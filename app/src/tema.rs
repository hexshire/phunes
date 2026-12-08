//! Los temas en egui: los 22 colores, la fuente y el redondeo de un tema (el JSON de
//! `phunes_cliente::tema`) pasados a la `Visuals`, el `Style` y las fuentes de egui.
//!
//! - `system` sigue al sistema: `light` o `dark` según lo que diga la ventana (`Context::system_theme`).
//! - Las fuentes: `system` es la proporcional de egui (la que trae), `mono` la monoespaciada de egui y
//!   `pixel` la Departure Mono que trae la app (`app/recursos/fuentes`).
//! - El tema elegido queda sin cifrar en la carpeta de la app (`phunes-tema`): así la pantalla de la
//!   contraseña ya sale con él.

use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle, Visuals};
use phunes_cliente::tema::{self as formato, Fuente, Tema};

/// Departure Mono (licencia OFL, al lado del archivo en `app/recursos/fuentes`).
const DEPARTURE: &[u8] = include_bytes!("../recursos/fuentes/DepartureMono-Regular.otf");
/// El archivo del tema elegido, en la carpeta de la app.
pub const ARCHIVO: &str = "phunes-tema";

/// Los colores de un tema, ya en egui.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paleta {
    pub fondo: Color32,
    pub superficie: Color32,
    pub elevado: Color32,
    pub borde: Color32,
    pub borde_fuerte: Color32,
    pub texto: Color32,
    pub apagado: Color32,
    pub tenue: Color32,
    pub acento: Color32,
    pub sobre_acento: Color32,
    pub propio: Color32,
    pub propio_texto: Color32,
    pub propio_rotulo: Color32,
    pub otro: Color32,
    pub otro_texto: Color32,
    pub otro_rotulo: Color32,
    pub enlace: Color32,
    pub seleccion: Color32,
    pub aviso: Color32,
    pub peligro: Color32,
    pub exito: Color32,
    pub velo: Color32,
    pub fuente: Fuente,
    /// El redondeo del tema (px).
    pub radio: u8,
    pub oscuro: bool,
}

/// Un color del tema en egui.
pub fn color(c: formato::Color) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// `color-mix(in srgb, a, b t)`: `a` con un `t` de `b` (de 0 a 1).
pub fn mezclar(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let canal = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    let ([ar, ag, ab, aa], [br, bg, bb, ba]) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
    Color32::from_rgba_unmultiplied(canal(ar, br), canal(ag, bg), canal(ab, bb), canal(aa, ba))
}

/// `color-mix(in srgb, c t, transparent)`: el color con esa opacidad.
pub fn con_opacidad(c: Color32, t: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * t.clamp(0.0, 1.0)).round() as u8)
}

impl Paleta {
    pub fn de(t: &Tema) -> Paleta {
        let c = |i: usize| color(t.colores[i]);
        Paleta {
            fondo: c(0),
            superficie: c(1),
            elevado: c(2),
            borde: c(3),
            borde_fuerte: c(4),
            texto: c(5),
            apagado: c(6),
            tenue: c(7),
            acento: c(8),
            sobre_acento: c(9),
            propio: c(10),
            propio_texto: c(11),
            propio_rotulo: c(12),
            otro: c(13),
            otro_texto: c(14),
            otro_rotulo: c(15),
            enlace: c(16),
            seleccion: c(17),
            aviso: c(18),
            peligro: c(19),
            exito: c(20),
            velo: c(21),
            fuente: t.fuente,
            radio: t.radio,
            oscuro: t.oscuro(),
        }
    }

    /// `--radius-s`: botones, campos.
    pub fn radio_chico(&self) -> CornerRadius {
        CornerRadius::same((f32::from(self.radio) * 0.6).round() as u8)
    }

    /// `--radius`: filas, miniaturas.
    pub fn radio_medio(&self) -> CornerRadius {
        CornerRadius::same(self.radio)
    }

    /// `--radius-l`: ventanas.
    pub fn radio_grande(&self) -> CornerRadius {
        CornerRadius::same((f32::from(self.radio) * 1.35).round() as u8)
    }

    /// `--pill`: avisos, rótulos redondos.
    pub fn pildora(&self) -> CornerRadius {
        CornerRadius::same(self.radio.saturating_mul(3))
    }

