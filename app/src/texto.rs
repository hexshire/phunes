//! El texto de un mensaje con su formato (la gramática de `phunes_cliente::formato`):
//! negrita, cursiva, subrayado, tachado, código, citas, listas y bloques de código, en texto de egui.
//! El texto va siempre como texto: no se arma ningún link ni se pide nada.
//!
//! egui no tiene pesos de letra: la negrita se dibuja dos veces, corrida un píxel (también con
//! la fuente `pixel`, que no trae negrita).

use std::sync::Arc;

use eframe::egui::{self, Color32, FontFamily, FontId, Galley, Stroke, TextFormat, text::LayoutJob};
use phunes_cliente::formato::{Bloque, Trozo};

use crate::tema::{con_opacidad, tam};

/// Cómo va un trozo de texto.
#[derive(Clone, Copy, Default)]
struct Marcas {
    negrita: bool,
    cursiva: bool,
    subrayado: bool,
    tachado: bool,
    codigo: bool,
}

/// Agrega los trozos al trabajo de texto (y anota dónde va negrita: rangos de bytes).
fn sumar(job: &mut LayoutJob, trozos: &[Trozo], m: Marcas, color: Color32, tamano: f32, negritas: &mut Vec<(usize, usize)>) {
    for t in trozos {
        match t {
            Trozo::Texto(s) => poner(job, s, m, color, tamano, negritas),
            Trozo::Codigo(s) => poner(job, s, Marcas { codigo: true, ..m }, color, tamano, negritas),
            Trozo::Negrita(h) => sumar(job, h, Marcas { negrita: true, ..m }, color, tamano, negritas),
            Trozo::Cursiva(h) => sumar(job, h, Marcas { cursiva: true, ..m }, color, tamano, negritas),
            Trozo::Subrayado(h) => sumar(job, h, Marcas { subrayado: true, ..m }, color, tamano, negritas),
            Trozo::Tachado(h) => sumar(job, h, Marcas { tachado: true, ..m }, color, tamano, negritas),
        }
    }
}

fn poner(job: &mut LayoutJob, s: &str, m: Marcas, color: Color32, tamano: f32, negritas: &mut Vec<(usize, usize)>) {
    if s.is_empty() {
        return;
    }
    let linea = Stroke::new(1.0, color);
    let formato = TextFormat {
        font_id: if m.codigo { FontId::new(tamano * 0.92, FontFamily::Monospace) } else { FontId::new(tamano, FontFamily::Proportional) },
        color,
        background: if m.codigo { con_opacidad(color, 0.1) } else { Color32::TRANSPARENT },
        italics: m.cursiva,
        underline: if m.subrayado { linea } else { Stroke::NONE },
        strikethrough: if m.tachado { linea } else { Stroke::NONE },
        ..Default::default()
    };
    let desde = job.text.len();
    job.append(s, 0.0, formato);
    if m.negrita {
        negritas.push((desde, job.text.len()));
    }
}

/// Un renglón (o varios) de trozos, ya armado para ese ancho.
pub struct Armado {
    pub galley: Arc<Galley>,
    /// El mismo texto con solo la negrita a la vista (para dibujarla otra vez, corrida).
    pub negrita: Option<Arc<Galley>>,
}

/// Arma los trozos para ese ancho.
pub fn armar(ui: &egui::Ui, trozos: &[Trozo], color: Color32, tamano: f32, ancho: f32) -> Armado {
    let mut job = LayoutJob::default();
    let mut negritas = vec![];
    sumar(&mut job, trozos, Marcas::default(), color, tamano, &mut negritas);
    job.wrap.max_width = ancho;
    let negrita = (!negritas.is_empty()).then(|| {
        let mut otra = job.clone();
        for s in &mut otra.sections {
            let es = negritas.iter().any(|(a, b)| s.byte_range.start >= *a && s.byte_range.end <= *b);
            if !es {
                s.format.color = Color32::TRANSPARENT;
                s.format.background = Color32::TRANSPARENT;
                s.format.underline = Stroke::NONE;
                s.format.strikethrough = Stroke::NONE;
            }
        }
        ui.fonts_mut(|f| f.layout_job(otra))
    });
    Armado { galley: ui.fonts_mut(|f| f.layout_job(job)), negrita }
}

/// Dibuja un texto armado (seleccionable, para copiarlo).
pub fn dibujar(ui: &mut egui::Ui, a: Armado) -> egui::Response {
    // Se puede seleccionar con el mouse. En una pantalla táctil no: arrastrar desplaza la lista y tocar
    // elige el mensaje (copiarlo es una de sus acciones).
    let r = ui.add(egui::Label::new(a.galley).selectable(!crate::ui::TACTIL));
    if let Some(n) = a.negrita {
        let corrido = r.rect.min + egui::vec2(0.6, 0.0);
        ui.painter().galley(corrido, n, Color32::TRANSPARENT);
    }
    r
}

/// Trozos sueltos (un texto sin formato) como un renglón con marcas.
pub fn renglon(ui: &mut egui::Ui, trozos: &[Trozo], color: Color32, tamano: f32) -> egui::Response {
    let ancho = ui.available_width();
    let a = armar(ui, trozos, color, tamano, ancho);
    dibujar(ui, a)
}

/// El texto entero de un mensaje: sus bloques, de arriba abajo.
pub fn mensaje(ui: &mut egui::Ui, bloques: &[Bloque], color: Color32) {
    ui.spacing_mut().item_spacing.y = 4.0;
    for b in bloques {
        bloque(ui, b, color);
    }
}

/// Un bloque de un mensaje (o del manual).
pub fn bloque(ui: &mut egui::Ui, b: &Bloque, color: Color32) {
    let tamano = tam::BASE;
    match b {
        Bloque::Parrafo(t) => {
            renglon(ui, t, color, tamano);
        }
        Bloque::Codigo(codigo) => {
            egui::Frame::new().fill(con_opacidad(color, 0.08)).corner_radius(4).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                egui::ScrollArea::horizontal().id_salt(codigo).show(ui, |ui| {
                    let job = LayoutJob::simple_singleline(codigo.clone(), FontId::new(tamano * 0.9, FontFamily::Monospace), color);
                    ui.add(egui::Label::new(job).selectable(!crate::ui::TACTIL).extend());
                });
            });
        }
        Bloque::Cita(t) => {
            ui.horizontal(|ui| {
                let alto = ui.spacing().interact_size.y;
                let (barra, _) = ui.allocate_exact_size(egui::vec2(3.0, alto), egui::Sense::hover());
                let r = ui.vertical(|ui| renglon(ui, t, con_opacidad(color, 0.85), tamano)).response;
                let barra = egui::Rect::from_min_max(barra.min, egui::pos2(barra.max.x, r.rect.max.y));
                ui.painter().rect_filled(barra, 0.0, con_opacidad(color, 0.35));
            });
        }
        Bloque::Lista(items) => {
            for item in items {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(egui::RichText::new("▪").color(color).size(tamano));
                    ui.vertical(|ui| renglon(ui, item, color, tamano));
                });
            }
        }
    }
}
