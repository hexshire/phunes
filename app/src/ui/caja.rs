//! La caja de escribir: Enter manda y Shift+Enter pone un renglón nuevo; Ctrl/Cmd+B, I y U ponen las
//! marcas; al lado, los bytes contra el tope y en cuántas transacciones sale (con lo que cuesta, cuando
//! ya no es un mensaje de los chicos), `img`, `voice` y `nudge`. Arriba, la barra de respuesta, la imagen
//! elegida con su deslizador y la nota grabada. Mientras se graba, la cuenta regresiva y `stop` en lugar de `voice`.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Key, Layout, Modifiers, RichText, Sense, Ui, WidgetInfo};
use phunes_cliente::cadena;
use phunes_cliente::costo::{self, Costo};
use phunes_cliente::formato;
use phunes_cliente::motor;
use phunes_nucleo::sala5::{FORMATO_1BIT, MAX_TEXTO5};

use super::comun::{self, Clase};
use super::{App, Espera};
use crate::archivos::Filtro;
use crate::elegir::{self, Elegida, Fase};
use crate::foto::SalaVista;
use crate::hilo::Orden;
use crate::sonido::grabar::Grabacion;
use crate::sonido::reloj;
use crate::tema::{con_opacidad, tam};
use crate::vista::{self, Barra};

/// La caja tiene este id (para saber si tiene el foco antes de dibujarla).
pub(crate) const CAJA: &str = "caja";
/// Lo que se espera desde la última tecla hasta preguntar lo que cuesta un texto largo.
const PAUSA_COSTO: Duration = Duration::from_millis(250);

/// Lo escrito y lo que se sabe de lo que cuesta.
#[derive(Default)]
pub struct Caja {
    pub texto: String,
    /// Lo que quedó escrito sin mandar en cada sala.
    pub borradores: HashMap<u64, String>,
    /// Un texto que está saliendo (hasta que el motor lo toma).
    pub enviando: Option<u64>,
    /// La nota grabada que está saliendo (el turno del micrófono), hasta que el motor la toma.
    pub nota_saliendo: Option<u64>,
    /// Lo último que se supo que cuesta un texto largo en una sala: (sala, wei).
    pub costo: Option<(u64, u128)>,
    /// Lo último que se preguntó: (sala, bytes) y cuándo cambió lo escrito.
    preguntado: Option<(u64, usize)>,
    cambio: Option<Instant>,
    /// Poner el cursor en la caja en el próximo cuadro.
    pub enfocar: bool,
    /// El alto de la caja en el cuadro anterior (crece con lo escrito, hasta un tope).
    pub alto: f32,
}

/// La marca que pone un atajo de la caja: Ctrl o Cmd con B, I o U, sin Alt ni Shift.
pub fn marca_de_atajo(mando: bool, otra: bool, tecla: Key) -> Option<&'static str> {
    if !mando || otra {
        return None;
    }
    match tecla {
        Key::B => Some("**"),
        Key::I => Some("*"),
        Key::U => Some("__"),
        _ => None,
    }
}

/// Una posición de UTF-16 (las de `formato::envolver`) en caracteres, dentro de `texto`.
fn utf16_a_caracteres(texto: &str, u: u32) -> usize {
    let mut cuenta = 0u32;
    for (i, c) in texto.chars().enumerate() {
        if cuenta >= u {
            return i;
        }
        cuenta += c.len_utf16() as u32;
    }
    texto.chars().count()
}

/// Pone las marcas alrededor de lo elegido (caracteres `desde..hasta`): el texto nuevo y lo que queda
/// elegido, en caracteres.
pub fn envolver_en(texto: &str, desde: usize, hasta: usize, marca: &str) -> (String, usize, usize) {
    let byte = |c: usize| texto.char_indices().nth(c).map_or(texto.len(), |(b, _)| b);
    let (a, b) = (byte(desde.min(hasta)), byte(desde.max(hasta)));
    let (nuevo, x, y) = formato::envolver(&texto[a..b], marca);
    let antes = texto[..a].chars().count();
    let resultado = format!("{}{}{}", &texto[..a], nuevo, &texto[b..]);
    (resultado, antes + utf16_a_caracteres(&nuevo, x), antes + utf16_a_caracteres(&nuevo, y))
}

