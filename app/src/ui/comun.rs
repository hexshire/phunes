//! Las piezas de la pantalla que se repiten: botones (el común, el principal, el de peligro, el chico),
//! campos con su rótulo, listas para elegir y textos de un tono. Con los colores del tema (`Paleta`).

use eframe::egui::{self, Color32, Response, RichText, Ui};

use crate::foto::Tono;
use crate::tema::{Paleta, con_opacidad, mezclar, tam};

/// Una pantalla táctil, sin mouse (Android): lo que en escritorio aparece al pasar el mouse, ahí aparece al
/// tocar, y lo que se toca es más grande (para el dedo).
pub const TACTIL: bool = cfg!(target_os = "android");

/// Hay un selector de archivos del sistema. En Android todavía no: sin él no se muestran los botones de
/// abrir y guardar archivos (al lado de cada uno está su par por el portapapeles: "copy", pegar).
pub const HAY_ARCHIVOS: bool = !cfg!(target_os = "android");

/// Hay avisos del sistema. En Android todavía no: sin ellos no se muestran sus ajustes.
pub const HAY_AVISOS: bool = !cfg!(target_os = "android");

/// Lo que una ventana deja libre a los costados (puntos). En una pantalla angosta se le suma su margen de
/// adentro, que si no la hace más ancha que la pantalla (en escritorio nunca llega a tanto).
pub const COSTADOS: f32 = if TACTIL { 32.0 + 40.0 } else { 32.0 };

/// El margen de adentro de un campo de texto: en una pantalla táctil, unos 40 puntos de alto en total.
pub fn margen_campo() -> egui::Margin {
    if TACTIL { egui::Margin::symmetric(12, 10) } else { egui::Margin::symmetric(10, 7) }
}

/// La paleta del tema que se ve (la deja `App::update` en la memoria de egui, una vez por cuadro).
pub fn paleta(ui: &Ui) -> Paleta {
    ui.ctx().data(|d| d.get_temp::<Paleta>(egui::Id::new("paleta"))).unwrap_or_else(|| Paleta::de(&crate::tema::del_sistema(false)))
}

pub fn color_de(p: &Paleta, tono: Tono) -> Color32 {
    match tono {
        Tono::Normal => p.texto,
        Tono::Tenue => p.tenue,
        Tono::Ambar => p.aviso,
        Tono::Rojo => p.peligro,
        Tono::Verde => p.exito,
    }
}

/// Un texto de un tono, en ese tamaño.
pub fn texto(ui: &mut Ui, t: impl Into<String>, tono: Tono, tamano: f32) -> Response {
    let p = paleta(ui);
    ui.label(RichText::new(t).color(color_de(&p, tono)).size(tamano))
}

/// Un rótulo chico y apagado (los de los campos, los de `dl`).
pub fn rotulo(ui: &mut Ui, t: &str) -> Response {
    let p = paleta(ui);
    ui.label(RichText::new(t).color(p.apagado).size(tam::S))
}

/// Un texto "en negrita" (egui no trae pesos: se dibuja dos veces, corrido un píxel), en un renglón.
pub fn negrita(ui: &mut Ui, t: impl Into<String>, tamano: f32, color: Color32) -> Response {
    let t = t.into();
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(t.clone(), egui::FontId::proportional(tamano), color));
    let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &t));
    // Más corrido cuanto más grande la letra (un píxel no engrosa un título).
    let corrido = (tamano / 24.0).clamp(0.6, 1.2);
    ui.painter().galley(rect.min, galley.clone(), color);
    ui.painter().galley(rect.min + egui::vec2(corrido / 2.0, 0.0), galley.clone(), color);
    ui.painter().galley(rect.min + egui::vec2(corrido, 0.0), galley, color);
    r
}

/// Los símbolos que ninguna de las fuentes trae (✓ ✗ ✕ ⓘ): se dibujan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icono {
    /// ✓
    Visto,
    /// ✓✓ (alguien lo leyó)
    Leido,
    /// ✗
    Fallo,
    /// ✕
    Cerrar,
    /// ⓘ
    Info,
}

impl Icono {
    /// El símbolo que dibuja (para la accesibilidad, y donde va como texto).
    pub fn texto(self) -> &'static str {
        match self {
            Icono::Visto => "✓",
            Icono::Leido => "✓✓",
            Icono::Fallo => "✗",
            Icono::Cerrar => "✕",
            Icono::Info => "ⓘ",
        }
    }
}

