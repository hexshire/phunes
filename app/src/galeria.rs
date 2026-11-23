//! Las imágenes del chat: lo que ya se puede ver (la miniatura de la lista y los datos como viajaron)
//! y lo que se le está pidiendo a la cadena. El historial guarda
//! solo la ficha; los datos llegan con la lectura (`Evento::Imagenes`), al salir (los propios) o se le
//! piden de nuevo al nodo por su tx (`Orden::TraerImagen`), comprobados por el motor.
//!
//! Abrir un JPEG lleva su tiempo: se abre en otro hilo y la textura se hace acá cuando llega. Cada
//! imagen se guarda bajo la clave de su marco (sala, tx, marca) o, la propia que todavía no salió, bajo
//! su `local`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc;

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use phunes_cliente::adjunto::SIN_IMAGEN;
use phunes_cliente::imagen::{self, formato_conocido};
use phunes_cliente::modelo::{Entrada, ImagenLeida};
use phunes_nucleo::sala5::FORMATO_1BIT;

/// Cuántas imágenes quedan listas para ver, y cuánto pueden ocupar sus datos entre todas.
const EN_CACHE: usize = 24;
const CACHE_BYTES: usize = 32_000_000;

/// La clave de una imagen: la de su marco, o la propia que todavía no salió.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Clave {
    Tx { sala: u64, tx: String, marca: String },
    Local(u64),
}

impl Clave {
    pub fn tx(sala: u64, tx: &str, marca: &str) -> Clave {
        Clave::Tx { sala, tx: tx.to_ascii_lowercase(), marca: marca.to_ascii_lowercase() }
    }
}

/// Las claves de una entrada: la de su marco (si tiene tx y marca) y la de su `local`.
pub fn claves_de(sala: u64, e: &Entrada) -> [Option<Clave>; 2] {
    let en_cadena = e.tx.as_deref().zip(e.marca.as_deref()).map(|(tx, marca)| Clave::tx(sala, tx, marca));
    [en_cadena, e.local.map(Clave::Local)]
}

/// Lo que se dibuja de una imagen del historial.
#[derive(Clone)]
pub enum Vista {
    /// No está en memoria: un toque se la pide al nodo.
    Quieta,
    Cargando,
    Lista(TextureHandle),
    NoSePuede,
    NoLlega,
    /// En varias transacciones, y todavía no llegaron todas.
    Llegando,
}