/// El micrófono en la caja de una sala.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mic {
    Libre,
    Ocupado,
    Grabando,
    /// Hay una nota grabada: va en su fila, arriba de la caja.
    Lista,
}

pub fn mic_de(g: &Grabacion) -> Mic {
    match g {
        Grabacion::Nada => Mic::Libre,
        Grabacion::Ocupado => Mic::Ocupado,
        Grabacion::Grabando { .. } => Mic::Grabando,
        Grabacion::Lista { .. } => Mic::Lista,
    }
}

/// Lo que va al lado de la caja: (`img`, `img` habilitado, `voice`, `nudge`). `img` y `nudge` solo con el
/// micrófono libre; el micrófono, solo sin una imagen elegida (o abriéndose) en la sala.
pub fn botones_de(imagen: (bool, bool, bool), con_imagen: bool, mic: Mic) -> (bool, bool, bool, bool) {
    let (img, habilitado, nudge) = imagen;
    let libre = mic == Mic::Libre;
    (img && libre, habilitado, !con_imagen, nudge && libre && !con_imagen)
}

/// ¿Va el botón `img`? No con una imagen ya elegida en la sala. ¿Y `nudge`? Tampoco mientras se abre una.
fn hay_img(elegida: Option<&Elegida>, sala: u64) -> (bool, bool, bool) {
    match elegida.filter(|e| e.sala == sala).map(|e| &e.fase) {
        None => (true, true, true),
        Some(Fase::Leyendo) => (true, false, false),
        Some(Fase::Lista(_)) => (false, false, false),
    }
}

/// ¿Se puede elegir una imagen en esa sala? No si hay otra sin mandar en otra sala (lo avisa).
fn puede_adjuntar(app: &mut App, sala: u64) -> bool {
    if let Some(otra) = app.elegida.as_ref().map(|e| e.sala).filter(|s| *s != sala) {
        let nombre = app.foto.nombre_de(otra).unwrap_or_default().to_string();
        app.avisar(&format!("unsent image in {nombre}"), true);
        return false;
    }
    true
}

fn adjuntar(app: &mut App, ctx: &egui::Context, sala: u64, ruta: Option<&Path>, bytes: Option<&[u8]>) {
    if !puede_adjuntar(app, sala) {
        return;
    }
    let turno = app.proximo_turno_imagen();
    app.elegida = Some(match (ruta, bytes) {
        (Some(r), _) => Elegida::de_archivo(ctx, sala, r, turno),
        (None, Some(b)) => Elegida::de_bytes(ctx, sala, Ok(b.to_vec()), turno),
        (None, None) => return,
    });
}

/// Un archivo soltado sobre la ventana con una sala abierta: a la vista previa.
pub(crate) fn soltar_imagen(app: &mut App, ctx: &egui::Context, ruta: Option<&Path>, bytes: Option<&[u8]>) {
    let Some(s) = app.foto.elegida.clone() else { return };
    if s.barra != Barra::Escribir {
        return;
    }
    adjuntar(app, ctx, s.id, ruta, bytes);
}

/// Lo que llegó de la imagen elegida y lo que pide (estimar, un error). Una imagen de una sala donde ya
/// no hay caja (se fue, cambió la clave) se descarta.
pub(crate) fn trabajar_imagen(app: &mut App, ctx: &egui::Context) {
    let Some(e) = app.elegida.as_mut() else { return };
    let sala = e.sala;
    let pedidos = e.recibir(ctx);
    for p in pedidos {
        match p {
            elegir::Pedido::Estimar { sala, formato, ancho, alto, bytes, nivel, gris } => {
                let turno = app.proximo_turno_imagen_actual();
                app.pedir(Orden::EstimarImagen { sala, formato, ancho, alto, bytes }, Espera::CostoImagen { turno, nivel, gris });
            }
            elegir::Pedido::Error(e) => {
                app.elegida = None;
                app.avisar(e, true);
                return;
            }
        }
    }
    if !app.foto.abierto {
        return;
    }
    let sigue = app.foto.elegida.as_ref().map(|s| s.id) != Some(sala) || app.foto.elegida.as_ref().is_some_and(|s| s.barra == Barra::Escribir);
    let existe = app.foto.salas.iter().any(|s| s.id == sala);
    if !existe || !sigue {
        app.elegida = None;
        app.avisar("image discarded", false);
    }
}