/// Dibuja un símbolo en ese cuadrado (del alto de la letra).
pub fn pintar_icono(pintor: &egui::Painter, rect: egui::Rect, icono: Icono, color: Color32) {
    let c = rect.center();
    let l = rect.height().min(rect.width()) * 0.5;
    let trazo = egui::Stroke::new((l * 0.2).max(1.2), color);
    let p = |x: f32, y: f32| c + egui::vec2(x * l, y * l);
    match icono {
        Icono::Visto => pintor.add(egui::Shape::line(vec![p(-0.62, 0.02), p(-0.2, 0.46), p(0.66, -0.52)], trazo)),
        // Dos tildes un poco más chicas, la segunda corrida a la derecha (el cuadrado es más ancho que alto).
        Icono::Leido => {
            let tilde = |dx: f32| vec![p(dx - 0.5, 0.02), p(dx - 0.16, 0.38), p(dx + 0.54, -0.42)];
            pintor.add(egui::Shape::line(tilde(-0.5), trazo));
            pintor.add(egui::Shape::line(tilde(0.5), trazo))
        }
        Icono::Fallo | Icono::Cerrar => {
            let k = if icono == Icono::Cerrar { 0.5 } else { 0.56 };
            pintor.line_segment([p(-k, -k), p(k, k)], trazo);
            pintor.line_segment([p(-k, k), p(k, -k)], trazo)
        }
        Icono::Info => {
            pintor.circle_stroke(c, l * 0.86, egui::Stroke::new((l * 0.13).max(1.0), color));
            pintor.circle_filled(p(0.0, -0.4), l * 0.12, color);
            pintor.line_segment([p(0.0, -0.12), p(0.0, 0.46)], egui::Stroke::new((l * 0.18).max(1.2), color))
        }
    };
}

/// Un símbolo suelto, del tamaño de una letra de ese tamaño (con su nombre para la accesibilidad).
pub fn icono(ui: &mut Ui, icono: Icono, tamano: f32, color: Color32) -> Response {
    let ancho = if icono == Icono::Leido { tamano * 1.5 } else { tamano * 0.9 };
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ancho, tamano), egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, icono.texto()));
    pintar_icono(ui.painter(), rect.shrink(tamano * 0.08), icono, color);
    r
}

/// Un botón chico con un símbolo dibujado (✕, ⓘ).
pub fn boton_icono(ui: &mut Ui, icono: Icono) -> Response {
    let p = paleta(ui);
    let r = ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(10.0, 4.0);
        ui.add(egui::Button::new(RichText::new("  ").size(tam::S)).fill(p.elevado).stroke(egui::Stroke::new(1.0, p.borde)).corner_radius(p.radio_chico()))
    });
    let r = r.inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, icono.texto()));
    let lado = tam::S;
    pintar_icono(ui.painter(), egui::Rect::from_center_size(r.rect.center(), egui::vec2(lado, lado)), icono, p.texto);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Cómo es un botón.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    Comun,
    /// `.boton`: el principal, con el color de acento.
    Principal,
    /// `.peligro`: borrar y lo que no tiene vuelta.
    Peligro,
}

