//! La pantalla de las salas: el encabezado (con tu wallet de la sala elegida), la lista de salas, el
//! encabezado de la sala, los mensajes y, abajo, la caja de escribir (`caja`) o la línea que la reemplaza.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Ui, WidgetInfo, WidgetType};
use phunes_cliente::adjunto::duracion;
use phunes_cliente::modelo::{self, Entrada};

use super::comun::{self, Clase};
use super::{App, Espera, caja, ventanas};
use crate::foto::{Burbuja, Cabecera, CitaFila, Cuerpo, Fila, FilaSala, Marca, SalaVista, Tono};
use crate::galeria::Vista;
use crate::hilo::Orden;
use crate::sonido::notas::Sonido;
use crate::tema::{Paleta, con_opacidad, tam};
use crate::vista::{self, Barra};

/// Lo que dura la marca de un mensaje al que se fue desde una cita.
const DESTELLO: Duration = Duration::from_millis(1600);
/// Lado de una miniatura en la lista (`--thumb`).
const MINIATURA: f32 = 240.0;

/// Por debajo de este ancho (puntos) la lista y la sala no entran una al lado de la otra: se ve una sola
/// (un teléfono parado). La ventana de escritorio nunca es tan angosta (`ventana`: 760 de mínimo).
pub(crate) const ANGOSTA: f32 = 600.0;

/// ¿Se ve una sola (la lista o la sala)?
pub(crate) fn angosta(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() < ANGOSTA
}

pub(crate) fn dibujar(app: &mut App, ctx: &egui::Context) {
    let p = app.tema.paleta;
    cambio_de_sala(app);
    egui::TopBottomPanel::top("cabecera")
        .exact_height(52.0)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie).inner_margin(egui::Margin::symmetric(16, 8)))
        .show(ctx, |ui| {
            linea_abajo(ui, &p);
            cabecera(app, ui)
        });
    if angosta(ctx) {
        // La sala tocada, a todo lo ancho, con "←" para volver a la lista.
        if app.chat.en_sala && app.foto.elegida.is_some() {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.fondo)).show(ctx, |ui| chat(app, ui));
        } else {
            app.chat.en_sala = false;
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.superficie)).show(ctx, |ui| lista(app, ui));
        }
        return;
    }
    egui::SidePanel::left("lista")
        .exact_width(300.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie))
        .show(ctx, |ui| {
            lista(app, ui);
            let r = ui.clip_rect();
            ui.painter().vline(r.max.x - 0.5, r.y_range(), egui::Stroke::new(1.0, p.borde));
        });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.fondo)).show(ctx, |ui| chat(app, ui));
}

/// La línea de abajo de un panel (`border-bottom`), en el borde de su rectángulo entero.
pub(crate) fn linea_abajo(ui: &Ui, p: &Paleta) {
    let r = ui.clip_rect();
    ui.painter().hline(r.x_range(), r.max.y - 0.5, egui::Stroke::new(1.0, p.borde));
}

/// La línea de arriba de un panel (`border-top`).
pub(crate) fn linea_arriba(ui: &Ui, p: &Paleta) {
    let r = ui.clip_rect();
    ui.painter().hline(r.x_range(), r.min.y + 0.5, egui::Stroke::new(1.0, p.borde));
}

/// Al cambiar de sala: lo escrito queda en la anterior y vuelve lo de esta, se cierra el visor y se baja.
fn cambio_de_sala(app: &mut App) {
    let sel = app.foto.sel;
    if app.chat.sel == sel {
        return;
    }
    let antes = std::mem::replace(&mut app.chat.sel, sel);
    let escrito = std::mem::take(&mut app.caja.texto);
    if let Some(a) = antes {
        if escrito.is_empty() {
            app.caja.borradores.remove(&a);
        } else {
            app.caja.borradores.insert(a, escrito);
        }
    }
    app.caja.texto = sel.and_then(|s| app.caja.borradores.remove(&s)).unwrap_or_default();
    app.caja.costo = None;
    app.cerrar_visor();
    // Lo que suena se calla y el micrófono no queda abierto (lo ya grabado queda en su sala).
    app.notas.callar();
    app.grabador.parar();
    app.chat.bajar = true;
    app.chat.abajo = false;
    app.chat.filas = 0;
    app.chat.tocado = None;
    app.caja.enfocar = true;
}