/// Lo que llegó del micrófono y del reproductor: un error va al aviso; una nota recién grabada queda
/// para escuchar y se estima lo que cuesta. Lo grabado de una sala donde ya no hay caja se descarta.
pub(crate) fn trabajar_nota(app: &mut App, ctx: &egui::Context) {
    let (error, lista) = app.grabador.recibir();
    if let Some(e) = error {
        app.avisar(e, true);
    }
    if lista && let Some(h) = app.grabador.hecha().cloned() {
        app.notas.poner_previa(h.codec, h.bytes.clone());
        let (sala, turno) = (app.grabador.sala, app.grabador.turno());
        app.pedir(Orden::EstimarAudio { sala, codec: h.codec, ds: h.ds, bytes: h.bytes.len() }, Espera::CostoAudio { turno });
    }
    if let Some(e) = app.notas.recibir(app.aparatos.parlante.as_mut()) {
        app.avisar(&e, true);
    }
    // La cuenta regresiva y por dónde va lo que suena.
    if app.notas.ocupado() || app.grabador.grabando() {
        ctx.request_repaint_after(Duration::from_millis(200));
    }
    if !app.foto.abierto {
        return;
    }
    let Some(sala) = app.grabador.ocupada() else { return };
    let existe = app.foto.salas.iter().any(|s| s.id == sala);
    let con_caja = app.foto.elegida.as_ref().filter(|s| s.id == sala).is_none_or(|s| s.barra == Barra::Escribir);
    if !existe || !con_caja {
        app.grabador.descartar();
        app.notas.soltar_previa();
        app.avisar("voice note discarded", false);
    }
}

/// El toque en `voice`: graba en esa sala (lo que suena se calla). Si hay una nota sin mandar en otra
/// sala, lo dice y no graba.
fn grabar(app: &mut App, ctx: &egui::Context, sala: u64) {
    if let Some(otra) = app.grabador.ocupada().filter(|s| *s != sala) {
        let nombre = app.foto.nombre_de(otra).unwrap_or_default().to_string();
        app.avisar(&format!("unsent voice note in {nombre}"), true);
        return;
    }
    app.notas.callar();
    app.notas.soltar_previa();
    app.grabador.grabar(ctx, sala);
}

fn enviar_nota(app: &mut App) {
    let Some(h) = app.grabador.hecha().cloned() else { return };
    if app.caja.nota_saliendo.is_some() {
        return;
    }
    let (sala, turno) = (app.grabador.sala, app.grabador.turno());
    app.caja.nota_saliendo = Some(turno);
    app.pedir(Orden::Audio { sala, codec: h.codec, ds: h.ds, bytes: h.bytes.to_vec() }, Espera::Audio { turno });
}

/// La nota recién grabada: escucharla, descartarla o mandarla (con lo que cuesta).
fn vista_previa(app: &mut App, ui: &mut Ui, sala: &SalaVista) {
    let p = app.tema.paleta;
    let Grabacion::Lista { ds, bytes, txs, costo } = app.grabador.grabacion(sala.id) else { return };
    let c = Costo { txs, wei: costo };
    let alcanza = c.alcanza(sala.saldo);
    let mut accion = 0u8;
    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let icono = if app.notas.previa_sonando() { "■" } else { "►" };
            let boton = egui::Button::new(RichText::new(format!("{icono} {}", phunes_cliente::adjunto::duracion(ds))).size(tam::S).color(p.texto))
                .fill(p.elevado)
                .corner_radius(p.pildora());
            if ui.add(boton).on_hover_text("voice note").clicked() {
                accion = 1;
            }
            // Los bytes, al pasar por encima.
            vista_costo(ui, c, sala.saldo).on_hover_text(format!("{bytes} bytes"));
            if comun::chico(ui, "discard").clicked() {
                accion = 2;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if comun::principal(ui, &vista::rotulo_de_envio(txs), alcanza && app.caja.nota_saliendo.is_none()).clicked() {
                    accion = 3;
                }
                if !alcanza {
                    ui.label(RichText::new("not enough gas").color(p.aviso).size(tam::S));
                }
            });
        });
    });
    match accion {
        1 => app.notas.tocar_previa(ui.ctx()),
        2 => {
            app.grabador.descartar();
            app.notas.soltar_previa();
        }
        3 => enviar_nota(app),
        _ => {}
    }
}

