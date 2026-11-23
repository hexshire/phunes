//! Grabar una nota (§8.1): `voice` abre el micrófono, una cuenta
//! regresiva dice cuánto queda, `stop` (o el tope de tamaño o de tiempo) corta, y lo grabado queda en la
//! vista previa hasta que se manda o se descarta. Una grabación a la vez, en una sala.
//!
//! La grabación corre en su propio hilo (abrir el micrófono puede esperar el permiso): pasa lo que llega
//! a 48 kHz, lo codifica en Opus y, al cortar, arma el WebM. La pantalla mira `Grabador::grabacion`.
//!
//! El tiempo es el del sonido grabado (las muestras), no el del reloj: con un micrófono de verdad es lo
//! mismo, y el de mentira de las pruebas puede ir más rápido.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use phunes_nucleo::sala5::{CODEC_OPUS, MAX_ADJUNTO};

use super::{Remuestreo, ds_de, opus, webm};
use crate::aparatos::Microfono;

/// Una nota nunca dura más que esto (segundos). El tope de verdad es el de bytes (`MAX_ADJUNTO`).
pub const TOPE_SEGUNDOS: u64 = 1500;
/// Con esto juntado se corta sola.
const TOPE_JUNTADO: f64 = 990_000.0;
/// Desde cuánto grabado (segundos) vale el ritmo medido para decir cuánto queda.
const MEDIR_DESDE: f64 = 1.0;
/// El "último tramo" con que se mide el ritmo de ahora (segundos), y lo mínimo que tiene que abarcar.
const VENTANA: f64 = 1.5;
const VENTANA_MINIMA: f64 = 0.5;
/// Al cortar tiene que quedar lugar para lo que entra en este tiempo (segundos).
const COLCHON: f64 = 1.0;
/// Más lejos que esto del final (segundos), la cuenta usa el promedio.
const CERCA: f64 = 30.0;
/// Cada cuánto se mide lo juntado (segundos de sonido): cada trozo de la grabación.
const MUESTRA: f64 = 0.25;

pub const NO_GRABA: &str = "can't record here";
pub const FALLO_GRABAR: &str = "recording failed";
pub const NADA_GRABADO: &str = "nothing recorded";
pub const MUY_LARGA: &str = "too long";

// ───────────── las cuentas ─────────────

/// El ritmo con que se viene juntando (bytes por segundo), de las `muestras` (segundos, bytes juntados):
/// (promedio desde la primera, el del último tramo). `None` hasta que haya un segundo medido.
fn ritmos(muestras: &[(f64, f64)]) -> Option<(f64, f64)> {
    let &(ahora, juntado) = muestras.last()?;
    if ahora < MEDIR_DESDE || juntado <= 0.0 {
        return None;
    }
    let desde_el_primero = match muestras.first() {
        Some(&(t, bytes)) if ahora - t >= VENTANA_MINIMA => (juntado - bytes) / (ahora - t),
        _ => 0.0,
    };
    let promedio = if desde_el_primero > 0.0 { desde_el_primero } else { juntado / ahora };
    let reciente = muestras
        .iter()
        .find(|(t, _)| ahora - t <= VENTANA)
        .filter(|(t, _)| ahora - t >= VENTANA_MINIMA)
        .map_or(0.0, |(t, bytes)| (juntado - bytes) / (ahora - t));
    Some((promedio, reciente))
}

/// El ritmo para cortar a tiempo: el mayor de los dos.
fn ritmo(muestras: &[(f64, f64)]) -> Option<f64> {
    ritmos(muestras).map(|(promedio, reciente)| promedio.max(reciente))
}

/// Con cuántos bytes juntados se corta: `TOPE_JUNTADO`, o antes si viene rápido.
pub fn tope_de_bytes(ritmo: Option<f64>) -> f64 {
    TOPE_JUNTADO.min(MAX_ADJUNTO as f64 - COLCHON * ritmo.unwrap_or(0.0)).max(0.0)
}

