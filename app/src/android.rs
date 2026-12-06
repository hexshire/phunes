//! Phunes en Android: la misma app (egui) dentro de GameActivity (`android-activity`, por winit), en la APK
//! que arma app/android. Lo que en Android no anda como en escritorio se resuelve acá y en un poco de Kotlin
//! (`Principal`, la Activity, y `Nativo`, lo que Kotlin le avisa a Rust):
//!
//! - El teclado: winit lo muestra y lo esconde (`set_ime_allowed`), pero no pasa lo que se escribe:
//!   GameActivity lo manda como el estado entero del texto, no como teclas. Cada cuadro se compara ese estado
//!   con el anterior y la diferencia va a egui como borrar, texto y Enter (`teclado`). El de una contraseña
//!   no sugiere ni aprende (`es_contrasena`).
//! - Los bordes: la ventana va de borde a borde y las barras del sistema y el teclado la tapan. Kotlin
//!   avisa cuánto y egui deja ese margen (`safe_area_insets`): lo de abajo queda arriba del teclado.
//! - Atrás: cierra lo que esté encima (como Escape), vuelve de la sala a la lista o manda la app al fondo.
//! - Copiar va al portapapeles del sistema (`despues`); pegar, desde el del teclado (llega como texto).
//! - Lo guardado va en la carpeta privada de la app (`files/phunes`).
//! - El micrófono: el permiso se pide al grabar la primera nota (`permiso_del_microfono`).
//! - Avisos del sistema y elegir archivos: todavía no (`aparatos`, `archivos`).
//! - Lo que la app escribe en stderr (y los pánicos) va al registro del sistema: `adb logcat -s phunes`.

use std::ffi::{CString, c_char, c_int, c_void};
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::Duration;

use android_activity::AndroidApp;
use android_activity::input::{TextInputState, TextSpan};
use eframe::egui;
use jni::objects::{JObject, JValue};
use jni::{jni_sig, jni_str};

use crate::aparatos::{Aparatos, FallaMic};
use crate::teclado;
use crate::ui::{App, Opciones};

/// La Activity de ahora (GameActivity crea una por proceso: ver `android_main`).
static ACTIVIDAD: Mutex<Option<AndroidApp>> = Mutex::new(None);
/// La ventana, para despertarla desde Kotlin (otro hilo).
static VENTANA: Mutex<Option<egui::Context>> = Mutex::new(None);
/// Lo que tapan las barras del sistema y el teclado (píxeles): izquierda, arriba, derecha, abajo.
static BORDES: [AtomicI32; 4] = [const { AtomicI32::new(0) }; 4];
/// El teclado se escondió (lo cerró la persona, con atrás o su botón).
static TECLADO_SE_FUE: AtomicBool = AtomicBool::new(false);
/// Se tocó Enter (o "listo", "enviar") en el teclado.
static ENTER: AtomicBool = AtomicBool::new(false);
/// Se pidió atrás (el gesto o el botón).
static ATRAS: AtomicBool = AtomicBool::new(false);
/// Quien espera la respuesta del permiso del micrófono.
static PERMISO: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);
/// Lo que ya pasó del teclado a egui.
static TECLADO: Mutex<Teclado> = Mutex::new(Teclado { texto: String::new(), foco: None, tipo: None });
/// Los campos de contraseña (los anota `es_contrasena`).
const CONTRASENA: &str = "android-contrasena";

fn tomar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// La entrada de la APK: GameActivity carga libphunes_app.so y llama a esta en su propio hilo.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    al_registro();
    *tomar(&ACTIVIDAD) = Some(app.clone());
    let Some(privada) = app.internal_data_path() else {
        eprintln!("phunes: no private folder");
        return;
    };
    let carpeta = privada.join("phunes");
    let candado = match crate::candado(&carpeta) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("phunes: {e}");
            return;
        }
    };
    let opciones = eframe::NativeOptions { android_app: Some(app), viewport: egui::ViewportBuilder::default().with_title("Phunes"), ..Default::default() };
    let resultado = eframe::run_native(
        "Phunes",
        opciones,
        Box::new(move |cc| {
            *tomar(&VENTANA) = Some(cc.egui_ctx.clone());
            Ok(Box::new(App::nueva(cc, Opciones { carpeta, elector: Box::new(crate::archivos::Sistema), aparatos: Aparatos::del_sistema() })))
        }),
    );
    drop(candado);
    if let Err(e) = resultado {
        eprintln!("phunes: cannot open the window: {e}");
    }
    // winit no deja armar otro bucle de eventos en el mismo proceso: si Android vuelve a abrir la app, que
    // sea en uno nuevo (lo guardado ya está escrito: el motor lo guarda entero en cada cambio).
    std::process::exit(0);
}

fn despertar() {
    if let Some(v) = tomar(&VENTANA).as_ref() {
        v.request_repaint();
    }
}

// ───────────── cada cuadro ─────────────