fn cabecera(app: &mut App, ui: &mut Ui) {
    let p = app.tema.paleta;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
        crate::logo::pintar(ui.painter(), rect, p.acento);
        if p.adornos() {
            ui.label(RichText::new("PHUNES").size(tam::L).color(p.texto));
            ui.label(RichText::new("▓▒░").size(tam::L).color(p.borde_fuerte));
        } else {
            comun::negrita(ui, "Phunes", tam::L, p.texto);
        }
        let n = app.foto.total_no_leidos;
        if n > 0 {
            ui.label(RichText::new(format!("● {n} unread")).color(p.aviso).size(tam::S));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(w) = app.foto.wallet.clone() {
                let color = if w.sin_gas { p.aviso } else { p.tenue };
                let r = egui::Frame::new()
                    .fill(p.elevado)
                    .corner_radius(p.pildora())
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| ui.add(egui::Label::new(RichText::new(&w.rotulo).color(color).size(tam::S)).sense(Sense::click()).truncate()))
                    .inner;
                let r = r.on_hover_text(format!("copy {}", w.completa)).on_hover_cursor(egui::CursorIcon::Copy);
                if r.clicked() {
                    app.copiar(ui.ctx(), w.completa.clone(), "wallet copied");
                }
            }
        });
    });
}

fn lista(app: &mut App, ui: &mut Ui) {
    let p = app.tema.paleta;
    egui::TopBottomPanel::bottom("acciones")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie).inner_margin(egui::Margin::same(12)))
        .show_inside(ui, |ui| {
            linea_arriba(ui, &p);
            ui.horizontal_wrapped(|ui| {
                if comun::principal(ui, "+ new", true).clicked() {
                    ventanas::abrir_nueva(app);
                }
                if comun::boton(ui, "join").clicked() {
                    ventanas::abrir_unirse(app, String::new(), None);
                }
                if comun::boton(ui, "settings").clicked() {
                    ventanas::abrir_ajustes(app, None);
                }
            });
        });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.superficie)).show_inside(ui, |ui| {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("ROOMS").color(p.apagado).size(tam::S).extra_letter_spacing(0.6));
        });
        ui.add_space(4.0);
        let salas = app.foto.salas.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(2.0);
            if salas.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.label(RichText::new("no rooms yet").color(p.tenue));
                });
            }
            for s in &salas {
                if item(ui, &p, s).clicked() {
                    elegir(app, s.id);
                    app.chat.en_sala = true;
                }
            }
        });
    });
}

/// Una sala de la lista: el nombre, la hora (o los no leídos) y lo último.
fn item(ui: &mut Ui, p: &Paleta, s: &FilaSala) -> egui::Response {
    let ancho = ui.available_width() - 16.0;
    let (fila, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 58.0), Sense::hover());
    let rect = egui::Rect::from_min_size(fila.min + egui::vec2(8.0, 1.0), egui::vec2(ancho, 56.0));
    let r = ui.interact(rect, ui.id().with(("sala", s.id)), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &s.nombre));
    let fondo = if s.elegida {
        p.seleccion
    } else if r.hovered() {
        p.elevado
    } else {
        Color32::TRANSPARENT
    };
    let pintor = ui.painter_at(rect);
    pintor.rect_filled(rect, p.radio_medio(), fondo);
    let adentro = rect.shrink2(egui::vec2(10.0, 8.0));
    let derecha = if s.no_leidos { p.aviso } else { p.tenue };
    let g_der = ui.fonts_mut(|f| f.layout_no_wrap(s.derecha.clone(), egui::FontId::proportional(tam::XS), derecha));
    let ancho_der = g_der.size().x;
    // Un canal o una charla de a dos llevan su marca al lado del nombre.
    let rotulo_marca = if s.canal { Some(vista::CANAL) } else if s.directo { Some(vista::DIRECTO) } else { None };
    let marca = rotulo_marca.map(|t| ui.fonts_mut(|f| f.layout_no_wrap(t.into(), egui::FontId::proportional(tam::XS), p.tenue)));
    let ancho_marca = marca.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let nombre = recortado(ui, &s.nombre, tam::BASE, p.texto, adentro.width() - ancho_der - 8.0 - ancho_marca);
    let ancho_nombre = nombre.size().x;
    pintor.galley(adentro.min, nombre.clone(), p.texto);
    pintor.galley(adentro.min + egui::vec2(0.6, 0.0), nombre, p.texto);
    if let Some(g) = marca {
        pintor.galley(egui::pos2(adentro.min.x + ancho_nombre + 8.0, adentro.min.y + 4.0), g, p.tenue);
    }
    pintor.galley(egui::pos2(adentro.max.x - ancho_der, adentro.min.y + 4.0), g_der, derecha);
    let color = if s.problema { p.peligro } else { p.apagado };
    let vista = recortado(ui, &s.vista, tam::S, color, adentro.width());
    pintor.galley(egui::pos2(adentro.min.x, adentro.min.y + 22.0), vista, color);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Un texto en un renglón, cortado con "…" si no entra en `ancho`.