impl App {
    fn proximo_turno_imagen_actual(&self) -> u64 {
        self.turno_imagen
    }
}

fn enviar_texto(app: &mut App, sala: u64) {
    if app.caja.texto.trim().is_empty() || app.caja.enviando.is_some() {
        return;
    }
    let texto = app.caja.texto.clone();
    let p = app.pedir(Orden::Texto { sala, texto: texto.clone() }, Espera::Texto { sala, texto });
    app.caja.enviando = Some(p);
}

fn enviar_imagen(app: &mut App) {
    let Some(e) = &app.elegida else { return };
    let sala = e.sala;
    let Some(n) = e.para_mandar() else { return };
    app.pedir(
        Orden::Imagen { sala, formato: n.formato, ancho: n.ancho, alto: n.alto, datos: n.datos.to_vec() },
        Espera::Imagen { formato: n.formato, ancho: n.ancho, alto: n.alto, datos: n.datos.clone() },
    );
}

/// "1 tx" y, cuando ya se sabe lo que cuesta, "1 tx · ≈ 0.0006 ETH" (en rojo si el saldo no alcanza).
fn vista_costo(ui: &mut Ui, c: Costo, saldo: Option<u128>) -> egui::Response {
    let p = comun::paleta(ui);
    let alcanza = c.alcanza(saldo);
    let color = if alcanza { p.tenue } else { p.peligro };
    let mut t = c.rotulo();
    if let Some(wei) = c.wei {
        t.push_str(&format!(" · ≈ {}", cadena::eth(wei)));
    }
    ui.label(RichText::new(t).color(color).size(tam::S))
}

pub(crate) fn dibujar(app: &mut App, ui: &mut Ui, sala: &SalaVista) {
    let p = app.tema.paleta;
    egui::TopBottomPanel::bottom("caja").show_separator_line(false).frame(egui::Frame::new().fill(p.superficie)).show_inside(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let r = ui.max_rect();
        ui.painter().hline(r.x_range(), r.min.y + 0.5, egui::Stroke::new(1.0, p.borde));
        if let Some(c) = &sala.respondiendo {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let ancho = ui.available_width() - 40.0;
                    let t = vista::renglon_de_cita(c);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ancho, 20.0), Sense::hover());
                    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, 20.0)), 0.0, p.acento);
                    let g = super::principal::recortado(ui, &t, tam::S, p.apagado, ancho - 12.0);
                    ui.painter().galley(rect.min + egui::vec2(10.0, 2.0), g, p.apagado);
                    let r = ui.allocate_ui_with_layout(egui::vec2(30.0, 22.0), Layout::right_to_left(Align::Center), |ui| comun::boton_icono(ui, comun::Icono::Cerrar));
                    if r.inner.on_hover_text("cancel").clicked() {
                        app.dejar_de_responder();
                    }
                });
            });
            linea_arriba(ui, &p);
        }
        if app.elegida.as_ref().is_some_and(|e| e.sala == sala.id && e.hecha().is_some()) {
            vista_foto(app, ui, sala);
            linea_arriba(ui, &p);
        }
        if matches!(app.grabador.grabacion(sala.id), Grabacion::Lista { .. }) {
            vista_previa(app, ui, sala);
            linea_arriba(ui, &p);
        }
        egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| fila(app, ui, sala));
    });
}

fn linea_arriba(ui: &mut Ui, p: &crate::tema::Paleta) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), egui::Stroke::new(1.0, p.borde));
}

