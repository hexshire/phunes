//! Opus con libopus (la de xiph, 1.3.1, pasada a Rust: `unsafe_libopus`). Se codifica en
//! mono, voz, 8 kbps; en cuadros de 60 ms (con 8 kbps, cuadros más cortos gastan más en
//! el WebM que en el sonido). Se decodifica siempre a 48 kHz, mono.

use unsafe_libopus::{
    OPUS_APPLICATION_VOIP, OPUS_GET_LOOKAHEAD_REQUEST, OPUS_OK, OPUS_SET_BITRATE_REQUEST, OPUS_SET_COMPLEXITY_REQUEST, OPUS_SET_SIGNAL_REQUEST, OPUS_SET_VBR_REQUEST,
    OPUS_SIGNAL_VOICE, OpusDecoder, OpusEncoder, opus_decode_float, opus_decoder_create, opus_decoder_destroy, opus_encode_float, opus_encoder_create,
    opus_encoder_ctl, opus_encoder_destroy,
};

/// Opus va siempre a 48 kHz (lo de adentro del códec es otra cosa).
pub const TASA: u32 = 48_000;
/// Lo que se le pide al códec (bits por segundo).
pub const BITS: i32 = 8_000;
/// Un cuadro: 60 ms.
pub const CUADRO_MS: u64 = 60;
pub const CUADRO: usize = (TASA as usize / 1000) * CUADRO_MS as usize;
/// Lo más largo que puede decodificar un paquete (120 ms).
const MAX_CUADRO: usize = TASA as usize / 1000 * 120;

/// El codificador: junta lo que llega y entrega un paquete por cuadro.
pub struct Codificador {
    st: *mut OpusEncoder,
    /// Lo que adelanta el códec: el `pre_skip` de la cabecera (muestras a 48 kHz).
    pub pre_skip: u16,
    resto: Vec<f32>,
    /// Las muestras de verdad que entraron (sin el relleno del último cuadro).
    pub muestras: u64,
}

// El estado del codificador es memoria propia (libopus no usa nada de afuera): se puede mover de hilo.
unsafe impl Send for Codificador {}

impl Codificador {
    pub fn nuevo() -> Result<Codificador, String> {
        let mut error = 0;
        // SAFETY: parámetros válidos; el puntero se revisa antes de usarlo y se libera en `drop`.
        let st = unsafe { opus_encoder_create(TASA as i32, 1, OPUS_APPLICATION_VOIP, &mut error) };
        if st.is_null() || error != OPUS_OK {
            return Err(format!("opus encoder: {error}"));
        }
        let mut adelanto = 0i32;
        // SAFETY: `st` es un codificador vivo; cada pedido lleva el tipo de argumento que espera.
        unsafe {
            opus_encoder_ctl!(st, OPUS_SET_BITRATE_REQUEST, BITS);
            opus_encoder_ctl!(st, OPUS_SET_VBR_REQUEST, 1);
            opus_encoder_ctl!(st, OPUS_SET_COMPLEXITY_REQUEST, 10);
            opus_encoder_ctl!(st, OPUS_SET_SIGNAL_REQUEST, OPUS_SIGNAL_VOICE);
            opus_encoder_ctl!(st, OPUS_GET_LOOKAHEAD_REQUEST, &mut adelanto);
        }
        Ok(Codificador { st, pre_skip: adelanto.clamp(0, i32::from(u16::MAX)) as u16, resto: Vec::with_capacity(CUADRO), muestras: 0 })
    }

    fn cuadro(&mut self, pcm: &[f32], salida: &mut Vec<Vec<u8>>) -> Result<(), String> {
        let mut paquete = vec![0u8; 1500];
        // SAFETY: `pcm` tiene un cuadro entero y `paquete` el lugar que se dice.
        let n = unsafe { opus_encode_float(self.st, pcm.as_ptr(), CUADRO as i32, paquete.as_mut_ptr(), paquete.len() as i32) };
        if n < 0 {
            return Err(format!("opus encode: {n}"));
        }
        paquete.truncate(n as usize);
        salida.push(paquete);
        Ok(())
    }

    /// Agrega muestras (mono, 48 kHz, -1..1); los cuadros que se completan van a `salida`.
    pub fn empujar(&mut self, pcm: &[f32], salida: &mut Vec<Vec<u8>>) -> Result<(), String> {
        self.muestras += pcm.len() as u64;
        let mut pcm = pcm;
        while !pcm.is_empty() {
            let falta = CUADRO - self.resto.len();
            let (ahora, despues) = pcm.split_at(falta.min(pcm.len()));
            self.resto.extend_from_slice(ahora);
            pcm = despues;
            if self.resto.len() == CUADRO {
                let cuadro = std::mem::take(&mut self.resto);
                self.cuadro(&cuadro, salida)?;
                self.resto = cuadro;
                self.resto.clear();
            }
        }
        Ok(())
    }