/// Un botón: el común, el principal o el de peligro; `chico` = el de las filas y la caja.
pub fn boton_de(ui: &mut Ui, t: &str, clase: Clase, chico: bool, habilitado: bool) -> Response {
    let p = paleta(ui);
    let tamano = if chico { tam::S } else { tam::BASE };
    let (fondo, borde, color) = match clase {
        Clase::Comun => (p.elevado, p.borde, p.texto),
        Clase::Principal => (p.acento, p.acento, p.sobre_acento),
        Clase::Peligro => (Color32::TRANSPARENT, con_opacidad(p.peligro, 0.45), p.peligro),
    };
    // "✓ copied": la tilde no está en las fuentes; se dibuja en el lugar que le dejan dos espacios.
    let con_tilde = t.strip_prefix("✓ ");
    let visible = con_tilde.map_or_else(|| t.to_string(), |resto| format!("    {resto}"));
    let rich = RichText::new(visible).size(tamano).color(color);
    let rich = if clase == Clase::Principal { rich.strong() } else { rich };
    ui.scope(|ui| {
        let s = ui.spacing_mut();
        s.button_padding = match (chico, TACTIL) {
            (true, false) => egui::vec2(10.0, 4.0),
            (false, false) => egui::vec2(14.0, 6.0),
            // Para el dedo: unos 36 y 40 puntos de alto.
            (true, true) => egui::vec2(12.0, 9.0),
            (false, true) => egui::vec2(16.0, 10.0),
        };
        if clase != Clase::Comun {
            let v = &mut ui.visuals_mut().widgets;
            let encima = match clase {
                Clase::Principal => mezclar(p.acento, p.texto, 0.14),
                _ => con_opacidad(p.peligro, 0.12),
            };
            v.hovered.weak_bg_fill = encima;
            v.active.weak_bg_fill = encima;
            v.hovered.bg_stroke = egui::Stroke::new(1.0, borde);
            v.active.bg_stroke = egui::Stroke::new(1.0, borde);
        }
        let b = egui::Button::new(rich).fill(fondo).stroke(egui::Stroke::new(1.0, borde)).corner_radius(p.radio_chico());
        let r = ui.add_enabled(habilitado, b);
        if con_tilde.is_some() {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, habilitado, t));
            let pad = ui.spacing().button_padding.x;
            let caja = egui::Rect::from_min_size(egui::pos2(r.rect.min.x + pad, r.rect.center().y - tamano * 0.5), egui::vec2(tamano, tamano));
            pintar_icono(ui.painter(), caja, Icono::Visto, color);
        }
        if habilitado { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r }
    })
    .inner
}

/// El logo de un botón de cadena: dibujado acá, sin imágenes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogoCadena {
    /// Un círculo azul con una raya que entra desde la izquierda.
    Base,
    /// El octaedro: un rombo arriba y una "v" abajo, con una cara más clara.
    Ethereum,
    /// Un "+": las demás cadenas.
    Mas,
}

/// Pinta ese logo en el cuadrado `rect`. `fondo`: lo de atrás (la raya de Base es un hueco).
pub fn pintar_logo_cadena(pintor: &egui::Painter, rect: egui::Rect, logo: LogoCadena, fondo: Color32, color: Color32) {
    let (c, l) = (rect.center(), rect.width().min(rect.height()) / 2.0);
    let p = |x: f32, y: f32| c + egui::vec2(x * l, y * l);
    match logo {
        LogoCadena::Base => {
            pintor.circle_filled(c, l, Color32::from_rgb(0x00, 0x52, 0xff));
            // La raya: del borde izquierdo hasta un poco pasado el medio, del color de atrás.
            let raya = egui::Rect::from_min_max(p(-1.05, -0.13), p(0.2, 0.13));
            pintor.rect_filled(raya, 0.0, fondo);
        }
        LogoCadena::Ethereum => {
            let (claro, oscuro) = (Color32::from_rgb(0x8a, 0x9e, 0xf0), Color32::from_rgb(0x62, 0x7e, 0xea));
            let (arriba, derecha, medio, izquierda) = (p(0.0, -1.0), p(0.62, 0.08), p(0.0, 0.42), p(-0.62, 0.08));
            let poligono = |puntos: Vec<egui::Pos2>, color| pintor.add(egui::Shape::convex_polygon(puntos, color, egui::Stroke::NONE));
            poligono(vec![arriba, medio, izquierda], claro);
            poligono(vec![arriba, derecha, medio], oscuro);
            let (izq, centro, der, abajo) = (p(-0.62, 0.22), p(0.0, 0.56), p(0.62, 0.22), p(0.0, 1.0));
            poligono(vec![izq, centro, abajo], claro);
            poligono(vec![centro, der, abajo], oscuro);
        }
        LogoCadena::Mas => {
            let trazo = egui::Stroke::new((l * 0.22).max(1.5), color);
            pintor.line_segment([p(-0.7, 0.0), p(0.7, 0.0)], trazo);
            pintor.line_segment([p(0.0, -0.7), p(0.0, 0.7)], trazo);
        }
    }
}