/// La fila de la caja: lo escrito, la cuenta, lo que cuesta, `img` y `nudge`.
fn fila(app: &mut App, ui: &mut Ui, sala: &SalaVista) {
    let p = app.tema.paleta;
    let id = egui::Id::new(CAJA);
    let listo = motor::texto_listo(&app.caja.texto);
    let bytes = listo.len();
    let pasado = bytes > MAX_TEXTO5;
    // Lo que cuesta un texto largo: se pregunta un momento después de la última tecla.
    if bytes > costo::DESDE && !pasado && app.caja.preguntado != Some((sala.id, bytes)) {
        match app.caja.cambio {
            Some(t) if t.elapsed() >= PAUSA_COSTO => {
                app.caja.cambio = None;
                app.caja.preguntado = Some((sala.id, bytes));
                app.pedir(Orden::EstimarTexto { sala: sala.id, texto: listo.clone() }, Espera::CostoTexto { sala: sala.id });
            }
            Some(t) => ui.ctx().request_repaint_after(PAUSA_COSTO.saturating_sub(t.elapsed())),
            None => app.caja.cambio = Some(Instant::now()),
        }
    }
    let wei = (bytes > costo::DESDE && !pasado).then(|| app.caja.costo.filter(|c| c.0 == sala.id).map(|c| c.1)).flatten();
    let grabacion = app.grabador.grabacion(sala.id);
    let mic = mic_de(&grabacion);
    let con_imagen = app.elegida.as_ref().is_some_and(|e| e.sala == sala.id);
    let (img, img_habilitado, voz, nudge) = botones_de(hay_img(app.elegida.as_ref(), sala.id), con_imagen, mic);
    // En Android todavía no hay cómo elegir una imagen (no hay selector de archivos).
    let img = img && !cfg!(target_os = "android");
    // En una pantalla angosta, la cuenta y lo que cuesta solo con un texto largo (cuando cuesta más).
    let angosta = super::principal::angosta(ui.ctx());
    // En un canal no hay zumbidos.
    let nudge = nudge && sala.cabecera.autores.is_none();
    // Enter (sin Shift) manda; los atajos ponen marcas. Se miran antes de que la caja los tome.
    let enfocada = ui.memory(|m| m.has_focus(id));
    let mut mandar = false;
    let mut atajo = None;
    if enfocada {
        ui.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if !modifiers.shift && !modifiers.command && !modifiers.alt => {
                    mandar = true;
                    false
                }
                egui::Event::Key { key, pressed: true, modifiers, .. } => match marca_de_atajo(modifiers.command, modifiers.alt || modifiers.shift, *key) {
                    Some(m) => {
                        atajo = Some(m);
                        false
                    }
                    None => true,
                },
                _ => true,
            });
        });
    }
    let mut zumbar = false;
    let mut elegir_img = false;
    let mut microfono = 0u8;
    let alto = app.caja.alto.clamp(30.0, 150.0);
    comun::fila(ui, alto, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if nudge && comun::chico(ui, "nudge").on_hover_text("nudge: a transaction, no message").clicked() {
            zumbar = true;
        }
        if voz {
            match grabacion {
                Grabacion::Grabando { quedan } => {
                    if comun::chico(ui, "stop").clicked() {
                        microfono = 2;
                    }
                    ui.label(RichText::new(format!("● {}", reloj(quedan))).color(p.peligro).size(tam::S));
                }
                Grabacion::Lista { .. } => {}
                _ => {
                    if comun::boton_de(ui, "voice", Clase::Comun, true, mic == Mic::Libre).on_hover_text("voice note").clicked() {
                        microfono = 1;
                    }
                }
            }
        }
        if img && comun::boton_de(ui, "img", Clase::Comun, true, img_habilitado).on_hover_text("image").clicked() {
            elegir_img = true;
        }
        if mic != Mic::Grabando && (!angosta || bytes > costo::DESDE) {
            vista_costo(ui, Costo { wei, ..Costo::UNA }, sala.saldo);
            let cuenta = if pasado { p.peligro } else { p.tenue };
            ui.label(RichText::new(format!("{bytes}/{MAX_TEXTO5}")).color(cuenta).size(tam::S));
        }
        let ancho = ui.available_width() - if p.adornos() { 24.0 } else { 0.0 };
        let caja = egui::TextEdit::multiline(&mut app.caja.texto)
            .id(id)
            .hint_text(RichText::new("message").color(p.tenue))
            .desired_rows(1)
            .desired_width(ancho)
            .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
            .margin(egui::Margin::symmetric(14, if comun::TACTIL { 11 } else { 8 }))
            .background_color(p.elevado)
            .font(egui::FontId::proportional(tam::BASE));
        let salida = ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;
            ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;
            ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, p.borde_fuerte);
            ui.visuals_mut().widgets.inactive.corner_radius = egui::CornerRadius::same((f32::from(p.radio) * 1.6).round() as u8);
            ui.visuals_mut().widgets.hovered.corner_radius = egui::CornerRadius::same((f32::from(p.radio) * 1.6).round() as u8);
            ui.visuals_mut().widgets.active.corner_radius = egui::CornerRadius::same((f32::from(p.radio) * 1.6).round() as u8);
            // La caja crece con lo escrito hasta su tope y de ahí corre adentro. Su alto sale de lo que medía
            // lo escrito en el cuadro anterior (en una fila, sin eso, nunca pasaría del alto de la fila).
            egui::ScrollArea::vertical().max_height(150.0).min_scrolled_height(alto).id_salt("caja-scroll").show(ui, |ui| caja.show(ui))
        });
        let medido = salida.inner.content_size.y;
        let salida = salida.inner.inner;
        if medido.is_finite() && (medido - app.caja.alto).abs() > 0.5 {
            app.caja.alto = medido;
            ui.ctx().request_repaint();
        }
        // Sin rótulo a la vista: la caja se llama "message" para la accesibilidad.
        ui.ctx().accesskit_node_builder(salida.response.id, |n| n.set_label("message"));
        if salida.response.changed() {
            app.caja.cambio = Some(Instant::now());
        }
        if app.caja.enfocar && app.modal.is_none() && app.contacto.is_none() {
            salida.response.request_focus();
            app.caja.enfocar = false;
        }
        if let (Some(marca), Some(rango)) = (atajo, salida.cursor_range) {
            let (a, b) = (rango.primary.index, rango.secondary.index);
            let (nuevo, x, y) = envolver_en(&app.caja.texto, a, b, marca);
            app.caja.texto = nuevo;
            let mut estado = salida.state.clone();
            estado.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(x), egui::text::CCursor::new(y))));
            estado.store(ui.ctx(), id);
        }
        if p.adornos() {
            ui.label(RichText::new(">").color(p.exito).size(tam::BASE));
        }
    });
    if mandar {
        enviar_texto(app, sala.id);
    }
    if zumbar {
        app.mandar(Orden::Zumbido { sala: sala.id });
        app.chat.bajar = true;
    }
    match microfono {
        1 => grabar(app, &ui.ctx().clone(), sala.id),
        2 => app.grabador.parar(),
        _ => {}
    }
    if elegir_img && puede_adjuntar(app, sala.id)
        && let Some(ruta) = app.elector.abrir(Filtro::Imagen)
    {
        let ctx = ui.ctx().clone();
        adjuntar(app, &ctx, sala.id, Some(&ruta), None);
    }
}

