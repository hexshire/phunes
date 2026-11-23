//! La imagen que se elige para mandar: abrir el archivo (PNG, JPEG, GIF, WebP o BMP, con topes), los
//! niveles del deslizador (1 bit a la izquierda; después JPEG en color, o en grises con `gray`, de más
//! lado y calidad hacia la derecha, `imagen::NIVELES_JPEG`), la marca del mejor que entra en una
//! transacción (donde arranca) y la vista previa tal como va a llegar. Con el decodificador de
//! imágenes de Rust (`image`).
//!
//! Todo lo que tarda (abrir, achicar, armar siete JPEG, abrir la vista previa) corre en otro hilo; la
//! pantalla recibe lo hecho con `recibir`.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, TextureHandle};
use phunes_cliente::imagen::{self, LADO_GRIS, NIVELES_JPEG, a_bits, comprimir, luz_de, reducir_a, rgb_de};
use phunes_cliente::jpeg;
use phunes_nucleo::sala5::{Adjunto, FORMATO_1BIT, FORMATO_JPEG, FORMATO_JPEG_COLOR, MAX_LADO, marcos_de};

use crate::galeria;

/// Tope del archivo elegido.
pub const MAX_ARCHIVO: usize = 50 * 1024 * 1024;
/// Tope de cada lado de la imagen elegida (px).
const MAX_PIXELES_LADO: u32 = 16_384;
/// Tope de memoria al abrirla.
const MAX_MEMORIA: u64 = 512 * 1024 * 1024;
/// Lo que se espera desde que se mueve el deslizador hasta armar la vista previa.
const PAUSA_PREVIA: Duration = Duration::from_millis(120);
const NO_LEE: &str = "can't read that image";

/// Lo dibujado del archivo: RGBA sobre blanco, achicado a cada lado mayor que usan los niveles (512,
/// 768, 1024; nunca agrandado). `(lado, rgba, ancho, alto)`.
pub struct Fuente(pub Vec<(u16, Vec<u8>, u16, u16)>);

impl Fuente {
    fn de_lado(&self, lado: u16) -> Option<&(u16, Vec<u8>, u16, u16)> {
        self.0.iter().find(|f| f.0 == lado).or_else(|| self.0.first())
    }
}

/// Un nivel del deslizador: la imagen como va a salir.
#[derive(Clone)]
pub struct Nivel {
    pub formato: u8,
    pub ancho: u16,
    pub alto: u16,
    pub datos: Arc<Vec<u8>>,
}

impl Nivel {
    /// En cuántas transacciones sale: 1 bit, en una; JPEG, en un índice y sus partes.
    pub fn txs(&self) -> usize {
        if self.formato == FORMATO_1BIT { 1 } else { marcos_de(self.datos.len()).max(1) }
    }

    pub fn adjunto(&self) -> Adjunto {
        Adjunto::Imagen { formato: self.formato, ancho: self.ancho, alto: self.alto }
    }
}

/// Abre un archivo de imagen y lo dibuja (sobre blanco) a cada lado que usan los niveles.
pub fn fuente_de(bytes: &[u8]) -> Result<Fuente, &'static str> {
    use image::ImageDecoder;
    let mut lector = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| NO_LEE)?;
    let mut topes = image::Limits::default();
    topes.max_image_width = Some(MAX_PIXELES_LADO);
    topes.max_image_height = Some(MAX_PIXELES_LADO);
    topes.max_alloc = Some(MAX_MEMORIA);
    lector.limits(topes);
    let mut decodificador = lector.into_decoder().map_err(|_| NO_LEE)?;
    // Como en un visor de fotos: la orientación de la foto (EXIF) se aplica.
    let orientacion = decodificador.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decodificador).map_err(|_| NO_LEE)?;
    img.apply_orientation(orientacion);
    let mut rgba = img.to_rgba8();
    if rgba.width() == 0 || rgba.height() == 0 {
        return Err(NO_LEE);
    }
    // Lo transparente queda sobre blanco.
    for p in rgba.pixels_mut() {
        let a = u16::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        p.0[3] = 255;
    }
    let mut fuente = vec![];
    for lado in [MAX_LADO, 768, LADO_GRIS] {
        let (ancho, alto) = reducir_a(rgba.width(), rgba.height(), lado);
        let chica = if (u32::from(ancho), u32::from(alto)) == rgba.dimensions() {
            rgba.clone()
        } else {
            image::imageops::resize(&rgba, u32::from(ancho), u32::from(alto), image::imageops::FilterType::Triangle)
        };
        fuente.push((lado, chica.into_raw(), ancho, alto));
    }
    Ok(Fuente(fuente))
}