pub(crate) fn recortado(ui: &Ui, t: &str, tamano: f32, color: Color32, ancho: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(t.replace('\n', " "), egui::TextFormat::simple(egui::FontId::proportional(tamano), color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(ancho.max(10.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

pub(crate) fn elegir(app: &mut App, id: u64) {
    app.mandar(Orden::Elegir(id));
}

fn chat(app: &mut App, ui: &mut Ui) {
    let p = app.tema.paleta;
    let Some(sala) = app.foto.elegida.clone() else {
        ui.add_space((ui.available_height() - 40.0).max(0.0));
        linea(ui, &p, "no rooms yet: new or join");
        return;
    };
    egui::TopBottomPanel::top("chat-cab")
        .exact_height(52.0)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie).inner_margin(egui::Margin::symmetric(16, 8)))
        .show_inside(ui, |ui| {
            linea_abajo(ui, &p);
            let atras = angosta(ui.ctx());
            cabecera_sala(app, ui, sala.id, &sala.cabecera, atras)
        });
    match sala.barra {
        Barra::Escribir => caja::dibujar(app, ui, &sala),
        Barra::Bloqueo => {
            barra_linea(ui, &p, "Key changed. Ask for a new invite.", Some("paste invite"), p.aviso).then(|| ventanas::abrir_unirse(app, String::new(), None));
        }
        Barra::SoloLectura => {
            barra_linea(ui, &p, vista::SOLO_LECTURA, None, p.apagado);
        }
        Barra::Espera => {
            if let Some(e) = &sala.espera {
                barra_espera(app, ui, sala.id, e);
            }
        }
    }
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.fondo)).show_inside(ui, |ui| mensajes(app, ui, &sala));
}

/// La línea que reemplaza a la caja (clave cambiada, canal de solo lectura), en ese color. Devuelve si
/// se tocó su botón.
fn barra_linea(ui: &mut Ui, p: &Paleta, texto: &str, boton: Option<&str>, color: Color32) -> bool {
    let mut tocado = false;
    egui::TopBottomPanel::bottom("barra")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie).inner_margin(egui::Margin::symmetric(16, 10)))
        .show_inside(ui, |ui| {
            linea_arriba(ui, p);
            comun::fila(ui, 28.0, |ui| {
                if let Some(b) = boton {
                    tocado = comun::chico(ui, b).clicked();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(RichText::new(texto).color(color)));
            });
        });
    tocado
}

/// La barra de una charla de a dos que espera: qué falta, tu dirección para pasársela y el paso que te
/// toca del saludo (saludar o responder: una transacción).
fn barra_espera(app: &mut App, ui: &mut Ui, id: u64, e: &crate::foto::Espera) {
    let p = app.tema.paleta;
    egui::TopBottomPanel::bottom("barra")
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(p.superficie).inner_margin(egui::Margin::symmetric(16, 10)))
        .show_inside(ui, |ui| {
            linea_arriba(ui, &p);
            ui.add(egui::Label::new(RichText::new(vista::rotulo_de_espera(&e.quien, e.paso)).color(p.aviso)).wrap());
            ui.add_space(6.0);
            comun::fila(ui, 28.0, |ui| {
                if let Some((rotulo, se_puede)) = vista::boton_de_espera(e.paso)
                    && comun::boton_de(ui, rotulo, Clase::Principal, true, se_puede)
                        .on_hover_text("one transaction to this chat with your part of its post-quantum key (about 16 kB)")
                        .clicked()
                {
                    app.mandar(Orden::Saludar { sala: id });
                }
                if comun::chico(ui, "copy my address").clicked() {
                    app.copiar(ui.ctx(), e.mi_direccion.clone(), "your address copied");
                }
            });
        });
}

/// `atras`: con "←" a la izquierda, que vuelve a la lista (en una pantalla angosta).
fn cabecera_sala(app: &mut App, ui: &mut Ui, id: u64, c: &Cabecera, atras: bool) {
    let p = app.tema.paleta;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if atras && comun::chico(ui, "←").on_hover_text("rooms").clicked() {
            app.chat.en_sala = false;
        }
        let ancho = (ui.available_width() * 0.5).max(80.0);
        let nombre = recortado(ui, &c.nombre, tam::L, p.texto, ancho);
        let (r, _) = ui.allocate_exact_size(nombre.size(), Sense::hover());
        ui.painter().galley(r.min, nombre.clone(), p.texto);
        ui.painter().galley(r.min + egui::vec2(0.6, 0.0), nombre, p.texto);
        let personas = if c.directo { format!(" · {}", vista::DIRECTO) } else { vista::rotulo_personas(c.personas, c.autores) };
        ui.label(RichText::new(personas).color(p.tenue).size(tam::S));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if comun::boton_icono(ui, comun::Icono::Info).on_hover_text("room").clicked() {
                ventanas::abrir_sala(app, id);
            }
            if c.invita && comun::chico(ui, "invite").clicked() {
                ventanas::abrir_invitacion(app, id);
            }
            if let Some(cadena) = c.sin_nodo
                && comun::chico(ui, "add node").clicked()
            {
                ventanas::abrir_ajustes(app, Some(cadena));
            }
            let color = comun::color_de(&p, c.tono);
            // Angosta: sin la cadena ni el bloque (lo que va en una ventana ancha), solo lo que anda mal.
            let estado = if atras { format!("●{}", c.siempre) } else { format!("●{}{}", c.ancho, c.siempre) };
            ui.label(RichText::new(estado).color(color).size(tam::S));
        });
    });
}