/// Antes de cada cuadro (`raw_input_hook`): los bordes, atrás y el teclado.
pub(crate) fn entrada(app: &mut App, ctx: &egui::Context, raw: &mut egui::RawInput) {
    let ppp = raw.viewports.get(&raw.viewport_id).and_then(|v| v.native_pixels_per_point).unwrap_or(1.0) * ctx.zoom_factor();
    let borde = |i: usize| BORDES[i].load(Ordering::Relaxed).max(0) as f32 / ppp.max(0.1);
    raw.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left: borde(0), top: borde(1), right: borde(2), bottom: borde(3) }));
    // En el teléfono, la caja no toma el foco sola (al elegir una sala, al cerrar una ventana): el teclado
    // taparía la mitad de la pantalla sin que se lo pida.
    app.caja.enfocar = false;
    // Atrás llega siempre por Kotlin (el gesto y el botón); el botón llega además como tecla (winit), que
    // se descarta para no hacerlo dos veces.
    raw.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::BrowserBack, .. }));
    if ATRAS.swap(false, Ordering::Relaxed) {
        if app.visor.is_some() || app.modal.is_some() || app.contacto.is_some() {
            teclado::tecla(&mut raw.events, egui::Key::Escape);
        } else if app.foto().abierto && app.chat.en_sala && crate::ui::angosta(ctx) {
            app.chat.en_sala = false;
        } else {
            al_fondo();
        }
    }
    let actividad = tomar(&ACTIVIDAD).clone();
    if let Some(a) = actividad {
        del_teclado(&a, ctx, raw);
    }
}

/// Después de cada cuadro: lo copiado va al portapapeles del sistema (egui-winit solo tiene uno propio en
/// Android).
pub(crate) fn despues(ctx: &egui::Context) {
    let copiado: Vec<String> = ctx.output(|o| {
        o.commands
            .iter()
            .filter_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    });
    for t in copiado {
        copiar(&t);
    }
}

// ───────────── el teclado ─────────────

struct Teclado {
    /// El texto del teclado que ya pasó a egui.
    texto: String,
    /// El campo con el foco.
    foco: Option<egui::Id>,
    /// El tipo de teclado pedido (`TIPO_*`).
    tipo: Option<i32>,
}

/// Los tipos de teclado (`Principal.tipoDeTeclado`): texto ("listo"), la caja de la sala ("enviar") y
/// contraseña.
const TIPO_TEXTO: i32 = 0;
const TIPO_CAJA: i32 = 1;
const TIPO_CONTRASENA: i32 = 2;

/// Lo que llama la caja de una contraseña en cada cuadro: queda anotada (antes de que tenga el foco, así su
/// teclado ya sale de contraseña).
pub(crate) fn es_contrasena(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(CONTRASENA).with(id), true));
}

/// Lo que cambió en el texto del teclado pasa a egui (`teclado::eventos`). El teclado tiene su propio texto
/// (para sugerir y corregir): se lo vacía cada vez que el foco cambia de campo y después de un Enter.
fn del_teclado(actividad: &AndroidApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    let mut t = tomar(&TECLADO);
    let campo = || ctx.memory(|m| m.focused()).filter(|id| egui::text_edit::TextEditState::load(ctx, *id).is_some());
    if TECLADO_SE_FUE.swap(false, Ordering::Relaxed) && campo().is_some() {
        // Cerró el teclado sin salir del campo: se suelta el foco, para que tocarlo de nuevo lo vuelva a abrir.
        ctx.memory_mut(|m| m.stop_text_input());
    }
    let foco = campo();
    if foco != t.foco {
        t.foco = foco;
        vaciar(actividad, &mut t);
        match foco {
            Some(id) => {
                let contrasena = ctx.data(|d| d.get_temp::<bool>(egui::Id::new(CONTRASENA).with(id))).unwrap_or(false);
                let tipo = if contrasena {
                    TIPO_CONTRASENA
                } else if id == egui::Id::new(crate::ui::CAJA) {
                    TIPO_CAJA
                } else {
                    TIPO_TEXTO
                };
                if t.tipo != Some(tipo) {
                    t.tipo = Some(tipo);
                    llamar_tipo(tipo);
                }
                // egui-winit lo pide una sola vez (al primer campo, y puede ser antes de que la ventana
                // esté lista): se pide en cada campo nuevo.
                actividad.show_soft_input(false);
            }
            None => actividad.hide_soft_input(false),
        }
    }
    let estado = actividad.text_input_state();
    let mut enter = false;
    if estado.text != t.texto {
        if foco.is_some() {
            let (eventos, hubo_enter) = teclado::eventos(&t.texto, &estado.text);
            raw.events.extend(eventos);
            enter = hubo_enter;
        }
        t.texto = estado.text;
    }
    if ENTER.swap(false, Ordering::Relaxed) && foco.is_some() {
        teclado::tecla(&mut raw.events, egui::Key::Enter);
        enter = true;
    }
    // Con Enter lo escrito se fue (se mandó, se entró): el teclado empieza de nuevo.
    if enter {
        vaciar(actividad, &mut t);
    }
}

