//! El manual (`phunes_cliente::manual`), con el formato de los mensajes
//! más sus títulos. Va en la ventana de siempre: arriba una barra que no se corre (el título, `contents`
//! y `✕`), y debajo el índice (un toque lleva a la sección) y el texto. Se cierra con `✕`, Escape o un
//! toque afuera.

use eframe::egui::{self, Align, Layout, RichText, Ui};
use phunes_cliente::formato::{Bloque, Parte, Trozo};
use phunes_cliente::manual;

use super::comun;
use crate::tema::tam;
use crate::texto;

/// "Ir al índice" (en `Manual::ir`).
const INDICE: usize = usize::MAX;

/// La ventana del manual.
pub struct Manual {
    partes: Vec<Parte>,
    indice: Vec<(usize, String)>,
    titulo: String,
    /// A qué parte llevar la vista en este cuadro (`INDICE`: al índice).
    ir: Option<usize>,
}

/// Los símbolos de la pantalla que ninguna fuente de la app trae (los botones los dibujan: `comun::Icono`),
/// y lo que va en su lugar en el texto del manual.
const SIMBOLOS: [(char, &str); 4] = [('✓', "✔"), ('✗', "✖"), ('✕', "✖"), ('ⓘ', "ℹ")];

fn con_simbolos(s: &str) -> String {
    SIMBOLOS.iter().fold(s.to_string(), |t, (de, a)| t.replace(*de, a))
}

fn trozos_con_simbolos(trozos: &[Trozo]) -> Vec<Trozo> {
    trozos
        .iter()
        .map(|t| match t {
            Trozo::Texto(s) => Trozo::Texto(con_simbolos(s)),
            Trozo::Codigo(s) => Trozo::Codigo(con_simbolos(s)),
            Trozo::Negrita(h) => Trozo::Negrita(trozos_con_simbolos(h)),
            Trozo::Cursiva(h) => Trozo::Cursiva(trozos_con_simbolos(h)),
            Trozo::Subrayado(h) => Trozo::Subrayado(trozos_con_simbolos(h)),
            Trozo::Tachado(h) => Trozo::Tachado(trozos_con_simbolos(h)),
        })
        .collect()
}

/// El manual con esos símbolos cambiados.
fn para_la_app(partes: Vec<Parte>) -> Vec<Parte> {
    partes
        .into_iter()
        .map(|p| match p {
            Parte::Titulo(n, t) => Parte::Titulo(n, trozos_con_simbolos(&t)),
            Parte::Bloque(Bloque::Parrafo(t)) => Parte::Bloque(Bloque::Parrafo(trozos_con_simbolos(&t))),
            Parte::Bloque(Bloque::Cita(t)) => Parte::Bloque(Bloque::Cita(trozos_con_simbolos(&t))),
            Parte::Bloque(Bloque::Lista(items)) => Parte::Bloque(Bloque::Lista(items.iter().map(|t| trozos_con_simbolos(t)).collect())),
            Parte::Bloque(Bloque::Codigo(c)) => Parte::Bloque(Bloque::Codigo(con_simbolos(&c))),
        })
        .collect()
}

impl Manual {
    pub fn nuevo() -> Manual {
        let partes = para_la_app(manual::partes());
        let indice = manual::indice(&partes);
        let titulo = manual::titulo(&partes);
        Manual { partes, indice, titulo, ir: None }
    }
}

/// Dibuja el manual en `alto` puntos. Devuelve si se tocó `✕`.
pub fn dibujar(ui: &mut Ui, m: &mut Manual, alto: f32) -> bool {
    let p = comun::paleta(ui);
    let mut cerrar = false;
    let barra = ui
        .horizontal(|ui| {
            comun::negrita(ui, &m.titulo, tam::XL, p.texto);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if comun::boton_icono(ui, comun::Icono::Cerrar).on_hover_text("close").clicked() {
                    cerrar = true;
                }
                if comun::chico(ui, "contents").clicked() {
                    m.ir = Some(INDICE);
                    ui.ctx().request_repaint();
                }
            });
        })
        .response;
    // La raya de la barra; lo que se corre empieza justo debajo.
    let linea = barra.rect.bottom() + 8.0;
    ui.painter().hline(barra.rect.x_range(), linea, egui::Stroke::new(1.0, p.borde));
    ui.add_space((linea + 1.0 - ui.cursor().top()).max(0.0));
    let ir = m.ir.take();
    // Siempre del mismo alto (el área de la ventana nace del tamaño del cuadro anterior: sin un mínimo,
    // quedaría del alto del primer cuadro).
    let alto = alto - barra.rect.height() - 20.0;
    egui::ScrollArea::vertical().id_salt("manual").min_scrolled_height(alto).max_height(alto).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width() - 8.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(6.0);
        // El índice: las secciones, numeradas.
        for (n, (i, t)) in m.indice.iter().enumerate() {
            let r = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(format!("{}.", n + 1)).color(p.tenue).size(tam::BASE));
                    ui.add(egui::Button::new(RichText::new(t).color(p.enlace).size(tam::BASE)).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand)
                })
                .inner;
            if n == 0 && ir == Some(INDICE) {
                r.scroll_to_me(Some(Align::TOP));
            }
            if r.clicked() {
                m.ir = Some(*i);
                ui.ctx().request_repaint();
            }
        }
        // El texto (el título del manual ya está en la barra).
        for (i, parte) in m.partes.iter().enumerate() {
            match parte {
                Parte::Titulo(1, _) => {}
                Parte::Titulo(nivel, trozos) => {
                    // Una sección empieza con una raya; al ir a ella, la raya queda justo arriba de lo
                    // que se ve (debajo de la de la barra no hace falta otra).
                    let seccion = *nivel == 2;
                    ui.add_space(if seccion { 18.0 } else { 6.0 });
                    let raya = ui.cursor().top() - 10.0;
                    if seccion {
                        ui.painter().hline(ui.max_rect().x_range(), raya, egui::Stroke::new(1.0, p.borde));
                    }
                    let tamano = if seccion { tam::XL } else { tam::L };
                    let r = texto::renglon(ui, &[Trozo::Negrita(trozos.clone())], p.texto, tamano);
                    if ir == Some(i) {
                        let desde = egui::pos2(r.rect.left(), raya + 1.0);
                        ui.scroll_to_rect(egui::Rect::from_min_max(desde, r.rect.max), Some(Align::TOP));
                    }
                }
                Parte::Bloque(b) => texto::bloque(ui, b, p.texto),
            }
        }
        ui.add_space(12.0);
    });
    cerrar
}
