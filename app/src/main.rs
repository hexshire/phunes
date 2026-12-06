//! Phunes: la app de escritorio. `phunes [--dir <carpeta>] [<invitación.phunes>]`.

#[cfg(not(target_os = "android"))]
use std::io::IsTerminal;
use std::path::PathBuf;

use phunes_app::aparatos::Aparatos;
use phunes_app::{App, Opciones, abrir, archivos, candado, carpeta, ventana};

const AYUDA: &str = "\
Phunes: end-to-end encrypted chat rooms on any EVM chain

  phunes [--dir <folder>] [<invite.phunes>]

  --dir <folder>    where the encrypted store lives (default: PHUNES_DIR, or the
                    user's data folder)
  <invite.phunes>   an invite file: opens join with it
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut dir = None;
    let mut archivos_de_invitacion = Vec::new();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "--dir" => {
                i += 1;
                match args.get(i) {
                    Some(d) => dir = Some(d.clone()),
                    None => salir("missing value for --dir", 2),
                }
            }
            "-h" | "--help" => {
                print!("{AYUDA}");
                return;
            }
            // El número de proceso que macOS viejo le pasaba a una app abierta desde el Finder.
            otro if otro.starts_with("-psn_") => {}
            otro if otro.starts_with('-') => salir(&format!("unknown argument: {otro}"), 2),
            // Así abren un `.phunes` Windows y Linux: la ruta como argumento.
            ruta => archivos_de_invitacion.push(PathBuf::from(ruta)),
        }
        i += 1;
    }
    let carpeta = carpeta(dir.as_deref()).unwrap_or_else(|e| salir_con_aviso(&e));
    let candado = candado(&carpeta).unwrap_or_else(|e| salir_con_aviso(&e));
    for ruta in archivos_de_invitacion {
        abrir::pedir(ruta);
    }
    // macOS manda los que se abren con la app (doble clic) como un evento, no como argumento.
    #[cfg(target_os = "macos")]
    abrir::escuchar_macos();
    let resultado = eframe::run_native(
        "Phunes",
        ventana(),
        Box::new(move |cc| {
            let mut app = App::nueva(cc, Opciones { carpeta, elector: Box::new(archivos::Sistema), aparatos: Aparatos::del_sistema() });
            app.escuchar_archivos();
            Ok(Box::new(app))
        }),
    );
    // El candado vive hasta que se cierra la ventana.
    drop(candado);
    if let Err(e) = resultado {
        salir(&format!("cannot open the window: {e}"), 1);
    }
}

/// Sin poder abrir lo guardado: abierta desde el Finder o el menú (sin terminal que lo muestre), el error
/// también en un cuadro.
fn salir_con_aviso(error: &str) -> ! {
    // En Android este binario no corre (la APK entra por `android::android_main`), pero compila.
    #[cfg(not(target_os = "android"))]
    if !std::io::stderr().is_terminal() && puede_mostrar_cuadros() {
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Phunes").set_description(error).set_buttons(rfd::MessageButtons::Ok).show();
    }
    salir(error, 1)
}

/// macOS solo muestra ventanas de una app empaquetada (`Phunes.app`); el binario suelto se quedaría
/// esperando un cuadro que nadie ve.
#[cfg(target_os = "macos")]
fn puede_mostrar_cuadros() -> bool {
    objc2_foundation::NSBundle::mainBundle().bundleIdentifier().is_some()
}

#[cfg(not(any(target_os = "macos", target_os = "android")))]
fn puede_mostrar_cuadros() -> bool {
    true
}

fn salir(error: &str, codigo: i32) -> ! {
    eprintln!("phunes: {}", error.replace(['\n', '\r'], " "));
    std::process::exit(codigo)
}