/// Un cartelito en el medio (el día, un evento): `.msg.sistema`, tan ancho como su texto.
fn linea(ui: &mut Ui, p: &Paleta, texto: &str) {
    let t = if p.adornos() { format!("── {texto} ──") } else { texto.to_string() };
    let maximo = (ui.available_width() * 0.9).max(40.0);
    let mut job = egui::text::LayoutJob::single_section(t.clone(), egui::TextFormat::simple(egui::FontId::proportional(tam::S), p.apagado));
    job.wrap.max_width = maximo - 24.0;
    job.halign = Align::Center;
    let g = ui.fonts_mut(|f| f.layout_job(job));
    let tamano = g.size() + egui::vec2(24.0, 8.0);
    let (fila, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), tamano.y), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, texto));
    let caja = egui::Rect::from_center_size(fila.center(), tamano);
    ui.painter().rect_filled(caja, p.pildora(), p.superficie);
    // Centrado: el galley va con su ancla en el medio.
    ui.painter().galley(egui::pos2(caja.center().x, caja.min.y + 4.0), g, p.apagado);
}

fn mensajes(app: &mut App, ui: &mut Ui, sala: &SalaVista) {
    let p = app.tema.paleta;
    let area = egui::ScrollArea::vertical().id_salt(("mensajes", sala.id)).auto_shrink([false, false]).stick_to_bottom(true);
    let bajar = std::mem::take(&mut app.chat.bajar);
    if bajar {
        app.chat.abajo = false;
    }
    let salida = area.show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 24, right: 24, top: 12, bottom: 16 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Pocos mensajes: abajo, junto a la caja (con lo que medían en el cuadro anterior).
            ui.add_space(app.chat.relleno);
            for f in &sala.filas {
                match f {
                    Fila::Linea(t) => {
                        ui.add_space(8.0);
                        linea(ui, &p, t);
                        ui.add_space(2.0);
                    }
                    Fila::NoSoportado => {
                        ui.add_space(8.0);
                        linea(ui, &p, "unsupported message");
                    }
                    Fila::Mensaje(b) => globo(app, ui, sala, b),
                }
            }
            // Abajo de todo: a donde se baja (al cambiar de sala, al mandar, con "↓ new").
            let (fin, _) = ui.allocate_exact_size(egui::vec2(1.0, 1.0), Sense::hover());
            if bajar {
                ui.scroll_to_rect(fin, Some(Align::BOTTOM));
            }
        });
    });
    let contenido = salida.content_size.y - app.chat.relleno;
    let relleno = (salida.inner_rect.height() - contenido).max(0.0);
    if (relleno - app.chat.relleno).abs() > 0.5 {
        app.chat.relleno = relleno;
        ui.ctx().request_repaint();
    }
    let al_fondo = salida.state.offset.y + salida.inner_rect.height() >= salida.content_size.y - 40.0;
    let filas = sala.filas.len();
    if al_fondo {
        app.chat.abajo = false;
    } else if filas > app.chat.filas && app.chat.filas > 0 {
        app.chat.abajo = true;
    }
    app.chat.filas = filas;
    app.chat.al_fondo = al_fondo;
    if app.chat.abajo {
        let r = salida.inner_rect;
        let pos = egui::pos2(r.max.x - 16.0, r.max.y - 16.0);
        egui::Area::new(egui::Id::new(("abajo", sala.id))).order(egui::Order::Middle).fixed_pos(pos).pivot(egui::Align2::RIGHT_BOTTOM).show(ui.ctx(), |ui| {
            if comun::chico(ui, "↓ new").clicked() {
                app.chat.bajar = true;
            }
        });
    }
}

