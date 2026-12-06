//! Manejar la app sin ventana (egui_kittest): tocar, escribir y elegir por los rótulos de accesibilidad,
//! esperar lo que el motor hace en su hilo y sacar fotos de la pantalla. Lo usan las pruebas de la
//! pantalla (`pruebas`, sobre el banco del motor) y el conductor de las pruebas de punta a punta
//! (`conductor`, sobre la red de verdad y un anvil).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::archivos::Guion;
use crate::foto::{Cuerpo, Fila};
use crate::ui::App;

/// La app en un arnés de kittest, con su guion de archivos.
pub struct Manejo {
    pub h: Harness<'static, App>,
    pub guion: Guion,
    /// Cuánto se espera algo antes de darlo por perdido.
    pub paciencia: Duration,
    /// Dónde van las fotos de la pantalla (`None`: no se sacan).
    pub fotos: Option<PathBuf>,
}

impl Manejo {
    /// El arnés (1100 × 760, a 2 píxeles por punto, como una pantalla Retina) con la app que arme `app`.
    pub fn con(guion: Guion, app: impl FnOnce(&mut eframe::CreationContext<'static>) -> App + 'static) -> Manejo {
        let h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).with_pixels_per_point(2.0).with_max_steps(10_000).wgpu().build_eframe(app);
        let fotos = std::env::var_os("PHUNES_FOTOS").map(PathBuf::from);
        let mut m = Manejo { h, guion, paciencia: Duration::from_secs(60), fotos };
        m.esperar("la primera foto", |m| m.h.state().foto().numero > 0);
        m
    }

