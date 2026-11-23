//! Los archivos de invitación que llegan de afuera de la ventana: los que se pasan al abrir la app
//! (`phunes <archivo>`: así abren un `.phunes` Windows y Linux) y los que manda macOS cuando se abre uno
//! con la app (doble clic, "abrir con": el evento "open documents", que AppKit le pasa al delegado de la
//! aplicación como `application:openURLs:`). Esperan en una cola hasta que la app puede mostrar "join".

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use eframe::egui;

static COLA: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// La ventana a despertar cuando llega uno (la de la app, desde que pidió la cola por primera vez).
static VENTANA: OnceLock<egui::Context> = OnceLock::new();

/// Deja un archivo para abrir, y despierta la ventana si ya está.
pub fn pedir(ruta: PathBuf) {
    COLA.lock().unwrap_or_else(|e| e.into_inner()).push(ruta);
    if let Some(ctx) = VENTANA.get() {
        ctx.request_repaint();
    }
}

/// Lo que llegó hasta ahora (lo saca de la cola). Desde la primera vez, lo que llegue despierta `ctx`.
pub fn tomar(ctx: &egui::Context) -> Vec<PathBuf> {
    let _ = VENTANA.set(ctx.clone());
    std::mem::take(&mut *COLA.lock().unwrap_or_else(|e| e.into_inner()))
}

/// macOS: le enseña `application:openURLs:` al delegado de la aplicación (el que pone winit, que no lo
/// trae). Tiene que estar antes de que AppKit reparta el evento con el que se abrió la app: se hace al
/// avisar `NSApplicationWillFinishLaunchingNotification`, que llega cuando el delegado ya está y antes de
/// ese evento. Se llama una vez, en el hilo principal, antes de `eframe::run_native`.
#[cfg(target_os = "macos")]
pub fn escuchar_macos() {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification};
    use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSURL};

    /// `- (void)application:(NSApplication *)app openURLs:(NSArray<NSURL *> *)urls`.
    unsafe extern "C-unwind" fn abrir_urls(_yo: &AnyObject, _cmd: Sel, _app: &AnyObject, urls: &NSArray<NSURL>) {
        for url in urls.iter() {
            if let Some(ruta) = url.to_file_path() {
                pedir(ruta);
            }
        }
    }

    let bloque = RcBlock::new(|_: NonNull<NSNotification>| {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Some(delegado) = NSApplication::sharedApplication(mtm).delegate() else { return };
        let objeto: &AnyObject = (*delegado).as_ref();
        let clase: *const AnyClass = objeto.class();
        let metodo: unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = abrir_urls;
        // SAFETY: la firma de `abrir_urls` es la del método y la de su codificación (`v@:@@`: nada, el
        // objeto, el selector y dos objetos). Si la clase ya lo tuviera, `class_addMethod` no hace nada.
        unsafe {
            let imp: Imp = std::mem::transmute::<unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>), Imp>(metodo);
            objc2::ffi::class_addMethod(clase.cast_mut(), sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
        }
    });
    let centro = NSNotificationCenter::defaultCenter();
    // SAFETY: sin cola, el bloque corre en el hilo que avisa (el principal), en el momento.
    let observador = unsafe { centro.addObserverForName_object_queue_usingBlock(Some(NSApplicationWillFinishLaunchingNotification), None, None, &bloque) };
    // Escucha mientras viva la app.
    std::mem::forget(observador);
}
