//! Phunes, la app de escritorio (egui) sobre el motor (`phunes_cliente`). El motor corre en su propio
//! hilo (`hilo`) y la pantalla (`ui`) dibuja lo que le manda (`foto`) sin esperarlo nunca.
//!
//! Lo guardado va en una carpeta propia (no la del MCP), en el sobre cifrado del motor; un respaldo
//! hecho acá lo importa el MCP (`phunes-mcp import`).
//!
//! La misma app corre en Android (la APK de app/android): entra por `android::android_main` y lo que allá
//! cambia está en `android`.

pub mod abrir;
#[cfg(target_os = "android")]
mod android;
pub mod aparatos;
pub mod archivos;
pub mod avisos;
pub mod elegir;
pub mod foto;
pub mod galeria;
pub mod hilo;
pub mod horas;
pub mod logo;
pub mod sonido;
#[cfg(any(test, feature = "conductor"))]
pub mod manejo;
#[cfg(feature = "conductor")]
pub mod conductor;
pub mod tema;
pub mod teclado;
pub mod texto;
pub mod ui;
pub mod vista;

#[cfg(test)]
mod pruebas;

use std::fs::File;
use std::path::{Path, PathBuf};

pub use ui::{App, Opciones};

/// La carpeta de la app si no se da otra (`--dir`).
pub const VARIABLE_CARPETA: &str = "PHUNES_DIR";

/// La carpeta de lo guardado: la dada, la de `PHUNES_DIR`, o la de datos del usuario (`phunes`):
/// `~/Library/Application Support/phunes` (macOS), `$XDG_DATA_HOME/phunes` o `~/.local/share/phunes`
/// (Linux), `%APPDATA%\phunes` (Windows).
pub fn carpeta(dada: Option<&str>) -> Result<PathBuf, String> {
    if let Some(c) = dada.filter(|c| !c.is_empty()) {
        return Ok(PathBuf::from(c));
    }
    if let Some(c) = std::env::var_os(VARIABLE_CARPETA).filter(|c| !c.is_empty()) {
        return Ok(PathBuf::from(c));
    }
    let casa = || std::env::var_os("HOME").filter(|c| !c.is_empty()).map(PathBuf::from).ok_or("cannot find the home folder: set PHUNES_DIR");
    let base = if cfg!(target_os = "macos") {
        casa()?.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).ok_or("cannot find APPDATA: set PHUNES_DIR")?
    } else {
        match std::env::var_os("XDG_DATA_HOME").filter(|c| !c.is_empty()) {
            Some(c) => PathBuf::from(c),
            None => casa()?.join(".local/share"),
        }
    };
    Ok(base.join("phunes"))
}

/// El candado de la carpeta: mientras vive, ninguna otra app usa lo guardado (se pisarían).
pub struct Candado(#[allow(dead_code)] File);

/// Toma el candado de la carpeta (la crea si falta, solo para su dueño).
pub fn candado(carpeta: &Path) -> Result<Candado, String> {
    phunes_cliente::nativo::crear_carpeta(carpeta)?;
    let ruta = carpeta.join("lock");
    let mut opciones = std::fs::OpenOptions::new();
    opciones.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opciones, 0o600);
    let archivo = opciones.open(&ruta).map_err(|e| format!("cannot open {}: {e}", ruta.display()))?;
    // En Android, std no trae `try_lock`: el mismo `flock` de Linux, a mano.
    #[cfg(target_os = "android")]
    let intento = {
        use std::os::fd::AsRawFd;
        // SAFETY: un descriptor abierto, que vive lo que `archivo`.
        match unsafe { libc::flock(archivo.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
            0 => Ok(()),
            _ => match std::io::Error::last_os_error() {
                e if e.kind() == std::io::ErrorKind::WouldBlock => Err(std::fs::TryLockError::WouldBlock),
                e => Err(std::fs::TryLockError::Error(e)),
            },
        }
    };
    #[cfg(not(target_os = "android"))]
    let intento = archivo.try_lock();
    match intento {
        Ok(()) => Ok(Candado(archivo)),
        Err(std::fs::TryLockError::WouldBlock) => Err("Phunes is already open with this folder".into()),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", ruta.display())),
    }
}

/// Las opciones de la ventana.
pub fn ventana() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Phunes")
            .with_app_id("phunes")
            .with_icon(std::sync::Arc::new(logo::icono()))
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 520.0])
            .with_drag_and_drop(true),
        ..Default::default()
    }
}
