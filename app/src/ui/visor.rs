//! El visor: la imagen entera, ajustada a la ventana; arriba quién la mandó y cuándo, `save` y `✕`. Se
//! cierra con `✕`, Escape o un toque afuera de la imagen; las flechas pasan de imagen.

use eframe::egui::{self, Align, Layout, RichText, Sense};
use phunes_cliente::modelo::Entrada;

use super::App;
use super::comun;
use crate::archivos::{self, Filtro};
use crate::galeria::Vista;
use crate::hilo::Orden;
use crate::horas;
use crate::tema::{con_opacidad, mezclar, tam};
use crate::vista;

/// La imagen abierta: de qué sala y qué entrada (como estaba al abrirla).
pub struct Visor {
    pub sala: u64,
    pub entrada: Entrada,
}

/// La entrada como está ahora en la sala (desde que se dibujó pudo ganar su tx, o confirmarse).
fn actual(app: &App, sala: u64, e: &Entrada) -> Entrada {
    app.foto
        .elegida
        .as_ref()
        .filter(|s| s.id == sala)
        .and_then(|s| s.imagenes.iter().rfind(|x| vista::la_misma(x, e)).cloned())
        .unwrap_or_else(|| e.clone())
}

/// El toque en una imagen de la lista: la abre en el visor. Si no está en memoria, se pide y el visor
/// la muestra cuando llega. Una que no se puede mostrar, o que todavía no llegó entera, no abre nada.
pub(crate) fn tocar_imagen(app: &mut App, sala: u64, e: &Entrada) {
    let e = actual(app, sala, e);
    if matches!(app.galeria.vista(sala, &e), Vista::NoSePuede | Vista::Llegando) {
        return;
    }
    cargar(app, sala, &e);
    app.visor = Some(Visor { sala, entrada: e });
}

fn cargar(app: &mut App, sala: u64, e: &Entrada) {
    if app.galeria.cargar(sala, e) {
        app.mandar(Orden::TraerImagen { sala, entrada: Box::new(e.clone()) });
    }
}

/// Las flechas: la imagen anterior (`-1`) o la siguiente (`1`) de la sala.
pub(crate) fn mover(app: &mut App, paso: isize) {
    let Some(v) = &app.visor else { return };
    let sala = v.sala;
    let Some(todas) = app.foto.elegida.as_ref().filter(|s| s.id == sala).map(|s| s.imagenes.clone()) else { return };
    let Some(i) = todas.iter().position(|e| vista::la_misma(e, &v.entrada)) else { return };
    let Some(otra) = i.checked_add_signed(paso).and_then(|j| todas.get(j)).cloned() else { return };
    app.galeria.soltar_completa();
    cargar(app, sala, &otra);
    app.visor = Some(Visor { sala, entrada: otra });
}

/// "save": la imagen como llegó, en un PNG.
fn guardar(app: &mut App, sala: u64, e: &Entrada) {
    let e = actual(app, sala, e);
    let Some(png) = app.galeria.png_de(sala, &e) else { return app.avisar("can't fetch image", true) };
    if let Some(ruta) = app.elector.guardar(&vista::nombre_de_imagen(&e), Filtro::Png)
        && let Err(err) = archivos::guardar(&ruta, &png)
    {
        app.avisar(&err, true);
    }
}

pub(crate) fn dibujar(app: &mut App, ctx: &egui::Context) {
    let Some(v) = &app.visor else { return };
    let (sala, entrada) = (v.sala, v.entrada.clone());
    let p = app.tema.paleta;
    let e = actual(app, sala, &entrada);
    let quien = app
        .foto
        .elegida
        .as_ref()
        .and_then(|s| s.filas.iter().find_map(|f| match f {
            crate::foto::Fila::Mensaje(b) if vista::la_misma(&b.entrada, &e) => Some(b.quien.clone()),
            _ => None,
        }))
        .unwrap_or_default();
    let cuando = format!("{} · {}", horas::dia(e.hora).1, horas::hora_exacta(e.hora));
    let completa = app.galeria.completa(ctx, sala, &e);
    let vista_ = app.galeria.vista(sala, &e);
    let pantalla = ctx.content_rect();
    let area = egui::Area::new(egui::Id::new("visor")).order(egui::Order::Foreground).fixed_pos(pantalla.min).interactable(true);
    ctx.memory_mut(|m| m.set_modal_layer(area.layer()));
    let mut cerrar = false;
    let mut salvar = false;
    area.show(ctx, |ui| {
        ui.set_min_size(pantalla.size());
        let fondo = ui.interact(pantalla, egui::Id::new("visor-fondo"), Sense::click());
        ui.painter().rect_filled(pantalla, 0.0, mezclar(con_opacidad(p.fondo, 0.25), p.velo, 0.75));
        // Arriba: quién y cuándo, `save` y `✕`.
        let cab = egui::Rect::from_min_size(pantalla.min, egui::vec2(pantalla.width(), 48.0));
        ui.painter().rect_filled(cab, 0.0, p.superficie);
        ui.painter().hline(cab.x_range(), cab.max.y, egui::Stroke::new(1.0, p.borde));
        ui.scope_builder(egui::UiBuilder::new().max_rect(cab.shrink2(egui::vec2(12.0, 8.0))), |ui| {
            ui.horizontal_centered(|ui| {
                comun::negrita(ui, &quien, tam::BASE, p.texto);
                ui.label(RichText::new(&cuando).color(p.apagado).size(tam::S));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if comun::boton_icono(ui, comun::Icono::Cerrar).on_hover_text("close").clicked() {
                        cerrar = true;
                    }
                    if comun::HAY_ARCHIVOS && comun::boton_de(ui, "save", comun::Clase::Comun, true, completa.is_some() || app.galeria.tiene(sala, &e)).clicked() {
                        salvar = true;
                    }
                });
            });
        });
        // La imagen entera, ajustada a la ventana.
        let lienzo = egui::Rect::from_min_max(egui::pos2(pantalla.min.x, cab.max.y), pantalla.max).shrink(16.0);
        let mut sobre_imagen = false;
        match (&completa, e.imagen) {
            (Some(t), _) => {
                let [w, h] = t.size();
                // Ajustada a la ventana, sin agrandarla de más.
                let escala = (lienzo.width() / w as f32).min(lienzo.height() / h as f32).min(1.0);
                let tam_img = egui::vec2(w as f32 * escala, h as f32 * escala);
                let rect = egui::Rect::from_center_size(lienzo.center(), tam_img);
                egui::Image::new(t).corner_radius(p.radio_chico()).paint_at(ui, rect);
                let r = ui.interact(rect, egui::Id::new("visor-imagen"), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, "image"));
                sobre_imagen = r.hovered() || r.clicked();
            }
            _ => {
                let t = match vista_.texto() {
                    "" => "loading",
                    t => t,
                };
                let g = ui.fonts_mut(|f| f.layout_no_wrap(t.to_string(), egui::FontId::proportional(tam::S), p.superficie));
                let caja = egui::Rect::from_center_size(lienzo.center(), g.size() + egui::vec2(28.0, 12.0));
                ui.painter().rect_filled(caja, p.pildora(), p.texto);
                ui.painter().galley(caja.min + egui::vec2(14.0, 6.0), g, p.superficie);
            }
        }
        if fondo.clicked() && !sobre_imagen && !cab.contains(fondo.interact_pointer_pos().unwrap_or_default()) {
            cerrar = true;
        }
    });
    if salvar {
        guardar(app, sala, &entrada);
    }
    if cerrar {
        app.cerrar_visor();
    }
}
