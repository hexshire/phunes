//! Lo que la app usa de la máquina, detrás de rasgos para que las pruebas pongan los suyos: el micrófono,
//! el parlante, los avisos del sistema y si el sistema pide no mover las cosas en la pantalla.
//!
//! Los de verdad: cpal (CoreAudio, ALSA, WASAPI, AAudio), notify-rust y, en macOS, AVFoundation (el permiso
//! del micrófono) y AppKit ("reducir movimiento"); en Android, el permiso del micrófono lo pide `android`.
//! Los de mentira (`mentira`): un micrófono que da un tono, un parlante y unos avisos que anotan lo que les
//! llega.

use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Muestras mono (-1..1) a una tasa.
#[derive(Clone, Debug)]
pub struct Pcm {
    pub muestras: Arc<Vec<f32>>,
    pub tasa: u32,
}

impl Pcm {
    pub fn segundos(&self) -> f64 {
        self.muestras.len() as f64 / f64::from(self.tasa.max(1))
    }
}

/// Lo que está sonando. Soltarlo lo calla.
pub trait Sonando {
    /// Por dónde va (segundos).
    fn segundos(&self) -> f64;
    fn termino(&self) -> bool;
}

pub trait Parlante {
    fn tocar(&mut self, pcm: Pcm) -> Result<Box<dyn Sonando>, String>;
}

/// Por qué no se abrió el micrófono.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallaMic {
    Denegado,
    SinMicrofono,
    Otra,
}

impl FallaMic {
    /// Lo que dice el aviso.
    pub fn texto(self) -> &'static str {
        match self {
            FallaMic::Denegado => "microphone denied",
            FallaMic::SinMicrofono => "no microphone",
            FallaMic::Otra => "microphone error",
        }
    }
}

/// Lo que capta el micrófono, mono, desde otro hilo.
pub type Entrega = Box<dyn FnMut(&[f32]) + Send>;

pub trait Microfono: Send + Sync {
    /// Abre el micrófono (puede esperar el permiso): lo que devuelve lo tiene abierto mientras viva, y la
    /// tasa de lo que entrega.
    fn abrir(&self, entrega: Entrega) -> Result<(Box<dyn Any>, u32), FallaMic>;
}

/// Un aviso del sistema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notificacion {
    pub titulo: String,
    pub cuerpo: String,
    /// Con el sonido del sistema ("notification sound").
    pub sonido: bool,
}

pub trait Notificador {
    fn avisar(&self, n: &Notificacion);
}

/// Todo junto, como lo recibe la app.
pub struct Aparatos {
    pub microfono: Arc<dyn Microfono>,
    pub parlante: Box<dyn Parlante>,
    pub notificador: Box<dyn Notificador>,
    /// ¿El sistema pide reducir el movimiento? (se mira en cada sacudida)
    pub quieto: fn() -> bool,
}

impl Aparatos {
    pub fn del_sistema() -> Aparatos {
        Aparatos { microfono: Arc::new(MicrofonoCpal), parlante: Box::new(ParlanteCpal), notificador: Box::new(NotificadorSistema), quieto: movimiento_reducido }
    }
}

// ───────────── el parlante (cpal) ─────────────

/// Por dónde va lo que suena: la posición en la fuente, en 1/65536 de muestra.
struct Avance {
    pos: AtomicU64,
    fin: AtomicBool,
}

struct SonandoCpal {
    _flujo: cpal::Stream,
    avance: Arc<Avance>,
    tasa: u32,
}

impl Sonando for SonandoCpal {
    fn segundos(&self) -> f64 {
        (self.avance.pos.load(Ordering::Relaxed) >> 16) as f64 / f64::from(self.tasa.max(1))
    }
    fn termino(&self) -> bool {
        self.avance.fin.load(Ordering::Relaxed)
    }
}

/// El parlante de verdad: la salida de audio de fábrica del sistema.
pub struct ParlanteCpal;