    /// Da cuadros (con una pausa: el motor corre en su hilo) hasta que se cumpla `listo`.
    pub fn esperar(&mut self, que: &str, mut listo: impl FnMut(&mut Manejo) -> bool) {
        let hasta = Instant::now() + self.paciencia;
        loop {
            self.h.step();
            if listo(self) {
                // Lo que llegó se termina de acomodar en un par de cuadros.
                self.pasos(4);
                return;
            }
            if Instant::now() > hasta {
                self.foto("falla");
                panic!("no pasó: {que}\n{:#?}", self.h.root());
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    /// Unos cuadros, para que se dibuje lo que cambió.
    pub fn pasos(&mut self, n: usize) {
        for _ in 0..n {
            self.h.step();
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    pub fn hay(&self, rotulo: &str) -> bool {
        self.h.query_all_by_label(rotulo).next().is_some()
    }

    pub fn hay_parte(&self, parte: &str) -> bool {
        self.h.query_all_by_label_contains(parte).next().is_some()
    }

    /// Un clic en el medio de ese rectángulo de accesibilidad. AccessKit da los rectángulos en píxeles
    /// de pantalla (la raíz va escalada por los píxeles por punto) y egui recibe puntos: se divide.
    pub fn clic(&mut self, rect: egui::Rect) {
        let ppp = self.h.ctx.pixels_per_point();
        let c = rect.center() / ppp;
        self.h.event(egui::Event::PointerMoved(c));
        for pressed in [true, false] {
            self.h.event(egui::Event::PointerButton { pos: c, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        self.pasos(3);
    }

    /// Pasa el puntero por el medio de ese rectángulo.
    pub fn pasar(&mut self, rect: egui::Rect) {
        let ppp = self.h.ctx.pixels_per_point();
        self.h.event(egui::Event::PointerMoved(rect.center() / ppp));
        self.pasos(3);
    }

    /// Toca el (último) nodo con ese rótulo.
    pub fn tocar(&mut self, rotulo: &str) {
        // Lo que cambió en el último paso (una ventana que crece) se acomoda antes de buscar dónde tocar.
        self.pasos(3);
        let Some(r) = self.h.query_all_by_label(rotulo).last().map(|n| n.rect()) else {
            self.foto("falla");
            panic!("no está: {rotulo}\n{:#?}", self.h.root());
        };
        self.clic(r);
    }

    /// Escribe en el campo con ese rótulo (o esa pista).
    pub fn escribir(&mut self, rotulo: &str, texto: &str) {
        self.pasos(3);
        let campo = |p: &Manejo| p.h.query_all_by_label(rotulo).find(|n| matches!(n.accesskit_node().role(), egui::accesskit::Role::TextInput | egui::accesskit::Role::MultilineTextInput | egui::accesskit::Role::PasswordInput)).map(|n| n.rect());
        let Some(r) = campo(self) else {
            self.foto("falla");
            panic!("no está el campo: {rotulo}\n{:#?}", self.h.root());
        };
        self.clic(r);
        self.h.query_all_by_label(rotulo).find(|n| n.rect() == r).unwrap().type_text(texto);
        self.pasos(2);
    }

    /// Elige una opción en la lista con ese rótulo.
    pub fn elegir(&mut self, rotulo: &str, opcion: &str) {
        let r = self.h.query_all_by_label(rotulo).find(|n| n.accesskit_node().role() == egui::accesskit::Role::ComboBox).map(|n| n.rect());
        let Some(r) = r else {
            self.foto("falla");
            panic!("no está la lista: {rotulo}");
        };
        self.clic(r);
        self.esperar(&format!("la opción {opcion}"), |p| p.hay(opcion));
        if let Some(n) = self.h.query_all_by_label(opcion).last() {
            n.scroll_to_me();
        }
        self.pasos(3);
        self.tocar(opcion);
    }

    /// Elige la cadena en "new room": su botón (Base, Ethereum) o, si no tiene, "more chains" y la lista.
    pub fn elegir_cadena(&mut self, cadena: u64) {
        use crate::vista::{CADENAS_DESTACADAS, MAS_CADENAS, OTRA_CADENA, rotulo_cadena};
        if let Some((nombre, _)) = CADENAS_DESTACADAS.iter().find(|c| c.1 == cadena) {
            return self.tocar(nombre);
        }
        if !self.hay(OTRA_CADENA) {
            self.tocar(MAS_CADENAS);
            self.esperar("la lista de las demás cadenas", |p| p.hay(OTRA_CADENA));
        }
        self.elegir(OTRA_CADENA, &rotulo_cadena(cadena));
    }

    pub fn tecla(&mut self, k: egui::Key) {
        self.h.key_press(k);
        self.pasos(3);
    }

    /// Crea lo guardado con una contraseña y espera las salas.
    pub fn crear_contrasena(&mut self, contrasena: &str) {
        self.esperar("la pantalla de la contraseña", |p| p.hay("new password"));
        self.escribir("new password", contrasena);
        self.escribir("repeat", contrasena);
        self.tocar("create");
        self.esperar("las salas", |p| p.hay("+ new"));
    }

    /// Una sala nueva en "Anvil (local)" (la cadena de mentira) con una wallet nueva.
    pub fn crear_sala(&mut self, nombre: &str) {
        self.tocar("+ new");
        self.esperar("la ventana de sala nueva", |p| p.hay("new room"));
        self.escribir("room name", nombre);
        self.elegir_cadena(31337);
        self.tocar("create");
        let titulo = format!("invite to {nombre}");
        self.esperar("la invitación", |p| p.hay(&titulo));
        self.tocar("done");
        self.esperar("la sala elegida", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == nombre));
    }

    /// Escribe en la caja y manda con Enter.
    pub fn mandar(&mut self, texto: &str) {
        self.escribir("message", texto);
        self.tecla(egui::Key::Enter);
    }

    /// La burbuja con ese texto (de la sala elegida), si está.
    pub fn burbuja(&self, texto: &str) -> Option<crate::foto::Burbuja> {
        let f = self.h.state().foto();
        f.elegida.as_ref()?.filas.iter().rev().find_map(|x| match x {
            Fila::Mensaje(b) if b.entrada.texto == texto => Some((**b).clone()),
            _ => None,
        })
    }

    pub fn confirmado(&self, texto: &str) -> bool {
        self.burbuja(texto).is_some_and(|b| b.propia && b.entrada.estado == phunes_cliente::modelo::Estado::Confirmado)
    }

    /// Las imágenes de la sala elegida.
    pub fn imagenes(&self) -> Vec<crate::foto::Burbuja> {
        let f = self.h.state().foto();
        f.elegida.as_ref().map_or(vec![], |s| {
            s.filas
                .iter()
                .filter_map(|x| match x {
                    Fila::Mensaje(b) if matches!(b.cuerpo, Cuerpo::Imagen(_)) => Some((**b).clone()),
                    _ => None,
                })
                .collect()
        })
    }

    /// Las notas de voz de la sala elegida.
    pub fn notas(&self) -> Vec<crate::foto::Burbuja> {
        let f = self.h.state().foto();
        f.elegida.as_ref().map_or(vec![], |s| {
            s.filas
                .iter()
                .filter_map(|x| match x {
                    Fila::Mensaje(b) if matches!(b.cuerpo, Cuerpo::Nota { .. } | Cuerpo::NotaSin) => Some((**b).clone()),
                    _ => None,
                })
                .collect()
        })
    }

    /// Guarda una foto de la pantalla en `fotos` (de `PHUNES_FOTOS`), si hay (sin el aviso del momento).
    pub fn foto(&mut self, nombre: &str) {
        self.h.state_mut().sin_aviso();
        self.pasos(4);
        let Some(dir) = self.fotos.clone() else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let img = self.h.render().expect("no se pudo dibujar");
        img.save(dir.join(format!("{nombre}.png"))).unwrap();
    }
}

/// Una "foto" de colores en PNG, para elegir: un cielo, un sol, unas colinas y grano (con grano, los
/// niveles de más calidad ya no entran en una transacción, como con una foto de verdad).
pub fn png_de_prueba(ruta: &Path, ancho: u32, alto: u32) {
    let mut semilla = 0x9e37_79b9u32;
    let mut ruido = move || {
        semilla ^= semilla << 13;
        semilla ^= semilla >> 17;
        semilla ^= semilla << 5;
        (semilla % 41) as i32 - 20
    };
    let img = image::RgbaImage::from_fn(ancho, alto, |x, y| {
        let (fx, fy) = (x as f32 / ancho as f32, y as f32 / alto as f32);
        let colina = 0.62 + 0.08 * (fx * 9.0).sin() + 0.05 * (fx * 23.0).cos();
        let (dx, dy) = (fx - 0.72, fy - 0.28);
        let base: [f32; 3] = if dx * dx + dy * dy < 0.012 {
            [250.0, 205.0, 90.0]
        } else if fy > colina {
            [60.0 + 60.0 * fx, 130.0 - 50.0 * (fy - colina), 70.0]
        } else {
            [90.0 + 80.0 * fy, 150.0 + 60.0 * fy, 235.0 - 30.0 * fy]
        };
        let r = ruido();
        let c = |v: f32| (v as i32 + r).clamp(0, 255) as u8;
        image::Rgba([c(base[0]), c(base[1]), c(base[2]), 255])
    });
    img.save(ruta).unwrap();
}