/// Los segundos que quedan, para la cuenta regresiva: el tope de tiempo hasta medir un segundo; después,
/// lo que falta para `tope_de_bytes` al ritmo medido, nunca más allá de `TOPE_SEGUNDOS`.
pub fn quedan_de(prometido: u32, pasado: f64, muestras: &[(f64, f64)]) -> u32 {
    let tope = TOPE_SEGUNDOS as f64;
    let total = match (ritmos(muestras), muestras.last()) {
        (Some((promedio, reciente)), Some(&(medido, juntado))) => {
            let falta = (tope_de_bytes(Some(promedio.max(reciente))) - juntado).max(0.0);
            let ritmo = if falta / promedio > CERCA { promedio } else { promedio.max(reciente) };
            medido + falta / ritmo
        }
        _ => f64::from(prometido),
    };
    (total.min(tope) - pasado.max(0.0)).ceil().max(0.0) as u32
}

/// ¿Se corta ya? Sin tiempo en la cuenta, o con lo juntado en el tope.
pub fn hay_que_cortar(quedan: u32, juntado: f64, muestras: &[(f64, f64)]) -> bool {
    quedan == 0 || juntado >= tope_de_bytes(ritmo(muestras))
}

// ───────────── la grabación ─────────────

/// La nota grabada, lista para mandar.
#[derive(Clone)]
pub struct Hecha {
    pub codec: u8,
    pub ds: u16,
    pub bytes: Arc<Vec<u8>>,
    /// En cuántas transacciones sale y lo que cuestan (wei, cuando se sabe).
    pub txs: usize,
    pub costo: Option<u128>,
}

/// Lo que muestra la caja de la sala.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grabacion {
    Nada,
    /// Abriendo el micrófono (o esperando el permiso), o terminando de armar la nota.
    Ocupado,
    Grabando { quedan: u32 },
    /// Una nota en la vista previa: su duración, bytes, transacciones y lo que cuesta.
    Lista { ds: u16, bytes: usize, txs: usize, costo: Option<u128> },
}

enum Fase {
    Nada,
    Pidiendo,
    Grabando { quedan: u32 },
    Cerrando,
    Lista(Hecha),
}

/// Lo que el hilo de la grabación le cuenta a la pantalla (con el turno de su grabación).
enum Noticia {
    Abierto,
    Quedan(u32),
    Hecha(Hecha),
    Falla(&'static str),
}

/// El micrófono de la app: una grabación a la vez.
pub struct Grabador {
    microfono: Arc<dyn Microfono>,
    pub sala: u64,
    fase: Fase,
    turno: u64,
    parar: Arc<AtomicBool>,
    envia: mpsc::Sender<(u64, Noticia)>,
    recibe: mpsc::Receiver<(u64, Noticia)>,
    /// Para redibujar cuando el hilo cuenta algo.
    despertar: Arc<Mutex<Option<eframe::egui::Context>>>,
}

impl Grabador {
    pub fn nuevo(microfono: Arc<dyn Microfono>) -> Grabador {
        let (envia, recibe) = mpsc::channel();
        Grabador { microfono, sala: 0, fase: Fase::Nada, turno: 0, parar: Arc::new(AtomicBool::new(true)), envia, recibe, despertar: Arc::new(Mutex::new(None)) }
    }

    /// Lo que se muestra en la caja de esa sala.
    pub fn grabacion(&self, sala: u64) -> Grabacion {
        if sala != self.sala {
            return Grabacion::Nada;
        }
        match &self.fase {
            Fase::Nada => Grabacion::Nada,
            Fase::Pidiendo | Fase::Cerrando => Grabacion::Ocupado,
            Fase::Grabando { quedan } => Grabacion::Grabando { quedan: *quedan },
            Fase::Lista(h) => Grabacion::Lista { ds: h.ds, bytes: h.bytes.len(), txs: h.txs, costo: h.costo },
        }
    }

    /// La sala con algo (pidiendo, grabando, una nota sin mandar).
    pub fn ocupada(&self) -> Option<u64> {
        (!matches!(self.fase, Fase::Nada)).then_some(self.sala)
    }

    /// ¿Hay un micrófono abierto (pidiéndose o grabando)?
    pub fn grabando(&self) -> bool {
        matches!(self.fase, Fase::Pidiendo | Fase::Grabando { .. })
    }

    pub fn hecha(&self) -> Option<&Hecha> {
        match &self.fase {
            Fase::Lista(h) => Some(h),
            _ => None,
        }
    }

    /// Lo que cuesta mandar la nota (si sigue siendo la misma).
    pub fn poner_costo(&mut self, turno: u64, wei: u128) {
        if let (Fase::Lista(h), true) = (&mut self.fase, turno == self.turno) {
            h.costo = Some(wei);
        }
    }

