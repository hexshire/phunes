//! Las pruebas de la pantalla: la app de verdad (`App`), manejada sin ventana con egui_kittest por sus
//! rótulos de accesibilidad (`manejo`), sobre el motor de verdad con el banco del motor (cadenas de
//! mentira que minan solas, lo guardado en memoria). Con `PHUNES_FOTOS=<carpeta>` deja ahí las fotos.

mod canal;
mod directo;
mod nueva;
mod pantalla;
mod readme;
mod sonido;

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use phunes_cliente::banco::{ANVIL, Otro};

pub use crate::manejo::{Manejo, png_de_prueba};
use crate::aparatos::Aparatos;
use crate::aparatos::mentira::Compartido;
use crate::archivos::Guion;
use crate::ui::App;

thread_local! {
    /// Otra persona en la sala (en el hilo del motor de la prueba): escribe directo en la cadena de mentira.
    pub static OTRO: RefCell<Option<Otro>> = const { RefCell::new(None) };
}

/// Una carpeta para la prueba (se borra al terminar).
pub fn carpeta(nombre: &str) -> PathBuf {
    let base = std::env::var_os("PHUNES_PRUEBAS").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let c = base.join(format!("phunes-app-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&c);
    std::fs::create_dir_all(&c).unwrap();
    c
}

/// La app manejada sobre el banco, con su carpeta.
pub struct Prueba {
    pub m: Manejo,
    pub carpeta: PathBuf,
    /// Lo que anotaron el micrófono, el parlante y los avisos de mentira.
    pub registro: Compartido,
}

impl Deref for Prueba {
    type Target = Manejo;
    fn deref(&self) -> &Manejo {
        &self.m
    }
}

impl DerefMut for Prueba {
    fn deref_mut(&mut self) -> &mut Manejo {
        &mut self.m
    }
}

impl Drop for Prueba {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.carpeta);
    }
}

impl Prueba {
    pub fn nueva(nombre: &str) -> Prueba {
        let carpeta = carpeta(nombre);
        let guion = Guion::en(&carpeta);
        let (g, c) = (guion.clone(), carpeta.clone());
        let registro = Compartido::default();
        let r = registro.clone();
        // El micrófono de mentira va 4 veces más rápido que el reloj.
        let m = Manejo::con(guion, move |cc| App::de_banco(cc, Box::new(g), Some(c), Aparatos::de_mentira(r, 4.0)));
        Prueba { m, carpeta, registro }
    }

    /// Corre algo en el hilo del motor y espera a que haya corrido.
    pub fn en_el_motor(&mut self, f: impl FnOnce() + Send + 'static) {
        let (listo, espera) = std::sync::mpsc::channel();
        self.h.state_mut().probar(move || {
            f();
            let _ = listo.send(());
        });
        let hasta = Instant::now() + Duration::from_secs(30);
        while espera.try_recv().is_err() {
            self.h.step();
            assert!(Instant::now() < hasta, "el motor no corrió lo pedido");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Otra persona crea una sala en la cadena de mentira y deja su invitación en un archivo.
    pub fn otro_crea_sala(&mut self, archivo: &Path) {
        let ruta = archivo.to_path_buf();
        self.en_el_motor(move || {
            let otro = Otro::creador(ANVIL);
            let texto = phunes_cliente::invitacion::texto_de_archivo(&otro.invitacion(), None);
            std::fs::write(&ruta, texto).unwrap();
            OTRO.with(|o| *o.borrow_mut() = Some(otro));
        });
    }

    /// Otra persona crea un canal (solo ella escribe) y deja su invitación en un archivo.
    pub fn otro_crea_canal(&mut self, archivo: &Path) {
        let ruta = archivo.to_path_buf();
        self.en_el_motor(move || {
            let otro = Otro::creador_de_canal(ANVIL);
            let texto = phunes_cliente::invitacion::texto_de_archivo(&otro.invitacion(), None);
            std::fs::write(&ruta, texto).unwrap();
            OTRO.with(|o| *o.borrow_mut() = Some(otro));
        });
    }

    /// En su canal, la otra persona deja como autores a estos (y a ella).
    pub fn otro_autores(&mut self, autores: Vec<[u8; 20]>) {
        self.en_el_motor(move || {
            OTRO.with(|o| {
                if let Some(otro) = o.borrow_mut().as_mut() {
                    let mut todos = autores.clone();
                    todos.push(phunes_cliente::banco::billetera(9).0.direccion);
                    otro.autores(&todos);
                }
            });
        });
    }

    /// La otra persona hace el paso que le toca del saludo de su charla de a dos: saluda o, si acá ya se
    /// saludó, responde.
    pub fn otro_saluda(&mut self) {
        self.en_el_motor(|| {
            OTRO.with(|o| {
                o.borrow_mut().as_mut().expect("sin otra persona").saluda();
            });
        });
    }

    /// Otra persona (wallet 9) abre una charla de a dos con `con` y lee la cadena una vez (si `con` ya
    /// saludó, con eso ve su saludo).
    pub fn otro_crea_directo(&mut self, con: [u8; 20]) {
        self.en_el_motor(move || {
            let mut otro = Otro::directo(ANVIL, &con);
            otro.lee();
            OTRO.with(|o| *o.borrow_mut() = Some(otro));
        });
    }

    /// Lo que la otra persona tiene de su sala, después de leer la cadena: `f` lo mira en el hilo del motor.
    pub fn otro_lee(&mut self, f: impl FnOnce(&phunes_cliente::modelo::SalaLocal) + Send + 'static) {
        self.en_el_motor(move || {
            OTRO.with(|o| {
                let mut o = o.borrow_mut();
                let otro = o.as_mut().expect("sin otra persona");
                otro.lee();
                otro.lee();
                f(otro.m.ver(otro.id).unwrap());
            });
        });
    }

    /// La otra persona escribe.
    pub fn otro_dice(&mut self, texto: &str) {
        let texto = texto.to_string();
        self.en_el_motor(move || {
            OTRO.with(|o| {
                if let Some(otro) = o.borrow_mut().as_mut() {
                    otro.dice(&texto);
                }
            });
        });
    }

}
