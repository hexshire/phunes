//! Las notas de voz y el zumbido: lo que suena y lo que se graba (sin la pantalla).
//!
//! - Grabar (`grabar`): el micrófono (`aparatos::Microfono`), mono, pasado a 48 kHz, codificado en Opus a
//!   8 kbps (`opus`) y armado en un WebM (`webm`); sale con el códec 1 del marco.
//! - Escuchar (`notas`): los bytes de la nota (de la lectura, de lo propio, o pedidos al nodo por su tx)
//!   se leen (`webm::leer`), se decodifican a PCM (`opus`) y van al parlante (`aparatos::Parlante`), una
//!   nota a la vez. Solo Opus en WebM (códec 1): lo demás (códec 2, MP4/AAC) muestra su duración
//!   y "can't play here".
//! - El zumbido (`zumbido`): un sonido corto hecho acá.

pub mod grabar;
pub mod notas;
pub mod opus;
pub mod webm;

use std::sync::Arc;

use phunes_nucleo::sala5::CODEC_OPUS;

use crate::aparatos::Pcm;

/// ¿Se puede escuchar acá una nota de ese códec? Solo Opus en WebM.
pub fn puede_sonar(codec: u8) -> bool {
    codec == CODEC_OPUS
}

/// Los bytes de una nota, listos para el parlante (mono, 48 kHz).
pub fn abrir(codec: u8, bytes: &[u8]) -> Result<Pcm, &'static str> {
    if !puede_sonar(codec) {
        return Err("can't play here");
    }
    let leido = webm::leer(bytes)?;
    let pre_skip = webm::pre_skip_de(&leido.cabeza).ok_or("not an Opus voice note")?;
    let mut pcm = opus::decodificar(pre_skip, &leido.paquetes).map_err(|_| "can't play here")?;
    // Lo que dice Info (lo pone la app): sin el relleno del último cuadro.
    if let Some(ms) = leido.duracion_ms {
        let n = (ms * f64::from(opus::TASA) / 1000.0).round() as usize;
        if n > 0 && n < pcm.len() {
            pcm.truncate(n);
        }
    }
    Ok(Pcm { muestras: Arc::new(pcm), tasa: opus::TASA })
}

/// Milisegundos → décimas de segundo, como viajan en el marco.
pub fn ds_de(ms: f64) -> u16 {
    let ds = (ms / 100.0).round();
    if ds >= 1.0 { ds.min(f64::from(u16::MAX)) as u16 } else { 1 }
}

/// "0:12".
pub fn reloj(segundos: u32) -> String {
    format!("{}:{:02}", segundos / 60, segundos % 60)
}

/// Pasa muestras de una tasa a otra (interpolando entre vecinas: alcanza para voz a 8 kbps), de a trozos.
pub struct Remuestreo {
    paso: f64,
    /// Dónde cae la próxima salida, contando desde `previa` (0 = `previa`, 1 = el primero del trozo).
    t: f64,
    previa: f32,
}

impl Remuestreo {
    pub fn nuevo(desde: u32, hasta: u32) -> Remuestreo {
        Remuestreo { paso: f64::from(desde.max(1)) / f64::from(hasta.max(1)), t: 0.0, previa: 0.0 }
    }

    pub fn empujar(&mut self, entrada: &[f32]) -> Vec<f32> {
        if (self.paso - 1.0).abs() < f64::EPSILON {
            return entrada.to_vec();
        }
        let n = entrada.len();
        let mut salida = Vec::with_capacity((n as f64 / self.paso) as usize + 2);
        while self.t < n as f64 {
            let i = self.t as usize;
            let f = (self.t - i as f64) as f32;
            let a = if i == 0 { self.previa } else { entrada[i - 1] };
            let b = entrada[i];
            salida.push(a + (b - a) * f);
            self.t += self.paso;
        }
        if let Some(u) = entrada.last() {
            self.t -= n as f64;
            self.previa = *u;
        }
        salida
    }
}

pub mod zumbido {
    //! El zumbido: dos tonos graves y ásperos, de a ráfagas, lo que dura la sacudida.

    use std::sync::Arc;

    use crate::aparatos::Pcm;

    /// Lo que dura (segundos): lo mismo que la sacudida.
    pub const DURACION: f64 = 0.6;
    const VOLUMEN: f32 = 0.12;
    const RAFAGA: f64 = 0.055;
    const PAUSA: f64 = 0.03;
    const TASA: u32 = 48_000;