    pub fn turno(&self) -> u64 {
        self.turno
    }

    /// Suelta lo que haya (grabación en curso o nota sin mandar), sin avisar.
    pub fn descartar(&mut self) {
        self.turno += 1;
        self.parar.store(true, Ordering::Relaxed);
        self.fase = Fase::Nada;
    }

    /// El toque en `voice`: abre el micrófono y graba para esa sala (lo de antes se descarta).
    pub fn grabar(&mut self, ctx: &eframe::egui::Context, sala: u64) {
        if self.sala == sala && matches!(self.fase, Fase::Pidiendo | Fase::Grabando { .. } | Fase::Cerrando) {
            return;
        }
        self.descartar();
        self.sala = sala;
        self.fase = Fase::Pidiendo;
        if let Ok(mut d) = self.despertar.lock() {
            *d = Some(ctx.clone());
        }
        let parar = Arc::new(AtomicBool::new(false));
        self.parar = parar.clone();
        let (turno, microfono, envia, despertar) = (self.turno, self.microfono.clone(), self.envia.clone(), self.despertar.clone());
        let contar = move |n: Noticia| {
            let _ = envia.send((turno, n));
            if let Some(ctx) = despertar.lock().ok().and_then(|d| d.clone()) {
                ctx.request_repaint();
            }
        };
        let lanzado = std::thread::Builder::new().name("phunes-grabar".into()).spawn(move || grabar_en_hilo(microfono.as_ref(), &parar, contar));
        if lanzado.is_err() {
            self.fase = Fase::Nada;
            let _ = self.envia.send((self.turno, Noticia::Falla(NO_GRABA)));
        }
    }

    /// El toque en `stop` (o el cambio de sala): corta; lo grabado queda en la vista previa.
    pub fn parar(&mut self) {
        match self.fase {
            Fase::Grabando { .. } => {
                self.parar.store(true, Ordering::Relaxed);
                self.fase = Fase::Cerrando;
            }
            // Todavía se estaba pidiendo el micrófono: no hay nada que cortar.
            Fase::Pidiendo => self.descartar(),
            _ => {}
        }
    }