/// Un mensaje en su globo.
fn globo(app: &mut App, ui: &mut Ui, sala: &SalaVista, b: &Burbuja) {
    let p = app.tema.paleta;
    let (fondo, color, rotulo) = if b.propia { (p.propio, p.propio_texto, p.propio_rotulo) } else { (p.otro, p.otro_texto, p.otro_rotulo) };
    ui.add_space(if b.sigue { 2.0 } else { 8.0 });
    let ancho_max = (ui.available_width() * 0.78).min(640.0);
    let con_foto = matches!(b.cuerpo, Cuerpo::Imagen(_));
    let disposicion = if b.propia { Layout::right_to_left(Align::TOP) } else { Layout::left_to_right(Align::TOP) };
    let marco = egui::Frame::new()
        .fill(fondo)
        .corner_radius(p.radio_globo())
        .inner_margin(if con_foto { egui::Margin::same(4) } else { egui::Margin { left: 12, right: 12, top: 6, bottom: 8 } })
        .shadow(egui::Shadow { offset: [0, 1], blur: 1, spread: 0, color: con_opacidad(p.velo, 0.18) });
    let margen = if con_foto { 8.0 } else { 24.0 };
    let nota = match b.cuerpo {
        Cuerpo::Nota { ds } => Some(rotulo_de_nota(app, sala.id, b, ds)),
        _ => None,
    };
    let ancho = ancho_de_burbuja(ui, b, nota.as_ref(), ancho_max - margen).max(112.0 - margen);
    let clave = if comun::TACTIL { clave_de(b) } else { String::new() };
    let tocado = comun::TACTIL && app.chat.tocado.as_deref() == Some(clave.as_str());
    // En una pantalla táctil todo el globo se toca (lo de adentro que se toca, como una nota o una cita,
    // sigue siendo suyo: queda encima).
    let tocable = if comun::TACTIL { egui::UiBuilder::new().sense(Sense::click()) } else { egui::UiBuilder::new() };
    let fila = ui.with_layout(disposicion, |ui| {
        ui.scope_builder(tocable, |ui| {
            marco
                .show(ui, |ui| {
                    ui.set_width(ancho);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let lado = if con_foto { 6.0 } else { 0.0 };
                        ui.horizontal(|ui| {
                            ui.add_space(lado);
                            encabezado(app, ui, sala.id, b, color, rotulo);
                        });
                        if let Some(c) = &b.cita {
                            ui.horizontal(|ui| {
                                ui.add_space(lado);
                                cita(app, ui, c, color);
                            });
                        }
                        cuerpo(app, ui, sala, b, color);
                        if let Marca::Fallo { error, local } = &b.marca {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(lado);
                                ui.spacing_mut().item_spacing.x = 4.0;
                                comun::icono(ui, comun::Icono::Fallo, tam::S, p.peligro);
                                ui.label(RichText::new(error).color(p.peligro).size(tam::S));
                                if let Some(local) = *local
                                    && comun::boton_de(ui, "retry", Clase::Peligro, true, true).clicked()
                                {
                                    app.pedir(Orden::Reintentar { sala: sala.id, local }, Espera::Reintentar);
                                }
                            });
                        }
                    });
                })
                .response
        })
    });
    let r = fila.inner.inner;
    if comun::TACTIL && fila.inner.response.clicked() {
        app.chat.tocado = if tocado { None } else { Some(clave) };
    }
    // A dónde lleva una cita, y su marca de un momento.
    if let Some(ancla) = &b.ancla {
        if app.chat.ir_a.as_ref() == Some(ancla) {
            r.scroll_to_me(Some(Align::Center));
            app.chat.ir_a = None;
            app.chat.destello = Some((ancla.clone(), Instant::now()));
        }
        if let Some((a, desde)) = &app.chat.destello
            && a == ancla
        {
            let t = desde.elapsed().as_secs_f32() / DESTELLO.as_secs_f32();
            if t < 1.0 {
                ui.painter().rect_stroke(r.rect.expand(2.0), p.radio_globo(), egui::Stroke::new(4.0, con_opacidad(p.acento, 0.6 * (1.0 - t))), egui::StrokeKind::Outside);
                ui.ctx().request_repaint();
            }
        }
    }
    if tocado {
        acciones(app, ui, sala, b, r.rect, disposicion);
    }
    // `↩` y, en lo ajeno, `✓` a su derecha: afuera del globo, al pasar por la fila (la de los propios a la
    // izquierda). La zona cubre el `✓` con holgura: el `↩` es un poco más ancho que `lado`. En una pantalla
    // táctil no se pasa por encima: están en `acciones`.
    if let Some(tx) = b.responder.as_ref().filter(|_| !comun::TACTIL) {
        let lado = 28.0;
        let x = if b.propia { r.rect.min.x - 8.0 - lado } else { r.rect.max.x + 8.0 };
        let boton = egui::Rect::from_min_size(egui::pos2(x, r.rect.center().y - lado / 2.0), egui::vec2(lado, lado));
        let tilde = if b.acusar.is_some() { boton.translate(egui::vec2(lado + 16.0, 0.0)) } else { boton };
        let zona = boton.union(tilde).union(r.rect).expand(4.0);
        if ui.rect_contains_pointer(zona) {
            let resp = flotante(
                ui,
                boton,
                egui::Button::new(RichText::new("↩").size(tam::S).color(p.apagado)).fill(p.superficie).stroke(egui::Stroke::new(1.0, p.borde)).corner_radius(p.pildora()),
            );
            let flecha = resp.rect;
            if resp.on_hover_text("reply").clicked() {
                app.pedir(Orden::Responder { sala: sala.id, tx: tx.clone() }, Espera::Avisar);
                app.caja.enfocar = true;
                app.chat.bajar = app.chat.al_fondo;
            }
            // El `✓`, del mismo tamaño que el `↩`: la tilde se dibuja (no está en las fuentes).
            if let Some(tx) = &b.acusar {
                let rect = flecha.translate(egui::vec2(flecha.width() + 4.0, 0.0));
                let resp = flotante(ui, rect, egui::Button::new("").min_size(rect.size()).fill(p.superficie).stroke(egui::Stroke::new(1.0, p.borde)).corner_radius(p.pildora()));
                resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "mark read"));
                comun::pintar_icono(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::vec2(tam::S, tam::S)), comun::Icono::Visto, p.apagado);
                if resp.on_hover_text("mark read: a transaction, no message").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    app.pedir(Orden::Acuse { sala: sala.id, tx: tx.clone() }, Espera::Avisar);
                }
            }
        }
    }
}