    /// Los globos: `min(radius × 1.4, 18px)`.
    pub fn radio_globo(&self) -> CornerRadius {
        CornerRadius::same(((f32::from(self.radio) * 1.4).min(18.0)).round() as u8)
    }

    /// Con `pixel` se ven los adornos de antes (`░▒▓`, `──`, el `>` de la caja).
    pub fn adornos(&self) -> bool {
        self.fuente == Fuente::Pixel
    }
}

/// Los tamaños de letra.
pub mod tam {
    pub const XS: f32 = 11.0;
    pub const S: f32 = 13.0;
    pub const M: f32 = 14.0;
    pub const BASE: f32 = 15.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 18.0;
    pub const LOGO: f32 = 28.0;
}

/// Las fuentes para esa elección: las de egui y, con `pixel`, Departure Mono adelante de todo.
pub fn fuentes(fuente: Fuente) -> FontDefinitions {
    let mut f = FontDefinitions::default();
    f.font_data.insert("departure".into(), Arc::new(FontData::from_static(DEPARTURE)));
    let primera = |f: &mut FontDefinitions, familia: FontFamily, nombre: &str| {
        if let Some(lista) = f.families.get_mut(&familia) {
            lista.retain(|n| n != nombre);
            lista.insert(0, nombre.to_string());
        }
    };
    // Los símbolos que la proporcional de egui no trae (●, ○, ▣, ►, ↩, ─, ░▒▓) los trae su monoespaciada:
    // va detrás de la primera, para lo que falte.
    let mono = f.families.get(&FontFamily::Monospace).and_then(|l| l.first()).cloned().unwrap_or_default();
    if let Some(lista) = f.families.get_mut(&FontFamily::Proportional) {
        lista.retain(|n| *n != mono);
        lista.insert(1.min(lista.len()), mono.clone());
        lista.push("departure".into());
    }
    match fuente {
        Fuente::Sistema => {}
        Fuente::Mono => primera(&mut f, FontFamily::Proportional, &mono),
        Fuente::Pixel => {
            primera(&mut f, FontFamily::Proportional, "departure");
            primera(&mut f, FontFamily::Monospace, "departure");
        }
    }
    f
}

/// El estilo de egui para esa paleta.
pub fn estilo(p: &Paleta, base: &egui::Style) -> egui::Style {
    let mut s = base.clone();
    let familia = FontFamily::Proportional;
    s.text_styles = [
        (TextStyle::Small, FontId::new(tam::XS, familia.clone())),
        (TextStyle::Body, FontId::new(tam::BASE, familia.clone())),
        (TextStyle::Button, FontId::new(tam::BASE, familia.clone())),
        (TextStyle::Heading, FontId::new(tam::XL, familia.clone())),
        (TextStyle::Monospace, FontId::new(tam::S, FontFamily::Monospace)),
    ]
    .into();
    s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    s.spacing.button_padding = egui::vec2(14.0, 6.0);
    s.spacing.interact_size = egui::vec2(24.0, 24.0);
    s.spacing.combo_width = 140.0;
    s.spacing.slider_width = 170.0;
    s.spacing.window_margin = egui::Margin::same(20);
    s.spacing.menu_margin = egui::Margin::same(6);
    s.spacing.scroll = egui::style::ScrollStyle::floating();
    // En el teléfono, los botones de egui (los de `comun` llevan los suyos) son más altos, para el dedo.
    if cfg!(target_os = "android") {
        s.spacing.button_padding = egui::vec2(16.0, 10.0);
    }
    s.interaction.selectable_labels = false;
    s.visuals = visuales(p, &s.visuals);
    s
}