    /// Lo que quedó (más lo que adelanta el códec), completado con silencio.
    pub fn terminar(&mut self, salida: &mut Vec<Vec<u8>>) -> Result<(), String> {
        let mut falta = self.resto.len() + usize::from(self.pre_skip);
        while falta > 0 {
            let mut cuadro = std::mem::take(&mut self.resto);
            cuadro.resize(CUADRO, 0.0);
            self.cuadro(&cuadro, salida)?;
            falta = falta.saturating_sub(CUADRO);
        }
        Ok(())
    }
}

impl Drop for Codificador {
    fn drop(&mut self) {
        // SAFETY: lo creó `opus_encoder_create` y no se usa más.
        unsafe { opus_encoder_destroy(self.st) }
    }
}

struct Decodificador(*mut OpusDecoder);

impl Drop for Decodificador {
    fn drop(&mut self) {
        // SAFETY: lo creó `opus_decoder_create` y no se usa más.
        unsafe { opus_decoder_destroy(self.0) }
    }
}

/// Decodifica los paquetes de una nota: mono, 48 kHz, sin el `pre_skip` del principio. Un paquete roto
/// se salta: suena un hueco, no se corta todo.
pub fn decodificar(pre_skip: u16, paquetes: &[Vec<u8>]) -> Result<Vec<f32>, String> {
    let mut error = 0;
    // SAFETY: parámetros válidos; el puntero se revisa y se libera al salir (`Decodificador`).
    let st = unsafe { opus_decoder_create(TASA as i32, 1, &mut error) };
    if st.is_null() || error != OPUS_OK {
        return Err(format!("opus decoder: {error}"));
    }
    let d = Decodificador(st);
    let mut pcm = Vec::with_capacity(paquetes.len() * CUADRO);
    let mut cuadro = vec![0f32; MAX_CUADRO];
    let mut buenos = 0;
    for p in paquetes.iter().filter(|p| !p.is_empty() && p.len() < i32::MAX as usize) {
        // SAFETY: `p` y `cuadro` tienen los largos que se dicen; `d.0` es un decodificador vivo.
        let n = unsafe { opus_decode_float(d.0, p.as_ptr(), p.len() as i32, cuadro.as_mut_ptr(), MAX_CUADRO as i32, 0) };
        if n > 0 {
            buenos += 1;
            pcm.extend_from_slice(&cuadro[..n as usize]);
        }
    }
    if buenos == 0 {
        return Err("no audio".into());
    }
    let saltar = usize::from(pre_skip).min(pcm.len());
    pcm.drain(..saltar);
    Ok(pcm)
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;

    /// Un tono como el del micrófono de mentira: 440 Hz con un poco de 660, a media voz.
    pub fn tono(segundos: f64, tasa: u32) -> Vec<f32> {
        let n = (segundos * f64::from(tasa)) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(tasa);
                (0.3 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() + 0.1 * (2.0 * std::f64::consts::PI * 660.0 * t).sin()) as f32
            })
            .collect()
    }

    pub fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64).sqrt()
    }

    #[test]
    fn ida_y_vuelta() {
        let original = tono(3.0, TASA);
        let mut c = Codificador::nuevo().unwrap();
        assert!(c.pre_skip > 0 && c.pre_skip < 1000, "pre_skip {}", c.pre_skip);
        let mut paquetes = vec![];
        // De a trozos desparejos, como llegan del micrófono.
        for trozo in original.chunks(1234) {
            c.empujar(trozo, &mut paquetes).unwrap();
        }
        c.terminar(&mut paquetes).unwrap();
        assert_eq!(c.muestras, original.len() as u64);
        let bytes: usize = paquetes.iter().map(Vec::len).sum();
        // 8 kbps: unos 1000 bytes por segundo (VBR: algo más o algo menos).
        assert!((1_500..=5_000).contains(&bytes), "{bytes} bytes en 3 s");
        let pcm = decodificar(c.pre_skip, &paquetes).unwrap();
        // Dura lo mismo (más el relleno del último cuadro, a lo sumo un cuadro).
        assert!(pcm.len() >= original.len() && pcm.len() <= original.len() + CUADRO, "{} contra {}", pcm.len(), original.len());
        // Y suena: la energía del medio queda cerca de la del tono (a 8 kbps no es idéntica).
        let (a, b) = (rms(&original[TASA as usize / 2..TASA as usize * 5 / 2]), rms(&pcm[TASA as usize / 2..TASA as usize * 5 / 2]));
        assert!((b / a - 1.0).abs() < 0.35, "rms {a} contra {b}");
        // Un paquete roto no corta todo.
        let mut rotos = paquetes.clone();
        rotos[3] = vec![0xFF; 3];
        assert!(decodificar(c.pre_skip, &rotos).unwrap().len() >= original.len() - CUADRO);
        assert!(decodificar(0, &[vec![]]).is_err());
    }
}