/// Lo que identifica a un mensaje en la lista (para el tocado): su referencia en la cadena o, lo que todavía
/// no salió, su número local.
fn clave_de(b: &Burbuja) -> String {
    b.ancla.clone().or_else(|| b.entrada.tx.clone()).unwrap_or_else(|| format!("local {:?} {}", b.entrada.local, b.entrada.hora))
}

/// Pantalla táctil: el mensaje tocado, marcado, y debajo (de su lado) lo que se puede hacer con él. Cada
/// acción suelta el mensaje.
fn acciones(app: &mut App, ui: &mut Ui, sala: &SalaVista, b: &Burbuja, globo: egui::Rect, disposicion: Layout) {
    let p = app.tema.paleta;
    ui.painter().rect_stroke(globo.expand(2.0), p.radio_globo(), egui::Stroke::new(2.0, con_opacidad(p.acento, 0.7)), egui::StrokeKind::Outside);
    ui.add_space(4.0);
    let texto = matches!(b.cuerpo, Cuerpo::Texto(_)) && !b.entrada.texto.is_empty();
    ui.with_layout(disposicion, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(tx) = &b.responder
            && comun::chico(ui, "↩ reply").clicked()
        {
            app.pedir(Orden::Responder { sala: sala.id, tx: tx.clone() }, Espera::Avisar);
            // A escribir la respuesta: la caja toma el foco (y se abre el teclado).
            ui.memory_mut(|m| m.request_focus(egui::Id::new(super::caja::CAJA)));
            app.chat.bajar = app.chat.al_fondo;
            app.chat.tocado = None;
        }
        if let Some(tx) = &b.acusar
            && comun::chico(ui, "✓ mark read").on_hover_text("a transaction, no message").clicked()
        {
            app.pedir(Orden::Acuse { sala: sala.id, tx: tx.clone() }, Espera::Avisar);
            app.chat.tocado = None;
        }
        if texto && comun::chico(ui, "copy").clicked() {
            app.copiar(ui.ctx(), b.entrada.texto.clone(), "message copied");
            app.chat.tocado = None;
        }
    });
}

/// Un botón encima de la fila sin ocupar lugar en ella. `ui.put` no sirve: deja el cursor del padre al pie del
/// botón (a media altura del globo) y los mensajes de abajo se encimaban al pasar el mouse.
fn flotante(ui: &mut Ui, rect: egui::Rect, boton: impl egui::Widget) -> egui::Response {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::centered_and_justified(egui::Direction::TopDown))).add(boton)
}