fn visuales(p: &Paleta, base: &Visuals) -> Visuals {
    let mut v = if p.oscuro { Visuals::dark() } else { Visuals::light() };
    v.text_cursor = base.text_cursor.clone();
    v.dark_mode = p.oscuro;
    v.override_text_color = None;
    v.panel_fill = p.superficie;
    v.window_fill = p.superficie;
    v.window_stroke = Stroke::new(1.0, p.borde);
    v.window_corner_radius = p.radio_grande();
    v.menu_corner_radius = p.radio_chico();
    v.window_shadow = Shadow { offset: [0, 18], blur: 60, spread: 0, color: con_opacidad(p.velo, 0.7) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 24, spread: 0, color: con_opacidad(p.velo, 0.5) };
    v.extreme_bg_color = p.elevado;
    v.text_edit_bg_color = Some(p.elevado);
    v.faint_bg_color = p.elevado;
    v.code_bg_color = mezclar(p.superficie, p.texto, 0.1);
    v.hyperlink_color = p.enlace;
    v.warn_fg_color = p.aviso;
    v.error_fg_color = p.peligro;
    v.weak_text_color = Some(p.tenue);
    v.selection.bg_fill = con_opacidad(p.acento, 0.3);
    v.selection.stroke = Stroke::new(1.0, p.acento);
    v.text_cursor.stroke = Stroke::new(2.0, p.acento);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.button_frame = true;
    let radio = p.radio_chico();
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.superficie;
    w.noninteractive.weak_bg_fill = p.superficie;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.borde);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.texto);
    w.noninteractive.corner_radius = radio;
    w.inactive.bg_fill = p.borde_fuerte;
    w.inactive.weak_bg_fill = p.elevado;
    w.inactive.bg_stroke = Stroke::new(1.0, p.borde);
    w.inactive.fg_stroke = Stroke::new(1.0, p.texto);
    w.inactive.corner_radius = radio;
    w.inactive.expansion = 0.0;
    let encima = mezclar(p.elevado, p.texto, 0.18);
    w.hovered.bg_fill = p.acento;
    w.hovered.weak_bg_fill = encima;
    w.hovered.bg_stroke = Stroke::new(1.0, p.borde_fuerte);
    w.hovered.fg_stroke = Stroke::new(1.5, p.texto);
    w.hovered.corner_radius = radio;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = p.acento;
    w.active.weak_bg_fill = mezclar(p.elevado, p.texto, 0.26);
    w.active.bg_stroke = Stroke::new(1.0, p.acento);
    w.active.fg_stroke = Stroke::new(1.5, p.texto);
    w.active.corner_radius = radio;
    w.active.expansion = 0.0;
    w.open = w.hovered;
    v
}

/// El tema que está elegido y lo que ya se puso en egui.
pub struct TemaActual {
    /// `None` = `system`.
    pub elegido: Option<Tema>,
    /// El que se ve ahora (con `system`, el de fábrica claro u oscuro).
    pub visto: Tema,
    pub paleta: Paleta,
    fuente_puesta: Option<Fuente>,
    puesto: Option<(String, bool)>,
}

/// Los de fábrica: `light`, `dark` y `classic`.
pub fn de_fabrica() -> Vec<Tema> {
    formato::de_fabrica()
}

/// El de fábrica claro u oscuro (lo que es `system`).
pub fn del_sistema(oscuro: bool) -> Tema {
    de_fabrica().swap_remove(usize::from(oscuro))
}

impl TemaActual {
    pub fn nuevo(elegido: Option<Tema>) -> TemaActual {
        let visto = elegido.clone().unwrap_or_else(|| del_sistema(false));
        TemaActual { paleta: Paleta::de(&visto), visto, elegido, fuente_puesta: None, puesto: None }
    }

    /// El nombre del elegido (`system` si no hay).
    pub fn nombre(&self) -> String {
        self.elegido.as_ref().map_or_else(|| formato::SISTEMA.to_string(), |t| t.nombre.clone())
    }

    /// Pone en egui el tema que va (con `system`, según el sistema). Solo cambia lo que cambió.
    pub fn aplicar(&mut self, ctx: &egui::Context) {
        let oscuro = ctx.system_theme() == Some(egui::Theme::Dark);
        let visto = self.elegido.clone().unwrap_or_else(|| del_sistema(oscuro));
        let clave = (visto.json(), oscuro);
        if self.puesto.as_ref() == Some(&clave) {
            return;
        }
        self.paleta = Paleta::de(&visto);
        self.visto = visto;
        if self.fuente_puesta != Some(self.paleta.fuente) {
            ctx.set_fonts(fuentes(self.paleta.fuente));
            self.fuente_puesta = Some(self.paleta.fuente);
        }
        let s = estilo(&self.paleta, &ctx.style());
        ctx.set_style_of(egui::Theme::Light, s.clone());
        ctx.set_style_of(egui::Theme::Dark, s);
        self.puesto = Some(clave);
    }