/// Dónde va la marca de un nivel debajo del deslizador (el centro de su perilla).
pub fn marca_de_nivel(nivel: usize, max: usize, ancho: f32, perilla: f32) -> f32 {
    nivel as f32 / max.max(1) as f32 * (ancho - perilla) + perilla / 2.0
}

/// El deslizador de niveles: 1 bit a la izquierda, JPEG de más calidad a la derecha, y debajo la marca
/// `1 tx` (el mejor que entra en una transacción). Devuelve el nivel nuevo si se movió.
fn deslizador(ui: &mut Ui, nivel: usize, niveles: usize, una_tx: usize) -> Option<usize> {
    let p = comun::paleta(ui);
    let (ancho, perilla) = (170.0, 18.0);
    let max = niveles.saturating_sub(1).max(1);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ancho, perilla + 14.0), Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::slider(true, nivel as f64, "quality"));
    if r.clicked() || r.drag_started() {
        r.request_focus();
    }
    // Con el foco, las flechas de los costados mueven el nivel (no pasan el foco a otro lado).
    if r.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
    }
    let mut nuevo = nivel;
    if let Some(pos) = r.interact_pointer_pos() {
        let t = ((pos.x - rect.min.x - perilla / 2.0) / (ancho - perilla)).clamp(0.0, 1.0);
        nuevo = (t * max as f32).round() as usize;
    }
    if r.has_focus() {
        ui.input(|i| {
            if i.key_pressed(Key::ArrowLeft) {
                nuevo = nuevo.saturating_sub(1);
            }
            if i.key_pressed(Key::ArrowRight) {
                nuevo = (nuevo + 1).min(max);
            }
        });
    }
    let pintor = ui.painter();
    let y = rect.min.y + perilla / 2.0;
    pintor.rect_filled(egui::Rect::from_min_max(egui::pos2(rect.min.x, y - 2.0), egui::pos2(rect.max.x, y + 2.0)), 2.0, p.borde_fuerte);
    let x = rect.min.x + marca_de_nivel(nuevo, max, ancho, perilla);
    pintor.circle(egui::pos2(x, y), perilla / 2.0, p.acento, egui::Stroke::new(2.0, p.superficie));
    if r.has_focus() {
        pintor.circle_stroke(egui::pos2(x, y), perilla / 2.0 + 3.0, egui::Stroke::new(2.0, con_opacidad(p.acento, 0.35)));
    }
    let xm = rect.min.x + marca_de_nivel(una_tx, max, ancho, perilla);
    let ym = rect.min.y + perilla + 2.0;
    pintor.vline(xm, ym..=ym + 4.0, egui::Stroke::new(1.0, p.apagado));
    pintor.text(egui::pos2(xm, ym + 4.0), egui::Align2::CENTER_TOP, "1 tx", egui::FontId::proportional(tam::XS), p.apagado);
    (nuevo != nivel).then_some(nuevo)
}