/// El nivel de 1 bit (`a_bits` con su tramado, `comprimir`).
pub fn nivel_1bit(rgba: &[u8], ancho: u16, alto: u16) -> Nivel {
    Nivel { formato: FORMATO_1BIT, ancho, alto, datos: Arc::new(comprimir(&a_bits(rgba, ancho, alto))) }
}

/// Un nivel JPEG de esa calidad, en grises o en color.
pub fn nivel_jpeg(rgba: &[u8], ancho: u16, alto: u16, calidad: u8, gris: bool) -> Nivel {
    if gris {
        return Nivel { formato: FORMATO_JPEG, ancho, alto, datos: Arc::new(jpeg::codificar(&luz_de(rgba, ancho, alto), ancho, alto, calidad)) };
    }
    Nivel { formato: FORMATO_JPEG_COLOR, ancho, alto, datos: Arc::new(jpeg::codificar_color(&rgb_de(rgba, ancho, alto), ancho, alto, calidad)) }
}

/// Los niveles JPEG de una imagen ya dibujada.
pub fn niveles_jpeg(fuente: &Fuente, gris: bool) -> Vec<Nivel> {
    NIVELES_JPEG.iter().filter_map(|&(lado, calidad)| fuente.de_lado(lado).map(|(_, rgba, a, b)| nivel_jpeg(rgba, *a, *b, calidad, gris))).collect()
}

/// Los niveles JPEG de menos a más bytes (sin repetidos), después del de 1 bit; y el mejor que entra
/// en una transacción.
pub fn ordenar_niveles(mut niveles: Vec<Nivel>) -> (Vec<Nivel>, usize) {
    if niveles.len() > 1 {
        niveles[1..].sort_by_key(|n| n.datos.len());
        let mut i = 1;
        while i < niveles.len() {
            if niveles[1..i].iter().any(|n| n.datos == niveles[i].datos) {
                niveles.remove(i);
            } else {
                i += 1;
            }
        }
    }
    let una_tx = niveles.iter().rposition(|n| n.txs() == 1).unwrap_or(0);
    (niveles, una_tx)
}

/// Todos los niveles (1 bit y los JPEG en color) de una imagen ya dibujada.
pub fn hacer(fuente: &Fuente) -> (Vec<Nivel>, usize) {
    let mut niveles = vec![];
    if let Some((_, rgba, ancho, alto)) = fuente.de_lado(MAX_LADO) {
        niveles.push(nivel_1bit(rgba, *ancho, *alto));
    }
    niveles.extend(niveles_jpeg(fuente, false));
    ordenar_niveles(niveles)
}

// ───────────── la imagen elegida en la pantalla ─────────────

/// Un nivel en la pantalla: con su vista previa, cuando ya se armó.
pub struct NivelVisto {
    pub nivel: Nivel,
    pub previa: Option<TextureHandle>,
}

/// La imagen elegida, ya en todos sus niveles.
pub struct Hecha {
    fuente: Arc<Fuente>,
    pub niveles: Vec<NivelVisto>,
    /// Los JPEG del otro modo, si ya se armaron.
    otros: Option<Vec<NivelVisto>>,
    pub gris: bool,
    /// Se están armando los del otro modo.
    pub armando: bool,
    pub elegido: usize,
    pub una_tx: usize,
    /// Lo que cuesta un nivel: (nivel, gris, wei).
    pub costo: Option<(usize, bool, u128)>,
    /// El deslizador se movió: la vista previa (y el costo) se arman un momento después.
    movida: Option<Instant>,
    previa_pedida: Option<(bool, usize)>,
}