/// Un botón de cadena de `ancho` px: su logo y `texto`; el elegido, con el borde de acento. `rotulo` lo
/// nombra para la accesibilidad (y las pruebas).
pub fn boton_cadena(ui: &mut Ui, rotulo: &str, texto: &str, logo: LogoCadena, elegido: bool, ancho: f32) -> Response {
    let p = paleta(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ancho, 40.0), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, elegido, rotulo));
    let fondo = match (elegido, r.hovered()) {
        (true, _) => mezclar(p.elevado, p.acento, 0.14),
        (false, true) => mezclar(p.elevado, p.texto, 0.05),
        (false, false) => p.elevado,
    };
    let borde = if elegido { egui::Stroke::new(2.0, p.acento) } else { egui::Stroke::new(1.0, if r.hovered() { p.borde_fuerte } else { p.borde }) };
    let pintor = ui.painter();
    pintor.rect_filled(rect, p.radio_medio(), fondo);
    pintor.rect_stroke(rect, p.radio_medio(), borde, egui::StrokeKind::Inside);
    let lado = 20.0;
    let color = if elegido { p.texto } else { p.apagado };
    let maximo = (ancho - lado - 8.0 - 20.0).max(10.0);
    let mut trabajo = egui::text::LayoutJob::single_section(texto.to_string(), egui::TextFormat::simple(egui::FontId::proportional(tam::BASE), color));
    trabajo.wrap = egui::text::TextWrapping::truncate_at_width(maximo);
    let galley = ui.fonts_mut(|f| f.layout_job(trabajo));
    let total = lado + 8.0 + galley.size().x;
    let x0 = rect.center().x - total / 2.0;
    pintar_logo_cadena(pintor, egui::Rect::from_min_size(egui::pos2(x0, rect.center().y - lado / 2.0), egui::vec2(lado, lado)), logo, fondo, color);
    pintor.galley(egui::pos2(x0 + lado + 8.0, rect.center().y - galley.size().y / 2.0), galley, color);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Unas opciones como botones de igual ancho, uno al lado del otro (la elegida, con el acento). Cada una
/// se nombra con su texto. Devuelve si cambió la elegida.
pub fn segmentos<T: PartialEq + Copy>(ui: &mut Ui, opciones: &[(&str, T)], valor: &mut T) -> bool {
    let p = paleta(ui);
    let separacion = 6.0;
    let ancho = ((ui.available_width() - separacion * (opciones.len().saturating_sub(1)) as f32) / opciones.len().max(1) as f32).max(40.0);
    let mut cambio = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = separacion;
        for (texto, opcion) in opciones {
            let elegida = *valor == *opcion;
            let (rect, r) = ui.allocate_exact_size(egui::vec2(ancho, if TACTIL { 40.0 } else { 32.0 }), egui::Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, elegida, *texto));
            let fondo = match (elegida, r.hovered()) {
                (true, _) => p.acento,
                (false, true) => mezclar(p.elevado, p.texto, 0.05),
                (false, false) => p.elevado,
            };
            let pintor = ui.painter();
            pintor.rect_filled(rect, p.radio_chico(), fondo);
            if !elegida {
                pintor.rect_stroke(rect, p.radio_chico(), egui::Stroke::new(1.0, p.borde), egui::StrokeKind::Inside);
            }
            let color = if elegida { p.sobre_acento } else { p.texto };
            pintor.text(rect.center(), egui::Align2::CENTER_CENTER, *texto, egui::FontId::proportional(tam::BASE), color);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !elegida {
                *valor = *opcion;
                cambio = true;
            }
        }
    });
    cambio
}

pub fn boton(ui: &mut Ui, t: &str) -> Response {
    boton_de(ui, t, Clase::Comun, false, true)
}

pub fn principal(ui: &mut Ui, t: &str, habilitado: bool) -> Response {
    boton_de(ui, t, Clase::Principal, false, habilitado)
}

pub fn chico(ui: &mut Ui, t: &str) -> Response {
    boton_de(ui, t, Clase::Comun, true, true)
}

/// Un campo de una línea, con su rótulo arriba (el rótulo lo nombra para la accesibilidad).
pub fn campo(ui: &mut Ui, rotulo_: &str, extra: Option<&str>, valor: &mut String, pista: &str) -> Response {
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let r = rotulo(ui, rotulo_);
        if let Some(e) = extra {
            let p = paleta(ui);
            ui.label(RichText::new(e).color(p.tenue).size(tam::S));
        }
        r
    });
    let l = r.inner;
    entrada(ui, valor, pista, false).labelled_by(l.id)
}