/// Lo que mide de ancho lo de adentro de un globo (a lo sumo `maximo`): un globo es tan ancho como lo
/// suyo. egui no achica un marco a lo que tiene adentro: se mide antes.
fn ancho_de_burbuja(ui: &Ui, b: &Burbuja, nota: Option<&(String, &'static str, bool)>, maximo: f32) -> f32 {
    let medir = |t: &str, tamano: f32| ui.fonts_mut(|f| f.layout_no_wrap(t.to_string(), egui::FontId::proportional(tamano), Color32::WHITE)).size().x;
    let mut cabeza = medir(&b.hora, tam::XS);
    if !b.sigue {
        cabeza += 8.0 + medir(&b.quien, tam::S);
    }
    if let Some(bloque) = b.entrada.bloque {
        cabeza += 8.0 + medir(&format!("#{bloque}"), tam::XS);
    }
    if let Marca::Normal { marca, .. } = &b.marca
        && !marca.is_empty()
    {
        cabeza += 8.0 + if *marca == "✓✓" { tam::S * 1.5 } else { tam::S };
    }
    let mut ancho = cabeza;
    if let Some(c) = &b.cita {
        let t = match c {
            CitaFila::Original { renglon, .. } => renglon.as_str(),
            CitaFila::SinOriginal => vista::CITA_SIN_ORIGINAL,
        };
        ancho = ancho.max(medir(t, tam::S) + 14.0);
    }
    let cuerpo = match &b.cuerpo {
        Cuerpo::Texto(bloques) => bloques
            .iter()
            .map(|bl| match bl {
                phunes_cliente::formato::Bloque::Parrafo(t) => crate::texto::armar(ui, t, Color32::WHITE, tam::BASE, maximo).galley.size().x + 2.0,
                phunes_cliente::formato::Bloque::Cita(t) => crate::texto::armar(ui, t, Color32::WHITE, tam::BASE, maximo - 11.0).galley.size().x + 13.0,
                phunes_cliente::formato::Bloque::Lista(items) => {
                    items.iter().map(|t| crate::texto::armar(ui, t, Color32::WHITE, tam::BASE, maximo - 20.0).galley.size().x + 22.0).fold(0.0, f32::max)
                }
                phunes_cliente::formato::Bloque::Codigo(c) => {
                    ui.fonts_mut(|f| f.layout_no_wrap(c.clone(), egui::FontId::monospace(tam::BASE * 0.9), Color32::WHITE)).size().x + 24.0
                }
            })
            .fold(0.0, f32::max),
        Cuerpo::Nota { .. } => {
            let (boton, linea, _) = nota.cloned().unwrap_or_default();
            let progreso = b.progreso.as_deref().map_or(0.0, |p| medir(p, tam::S) + 8.0);
            medir(&boton, tam::S) + 28.0 + if linea.is_empty() { 0.0 } else { medir(linea, tam::S) + 8.0 } + progreso
        }
        Cuerpo::NotaSin => medir("voice note", tam::BASE),
        Cuerpo::ImagenSin => medir("image", tam::BASE),
        Cuerpo::Imagen(_) => MINIATURA,
    };
    ancho = ancho.max(cuerpo);
    if let Marca::Fallo { error, local } = &b.marca {
        ancho = ancho.max(tam::S + 4.0 + medir(error, tam::S) + if local.is_some() { 64.0 } else { 0.0 });
    }
    ancho.min(maximo).ceil()
}

/// Quién, la hora, el bloque y la marca de estado.
fn encabezado(app: &mut App, ui: &mut Ui, sala: u64, b: &Burbuja, color: Color32, rotulo: Color32) {
    let p = app.tema.paleta;
    ui.spacing_mut().item_spacing.x = 8.0;
    if !b.sigue {
        let q = ui.add(egui::Label::new(RichText::new(&b.quien).color(rotulo).size(tam::S)).sense(if b.nombrable.is_some() { Sense::click() } else { Sense::hover() }));
        if let Some(w) = b.nombrable {
            let q = q.on_hover_text(&b.wallet).on_hover_cursor(egui::CursorIcon::PointingHand);
            if q.clicked() {
                ventanas::abrir_contacto(app, w);
            }
        }
    }
    ui.label(RichText::new(&b.hora).color(con_opacidad(color, 0.7)).size(tam::XS));
    if let Some(bloque) = b.entrada.bloque {
        let r = ui.add(egui::Label::new(RichText::new(format!("#{bloque}")).color(con_opacidad(color, 0.5)).size(tam::XS)).sense(Sense::click()));
        if r.on_hover_text("copy block").on_hover_cursor(egui::CursorIcon::Copy).clicked() {
            app.copiar(ui.ctx(), bloque.to_string(), "block copied");
        }
    }
    if let Marca::Normal { marca, tono, titulo } = &b.marca
        && !marca.is_empty()
    {
        let c = if *tono == Tono::Tenue { con_opacidad(color, 0.6) } else { comun::color_de(&p, *tono) };
        let r = match *marca {
            "✓" => comun::icono(ui, comun::Icono::Visto, tam::S, c),
            "✓✓" => comun::icono(ui, comun::Icono::Leido, tam::S, c),
            _ => ui.label(RichText::new(*marca).color(c).size(tam::S)),
        };
        r.on_hover_text(titulo);
    }
    let _ = sala;
}

/// El mensaje al que responde: un renglón (clic = ir a él).
fn cita(app: &mut App, ui: &mut Ui, c: &CitaFila, color: Color32) {
    let (texto, referencia) = match c {
        CitaFila::Original { renglon, referencia } => (renglon.as_str(), Some(referencia)),
        CitaFila::SinOriginal => (vista::CITA_SIN_ORIGINAL, None),
    };
    let ancho = ui.available_width().max(60.0);
    let g = recortado(ui, texto, tam::S, con_opacidad(color, 0.72), ancho - 14.0);
    let alto = g.size().y + 4.0;
    let (rect, r) = ui.allocate_exact_size(egui::vec2((g.size().x + 14.0).min(ancho), alto), if referencia.is_some() { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, referencia.is_some(), texto));
    let fondo = if r.hovered() && referencia.is_some() { con_opacidad(color, 0.14) } else { con_opacidad(color, 0.08) };
    let pintor = ui.painter();
    pintor.rect_filled(rect, egui::CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 }, fondo);
    pintor.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, alto)), 0.0, color);
    pintor.galley(rect.min + egui::vec2(10.0, 2.0), g, color);
    if let Some(referencia) = referencia
        && r.on_hover_text("go to message").on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    {
        app.chat.ir_a = Some(referencia.clone());
    }
}