impl Hecha {
    pub fn nivel(&self) -> Option<&NivelVisto> {
        self.niveles.get(self.elegido)
    }

    /// Lo que cuesta el elegido, si ya se sabe.
    pub fn costo_actual(&self) -> Option<u128> {
        self.costo.filter(|c| (c.0, c.1) == (self.elegido, self.gris)).map(|c| c.2)
    }
}

pub enum Fase {
    Leyendo,
    Lista(Hecha),
}

/// Lo que vuelve de los hilos que trabajan la imagen.
enum Trabajo {
    Leida { turno: u64, r: Result<(Arc<Fuente>, Vec<Nivel>, usize), &'static str> },
    Otros { turno: u64, gris: bool, niveles: Vec<Nivel> },
    Previa { turno: u64, gris: bool, nivel: usize, imagen: Option<ColorImage> },
}

/// Lo que la imagen elegida le pide a la pantalla.
#[derive(Debug, PartialEq, Eq)]
pub enum Pedido {
    /// Estimar lo que cuesta el nivel elegido.
    Estimar { sala: u64, formato: u8, ancho: u16, alto: u16, bytes: usize, nivel: usize, gris: bool },
    Error(&'static str),
}

/// La imagen elegida: una sola en toda la app, de una sala.
pub struct Elegida {
    pub sala: u64,
    pub fase: Fase,
    turno: u64,
    envia: mpsc::Sender<Trabajo>,
    recibe: mpsc::Receiver<Trabajo>,
}

impl Elegida {
    /// Elige un archivo para esa sala: lo abre y arma los niveles en otro hilo.
    pub fn de_archivo(ctx: &egui::Context, sala: u64, ruta: &Path, turno: u64) -> Elegida {
        let bytes = crate::archivos::leer_bytes(ruta, MAX_ARCHIVO);
        Self::de_bytes(ctx, sala, bytes, turno)
    }

    pub fn de_bytes(ctx: &egui::Context, sala: u64, bytes: Result<Vec<u8>, String>, turno: u64) -> Elegida {
        let (envia, recibe) = mpsc::channel();
        let (e, ctx) = (envia.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = bytes.map_err(|_| NO_LEE).and_then(|b| fuente_de(&b)).map(|f| {
                let (niveles, una_tx) = hacer(&f);
                (Arc::new(f), niveles, una_tx)
            });
            let _ = e.send(Trabajo::Leida { turno, r });
            ctx.request_repaint();
        });
        Elegida { sala, fase: Fase::Leyendo, turno, envia, recibe }
    }

    pub fn hecha(&self) -> Option<&Hecha> {
        match &self.fase {
            Fase::Lista(h) => Some(h),
            Fase::Leyendo => None,
        }
    }

    /// El deslizador se movió al nivel `k`.
    pub fn mover(&mut self, k: usize) {
        if let Fase::Lista(h) = &mut self.fase
            && k < h.niveles.len()
            && h.elegido != k
        {
            h.elegido = k;
            h.movida = Some(Instant::now());
        }
    }

    /// `gray`: los niveles JPEG en grises (`true`) o de vuelta en color.
    pub fn gris(&mut self, ctx: &egui::Context, si: bool) {
        let Fase::Lista(h) = &mut self.fase else { return };
        if h.gris == si || h.armando {
            return;
        }
        if let Some(otros) = h.otros.take() {
            cambiar_modo(h, si, otros);
            return;
        }
        h.armando = true;
        let (fuente, e, ctx, turno) = (h.fuente.clone(), self.envia.clone(), ctx.clone(), self.turno);
        std::thread::spawn(move || {
            let niveles = niveles_jpeg(&fuente, si);
            let _ = e.send(Trabajo::Otros { turno, gris: si, niveles });
            ctx.request_repaint();
        });
    }