    /// Las ráfagas: cuándo empieza y termina cada una (segundos), enteras dentro de `DURACION`.
    pub fn rafagas() -> Vec<(f64, f64)> {
        let paso = RAFAGA + PAUSA;
        (0..).map(|i| f64::from(i) * paso).take_while(|inicio| inicio + RAFAGA <= DURACION).map(|inicio| (inicio, inicio + RAFAGA)).collect()
    }

    /// El sonido: un diente de sierra de 104 Hz y una cuadrada de 157 Hz, juntos, solo en las ráfagas.
    pub fn sonido() -> Pcm {
        let rafagas = rafagas();
        let n = (DURACION * f64::from(TASA)) as usize;
        let muestras = (0..n)
            .map(|k| {
                let t = k as f64 / f64::from(TASA);
                if !rafagas.iter().any(|(a, b)| t >= *a && t < *b) {
                    return 0.0;
                }
                let sierra = 2.0 * (t * 104.0).fract() - 1.0;
                let cuadrada = if (t * 157.0).fract() < 0.5 { 1.0 } else { -1.0 };
                VOLUMEN * (sierra + cuadrada) as f32
            })
            .collect();
        Pcm { muestras: Arc::new(muestras), tasa: TASA }
    }
}

#[cfg(test)]
mod pruebas {
    use super::opus::pruebas::{rms, tono};
    use super::*;

    #[test]
    fn remuestrear() {
        // 44,1 kHz → 48 kHz, de a trozos desparejos: el largo y la energía se mantienen.
        let original = tono(1.0, 44_100);
        let mut r = Remuestreo::nuevo(44_100, 48_000);
        let mut salida = vec![];
        for t in original.chunks(441 + 37) {
            salida.extend(r.empujar(t));
        }
        assert!((salida.len() as i64 - 48_000).abs() <= 2, "{}", salida.len());
        assert!((rms(&salida) / rms(&original) - 1.0).abs() < 0.02);
        // Sin cambio de tasa, igual.
        assert_eq!(Remuestreo::nuevo(48_000, 48_000).empujar(&[0.5, -0.5]), vec![0.5, -0.5]);
    }

    #[test]
    fn abrir_una_nota() {
        let mut c = opus::Codificador::nuevo().unwrap();
        let mut paquetes = vec![];
        let original = tono(2.0, opus::TASA);
        c.empujar(&original, &mut paquetes).unwrap();
        c.terminar(&mut paquetes).unwrap();
        let w = webm::armar(&paquetes, opus::CUADRO_MS, c.pre_skip, 2_000.0);
        let pcm = abrir(CODEC_OPUS, &w).unwrap();
        // Recortada a lo que dice Info: 2 s justos.
        assert_eq!(pcm.muestras.len(), 96_000);
        assert!(rms(&pcm.muestras) > 0.1);
        // Un MP4 (códec 2) no se escucha acá; lo roto tampoco, sin reventar.
        assert_eq!(abrir(2, &w).unwrap_err(), "can't play here");
        assert!(abrir(CODEC_OPUS, &w[..30]).is_err());
        assert!(abrir(CODEC_OPUS, b"nada").is_err());
    }

    #[test]
    fn el_zumbido() {
        let r = zumbido::rafagas();
        // Siete ráfagas cortas, en orden, dentro de lo que dura la sacudida.
        assert_eq!(r.len(), 7);
        assert!(r.windows(2).all(|p| p[1].0 > p[0].1) && r.last().unwrap().1 <= zumbido::DURACION);
        let s = zumbido::sonido();
        assert!((s.segundos() - zumbido::DURACION).abs() < 0.001);
        assert!(rms(&s.muestras) > 0.05 && s.muestras.iter().all(|x| x.abs() <= 0.25));
        // En las pausas, silencio.
        assert_eq!(s.muestras[(0.07 * 48_000.0) as usize], 0.0);
    }

    #[test]
    fn cuentas() {
        assert_eq!((ds_de(0.0), ds_de(149.0), ds_de(151.0), ds_de(65_432.0)), (1, 1, 2, 654));
        assert_eq!((reloj(0), reloj(65), reloj(1500)), ("0:00".to_string(), "1:05".to_string(), "25:00".to_string()));
        assert!(puede_sonar(1) && !puede_sonar(2) && !puede_sonar(0));
    }
}