/// La imagen elegida, como va a salir.
fn vista_foto(app: &mut App, ui: &mut Ui, sala: &SalaVista) {
    let p = app.tema.paleta;
    let ctx = ui.ctx().clone();
    let Some(e) = app.elegida.as_ref() else { return };
    let Some(h) = e.hecha() else { return };
    let Some(n) = h.nivel() else { return };
    let (formato, ancho, alto, bytes, txs) = (n.nivel.formato, n.nivel.ancho, n.nivel.alto, n.nivel.datos.len(), n.nivel.txs());
    let previa = n.previa.clone();
    let (nivel, niveles, una_tx, gris, armando) = (h.elegido, h.niveles.len(), h.una_tx, h.gris, h.armando);
    let costo = Costo { txs, wei: h.costo_actual() };
    let alcanza = costo.alcanza(sala.saldo);
    let mut movido = None;
    let mut cambiar_gris = false;
    let mut descartar = false;
    let mut mandar = false;
    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let max = egui::vec2(320.0f32.min(ui.available_width()), 240.0);
            let escala = (max.x / f32::from(ancho)).min(max.y / f32::from(alto)).min(1.0);
            let tam_img = egui::vec2(f32::from(ancho) * escala, f32::from(alto) * escala);
            let (rect, r) = ui.allocate_exact_size(tam_img, Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(egui::WidgetType::Image, true, "image"));
            match &previa {
                Some(t) => {
                    egui::Image::new(t).corner_radius(p.radio_chico()).paint_at(ui, rect);
                }
                None => {
                    ui.painter().rect_filled(rect, p.radio_chico(), p.elevado);
                }
            }
            ui.painter().rect_stroke(rect, p.radio_chico(), egui::Stroke::new(1.0, p.borde), egui::StrokeKind::Inside);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new(format!("{} {}", vista::rotulo_de_formato(formato), elegir::medidas(ancho, alto))).color(p.apagado).size(tam::S))
                    .on_hover_text(format!("{bytes} bytes"));
                if niveles > 1 {
                    movido = deslizador(ui, nivel, niveles, una_tx);
                    let b = ui.scope(|ui| {
                        if gris {
                            ui.visuals_mut().widgets.inactive.weak_bg_fill = p.seleccion;
                            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, p.acento);
                        }
                        comun::boton_de(ui, "gray", Clase::Comun, true, !armando)
                    });
                    if b.inner.on_hover_text("grayscale").clicked() {
                        cambiar_gris = true;
                    }
                }
                vista_costo(ui, costo, sala.saldo);
                if comun::chico(ui, "discard").clicked() {
                    descartar = true;
                }
                if !alcanza {
                    ui.label(RichText::new("not enough gas").color(p.aviso).size(tam::S));
                }
                if comun::boton_de(ui, &vista::rotulo_de_envio(txs), Clase::Principal, true, alcanza).clicked() {
                    mandar = true;
                }
            });
        });
    });
    let _ = FORMATO_1BIT;
    if let Some(k) = movido
        && let Some(e) = app.elegida.as_mut()
    {
        e.mover(k);
    }
    if cambiar_gris && let Some(e) = app.elegida.as_mut() {
        e.gris(&ctx, !gris);
    }
    if descartar {
        app.elegida = None;
    }
    if mandar {
        enviar_imagen(app);
    }
    let _: Color32 = p.texto;
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn atajos() {
        assert_eq!(marca_de_atajo(true, false, Key::B), Some("**"));
        assert_eq!(marca_de_atajo(true, false, Key::I), Some("*"));
        assert_eq!(marca_de_atajo(true, false, Key::U), Some("__"));
        assert_eq!(marca_de_atajo(true, true, Key::B), None);
        assert_eq!(marca_de_atajo(false, false, Key::B), None);
        assert_eq!(marca_de_atajo(true, false, Key::X), None);
    }

    #[test]
    fn envolver_lo_elegido() {
        assert_eq!(envolver_en("hola che", 0, 4, "**"), ("**hola** che".into(), 2, 6));
        // Sin nada elegido: el par, con el cursor en el medio.
        assert_eq!(envolver_en("ab", 1, 1, "*"), ("a**b".into(), 2, 2));
        // Con caracteres de más de un byte (y de más de una unidad de UTF-16).
        assert_eq!(envolver_en("ñ🦙x", 0, 2, "__"), ("__ñ🦙__x".into(), 2, 4));
        // Al revés también.
        assert_eq!(envolver_en("hola", 4, 0, "*"), ("*hola*".into(), 1, 5));
    }

    #[test]
    fn marcas_del_deslizador() {
        assert_eq!(marca_de_nivel(0, 7, 170.0, 18.0), 9.0);
        assert_eq!(marca_de_nivel(7, 7, 170.0, 18.0), 161.0);
        assert_eq!(marca_de_nivel(0, 0, 170.0, 18.0), 9.0);
    }

    #[test]
    fn botones_de_la_caja() {
        assert_eq!(hay_img(None, 1), (true, true, true));
        // `img` y `nudge` solo con el micrófono libre; `voice` solo sin imagen elegida.
        assert_eq!(botones_de((true, true, true), false, Mic::Libre), (true, true, true, true));
        for mic in [Mic::Ocupado, Mic::Grabando, Mic::Lista] {
            assert_eq!(botones_de((true, true, true), false, mic), (false, true, true, false), "{mic:?}");
        }
        assert_eq!(botones_de((true, false, false), true, Mic::Libre), (true, false, false, false));
        assert_eq!(botones_de((false, false, false), true, Mic::Libre), (false, false, false, false));
        assert_eq!([Grabacion::Nada, Grabacion::Ocupado, Grabacion::Grabando { quedan: 3 }, Grabacion::Lista { ds: 1, bytes: 1, txs: 1, costo: None }].map(|g| mic_de(&g)), [Mic::Libre, Mic::Ocupado, Mic::Grabando, Mic::Lista]);
    }
}
