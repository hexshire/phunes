//! Una prueba de humo de la app en una ventana de verdad (eframe, glow, la pantalla de esta máquina): la
//! misma `App` que el binario `phunes`, a la que se le escribe la contraseña por la entrada de egui
//! (`raw_input_hook`: sin permisos del sistema para manejar el teclado). Crea lo guardado (o lo abre),
//! espera la pantalla de las salas, saca una foto de la ventana y la cierra.
//!
//! `cargo run --release -p phunes-app --example ventana -- --dir <carpeta nueva> --foto <archivo.png>`

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use phunes_app::{App, Opciones, archivos, candado, ventana};

const CONTRASENA: &str = "una contraseña de humo";

struct Humo {
    app: App,
    cuadros: u64,
    paso: u8,
    desde: Instant,
    foto: std::path::PathBuf,
    listo: Arc<AtomicBool>,
}

impl eframe::App for Humo {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.update(ctx, frame);
        self.cuadros += 1;
        let f = self.app.foto();
        if self.paso == 4 && f.abierto && self.cuadros > 40 {
            self.paso = 5;
            eprintln!("ventana: la pantalla de las salas; foto");
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        if self.paso == 6 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.desde.elapsed() > Duration::from_secs(90) {
            eprintln!("ventana: no llegó a las salas a tiempo");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let tecla = |key| {
            [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
        };
        for e in &raw.events {
            if let egui::Event::Screenshot { image, .. } = e {
                let [w, h] = image.size;
                let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                    let _ = img.save(&self.foto);
                    eprintln!("ventana: foto {w}×{h} en {}", self.foto.display());
                    self.listo.store(true, Ordering::SeqCst);
                }
                self.paso = 6;
            }
        }
        if self.paso == 6 {
            return;
        }
        let f = self.app.foto();
        // La pantalla de la contraseña ya está (el campo tiene el cursor): se escribe y se manda.
        if self.paso == 0 && f.numero > 0 && !f.abierto && self.cuadros > 20 {
            raw.events.push(egui::Event::Text(CONTRASENA.into()));
            self.paso = if f.hay_guardado { 3 } else { 1 };
            eprintln!("ventana: la contraseña ({})", if f.hay_guardado { "abrir" } else { "crear" });
        } else if self.paso == 1 {
            raw.events.extend(tecla(egui::Key::Tab));
            self.paso = 2;
        } else if self.paso == 2 {
            raw.events.push(egui::Event::Text(CONTRASENA.into()));
            self.paso = 3;
        } else if self.paso == 3 {
            raw.events.extend(tecla(egui::Key::Enter));
            self.paso = 4;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let valor = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let (Some(dir), Some(foto)) = (valor("--dir"), valor("--foto")) else {
        eprintln!("ventana: --dir <folder> --foto <file.png>");
        std::process::exit(2);
    };
    let carpeta = std::path::PathBuf::from(dir);
    let candado = candado(&carpeta).unwrap_or_else(|e| {
        eprintln!("ventana: {e}");
        std::process::exit(1)
    });
    let listo = Arc::new(AtomicBool::new(false));
    let l = listo.clone();
    let r = eframe::run_native(
        "Phunes",
        ventana(),
        Box::new(move |cc| {
            let app = App::nueva(cc, Opciones { carpeta, elector: Box::new(archivos::Sistema), aparatos: phunes_app::aparatos::Aparatos::del_sistema() });
            Ok(Box::new(Humo { app, cuadros: 0, paso: 0, desde: Instant::now(), foto: foto.into(), listo: l }))
        }),
    );
    drop(candado);
    if let Err(e) = r {
        eprintln!("ventana: {e}");
        std::process::exit(1);
    }
    std::process::exit(if listo.load(Ordering::SeqCst) { 0 } else { 1 });
}