/// Un flujo de salida de muestras `T` que recorre `pcm` (a la tasa del aparato, de a `canales`).
fn salida<T: cpal::SizedSample + cpal::FromSample<f32>>(
    aparato: &cpal::Device,
    config: cpal::StreamConfig,
    pcm: Pcm,
    avance: Arc<Avance>,
) -> Result<cpal::Stream, cpal::Error> {
    use cpal::traits::DeviceTrait;
    let canales = usize::from(config.channels.max(1));
    let paso = ((f64::from(pcm.tasa) / f64::from(config.sample_rate.max(1))) * 65536.0) as u64;
    let m = pcm.muestras;
    aparato.build_output_stream::<T, _, _>(
        config,
        move |datos: &mut [T], _| {
            let mut pos = avance.pos.load(Ordering::Relaxed);
            for cuadro in datos.chunks_mut(canales) {
                let i = (pos >> 16) as usize;
                let f = (pos & 0xFFFF) as f32 / 65536.0;
                let x = match (m.get(i), m.get(i + 1)) {
                    (Some(a), Some(b)) => a + (b - a) * f,
                    (Some(a), None) => *a,
                    _ => {
                        avance.fin.store(true, Ordering::Relaxed);
                        0.0
                    }
                };
                let v = T::from_sample(x);
                cuadro.iter_mut().for_each(|c| *c = v);
                if i < m.len() {
                    pos += paso;
                }
            }
            avance.pos.store(pos, Ordering::Relaxed);
        },
        |e| eprintln!("phunes: audio output: {e}"),
        None,
    )
}

impl Parlante for ParlanteCpal {
    fn tocar(&mut self, pcm: Pcm) -> Result<Box<dyn Sonando>, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let aparato = cpal::default_host().default_output_device().ok_or("no audio output")?;
        let elegida = aparato.default_output_config().map_err(|e| format!("audio output: {e}"))?;
        let avance = Arc::new(Avance { pos: AtomicU64::new(0), fin: AtomicBool::new(false) });
        let tasa = pcm.tasa;
        let config = elegida.config();
        let flujo = match elegida.sample_format() {
            cpal::SampleFormat::F32 => salida::<f32>(&aparato, config, pcm, avance.clone()),
            cpal::SampleFormat::I16 => salida::<i16>(&aparato, config, pcm, avance.clone()),
            cpal::SampleFormat::U16 => salida::<u16>(&aparato, config, pcm, avance.clone()),
            cpal::SampleFormat::I32 => salida::<i32>(&aparato, config, pcm, avance.clone()),
            otro => return Err(format!("audio output: {otro} samples")),
        }
        .map_err(|e| format!("audio output: {e}"))?;
        flujo.play().map_err(|e| format!("audio output: {e}"))?;
        Ok(Box::new(SonandoCpal { _flujo: flujo, avance, tasa }))
    }
}

// ───────────── el micrófono (cpal) ─────────────

/// El micrófono de verdad: la entrada de fábrica del sistema.
pub struct MicrofonoCpal;

fn falla_de(e: &cpal::Error) -> FallaMic {
    match e.kind() {
        cpal::ErrorKind::PermissionDenied => FallaMic::Denegado,
        cpal::ErrorKind::DeviceNotAvailable => FallaMic::SinMicrofono,
        _ => FallaMic::Otra,
    }
}

/// Un flujo de entrada de muestras `T`: lo pasa a mono y se lo da a `entrega`.
fn entrada<T: cpal::SizedSample>(aparato: &cpal::Device, config: cpal::StreamConfig, mut entrega: Entrega) -> Result<cpal::Stream, cpal::Error>
where
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    use cpal::traits::DeviceTrait;
    let canales = usize::from(config.channels.max(1));
    let mut mono = Vec::new();
    aparato.build_input_stream::<T, _, _>(
        config,
        move |datos: &[T], _| {
            mono.clear();
            mono.extend(datos.chunks(canales).map(|c| c.iter().map(|x| f32::from_sample(*x)).sum::<f32>() / canales as f32));
            entrega(&mono);
        },
        |e| eprintln!("phunes: microphone: {e}"),
        None,
    )
}