    /// Lo que contó el hilo: devuelve un error para el aviso (y la nota hecha, para estimar lo que cuesta).
    pub fn recibir(&mut self) -> (Option<&'static str>, bool) {
        let mut error = None;
        let mut lista = false;
        while let Ok((turno, n)) = self.recibe.try_recv() {
            if turno != self.turno {
                continue;
            }
            match n {
                Noticia::Abierto => {
                    if matches!(self.fase, Fase::Pidiendo) {
                        self.fase = Fase::Grabando { quedan: TOPE_SEGUNDOS as u32 };
                    }
                }
                Noticia::Quedan(q) => {
                    if let Fase::Grabando { quedan } = &mut self.fase {
                        *quedan = q;
                    }
                }
                Noticia::Hecha(h) => {
                    self.fase = Fase::Lista(h);
                    lista = true;
                }
                Noticia::Falla(e) => {
                    self.fase = Fase::Nada;
                    error = Some(e);
                }
            }
        }
        (error, lista)
    }
}

/// La grabación, en su hilo: abre el micrófono, codifica lo que llega hasta que le dicen que pare o se
/// llega al tope, y arma la nota.
fn grabar_en_hilo(microfono: &dyn Microfono, parar: &AtomicBool, contar: impl Fn(Noticia)) {
    let (envia, recibe) = mpsc::channel::<Vec<f32>>();
    let (abierto, tasa) = match microfono.abrir(Box::new(move |m: &[f32]| {
        let _ = envia.send(m.to_vec());
    })) {
        Ok(x) => x,
        Err(f) => return contar(Noticia::Falla(f.texto())),
    };
    if parar.load(Ordering::Relaxed) {
        return;
    }
    contar(Noticia::Abierto);
    let Ok(mut codificador) = opus::Codificador::nuevo() else { return contar(Noticia::Falla(FALLO_GRABAR)) };
    let mut remuestreo = Remuestreo::nuevo(tasa, opus::TASA);
    let mut paquetes: Vec<Vec<u8>> = vec![];
    let mut bytes = 0usize;
    let mut muestras: Vec<(f64, f64)> = vec![];
    let mut quedan = TOPE_SEGUNDOS as u32;
    while !parar.load(Ordering::Relaxed) {
        let trozo = match recibe.recv_timeout(Duration::from_millis(50)) {
            Ok(t) => t,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            // El micrófono se cerró solo (se desenchufó): lo grabado vale.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let antes = paquetes.len();
        if codificador.empujar(&remuestreo.empujar(&trozo), &mut paquetes).is_err() {
            return contar(Noticia::Falla(FALLO_GRABAR));
        }
        bytes += paquetes[antes..].iter().map(Vec::len).sum::<usize>();
        let pasado = codificador.muestras as f64 / f64::from(opus::TASA);
        if muestras.last().is_none_or(|(t, _)| pasado - t >= MUESTRA) {
            let juntado = webm::estimar(paquetes.len(), bytes, opus::CUADRO_MS) as f64;
            muestras.push((pasado, juntado));
            let ahora = quedan_de(TOPE_SEGUNDOS as u32, pasado, &muestras);
            if ahora != quedan {
                quedan = ahora;
                contar(Noticia::Quedan(quedan));
            }
            if hay_que_cortar(quedan, juntado, &muestras) {
                break;
            }
        }
    }
    drop(abierto);
    contar(match armar(codificador, paquetes) {
        Ok(h) => Noticia::Hecha(h),
        Err(e) => Noticia::Falla(e),
    });
}

/// La nota: lo que quedó en el codificador y el WebM.
fn armar(mut codificador: opus::Codificador, mut paquetes: Vec<Vec<u8>>) -> Result<Hecha, &'static str> {
    if codificador.muestras == 0 {
        return Err(NADA_GRABADO);
    }
    codificador.terminar(&mut paquetes).map_err(|_| FALLO_GRABAR)?;
    let ms = codificador.muestras as f64 * 1000.0 / f64::from(opus::TASA);
    let bytes = webm::armar(&paquetes, opus::CUADRO_MS, codificador.pre_skip, ms);
    if bytes.len() > MAX_ADJUNTO {
        return Err(MUY_LARGA);
    }
    let txs = txs_de(bytes.len());
    Ok(Hecha { codec: CODEC_OPUS, ds: ds_de(ms), bytes: Arc::new(bytes), txs, costo: None })
}

/// En cuántas transacciones sale una nota de tantos bytes: una, o una por marco (`partes`).
pub fn txs_de(bytes: usize) -> usize {
    use phunes_nucleo::sala5::{Adjunto, marcos_de};
    let que = Adjunto::Audio { codec: CODEC_OPUS, ds: 1 };
    if phunes_cliente::partes::va_en_partes(&que, bytes) { marcos_de(bytes) } else { 1 }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::aparatos::mentira::{MicrofonoTono, Registro};
    use crate::aparatos::FallaMic;
    use std::time::Instant;

    #[test]
    fn la_cuenta_regresiva() {
        // Antes de medir un segundo: el tope de tiempo.
        assert_eq!(quedan_de(1500, 0.5, &[(0.25, 300.0), (0.5, 600.0)]), 1500);
        // A unos 1150 bytes por segundo (lo que da la app): unos 14 minutos.
        let m: Vec<(f64, f64)> = (1..=40).map(|i| (f64::from(i) * 0.25, 160.0 + f64::from(i) * 0.25 * 1150.0)).collect();
        let q = quedan_de(1500, 10.0, &m);
        assert!((840..=860).contains(&q), "{q}");
        // Nunca más que el tope de tiempo, aunque venga lento.
        let lento: Vec<(f64, f64)> = (1..=40).map(|i| (f64::from(i) * 0.25, f64::from(i) * 10.0)).collect();
        assert_eq!(quedan_de(1500, 10.0, &lento), 1490);
        // El tope de bytes deja lugar para un segundo más.
        assert_eq!(tope_de_bytes(None), 990_000.0);
        assert_eq!(tope_de_bytes(Some(20_000.0)), 980_000.0);
        assert!(hay_que_cortar(0, 10.0, &m) && hay_que_cortar(5, 990_000.0, &m) && !hay_que_cortar(5, 500_000.0, &m));
    }

    #[test]
    fn transacciones() {
        assert_eq!((txs_de(1), txs_de(60_000)), (1, 1));
        assert!(txs_de(60_001) >= 1 && txs_de(200_000) >= 3 && txs_de(MAX_ADJUNTO) <= 20);
    }

    fn esperar(g: &mut Grabador, que: &str, mut f: impl FnMut(&mut Grabador) -> bool) -> Option<&'static str> {
        let hasta = Instant::now() + Duration::from_secs(30);
        loop {
            let (e, _) = g.recibir();
            if e.is_some() || f(g) {
                return e;
            }
            assert!(Instant::now() < hasta, "no llegó: {que}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn grabar_con_el_tono() {
        let ctx = eframe::egui::Context::default();
        let registro = Arc::new(Mutex::new(Registro::default()));
        // Diez veces más rápido que el reloj: 3 s de sonido en unos 0,3 s.
        let mut g = Grabador::nuevo(Arc::new(MicrofonoTono { registro: registro.clone(), velocidad: 10.0, falla: None }));
        g.grabar(&ctx, 7);
        assert_eq!(g.grabacion(7), Grabacion::Ocupado);
        assert_eq!(g.grabacion(8), Grabacion::Nada);
        esperar(&mut g, "grabando", |g| matches!(g.grabacion(7), Grabacion::Grabando { .. }));
        assert_eq!(g.grabacion(7), Grabacion::Grabando { quedan: 1500 });
        assert!(g.grabando());
        // Después del primer segundo, la cuenta baja a lo que da el ritmo de verdad.
        esperar(&mut g, "la cuenta medida", |g| matches!(g.grabacion(7), Grabacion::Grabando { quedan } if quedan < 1490));
        std::thread::sleep(Duration::from_millis(150));
        g.parar();
        assert_eq!(g.grabacion(7), Grabacion::Ocupado);
        assert!(esperar(&mut g, "la nota", |g| g.hecha().is_some()).is_none());
        let h = g.hecha().unwrap().clone();
        assert!(h.ds >= 15 && h.ds < 100, "{}", h.ds);
        assert_eq!((h.codec, h.txs), (CODEC_OPUS, 1));
        // Se escucha y dura lo que dice.
        let pcm = crate::sonido::abrir(h.codec, &h.bytes).unwrap();
        assert!((pcm.segundos() * 10.0 - f64::from(h.ds)).abs() <= 1.0);
        assert!(crate::aparatos::mentira::energia(&pcm.muestras) > 0.1);
        assert_eq!(registro.lock().unwrap().aperturas, 1);
        // Descartada, no queda nada.
        g.descartar();
        assert_eq!(g.grabacion(7), Grabacion::Nada);
        assert_eq!(g.ocupada(), None);
    }

    #[test]
    fn microfono_que_no_abre() {
        let ctx = eframe::egui::Context::default();
        for (falla, texto) in [(FallaMic::Denegado, "microphone denied"), (FallaMic::SinMicrofono, "no microphone"), (FallaMic::Otra, "microphone error")] {
            let mut g = Grabador::nuevo(Arc::new(MicrofonoTono { registro: Default::default(), velocidad: 1.0, falla: Some(falla) }));
            g.grabar(&ctx, 1);
            assert_eq!(esperar(&mut g, texto, |_| false), Some(texto));
            assert_eq!(g.grabacion(1), Grabacion::Nada);
        }
        // Cortar mientras se pide el micrófono: no queda nada.
        let mut g = Grabador::nuevo(Arc::new(MicrofonoTono { registro: Default::default(), velocidad: 1.0, falla: None }));
        g.grabar(&ctx, 1);
        g.parar();
        assert_eq!(g.grabacion(1), Grabacion::Nada);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(g.recibir(), (None, false));
        assert_eq!(g.grabacion(1), Grabacion::Nada);
    }

    #[test]
    fn nada_grabado_y_muy_larga() {
        let c = opus::Codificador::nuevo().unwrap();
        assert_eq!(armar(c, vec![]).err(), Some(NADA_GRABADO));
        // Más de 1 MB: no se arma (el tope corta antes; esto es por las dudas).
        let mut c = opus::Codificador::nuevo().unwrap();
        c.muestras = 48_000;
        let enorme = vec![vec![0u8; 1000]; 1100];
        assert_eq!(armar(c, enorme).err(), Some(MUY_LARGA));
    }
}