fn cuerpo(app: &mut App, ui: &mut Ui, sala: &SalaVista, b: &Burbuja, color: Color32) {
    let p = app.tema.paleta;
    match &b.cuerpo {
        Cuerpo::Texto(bloques) => {
            ui.add_space(2.0);
            crate::texto::mensaje(ui, bloques, color);
        }
        Cuerpo::Nota { ds } => {
            let (rotulo, linea, habilitado) = rotulo_de_nota(app, sala.id, b, *ds);
            ui.horizontal_wrapped(|ui| {
                let boton = egui::Button::new(RichText::new(rotulo).size(tam::S).color(color)).fill(con_opacidad(color, 0.1)).corner_radius(p.pildora());
                let r = ui.add_enabled(habilitado, boton).on_hover_text("voice note");
                if r.clicked() && app.notas.tocar(ui.ctx(), sala.id, &b.entrada) {
                    app.mandar(Orden::TraerNota { sala: sala.id, entrada: Box::new(b.entrada.clone()) });
                }
                if !linea.is_empty() {
                    ui.label(RichText::new(linea).color(con_opacidad(color, 0.65)).size(tam::S));
                }
                if let Some(pr) = &b.progreso {
                    ui.label(RichText::new(pr).color(p.aviso).size(tam::S));
                }
            });
        }
        Cuerpo::NotaSin => {
            ui.label(RichText::new("voice note").color(con_opacidad(color, 0.65)));
        }
        Cuerpo::ImagenSin => {
            ui.label(RichText::new("image").color(con_opacidad(color, 0.65)));
        }
        Cuerpo::Imagen(foto) => {
            ui.add_space(2.0);
            miniatura(app, ui, sala.id, &b.entrada, foto, b.progreso.as_deref(), color);
        }
    }
}

/// El botón de una nota de voz ("► 0:07", o "■ 0:03 / 0:07" mientras suena), la línea de al lado
/// ("loading", "can't play here", …) y si el botón responde (no mientras llegan sus partes).
fn rotulo_de_nota(app: &App, sala: u64, b: &Burbuja, ds: u16) -> (String, &'static str, bool) {
    let s = app.notas.sonido(sala, &b.entrada);
    let icono = if s == Sonido::Sonando { "■" } else { "►" };
    let avance = app.notas.avance(sala, &b.entrada).map(|a| format!("{a} / ")).unwrap_or_default();
    (format!("{icono} {avance}{}", duracion(ds)), s.texto(), b.progreso.is_none() || b.entrada.local.is_some())
}

/// Una imagen en la lista: un cuadrado con su miniatura (un toque la abre entera) o, si no está en
/// memoria, el cuadrado con sus medidas y lo que le pasa (un toque la pide y la abre).
fn miniatura(app: &mut App, ui: &mut Ui, sala: u64, e: &Entrada, foto: &modelo::Foto, progreso: Option<&str>, color: Color32) {
    let p = app.tema.paleta;
    let lado = MINIATURA.min(ui.available_width().max(120.0));
    let vista_ = app.galeria.vista(sala, e);
    let habilitada = !matches!(vista_, Vista::NoSePuede) && (progreso.is_none() || matches!(vista_, Vista::Lista(_)));
    let (rect, r) = ui.allocate_exact_size(egui::vec2(lado, lado), if habilitada { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, habilitada, "image"));
    let radio = p.radio_medio();
    match &vista_ {
        Vista::Lista(t) => {
            egui::Image::new(t).corner_radius(radio).paint_at(ui, rect);
        }
        otra => {
            let fondo = if r.hovered() && habilitada { con_opacidad(color, 0.12) } else { con_opacidad(color, 0.08) };
            ui.painter().rect_filled(rect, radio, fondo);
            let medidas = format!("▣ {}", crate::elegir::medidas(foto.ancho, foto.alto));
            ui.painter().text(rect.center() - egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, medidas, egui::FontId::proportional(tam::S), color);
            ui.painter().text(rect.center() + egui::vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, otra.texto(), egui::FontId::proportional(tam::XS), con_opacidad(color, 0.65));
        }
    }
    if let Some(pr) = progreso {
        let g = ui.fonts_mut(|f| f.layout_no_wrap(pr.to_string(), egui::FontId::proportional(tam::S), p.aviso));
        let caja = egui::Rect::from_min_size(rect.max - g.size() - egui::vec2(16.0, 12.0), g.size() + egui::vec2(16.0, 4.0));
        ui.painter().rect_filled(caja, p.pildora(), p.superficie);
        ui.painter().galley(caja.min + egui::vec2(8.0, 2.0), g, p.aviso);
    }
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        super::visor::tocar_imagen(app, sala, e);
    }
}