impl Microfono for MicrofonoCpal {
    fn abrir(&self, entrega: Entrega) -> Result<(Box<dyn Any>, u32), FallaMic> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        #[cfg(target_os = "macos")]
        macos::permiso_del_microfono()?;
        #[cfg(target_os = "android")]
        crate::android::permiso_del_microfono()?;
        let aparato = cpal::default_host().default_input_device().ok_or(FallaMic::SinMicrofono)?;
        let elegida = aparato.default_input_config().map_err(|e| falla_de(&e))?;
        let tasa = elegida.sample_rate();
        let config = elegida.config();
        let flujo = match elegida.sample_format() {
            cpal::SampleFormat::F32 => entrada::<f32>(&aparato, config, entrega),
            cpal::SampleFormat::I16 => entrada::<i16>(&aparato, config, entrega),
            cpal::SampleFormat::I32 => entrada::<i32>(&aparato, config, entrega),
            cpal::SampleFormat::U16 => entrada::<u16>(&aparato, config, entrega),
            _ => return Err(FallaMic::Otra),
        }
        .map_err(|e| falla_de(&e))?;
        flujo.play().map_err(|e| falla_de(&e))?;
        Ok((Box::new(flujo), tasa))
    }
}

// ───────────── los avisos del sistema ─────────────

/// Los avisos de verdad (notify-rust): el Centro de notificaciones de macOS, el servicio de avisos del
/// escritorio en Linux (D-Bus), los "toasts" de Windows. Salen desde otro hilo: nunca traban la pantalla.
/// En Android todavía no hay: el aviso queda en el registro (falta pasarlo a `NotificationManager`).
pub struct NotificadorSistema;

#[cfg(target_os = "android")]
impl Notificador for NotificadorSistema {
    fn avisar(&self, n: &Notificacion) {
        eprintln!("phunes: notification (not shown on Android yet): {}", n.titulo);
    }
}

#[cfg(not(target_os = "android"))]
impl Notificador for NotificadorSistema {
    fn avisar(&self, n: &Notificacion) {
        let n = n.clone();
        std::thread::spawn(move || {
            #[cfg(target_os = "macos")]
            macos::elegir_aplicacion();
            let mut aviso = notify_rust::Notification::new();
            aviso.summary(&n.titulo).body(&n.cuerpo).appname("Phunes");
            if n.sonido {
                #[cfg(target_os = "macos")]
                aviso.sound_name("NSUserNotificationDefaultSoundName");
                #[cfg(all(unix, not(target_os = "macos")))]
                aviso.sound_name("message-new-instant");
                #[cfg(windows)]
                aviso.sound_name("Default");
            } else {
                #[cfg(all(unix, not(target_os = "macos")))]
                aviso.hint(notify_rust::Hint::SuppressSound(true));
            }
            if let Err(e) = aviso.show() {
                eprintln!("phunes: notification: {e}");
            }
        });
    }
}

/// ¿El sistema pide reducir el movimiento? Solo se sabe en macOS ("Reducir movimiento", en
/// Accesibilidad); en los demás, no.
pub fn movimiento_reducido() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::movimiento_reducido()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::FallaMic;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

    /// El permiso del micrófono: si todavía no se pidió, lo pide (macOS pregunta, en nombre de la app o,
    /// sin una app empaquetada, de la terminal que la abrió) y espera la respuesta.
    pub fn permiso_del_microfono() -> Result<(), FallaMic> {
        // SAFETY: una constante de AVFoundation, enlazada con el framework.
        let Some(tipo) = (unsafe { AVMediaTypeAudio }) else { return Err(FallaMic::Otra) };
        // SAFETY: llamadas de clase de AVCaptureDevice con un tipo de medio válido.
        let estado = unsafe { AVCaptureDevice::authorizationStatusForMediaType(tipo) };
        if estado == AVAuthorizationStatus::Authorized {
            return Ok(());
        }
        if estado != AVAuthorizationStatus::NotDetermined {
            return Err(FallaMic::Denegado);
        }
        let (envia, recibe) = mpsc::channel();
        let respuesta = block2::RcBlock::new(move |si: objc2::runtime::Bool| {
            let _ = envia.send(si.as_bool());
        });
        // SAFETY: el bloque vive lo que dura la llamada (AVFoundation lo copia).
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(tipo, &respuesta) };
        match recibe.recv_timeout(Duration::from_secs(120)) {
            Ok(true) => Ok(()),
            _ => Err(FallaMic::Denegado),
        }
    }

    /// El permiso del micrófono como está, sin pedirlo (para la prueba con los aparatos de verdad).
    #[cfg(test)]
    pub fn permiso_sin_pedir() -> &'static str {
        // SAFETY: como en `permiso_del_microfono`.
        let Some(tipo) = (unsafe { AVMediaTypeAudio }) else { return "unknown" };
        match unsafe { AVCaptureDevice::authorizationStatusForMediaType(tipo) } {
            AVAuthorizationStatus::Authorized => "authorized",
            AVAuthorizationStatus::NotDetermined => "not determined",
            AVAuthorizationStatus::Denied => "denied",
            _ => "restricted",
        }
    }

    /// Los avisos de macOS van a nombre de una app: la propia si está empaquetada; si no (el binario
    /// suelto), la Terminal (sin esto, mac-notification-sys los pone a nombre del Finder).
    pub fn elegir_aplicacion() {
        static UNA_VEZ: std::sync::Once = std::sync::Once::new();
        UNA_VEZ.call_once(|| {
            let propia = objc2_foundation::NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string());
            let _ = notify_rust::set_application(propia.as_deref().unwrap_or("com.apple.Terminal"));
        });
    }

    pub fn movimiento_reducido() -> bool {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
}