    /// Lo que costaba un nivel llegó.
    pub fn poner_costo(&mut self, nivel: usize, gris: bool, wei: u128) {
        if let Fase::Lista(h) = &mut self.fase {
            h.costo = Some((nivel, gris, wei));
        }
    }

    /// Lo que llegó de los hilos, la vista previa que falta y lo que hay que estimar.
    pub fn recibir(&mut self, ctx: &egui::Context) -> Vec<Pedido> {
        let mut pedidos = vec![];
        while let Ok(t) = self.recibe.try_recv() {
            match t {
                Trabajo::Leida { turno, r } if turno == self.turno => match r {
                    Ok((fuente, niveles, una_tx)) => {
                        let niveles = niveles.into_iter().map(|nivel| NivelVisto { nivel, previa: None }).collect();
                        self.fase = Fase::Lista(Hecha {
                            fuente,
                            niveles,
                            otros: None,
                            gris: false,
                            armando: false,
                            elegido: una_tx,
                            una_tx,
                            costo: None,
                            movida: Some(Instant::now() - PAUSA_PREVIA),
                            previa_pedida: None,
                        });
                    }
                    Err(e) => pedidos.push(Pedido::Error(e)),
                },
                Trabajo::Otros { turno, gris, niveles } if turno == self.turno => {
                    if let Fase::Lista(h) = &mut self.fase {
                        h.armando = false;
                        let niveles = niveles.into_iter().map(|nivel| NivelVisto { nivel, previa: None }).collect();
                        cambiar_modo(h, gris, niveles);
                    }
                }
                Trabajo::Previa { turno, gris, nivel, imagen } if turno == self.turno => {
                    if let Fase::Lista(h) = &mut self.fase {
                        if h.previa_pedida == Some((gris, nivel)) {
                            h.previa_pedida = None;
                        }
                        if h.gris == gris
                            && let (Some(n), Some(img)) = (h.niveles.get_mut(nivel), imagen)
                        {
                            n.previa = Some(ctx.load_texture(format!("previa {nivel} {gris}"), img, galeria::opciones(n.nivel.formato)));
                        }
                    }
                }
                _ => {}
            }
        }
        let sala = self.sala;
        let (e, turno) = (self.envia.clone(), self.turno);
        if let Fase::Lista(h) = &mut self.fase
            && let Some(cuando) = h.movida
        {
            let falta = PAUSA_PREVIA.saturating_sub(cuando.elapsed());
            if !falta.is_zero() {
                ctx.request_repaint_after(falta);
            } else {
                h.movida = None;
                let (gris, k) = (h.gris, h.elegido);
                if let Some(n) = h.niveles.get(k) {
                    pedidos.push(Pedido::Estimar { sala, formato: n.nivel.formato, ancho: n.nivel.ancho, alto: n.nivel.alto, bytes: n.nivel.datos.len(), nivel: k, gris });
                    if n.previa.is_none() && h.previa_pedida != Some((gris, k)) {
                        h.previa_pedida = Some((gris, k));
                        let (nivel, ctx) = (n.nivel.clone(), ctx.clone());
                        std::thread::spawn(move || {
                            let imagen = galeria::abrir(nivel.formato, nivel.ancho, nivel.alto, &nivel.datos, false);
                            let _ = e.send(Trabajo::Previa { turno, gris, nivel: k, imagen });
                            ctx.request_repaint();
                        });
                    }
                }
            }
        }
        pedidos
    }

