//! El logo, "el teléfono que ve" (un teléfono de escritorio viejo cuyo disco es un ojo): la silueta de
//! `app/recursos/logo.svg` pasada a una máscara (`logo-mascara.png`, blanca sobre transparente, 256 px; la
//! arman `app/recursos/logo.py` e `iconos.py`), pintada con el color de acento. Y el ícono de la ventana.

use std::sync::OnceLock;

use eframe::egui::{self, Color32, ColorImage, Painter, Pos2, Rect, TextureFilter, TextureHandle, TextureOptions, Vec2};

const MASCARA: &[u8] = include_bytes!("../recursos/logo-mascara.png");
/// El ícono de la app (el del Dock y la barra de tareas), 512 px.
const ICONO: &[u8] = include_bytes!("../recursos/icono/icon_512x512.png");

/// Un PNG como RGBA sin premultiplicar: (ancho, alto, píxeles). Los dos van adentro del binario.
fn rgba(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let imagen = image::load_from_memory_with_format(png, image::ImageFormat::Png).expect("PNG del logo").to_rgba8();
    (imagen.width(), imagen.height(), imagen.into_raw())
}

fn mascara() -> &'static ColorImage {
    static M: OnceLock<ColorImage> = OnceLock::new();
    M.get_or_init(|| {
        let (ancho, alto, pixeles) = rgba(MASCARA);
        ColorImage::from_rgba_unmultiplied([ancho as usize, alto as usize], &pixeles)
    })
}

/// La textura de la máscara en ese contexto (se sube una vez y queda en su memoria). Con mipmaps: se ve
/// nítida chica (la cabecera) y grande (la pantalla de inicio).
fn textura(ctx: &egui::Context) -> TextureHandle {
    let id = egui::Id::new("logo-mascara");
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let opciones = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
    let t = ctx.load_texture("logo", mascara().clone(), opciones);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Pinta el logo en ese cuadrado, del color dado.
pub fn pintar(painter: &Painter, rect: Rect, color: Color32) {
    let lado = rect.width().min(rect.height());
    let cuadro = Rect::from_center_size(rect.center(), Vec2::splat(lado));
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    painter.image(textura(painter.ctx()).id(), cuadro, uv, color);
}

/// El ícono de la ventana.
pub fn icono() -> egui::IconData {
    let (width, height, rgba) = rgba(ICONO);
    egui::IconData { rgba, width, height }
}

#[cfg(test)]
mod pruebas {
    #[test]
    fn la_mascara_y_el_icono_se_leen() {
        let m = super::mascara();
        assert_eq!(m.size, [256, 256]);
        let alfa = |x: usize, y: usize| m.pixels[y * 256 + x].a();
        // Afuera, transparente; en el cuerpo del teléfono, lleno; en la pupila del ojo, lleno; en el blanco
        // del ojo (el agujero), transparente.
        assert_eq!((alfa(0, 0), alfa(255, 255), alfa(128, 0)), (0, 0, 0));
        assert_eq!(alfa(128, 140), 255);
        assert_eq!(alfa(128, 186), 255);
        assert_eq!(alfa(100, 186), 0);
        let i = super::icono();
        assert_eq!((i.width, i.height, i.rgba.len()), (512, 512, 512 * 512 * 4));
    }
}