// ───────────── los de mentira (pruebas y conductor) ─────────────

pub mod mentira {
    //! Un micrófono que da un tono (a 44,1 kHz, para que la app tenga que pasarlo a 48), un parlante y
    //! unos avisos que anotan lo que les llega en un `Registro` compartido. Nada de esto toca la máquina.

    use super::*;
    use std::time::{Duration, Instant};

    /// Algo que sonó por el parlante de mentira.
    #[derive(Clone, Debug)]
    pub struct Tocada {
        pub segundos: f64,
        /// La energía (raíz del promedio de los cuadrados): 0 = silencio.
        pub energia: f64,
        pub tasa: u32,
    }

    #[derive(Default, Debug)]
    pub struct Registro {
        pub tocadas: Vec<Tocada>,
        pub avisos: Vec<Notificacion>,
        /// Cuántas veces se abrió el micrófono.
        pub aperturas: u32,
    }

    pub type Compartido = Arc<Mutex<Registro>>;

    pub fn energia(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64).sqrt()
    }

    /// El micrófono de mentira: un tono de 440 Hz con algo de 660, entregado de a 20 ms, `velocidad`
    /// veces más rápido que el reloj. Con `falla`, no abre.
    pub struct MicrofonoTono {
        pub registro: Compartido,
        pub velocidad: f64,
        pub falla: Option<FallaMic>,
    }

    pub const TASA_TONO: u32 = 44_100;

    struct Cerrar(Arc<AtomicBool>);

    impl Drop for Cerrar {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    impl Microfono for MicrofonoTono {
        fn abrir(&self, mut entrega: Entrega) -> Result<(Box<dyn Any>, u32), FallaMic> {
            if let Some(f) = self.falla {
                return Err(f);
            }
            if let Ok(mut r) = self.registro.lock() {
                r.aperturas += 1;
            }
            let cerrado = Arc::new(AtomicBool::new(false));
            let c = cerrado.clone();
            let velocidad = self.velocidad.max(0.1);
            std::thread::spawn(move || {
                let trozo = TASA_TONO as usize / 50;
                let mut n = 0usize;
                let empezo = Instant::now();
                let mut v = vec![0f32; trozo];
                while !c.load(Ordering::Relaxed) {
                    for (k, x) in v.iter_mut().enumerate() {
                        let t = (n + k) as f64 / f64::from(TASA_TONO);
                        *x = (0.3 * (std::f64::consts::TAU * 440.0 * t).sin() + 0.1 * (std::f64::consts::TAU * 660.0 * t).sin()) as f32;
                    }
                    entrega(&v);
                    n += trozo;
                    let debido = Duration::from_secs_f64(n as f64 / f64::from(TASA_TONO) / velocidad);
                    if let Some(falta) = debido.checked_sub(empezo.elapsed()) {
                        std::thread::sleep(falta);
                    }
                }
            });
            Ok((Box::new(Cerrar(cerrado)), TASA_TONO))
        }
    }

    struct SonandoFalso {
        empezo: Instant,
        total: f64,
    }

    impl Sonando for SonandoFalso {
        fn segundos(&self) -> f64 {
            self.empezo.elapsed().as_secs_f64().min(self.total)
        }
        fn termino(&self) -> bool {
            self.empezo.elapsed().as_secs_f64() >= self.total
        }
    }

    /// El parlante de mentira: anota lo que le dan y "suena" lo que dura, con el reloj.
    pub struct ParlanteFalso(pub Compartido);

    impl Parlante for ParlanteFalso {
        fn tocar(&mut self, pcm: Pcm) -> Result<Box<dyn Sonando>, String> {
            let total = pcm.segundos();
            if let Ok(mut r) = self.0.lock() {
                r.tocadas.push(Tocada { segundos: total, energia: energia(&pcm.muestras), tasa: pcm.tasa });
            }
            Ok(Box::new(SonandoFalso { empezo: Instant::now(), total }))
        }
    }

    pub struct NotificadorFalso(pub Compartido);

    impl Notificador for NotificadorFalso {
        fn avisar(&self, n: &Notificacion) {
            if let Ok(mut r) = self.0.lock() {
                r.avisos.push(n.clone());
            }
        }
    }

    fn nunca_quieto() -> bool {
        false
    }

    impl Aparatos {
        /// Todo de mentira, anotando en `registro`.
        pub fn de_mentira(registro: Compartido, velocidad: f64) -> Aparatos {
            Aparatos {
                microfono: Arc::new(MicrofonoTono { registro: registro.clone(), velocidad, falla: None }),
                parlante: Box::new(ParlanteFalso(registro.clone())),
                notificador: Box::new(NotificadorFalso(registro)),
                quieto: nunca_quieto,
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Con los aparatos de verdad de esta máquina (`cargo test -p phunes-app -- --ignored de_verdad`):
    /// una nota suena un segundo por el parlante, el micrófono se abre un segundo (solo si el permiso ya
    /// está dado: no lo pide) y sale un aviso del sistema. Lo que pasa queda en la salida.
    #[test]
    #[ignore]
    fn de_verdad() {
        use crate::sonido::{abrir, opus, webm};
        let mut c = opus::Codificador::nuevo().unwrap();
        let mut p = vec![];
        c.empujar(&opus::pruebas::tono(1.5, opus::TASA), &mut p).unwrap();
        c.terminar(&mut p).unwrap();
        let nota = abrir(1, &webm::armar(&p, opus::CUADRO_MS, c.pre_skip, 1500.0)).unwrap();
        match ParlanteCpal.tocar(nota) {
            Ok(s) => {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                eprintln!("speaker: played {:.2} s, ended: {}", s.segundos(), s.termino());
                assert!(s.segundos() > 0.5);
            }
            Err(e) => panic!("speaker: {e}"),
        }
        #[cfg(target_os = "macos")]
        let permiso = macos::permiso_sin_pedir();
        #[cfg(not(target_os = "macos"))]
        let permiso = "authorized";
        eprintln!("microphone permission: {permiso}");
        if permiso == "authorized" {
            let captado = Arc::new(Mutex::new(Vec::<f32>::new()));
            let c = captado.clone();
            match MicrofonoCpal.abrir(Box::new(move |m: &[f32]| c.lock().unwrap().extend_from_slice(m))) {
                Ok((abierto, tasa)) => {
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                    drop(abierto);
                    let v = captado.lock().unwrap();
                    eprintln!("microphone: {} samples at {tasa} Hz, energy {:.5}", v.len(), mentira::energia(&v));
                }
                Err(f) => eprintln!("microphone: {}", f.texto()),
            }
        }
        #[cfg(target_os = "macos")]
        macos::elegir_aplicacion();
        let r = notify_rust::Notification::new().summary("Phunes · prueba").body("New message").appname("Phunes").show();
        eprintln!("notification: {:?}", r.map(|_| "sent"));
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}