    /// Lo que se manda: el nivel elegido.
    pub fn para_mandar(&self) -> Option<Nivel> {
        self.hecha().and_then(|h| h.nivel()).map(|n| n.nivel.clone())
    }
}

/// Pasa los niveles JPEG del modo de ahora a los del otro. Si el deslizador estaba en la marca de una
/// transacción, queda en la del otro modo; si no, en el mismo lugar (o en el último).
fn cambiar_modo(h: &mut Hecha, gris: bool, otros: Vec<NivelVisto>) {
    let estos: Vec<NivelVisto> = h.niveles.drain(1..).collect();
    let mut todos = std::mem::take(&mut h.niveles);
    todos.extend(otros);
    // Ordenar por bytes (sin repetidos), como `ordenar_niveles`, llevando las vistas previas.
    if todos.len() > 1 {
        todos[1..].sort_by_key(|n| n.nivel.datos.len());
        let mut i = 1;
        while i < todos.len() {
            if todos[1..i].iter().any(|n| n.nivel.datos == todos[i].nivel.datos) {
                todos.remove(i);
            } else {
                i += 1;
            }
        }
    }
    let una_tx = todos.iter().rposition(|n| n.nivel.txs() == 1).unwrap_or(0);
    let en_la_marca = h.elegido == h.una_tx;
    h.niveles = todos;
    h.otros = Some(estos);
    h.gris = gris;
    h.elegido = if en_la_marca { una_tx } else { h.elegido.min(h.niveles.len() - 1) };
    h.una_tx = una_tx;
    h.movida = Some(Instant::now() - PAUSA_PREVIA);
}

/// "512×384".
pub fn medidas(ancho: u16, alto: u16) -> String {
    imagen::medidas(ancho, alto)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Una foto de colores de `ancho` × `alto` en PNG.
    pub fn png_de_prueba(ancho: u32, alto: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(ancho, alto, |x, y| {
            let (dx, dy) = (x as i64 - ancho as i64 / 2, y as i64 - alto as i64 / 2);
            let dentro = dx * dx + dy * dy < (alto as i64 / 4).pow(2);
            if dentro { image::Rgba([200, 30, 40, 255]) } else { image::Rgba([(x * 255 / ancho) as u8, (y * 255 / alto) as u8, 160, if x < 4 { 0 } else { 255 }]) }
        });
        let mut salida = Cursor::new(vec![]);
        img.write_to(&mut salida, image::ImageFormat::Png).unwrap();
        salida.into_inner()
    }

    #[test]
    fn abrir_y_achicar() {
        let f = fuente_de(&png_de_prueba(1600, 1200)).unwrap();
        let lados: Vec<(u16, u16, u16)> = f.0.iter().map(|x| (x.0, x.2, x.3)).collect();
        assert_eq!(lados, [(512, 512, 384), (768, 768, 576), (1024, 1024, 768)]);
        // Lo transparente quedó sobre blanco y opaco.
        let (_, rgba, ..) = &f.0[2];
        assert_eq!(&rgba[..4], &[255, 255, 255, 255]);
        // Una chica no se agranda.
        let chica = fuente_de(&png_de_prueba(300, 200)).unwrap();
        assert!(chica.0.iter().all(|x| (x.2, x.3) == (300, 200)));
        assert_eq!(fuente_de(b"no es una imagen").err(), Some(NO_LEE));
        assert!(fuente_de(&[]).is_err());
    }

    #[test]
    fn los_niveles() {
        let f = fuente_de(&png_de_prueba(1600, 1200)).unwrap();
        let (niveles, una_tx) = hacer(&f);
        assert_eq!(niveles[0].formato, FORMATO_1BIT);
        assert!(niveles.len() > 2 && niveles.len() <= 1 + NIVELES_JPEG.len());
        assert!(niveles[1..].windows(2).all(|w| w[0].datos.len() <= w[1].datos.len()));
        assert!(niveles[1..].iter().all(|n| n.formato == FORMATO_JPEG_COLOR));
        // La marca es el último que entra en una transacción, y después ya no entran.
        assert_eq!(niveles[una_tx].txs(), 1);
        assert!(niveles[una_tx + 1..].iter().all(|n| n.txs() > 1));
        // En grises son más chicos.
        let grises = niveles_jpeg(&f, true);
        assert!(grises.iter().all(|n| n.formato == FORMATO_JPEG));
        assert!(grises[0].datos.len() < niveles_jpeg(&f, false)[0].datos.len());
        // Cada nivel abre como lo va a abrir quien lo reciba.
        for n in &niveles {
            assert!(galeria::abrir(n.formato, n.ancho, n.alto, &n.datos, false).is_some());
        }
    }
}