impl Vista {
    /// La línea corta que acompaña al cuadrado ("" = ninguna).
    pub fn texto(&self) -> &'static str {
        match self {
            Vista::Quieta | Vista::Lista(_) | Vista::Llegando => "",
            Vista::Cargando => "loading",
            Vista::NoSePuede => "can't show here",
            Vista::NoLlega => SIN_IMAGEN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nota {
    Cargando,
    NoSePuede,
    NoLlega,
}

struct Guardada {
    miniatura: TextureHandle,
    formato: u8,
    ancho: u16,
    alto: u16,
    datos: Arc<Vec<u8>>,
}

/// Lo que vuelve del hilo que abre las imágenes.
enum Abierta {
    Miniatura { clave: Clave, formato: u8, ancho: u16, alto: u16, datos: Arc<Vec<u8>>, imagen: Option<ColorImage> },
    Completa { clave: Clave, imagen: Option<ColorImage> },
}

/// Lo que se puede ver de las imágenes del chat.
pub struct Galeria {
    guardadas: HashMap<Clave, Guardada>,
    /// De la más vieja a la más nueva (en uso).
    orden: VecDeque<Clave>,
    notas: HashMap<Clave, Nota>,
    abriendo: HashSet<Clave>,
    /// La imagen entera que muestra el visor.
    completa: Option<(Clave, TextureHandle)>,
    pedida: Option<Clave>,
    envia: mpsc::Sender<Abierta>,
    recibe: mpsc::Receiver<Abierta>,
}

impl Default for Galeria {
    fn default() -> Self {
        let (envia, recibe) = mpsc::channel();
        Galeria {
            guardadas: HashMap::new(),
            orden: VecDeque::new(),
            notas: HashMap::new(),
            abriendo: HashSet::new(),
            completa: None,
            pedida: None,
            envia,
            recibe,
        }
    }
}

/// Los píxeles de una imagen como viajó, en egui: entera, o (`miniatura`) su cuadrado del medio, a lo
/// sumo de `imagen::MINIATURA` de lado (una de 1 bit, sin achicar: el tramado se vería gris).
pub fn abrir(formato: u8, ancho: u16, alto: u16, datos: &[u8], miniatura: bool) -> Option<ColorImage> {
    let (canales, px) = imagen::pixeles_8bits(formato, ancho, alto, datos)?;
    let (w, h) = (usize::from(ancho), usize::from(alto));
    let (px, lado_x, lado_y) = if !miniatura {
        (px, w, h)
    } else if formato == FORMATO_1BIT {
        let lado = w.min(h);
        let (x0, y0) = ((w - lado) / 2, (h - lado) / 2);
        let mut v = Vec::with_capacity(lado * lado * canales);
        for y in y0..y0 + lado {
            v.extend_from_slice(px.get((y * w + x0) * canales..(y * w + x0 + lado) * canales)?);
        }
        (v, lado, lado)
    } else {
        let (v, n) = imagen::recorte(&px, canales, ancho, alto);
        (v, usize::from(n), usize::from(n))
    };
    Some(match canales {
        3 => ColorImage::from_rgb([lado_x, lado_y], &px),
        _ => ColorImage::from_gray([lado_x, lado_y], &px),
    })
}

/// Cómo se agranda una imagen: la de 1 bit, a píxeles (sin suavizar).
pub fn opciones(formato: u8) -> TextureOptions {
    if formato == FORMATO_1BIT { TextureOptions::NEAREST } else { TextureOptions::LINEAR }
}

impl Galeria {
    fn en_cache(&self, c: &Clave) -> bool {
        self.guardadas.contains_key(c)
    }

    fn usar(&mut self, c: &Clave) {
        if let Some(i) = self.orden.iter().position(|x| x == c) {
            let c = self.orden.remove(i).unwrap_or_else(|| c.clone());
            self.orden.push_back(c);
        }
    }

    fn poner(&mut self, c: Clave, g: Guardada) {
        self.guardadas.insert(c.clone(), g);
        self.orden.retain(|x| *x != c);
        self.orden.push_back(c);
        let bytes = |s: &Galeria| s.guardadas.values().map(|g| g.datos.len()).sum::<usize>();
        while self.orden.len() > EN_CACHE || (self.orden.len() > 1 && bytes(self) > CACHE_BYTES) {
            if let Some(vieja) = self.orden.pop_front() {
                self.guardadas.remove(&vieja);
                if self.completa.as_ref().is_some_and(|x| x.0 == vieja) {
                    self.completa = None;
                }
            }
        }
    }

    /// Abre en otro hilo la miniatura de esos datos, para guardarla bajo `clave`.
    fn abrir_miniatura(&mut self, ctx: &egui::Context, clave: Clave, formato: u8, ancho: u16, alto: u16, datos: Arc<Vec<u8>>) {
        if !self.abriendo.insert(clave.clone()) {
            return;
        }
        let (envia, ctx) = (self.envia.clone(), ctx.clone());
        std::thread::spawn(move || {
            let imagen = abrir(formato, ancho, alto, &datos, true);
            let _ = envia.send(Abierta::Miniatura { clave, formato, ancho, alto, datos, imagen });
            ctx.request_repaint();
        });
    }

    /// Imágenes de esa sala que pasaron por la lectura o que acaban de salir.
    pub fn recordar(&mut self, ctx: &egui::Context, sala: u64, fotos: Vec<ImagenLeida>) {
        for f in fotos {
            let clave = Clave::tx(sala, &f.tx, &f.marca);
            if !self.en_cache(&clave) {
                self.abrir_miniatura(ctx, clave, f.formato, f.ancho, f.alto, Arc::new(f.datos));
            }
        }
    }

    /// La imagen propia `local` salió en esa tx: lo suyo pasa a la clave de su marco.
    pub fn salio(&mut self, sala: u64, local: u64, tx: &str, marca: &str) {
        let (vieja, nueva) = (Clave::Local(local), Clave::tx(sala, tx, marca));
        self.notas.remove(&vieja);
        if self.en_cache(&nueva) {
            return;
        }
        if let Some(g) = self.guardadas.remove(&vieja) {
            self.guardadas.insert(nueva.clone(), g);
            for c in self.orden.iter_mut().filter(|c| **c == vieja) {
                *c = nueva.clone();
            }
        }
    }

    /// Lo que se acaba de mandar ya se ve (y entero), hasta que tenga tx.
    pub fn propia(&mut self, ctx: &egui::Context, local: u64, formato: u8, ancho: u16, alto: u16, datos: Arc<Vec<u8>>) {
        self.abrir_miniatura(ctx, Clave::Local(local), formato, ancho, alto, datos);
    }

    /// Lo que dio la cadena por la imagen de una entrada.
    pub fn traida(&mut self, ctx: &egui::Context, sala: u64, e: &Entrada, r: Result<Vec<u8>, String>) {
        let (Some(foto), [Some(clave), _]) = (e.imagen, claves_de(sala, e)) else { return };
        match r {
            Ok(datos) => self.abrir_miniatura(ctx, clave, foto.formato, foto.ancho, foto.alto, Arc::new(datos)),
            Err(_) => {
                self.notas.insert(clave, Nota::NoLlega);
            }
        }
    }

    /// Lo que llegó de los hilos que abren imágenes: las texturas.
    pub fn recibir(&mut self, ctx: &egui::Context) {
        while let Ok(a) = self.recibe.try_recv() {
            match a {
                Abierta::Miniatura { clave, formato, ancho, alto, datos, imagen } => {
                    self.abriendo.remove(&clave);
                    match imagen {
                        Some(img) => {
                            let miniatura = ctx.load_texture(format!("mini {clave:?}"), img, opciones(formato));
                            self.notas.remove(&clave);
                            self.poner(clave, Guardada { miniatura, formato, ancho, alto, datos });
                        }
                        None => {
                            self.notas.insert(clave, Nota::NoSePuede);
                        }
                    }
                }
                Abierta::Completa { clave, imagen } => {
                    let formato = self.guardadas.get(&clave).map_or(0, |g| g.formato);
                    if self.pedida.as_ref() == Some(&clave) {
                        self.pedida = None;
                        if let Some(img) = imagen {
                            self.completa = Some((clave.clone(), ctx.load_texture(format!("entera {clave:?}"), img, opciones(formato))));
                        }
                    }
                }
            }
        }
    }

    /// La clave bajo la que está en memoria una entrada de esa sala.
    fn guardada(&self, sala: u64, e: &Entrada) -> Option<Clave> {
        claves_de(sala, e).into_iter().flatten().find(|c| self.en_cache(c))
    }

    /// Lo que se dibuja de una imagen del historial de esa sala.
    pub fn vista(&mut self, sala: u64, e: &Entrada) -> Vista {
        let Some(foto) = e.imagen else { return Vista::Quieta };
        if !formato_conocido(foto.formato) || e.partes.as_ref().is_some_and(|p| p.rota) {
            return Vista::NoSePuede;
        }
        if let Some(c) = self.guardada(sala, e) {
            self.usar(&c);
            return self.guardadas.get(&c).map_or(Vista::Quieta, |g| Vista::Lista(g.miniatura.clone()));
        }
        let claves = claves_de(sala, e);
        if claves.iter().flatten().any(|c| self.abriendo.contains(c)) {
            return Vista::Cargando;
        }
        if e.progreso().is_some() {
            return Vista::Llegando;
        }
        match claves.iter().flatten().find_map(|c| self.notas.get(c).copied()) {
            Some(Nota::Cargando) => Vista::Cargando,
            Some(Nota::NoSePuede) => Vista::NoSePuede,
            Some(Nota::NoLlega) => Vista::NoLlega,
            None if claves[0].is_some() && e.bloque.is_some() => Vista::Quieta,
            None => Vista::NoLlega,
        }
    }

    /// Un toque en una imagen que no está en memoria: hay que pedirla (devuelve si hay que mandar la
    /// orden) y queda "loading".
    pub fn cargar(&mut self, sala: u64, e: &Entrada) -> bool {
        let Some(foto) = e.imagen else { return false };
        let ([Some(clave), _], Some(_)) = (claves_de(sala, e), e.bloque) else { return false };
        if !formato_conocido(foto.formato) || self.en_cache(&clave) || matches!(self.notas.get(&clave), Some(Nota::Cargando | Nota::NoSePuede)) {
            return false;
        }
        if matches!(self.vista(sala, e), Vista::Llegando | Vista::NoSePuede | Vista::Lista(_)) {
            return false;
        }
        self.notas.insert(clave, Nota::Cargando);
        true
    }

    /// La imagen entera, para el visor (si no está, se abre en otro hilo y llega después).
    pub fn completa(&mut self, ctx: &egui::Context, sala: u64, e: &Entrada) -> Option<TextureHandle> {
        let clave = self.guardada(sala, e)?;
        if let Some((c, t)) = &self.completa
            && *c == clave
        {
            return Some(t.clone());
        }
        if self.pedida.as_ref() != Some(&clave) {
            self.pedida = Some(clave.clone());
            let g = self.guardadas.get(&clave)?;
            let (formato, ancho, alto, datos) = (g.formato, g.ancho, g.alto, g.datos.clone());
            let (envia, ctx) = (self.envia.clone(), ctx.clone());
            std::thread::spawn(move || {
                let imagen = abrir(formato, ancho, alto, &datos, false);
                let _ = envia.send(Abierta::Completa { clave, imagen });
                ctx.request_repaint();
            });
        }
        None
    }

    /// La imagen como llegó, en un PNG (si está en memoria).
    pub fn png_de(&self, sala: u64, e: &Entrada) -> Option<Vec<u8>> {
        let g = self.guardadas.get(&self.guardada(sala, e)?)?;
        imagen::png(g.formato, g.ancho, g.alto, &g.datos)
    }

    /// ¿Está esa entrada en memoria?
    pub fn tiene(&self, sala: u64, e: &Entrada) -> bool {
        self.guardada(sala, e).is_some()
    }

    /// Suelta la imagen entera (el visor se cerró).
    pub fn soltar_completa(&mut self) {
        self.completa = None;
        self.pedida = None;
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use phunes_cliente::imagen::{a_bits, comprimir};
    use phunes_cliente::modelo::Foto;

    fn grises(ancho: u16, alto: u16) -> Vec<u8> {
        (0..usize::from(ancho) * usize::from(alto)).flat_map(|i| [(i % 256) as u8, (i % 256) as u8, (i % 256) as u8, 255]).collect()
    }

    #[test]
    fn miniaturas_y_enteras() {
        let datos = comprimir(&a_bits(&grises(96, 64), 96, 64));
        let mini = abrir(FORMATO_1BIT, 96, 64, &datos, true).unwrap();
        assert_eq!(mini.size, [64, 64]);
        let entera = abrir(FORMATO_1BIT, 96, 64, &datos, false).unwrap();
        assert_eq!(entera.size, [96, 64]);
        assert!(abrir(FORMATO_1BIT, 97, 64, &datos, true).is_none());
        assert!(abrir(9, 96, 64, &datos, true).is_none());
        let rgb: Vec<u8> = (0..800 * 600).flat_map(|i| [(i % 251) as u8, 40, 200]).collect();
        let jpeg = phunes_cliente::jpeg::codificar_color(&rgb, 800, 600, 70);
        let mini = abrir(phunes_nucleo::sala5::FORMATO_JPEG_COLOR, 800, 600, &jpeg, true).unwrap();
        assert_eq!(mini.size, [usize::from(imagen::MINIATURA); 2]);
        assert_eq!(opciones(FORMATO_1BIT), TextureOptions::NEAREST);
    }

    #[test]
    fn claves_y_vistas_sin_memoria() {
        let mut e: Entrada = serde_json::from_str(r#"{"d":"Otro","h":1,"e":"Recibido"}"#).unwrap();
        e.clase = phunes_cliente::modelo::Clase::Imagen;
        e.imagen = Some(Foto { formato: FORMATO_1BIT, ancho: 96, alto: 64, bytes: 10 });
        let mut g = Galeria::default();
        // Sin tx ni bloque no hay a quién pedírsela.
        assert!(matches!(g.vista(1, &e), Vista::NoLlega));
        assert!(!g.cargar(1, &e));
        e.tx = Some("0xAB".into());
        e.marca = Some("CD".into());
        e.bloque = Some(5);
        assert_eq!(claves_de(1, &e)[0], Some(Clave::tx(1, "0xab", "cd")));
        assert!(matches!(g.vista(1, &e), Vista::Quieta));
        assert!(g.cargar(1, &e));
        assert!(matches!(g.vista(1, &e), Vista::Cargando));
        // Mientras carga no se pide de nuevo.
        assert!(!g.cargar(1, &e));
        g.notas.insert(claves_de(1, &e)[0].clone().unwrap(), Nota::NoLlega);
        assert_eq!(g.vista(1, &e).texto(), "can't fetch image");
        assert!(g.cargar(1, &e));
        e.imagen = Some(Foto { formato: 9, ancho: 96, alto: 64, bytes: 10 });
        assert!(matches!(g.vista(1, &e), Vista::NoSePuede));
    }
}
