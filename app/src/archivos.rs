//! Elegir un archivo para abrir y dónde guardar uno: con los diálogos del sistema (`rfd`) en la app, y
//! con un guion (`Guion`) en las pruebas, que no pueden tocar un diálogo de verdad.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Qué se elige: los filtros del diálogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filtro {
    Imagen,
    Invitacion,
    Respaldo,
    Tema,
    Png,
}

impl Filtro {
    #[cfg_attr(target_os = "android", allow(dead_code))]
    fn nombre_y_extensiones(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Filtro::Imagen => ("image", &["png", "jpg", "jpeg", "gif", "webp", "bmp"]),
            Filtro::Invitacion => ("Phunes invite", &["phunes", "txt"]),
            Filtro::Respaldo => ("Phunes backup", &["txt"]),
            Filtro::Tema => ("theme", &["json", "txt"]),
            Filtro::Png => ("PNG", &["png"]),
        }
    }
}

/// Quien elige archivos.
pub trait Elector {
    /// Un archivo para abrir (`None`: no se eligió ninguno).
    fn abrir(&mut self, filtro: Filtro) -> Option<PathBuf>;
    /// Dónde guardar uno que se llama `nombre`.
    fn guardar(&mut self, nombre: &str, filtro: Filtro) -> Option<PathBuf>;
}

/// Los diálogos del sistema. En Android no hay (falta el selector de archivos del sistema): nunca se elige
/// nada, y lo que se comparte va por el portapapeles ("copy invite", "copy" del respaldo).
pub struct Sistema;

#[cfg(target_os = "android")]
impl Elector for Sistema {
    fn abrir(&mut self, _filtro: Filtro) -> Option<PathBuf> {
        None
    }

    fn guardar(&mut self, _nombre: &str, _filtro: Filtro) -> Option<PathBuf> {
        None
    }
}

#[cfg(not(target_os = "android"))]
impl Elector for Sistema {
    fn abrir(&mut self, filtro: Filtro) -> Option<PathBuf> {
        let (nombre, ext) = filtro.nombre_y_extensiones();
        rfd::FileDialog::new().add_filter(nombre, ext).pick_file()
    }

    fn guardar(&mut self, nombre: &str, filtro: Filtro) -> Option<PathBuf> {
        let (rotulo, ext) = filtro.nombre_y_extensiones();
        rfd::FileDialog::new().add_filter(rotulo, ext).set_file_name(nombre).save_file()
    }
}

/// Un elector con guion: abre los archivos de la cola, uno por pedido, y guarda en una carpeta con el
/// nombre que se pida. Se comparte (`Arc`): la prueba llena la cola mientras la app corre.
#[derive(Clone, Default)]
pub struct Guion {
    pub abrir: Arc<Mutex<VecDeque<PathBuf>>>,
    pub guardar_en: Arc<Mutex<Option<PathBuf>>>,
    /// Lo que se guardó, en orden.
    pub guardados: Arc<Mutex<Vec<PathBuf>>>,
}

impl Guion {
    pub fn en(carpeta: &Path) -> Guion {
        let g = Guion::default();
        *g.guardar_en.lock().unwrap_or_else(|e| e.into_inner()) = Some(carpeta.to_path_buf());
        g
    }

    /// El próximo archivo que se "elige".
    pub fn proximo(&self, ruta: impl Into<PathBuf>) {
        self.abrir.lock().unwrap_or_else(|e| e.into_inner()).push_back(ruta.into());
    }

    pub fn ultimo_guardado(&self) -> Option<PathBuf> {
        self.guardados.lock().unwrap_or_else(|e| e.into_inner()).last().cloned()
    }
}

impl Elector for Guion {
    fn abrir(&mut self, _filtro: Filtro) -> Option<PathBuf> {
        self.abrir.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }

    fn guardar(&mut self, nombre: &str, _filtro: Filtro) -> Option<PathBuf> {
        let ruta = self.guardar_en.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.join(nombre);
        self.guardados.lock().unwrap_or_else(|e| e.into_inner()).push(ruta.clone());
        Some(ruta)
    }
}

/// Los bytes de un archivo, con tope (lo que pase de `tope` es un error, sin leerlo entero).
pub fn leer_bytes(ruta: &Path, tope: usize) -> Result<Vec<u8>, String> {
    let archivo = std::fs::File::open(ruta).map_err(|_| "could not read that file".to_string())?;
    let mut bytes = vec![];
    archivo.take(tope as u64 + 1).read_to_end(&mut bytes).map_err(|_| "could not read that file".to_string())?;
    if bytes.len() > tope {
        return Err("file too large".into());
    }
    Ok(bytes)
}

/// El texto de un archivo, con tope.
pub fn leer_texto(ruta: &Path, tope: usize) -> Result<String, String> {
    String::from_utf8(leer_bytes(ruta, tope)?).map_err(|_| "could not read that file".to_string())
}

/// Guarda un archivo que lleva un secreto (una invitación, un respaldo): solo para su dueño.
pub fn guardar_secreto(ruta: &Path, texto: &str) -> Result<(), String> {
    phunes_cliente::nativo::escribir_archivo(ruta, texto.as_bytes())
}

/// Guarda un archivo común (un tema, una imagen).
pub fn guardar(ruta: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(ruta, bytes).map_err(|e| format!("cannot save {}: {e}", ruta.display()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_guion_abre_en_orden_y_guarda_en_su_carpeta() {
        let carpeta = std::env::temp_dir().join(format!("phunes-app-guion-{}", std::process::id()));
        let mut g = Guion::en(&carpeta);
        let otro = g.clone();
        otro.proximo("/a");
        otro.proximo("/b");
        assert_eq!(g.abrir(Filtro::Imagen), Some(PathBuf::from("/a")));
        assert_eq!(g.abrir(Filtro::Imagen), Some(PathBuf::from("/b")));
        assert_eq!(g.abrir(Filtro::Imagen), None);
        assert_eq!(g.guardar("x.txt", Filtro::Respaldo), Some(carpeta.join("x.txt")));
        assert_eq!(otro.ultimo_guardado(), Some(carpeta.join("x.txt")));
    }

    #[test]
    fn leer_con_tope() {
        let carpeta = std::env::temp_dir().join(format!("phunes-app-leer-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let ruta = carpeta.join("x");
        std::fs::write(&ruta, b"hola").unwrap();
        assert_eq!(leer_texto(&ruta, 4).unwrap(), "hola");
        assert_eq!(leer_texto(&ruta, 3).unwrap_err(), "file too large");
        assert!(leer_bytes(&carpeta.join("no"), 10).is_err());
        guardar_secreto(&carpeta.join("s"), "secreto").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(carpeta.join("s")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