    /// Elige otro (`None` = `system`) y lo deja anotado en la carpeta (si hay).
    pub fn elegir(&mut self, t: Option<Tema>, carpeta: Option<&Path>) -> Result<(), String> {
        if let Some(c) = carpeta {
            guardar_elegido(c, t.as_ref())?;
        }
        self.elegido = t;
        self.puesto = None;
        Ok(())
    }
}

/// El tema que quedó elegido en esa carpeta (`None` = `system`, o nada que se entienda).
pub fn leer_elegido(carpeta: &Path) -> Option<Tema> {
    let texto = std::fs::read_to_string(carpeta.join(ARCHIVO)).ok()?;
    formato::de_texto_elegido(&texto)
}

/// Deja anotado el elegido (sin cifrar: colores, una fuente y un número). `system` borra el archivo.
pub fn guardar_elegido(carpeta: &Path, t: Option<&Tema>) -> Result<(), String> {
    let ruta = carpeta.join(ARCHIVO);
    match formato::texto_elegido(t) {
        Some(texto) => phunes_cliente::nativo::escribir_archivo(&ruta, texto.as_bytes()),
        None => match std::fs::remove_file(&ruta) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cannot save the theme: {e}")),
        },
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn colores_y_mezclas() {
        let t = de_fabrica();
        let claro = Paleta::de(&t[0]);
        assert_eq!(claro.fondo, Color32::from_rgb(0xed, 0xf0, 0xf4));
        assert_eq!(claro.acento, Color32::from_rgb(0x2e, 0x6b, 0xe6));
        assert!(!claro.oscuro && Paleta::de(&t[1]).oscuro);
        // El velo del claro lleva su opacidad (#1a1e248c; egui lo guarda premultiplicado: ±1).
        let velo = claro.velo.to_srgba_unmultiplied();
        assert!(velo.iter().zip([0x1a, 0x1e, 0x24, 0x8c]).all(|(a, b)| a.abs_diff(b) <= 1), "{velo:?}");
        assert_eq!(mezclar(Color32::BLACK, Color32::WHITE, 0.5), Color32::from_rgb(128, 128, 128));
        assert_eq!(con_opacidad(Color32::from_rgb(10, 20, 30), 0.5).to_srgba_unmultiplied(), [10, 20, 30, 128]);
        assert_eq!(claro.radio_chico(), CornerRadius::same(7));
        assert_eq!(claro.radio_grande(), CornerRadius::same(16));
        let clasico = Paleta::de(&t[2]);
        assert!(clasico.adornos() && !claro.adornos());
        assert_eq!(clasico.radio_globo(), CornerRadius::same(0));
    }

    #[test]
    fn fuentes_por_tema() {
        let pixel = fuentes(Fuente::Pixel);
        assert_eq!(pixel.families[&FontFamily::Proportional][0], "departure");
        assert_eq!(pixel.families[&FontFamily::Monospace][0], "departure");
        let mono = fuentes(Fuente::Mono);
        assert_eq!(mono.families[&FontFamily::Proportional][0], mono.families[&FontFamily::Monospace][0]);
        let sistema = fuentes(Fuente::Sistema);
        let de_egui = FontDefinitions::default();
        assert_eq!(sistema.families[&FontFamily::Proportional][0], de_egui.families[&FontFamily::Proportional][0]);
        // Detrás, la monoespaciada (trae los símbolos que la proporcional no tiene).
        assert_eq!(sistema.families[&FontFamily::Proportional][1], de_egui.families[&FontFamily::Monospace][0]);
    }

    #[test]
    fn el_elegido_queda_en_la_carpeta() {
        let carpeta = std::env::temp_dir().join(format!("phunes-app-tema-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        assert!(leer_elegido(&carpeta).is_none());
        let oscuro = de_fabrica().swap_remove(1);
        guardar_elegido(&carpeta, Some(&oscuro)).unwrap();
        assert_eq!(leer_elegido(&carpeta).map(|t| t.nombre), Some("dark".into()));
        // Uno importado va entero.
        let mut otro = oscuro.clone();
        otro.nombre = "ocean".into();
        guardar_elegido(&carpeta, Some(&otro)).unwrap();
        assert_eq!(leer_elegido(&carpeta), Some(otro));
        guardar_elegido(&carpeta, None).unwrap();
        assert!(leer_elegido(&carpeta).is_none());
        guardar_elegido(&carpeta, None).unwrap();
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