fn vaciar(actividad: &AndroidApp, t: &mut Teclado) {
    t.texto.clear();
    actividad.set_text_input_state(TextInputState { text: String::new(), selection: TextSpan { start: 0, end: 0 }, compose_region: None });
}

// ───────────── lo que llama Kotlin (`Nativo`) ─────────────

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_bordes(_env: *mut c_void, _clase: *mut c_void, izquierda: i32, arriba: i32, derecha: i32, abajo: i32) {
    for (b, v) in BORDES.iter().zip([izquierda, arriba, derecha, abajo]) {
        b.store(v, Ordering::Relaxed);
    }
    despertar();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_cambioElTexto(_env: *mut c_void, _clase: *mut c_void) {
    despertar();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_tecladoVisible(_env: *mut c_void, _clase: *mut c_void, visible: u8) {
    if visible == 0 {
        TECLADO_SE_FUE.store(true, Ordering::Relaxed);
        despertar();
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_enter(_env: *mut c_void, _clase: *mut c_void) {
    ENTER.store(true, Ordering::Relaxed);
    despertar();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_atras(_env: *mut c_void, _clase: *mut c_void) {
    ATRAS.store(true, Ordering::Relaxed);
    despertar();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_hexshire_phunes_Nativo_alPermiso(_env: *mut c_void, _clase: *mut c_void, concedido: u8) {
    if let Some(e) = tomar(&PERMISO).take() {
        let _ = e.send(concedido != 0);
    }
}

// ───────────── lo que Rust le pide a Kotlin (`Principal`) ─────────────

/// Corre `f` con la Activity, en este hilo (enganchado a la máquina de Java si hace falta).
fn con_actividad<T>(f: impl FnOnce(&mut jni::Env, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let app = tomar(&ACTIVIDAD).clone()?;
    // SAFETY: el puntero es el de la máquina de Java de este proceso (lo da android-activity).
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let actividad = app.activity_as_ptr() as jni::sys::jobject;
    let r = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        // SAFETY: una referencia global que android-activity tiene mientras viva `app`; `Cast` no la borra.
        let actividad = unsafe { env.as_cast_raw::<JObject>(&actividad)? };
        f(env, &actividad)
    });
    r.map_err(|e| eprintln!("phunes: android: {e}")).ok()
}

/// La app al fondo (atrás sin nada más que cerrar): queda abierta, como con el botón de inicio.
fn al_fondo() {
    con_actividad(|env, a| env.call_method(a, jni_str!("alFondo"), jni_sig!("()V"), &[])?.v());
}

fn llamar_tipo(tipo: i32) {
    con_actividad(|env, a| env.call_method(a, jni_str!("tipoDeTeclado"), jni_sig!("(I)V"), &[JValue::Int(tipo)])?.v());
}

fn copiar(texto: &str) {
    con_actividad(|env, a| {
        let s = env.new_string(texto)?;
        env.call_method(a, jni_str!("copiar"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&s)])?.v()
    });
}

/// El permiso del micrófono: si no está, lo pide (Android pregunta) y espera la respuesta. Corre en el
/// hilo de la grabación.
pub(crate) fn permiso_del_microfono() -> Result<(), FallaMic> {
    let (envia, recibe) = mpsc::channel();
    *tomar(&PERMISO) = Some(envia);
    let ya = con_actividad(|env, a| env.call_method(a, jni_str!("pedirMicrofono"), jni_sig!("()Z"), &[])?.z()).ok_or(FallaMic::Otra)?;
    if ya {
        tomar(&PERMISO).take();
        return Ok(());
    }
    match recibe.recv_timeout(Duration::from_secs(120)) {
        Ok(true) => Ok(()),
        _ => Err(FallaMic::Denegado),
    }
}

// ───────────── el registro ─────────────

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prioridad: c_int, etiqueta: *const c_char, texto: *const c_char) -> c_int;
}

/// stderr (los `eprintln!` de la app y los pánicos) va al registro del sistema, con la etiqueta "phunes".
fn al_registro() {
    static UNA_VEZ: std::sync::Once = std::sync::Once::new();
    UNA_VEZ.call_once(|| {
        let mut extremos = [0 as c_int; 2];
        // SAFETY: `pipe` llena los dos descriptores; `dup2` pone el de escritura en lugar de stderr.
        let lectura = unsafe {
            if libc::pipe(extremos.as_mut_ptr()) != 0 {
                return;
            }
            libc::dup2(extremos[1], libc::STDERR_FILENO);
            libc::close(extremos[1]);
            std::fs::File::from_raw_fd(extremos[0])
        };
        std::thread::spawn(move || {
            for linea in BufReader::new(lectura).lines().map_while(Result::ok) {
                let Ok(texto) = CString::new(linea.replace('\0', " ")) else { continue };
                // SAFETY: dos textos terminados en cero que viven lo que dura la llamada. 5: ANDROID_LOG_WARN.
                unsafe { __android_log_write(5, c"phunes".as_ptr(), texto.as_ptr()) };
            }
        });
    });
}