/// Una caja de texto de una línea (o de contraseña), del ancho disponible.
pub fn entrada(ui: &mut Ui, valor: &mut String, pista: &str, contrasena: bool) -> Response {
    let p = paleta(ui);
    let r = ui.add(
        egui::TextEdit::singleline(valor)
            .hint_text(RichText::new(pista).color(p.tenue))
            .password(contrasena)
            .desired_width(f32::INFINITY)
            .margin(margen_campo())
            .font(egui::FontId::proportional(tam::BASE)),
    );
    // El teclado de Android, de contraseña: sin sugerencias y sin aprender lo que se escribe.
    #[cfg(target_os = "android")]
    if contrasena {
        crate::android::es_contrasena(ui.ctx(), r.id);
    }
    r
}

/// Una caja de texto de varias líneas, con su rótulo arriba.
pub fn area(ui: &mut Ui, rotulo_: Option<&str>, valor: &mut String, pista: &str, filas: usize) -> Response {
    let p = paleta(ui);
    let l = rotulo_.map(|t| rotulo(ui, t));
    // De `filas` renglones (como un `<textarea rows>`): lo que no entra corre adentro.
    let alto = filas as f32 * 18.0 + 16.0;
    let id = ui.next_auto_id();
    let r = egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(alto)
        .min_scrolled_height(alto)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(valor)
                    .hint_text(RichText::new(pista).color(p.tenue))
                    .desired_rows(filas)
                    .desired_width(f32::INFINITY)
                    .margin(margen_campo())
                    .font(egui::FontId::proportional(tam::S)),
            )
        })
        .inner;
    match l {
        Some(l) => r.labelled_by(l.id),
        None => r,
    }
}

/// Una lista para elegir (`<select>`): el rótulo arriba (que la nombra), las opciones y el valor
/// elegido. Sin rótulo a la vista, `nombre` la nombra para la accesibilidad.
pub fn elegir<T: PartialEq + Clone>(ui: &mut Ui, id: &str, rotulo_: Option<&str>, opciones: &[(String, T)], valor: &mut T) -> Response {
    let l = rotulo_.map(|t| rotulo(ui, t));
    let actual = opciones.iter().find(|o| o.1 == *valor).map(|o| o.0.clone()).unwrap_or_default();
    let ancho = ui.available_width();
    let alto = ui.ctx().content_rect().height() * 0.6;
    // Para el dedo, la lista y cada opción miden 40 puntos de alto.
    let para_el_dedo = |ui: &mut Ui| {
        if TACTIL {
            ui.spacing_mut().interact_size.y = 40.0;
        }
    };
    let r = ui
        .scope(|ui| {
            para_el_dedo(ui);
            egui::ComboBox::from_id_salt(id)
                .selected_text(actual)
                .width(ancho)
                .height(alto)
                .show_ui(ui, |ui| {
                    para_el_dedo(ui);
                    for (t, v) in opciones {
                        if ui.selectable_label(*valor == *v, t).clicked() {
                            *valor = v.clone();
                        }
                    }
                })
                .response
        })
        .inner;
    match l {
        Some(l) => r.labelled_by(l.id),
        None => {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, id));
            r
        }
    }
}

/// Una fila de ese alto, de derecha a izquierda, con todo centrado en el alto. (Centrar sin un alto
/// fijo toma el de lo disponible, que en un panel es el del cuadro anterior: la fila no achica nunca.)
pub fn fila<R>(ui: &mut Ui, alto: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), alto), egui::Layout::right_to_left(egui::Align::Center), f).inner
}

/// Los botones de abajo de una ventana, a la derecha (`.botones`).
pub fn botones<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(4.0);
    fila(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        f(ui)
    })
}

/// El error de una ventana, en rojo.
pub fn error(ui: &mut Ui, e: &Option<String>) {
    if let Some(e) = e {
        let p = paleta(ui);
        ui.label(RichText::new(e).color(p.peligro).size(tam::S));
    }
}

/// Un código o una dirección en su caja punteada (`.invitacion`).
pub fn caja_codigo(ui: &mut Ui, t: &str) -> Response {
    let p = paleta(ui);
    egui::Frame::new()
        .fill(p.elevado)
        .stroke(egui::Stroke::new(1.0, p.borde_fuerte))
        .corner_radius(p.radio_chico())
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Con el mouse se selecciona; en una pantalla táctil se copia con su botón (arrastrar desplaza).
            ui.add(egui::Label::new(RichText::new(t).monospace().size(tam::S).color(p.texto)).wrap().selectable(!TACTIL))
        })
        .inner
}
