//! Las imágenes, el formato (lo que no depende de la pantalla). Tres formatos:
//! - 1 bit por píxel (clase 6, IMAGEN): blanco y negro con tramado, de hasta 512 px de lado, comprimido
//!   con DEFLATE. Entra siempre en una transacción (lo peor: 512 × 512 / 8 = 32 768 bytes).
//! - JPEG en grises (`FORMATO_JPEG`, desde 5.4) y en color (`FORMATO_JPEG_COLOR`, desde 5.5): de hasta
//!   1024 px de lado, en un ÍNDICE y sus PARTES (`sala5`), en una transacción o en varias. Lo arma y lo
//!   abre el motor (`jpeg`), no el sistema.
//!
//! Acá está reducir, pasar a 1 bit con tramado, comprimir, armar el BMP que se muestra, la miniatura y
//! el PNG que se guarda, y comprobar que lo que da el nodo sea la imagen de una entrada. Elegir una
//! imagen, sus niveles y la memoria de lo que se puede ver son de la pantalla (`app/src/elegir.rs`).

use base64ct::{Base64, Encoding};
use phunes_nucleo::sala5::{Cuerpo, FORMATO_1BIT, FORMATO_JPEG, FORMATO_JPEG_COLOR, MAX_IMAGEN, MAX_LADO, Recorrido};
use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use miniz_oxide::inflate::decompress_to_vec_with_limit;

use crate::adjunto::{Falla, cuerpo_de_tx, largo_de_marco};
use crate::cadena::EntradaTx;
use crate::modelo::{Entrada, SalaLocal};

/// Lado (px) de la miniatura de una imagen en grises o en color: la lista la muestra en un cuadrado de
/// 240 px (200 en un teléfono), y así queda nítida con más de un píxel de pantalla por punto.
pub const MINIATURA: u16 = 384;

/// Los niveles JPEG del deslizador de la vista previa (en color, o en grises): (lado mayor, calidad). Van
/// después del de 1 bit, de menos a más (si dos dan lo mismo en una imagen chica, queda uno). Los usa
/// la app (`app/src/elegir.rs`).
pub const NIVELES_JPEG: [(u16, u8); 7] = [(512, 40), (512, 70), (768, 60), (768, 80), (1024, 75), (1024, 88), (1024, 96)];
/// Lado mayor de una imagen JPEG.
pub const LADO_GRIS: u16 = 1024;

/// Los dos colores con que se muestra una de 1 bit: negro (bit 0) y blanco (bit 1), como RGB. Sus
/// colores de verdad, con el tema que sea.
const OSCURO: [u8; 3] = [0, 0, 0];
const CLARO: [u8; 3] = [255, 255, 255];

// ───────────── el formato ─────────────

/// Las medidas con que viaja una imagen de `ancho` × `alto` en 1 bit: entra en 512 × 512 con la misma
/// proporción. No se agranda, y ningún lado baja de 1.
pub fn reducir(ancho: u32, alto: u32) -> (u16, u16) {
    reducir_a(ancho, alto, MAX_LADO)
}

/// Lo mismo, para que entre en `lado` × `lado`.
pub fn reducir_a(ancho: u32, alto: u32, lado: u16) -> (u16, u16) {
    let tope = u64::from(lado.max(1));
    let (ancho, alto) = (u64::from(ancho.max(1)), u64::from(alto.max(1)));
    let mayor = ancho.max(alto);
    if mayor <= tope {
        return (ancho as u16, alto as u16);
    }
    // Redondeado al más cercano.
    let lado = |x: u64| ((x * tope + mayor / 2) / mayor).clamp(1, tope) as u16;
    (lado(ancho), lado(alto))
}

/// Bytes de una fila: sus píxeles, completados a un byte entero.
fn largo_fila(ancho: u16) -> usize {
    usize::from(ancho).div_ceil(8)
}

/// Bytes de una imagen de 1 bit sin comprimir.
pub fn largo_bits(ancho: u16, alto: u16) -> usize {
    largo_fila(ancho) * usize::from(alto)
}

/// ¿El píxel (x, y) es claro?
pub fn bit(bits: &[u8], ancho: u16, x: usize, y: usize) -> bool {
    bits.get(y * largo_fila(ancho) + x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
}

/// Un píxel RGBA sobre blanco: lo transparente queda blanco.
fn sobre_blanco(c: u8, a: u8) -> u8 {
    ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8
}

/// De RGBA (4 bytes por píxel, filas de arriba abajo) a grises, un byte por píxel: luminancia (0,299 R +
/// 0,587 G + 0,114 B), con lo transparente sobre blanco. Lo que falte de `rgba` es blanco.
pub fn luz_de(rgba: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let total = usize::from(ancho) * usize::from(alto);
    let mut luz: Vec<u8> = rgba
        .chunks_exact(4)
        .take(total)
        .map(|p| {
            let (r, g, b) = (u32::from(p[0]), u32::from(p[1]), u32::from(p[2]));
            let gris = ((299 * r + 587 * g + 114 * b + 500) / 1000) as u8;
            sobre_blanco(gris, p[3])
        })
        .collect();
    luz.resize(total, 255);
    luz
}

/// De RGBA a RGB (3 bytes por píxel), con lo transparente sobre blanco. Lo que falte es blanco.
pub fn rgb_de(rgba: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let total = usize::from(ancho) * usize::from(alto);
    let mut rgb: Vec<u8> = rgba.chunks_exact(4).take(total).flat_map(|p| [sobre_blanco(p[0], p[3]), sobre_blanco(p[1], p[3]), sobre_blanco(p[2], p[3])]).collect();
    rgb.resize(total * 3, 255);
    rgb
}

/// De RGBA (4 bytes por píxel, filas de arriba abajo) a 1 bit por píxel: luminancia (`luz_de`) y
/// tramado de Atkinson. Filas de arriba abajo, cada una completada a un byte, el bit alto primero,
/// 1 = claro. Lo que falte de `rgba` es blanco.
pub fn a_bits(rgba: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let (w, h) = (usize::from(ancho), usize::from(alto));
    let mut luz: Vec<i32> = luz_de(rgba, ancho, alto).into_iter().map(i32::from).collect();
    let fila = largo_fila(ancho);
    let mut bits = vec![0u8; fila * h];
    for y in 0..h {
        for x in 0..w {
            let valor = luz[y * w + x];
            let claro = valor >= 128;
            if claro {
                bits[y * fila + x / 8] |= 0x80 >> (x % 8);
            }
            // Atkinson: un octavo del error a cada uno de seis vecinos (los otros dos octavos se pierden).
            let parte = (valor - if claro { 255 } else { 0 }) / 8;
            for (dx, dy) in [(1isize, 0usize), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                let (vx, vy) = (x as isize + dx, y + dy);
                if vx >= 0 && (vx as usize) < w && vy < h {
                    luz[vy * w + vx as usize] += parte;
                }
            }
        }
    }
    bits
}

/// Lo mismo sin comprimir, en bloques guardados de DEFLATE: 5 bytes más cada 65 535.
fn guardado(bits: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(bits.len() + 5 * (bits.len() / 0xffff + 1));
    let mut trozos = bits.chunks(0xffff).peekable();
    if trozos.peek().is_none() {
        return vec![1, 0, 0, 0xff, 0xff];
    }
    while let Some(trozo) = trozos.next() {
        let largo = trozo.len() as u16;
        d.push(u8::from(trozos.peek().is_none()));
        d.extend_from_slice(&largo.to_le_bytes());
        d.extend_from_slice(&(!largo).to_le_bytes());
        d.extend_from_slice(trozo);
    }
    d
}

/// Los datos de una imagen como viajan: DEFLATE crudo (RFC 1951), al máximo. Si comprimido ocupa más
/// (ruido puro), va sin comprimir: una imagen de hasta 512 × 512 nunca pasa de `MAX_IMAGEN`.
pub fn comprimir(bits: &[u8]) -> Vec<u8> {
    let comprimido = compress_to_vec(bits, 10);
    let sin_comprimir = bits.len() + 5 * bits.len().div_ceil(0xffff).max(1);
    if comprimido.len() <= sin_comprimir { comprimido } else { guardado(bits) }
}

/// Los bits de una imagen que llegó. `None` si el formato no se conoce, las medidas no valen o los
/// datos no dan exactamente `alto × ⌈ancho / 8⌉` bytes (nunca se descomprime más que eso).
pub fn descomprimir(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<Vec<u8>> {
    let lado = |l: u16| (1..=MAX_LADO).contains(&l);
    if formato != FORMATO_1BIT || !lado(ancho) || !lado(alto) || datos.len() > MAX_IMAGEN {
        return None;
    }
    let largo = largo_bits(ancho, alto);
    decompress_to_vec_with_limit(datos, largo).ok().filter(|bits| bits.len() == largo)
}

/// La cabecera de un BMP sin comprimir: archivo (14) y BITMAPINFOHEADER (40), con `bits` por píxel,
/// `colores` en la paleta (que va después) y `pixeles` bytes de filas. Alto positivo: filas de abajo arriba.
fn cabeza_bmp(ancho: u16, alto: u16, bits: u16, colores: u32, pixeles: u32) -> Vec<u8> {
    let cabeza = 14 + 40 + 4 * colores;
    let mut b = Vec::with_capacity((cabeza + pixeles) as usize);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(cabeza + pixeles).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&cabeza.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&i32::from(ancho).to_le_bytes());
    b.extend_from_slice(&i32::from(alto).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&bits.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&pixeles.to_le_bytes());
    b.extend_from_slice(&2835i32.to_le_bytes());
    b.extend_from_slice(&2835i32.to_le_bytes());
    b.extend_from_slice(&colores.to_le_bytes());
    b.extend_from_slice(&colores.to_le_bytes());
    b
}

/// Un BMP de 1 bit por píxel con dos colores (negro y blanco): filas de abajo arriba, cada una
/// completada a 4 bytes.
pub fn bmp(bits: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let (fila, h) = (largo_fila(ancho), usize::from(alto));
    let fila_bmp = usize::from(ancho).div_ceil(32) * 4;
    let mut b = cabeza_bmp(ancho, alto, 1, 2, (fila_bmp * h) as u32);
    // La paleta, en azul, verde, rojo y un cero.
    for [r, g, a] in [OSCURO, CLARO] {
        b.extend_from_slice(&[a, g, r, 0]);
    }
    for y in (0..h).rev() {
        let desde = b.len();
        b.extend(bits.iter().skip(y * fila).take(fila));
        b.resize(desde + fila_bmp, 0);
    }
    b
}

/// La imagen como una URI `data:` que un `<img>` puede mostrar.
pub fn uri(bits: &[u8], ancho: u16, alto: u16) -> String {
    format!("data:image/bmp;base64,{}", Base64::encode_string(&bmp(bits, ancho, alto)))
}

/// Un BMP de 8 bits por píxel en grises (del negro, 0, al blanco, 255). Filas de abajo arriba, cada una
/// completada a 4 bytes.
pub fn bmp_gris(luz: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let (w, h) = (usize::from(ancho), usize::from(alto));
    let fila_bmp = w.div_ceil(4) * 4;
    let mut b = cabeza_bmp(ancho, alto, 8, 256, (fila_bmp * h) as u32);
    for i in 0..=255u8 {
        b.extend_from_slice(&[i, i, i, 0]);
    }
    for y in (0..h).rev() {
        let desde = b.len();
        b.extend(luz.iter().skip(y * w).take(w));
        b.resize(desde + fila_bmp, 0);
    }
    b
}

/// Una imagen en grises como una URI `data:`.
pub fn uri_gris(luz: &[u8], ancho: u16, alto: u16) -> String {
    format!("data:image/bmp;base64,{}", Base64::encode_string(&bmp_gris(luz, ancho, alto)))
}

/// Un BMP de 24 bits por píxel (RGB, que en el BMP va como azul, verde, rojo). Filas de abajo arriba,
/// cada una completada a 4 bytes.
pub fn bmp_color(rgb: &[u8], ancho: u16, alto: u16) -> Vec<u8> {
    let (w, h) = (usize::from(ancho), usize::from(alto));
    let fila_bmp = (w * 3).div_ceil(4) * 4;
    let mut b = cabeza_bmp(ancho, alto, 24, 0, (fila_bmp * h) as u32);
    for y in (0..h).rev() {
        let desde = b.len();
        for x in 0..w {
            let i = (y * w + x) * 3;
            let p = rgb.get(i..i + 3).unwrap_or(&[0, 0, 0]);
            b.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        b.resize(desde + fila_bmp, 0);
    }
    b
}

/// Una imagen en color como una URI `data:`.
pub fn uri_color(rgb: &[u8], ancho: u16, alto: u16) -> String {
    format!("data:image/bmp;base64,{}", Base64::encode_string(&bmp_color(rgb, ancho, alto)))
}

/// Una imagen como viajó, ya abierta: 1 bit (sus bits), grises (un byte por píxel) o color (RGB).
enum Pixeles {
    UnBit(Vec<u8>),
    Gris(Vec<u8>),
    Color(Vec<u8>),
}

/// Abre los datos de una imagen como viajó. `None` si no se puede: un formato que no se conoce, o datos
/// que no son esa imagen (`descomprimir`, `jpeg::decodificar`, `jpeg::decodificar_color`).
fn abrir(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<Pixeles> {
    match formato {
        FORMATO_1BIT => descomprimir(formato, ancho, alto, datos).map(Pixeles::UnBit),
        FORMATO_JPEG => crate::jpeg::decodificar(datos, ancho, alto).map(Pixeles::Gris),
        FORMATO_JPEG_COLOR => crate::jpeg::decodificar_color(datos, ancho, alto).map(Pixeles::Color),
        _ => None,
    }
}

/// La URI de una imagen como viajó, entera. `None` si no se puede mostrar (`abrir`).
pub fn uri_de(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<String> {
    Some(match abrir(formato, ancho, alto, datos)? {
        Pixeles::UnBit(bits) => uri(&bits, ancho, alto),
        Pixeles::Gris(luz) => uri_gris(&luz, ancho, alto),
        Pixeles::Color(rgb) => uri_color(&rgb, ancho, alto),
    })
}

/// El cuadrado del medio de una imagen abierta (`canales` bytes por píxel), achicado a lo sumo a
/// `MINIATURA` de lado: cada píxel es el promedio de los que cubre. Devuelve los píxeles y el lado.
pub fn recorte(px: &[u8], canales: usize, ancho: u16, alto: u16) -> (Vec<u8>, u16) {
    let (w, h) = (usize::from(ancho.max(1)), usize::from(alto.max(1)));
    let lado = w.min(h);
    let (x0, y0) = ((w - lado) / 2, (h - lado) / 2);
    let n = lado.min(usize::from(MINIATURA));
    let mut salida = vec![0u8; n * n * canales];
    // Qué filas (o columnas) de la imagen cubre cada una de la miniatura: [desde, hasta).
    let tramo = |i: usize| (i * lado / n, ((i + 1) * lado / n).max(i * lado / n + 1));
    for ty in 0..n {
        let (ya, yb) = tramo(ty);
        for tx in 0..n {
            let (xa, xb) = tramo(tx);
            let cuantos = ((yb - ya) * (xb - xa)) as u32;
            for k in 0..canales {
                let mut suma = 0u32;
                for y in ya..yb {
                    for x in xa..xb {
                        suma += u32::from(*px.get(((y0 + y) * w + x0 + x) * canales + k).unwrap_or(&0));
                    }
                }
                salida[(ty * n + tx) * canales + k] = ((suma + cuantos / 2) / cuantos) as u8;
            }
        }
    }
    (salida, n as u16)
}

/// La miniatura de una imagen como viajó, para la lista: una de 1 bit va entera (es chica, y achicada
/// el tramado se vuelve gris); una en grises o en color, su cuadrado del medio a lo sumo de
/// `MINIATURA` de lado. `None` si no se puede mostrar.
pub fn miniatura(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<String> {
    Some(match abrir(formato, ancho, alto, datos)? {
        Pixeles::UnBit(bits) => uri(&bits, ancho, alto),
        Pixeles::Gris(luz) => {
            let (px, n) = recorte(&luz, 1, ancho, alto);
            uri_gris(&px, n, n)
        }
        Pixeles::Color(rgb) => {
            let (px, n) = recorte(&rgb, 3, ancho, alto);
            uri_color(&px, n, n)
        }
    })
}

/// CRC-32 (el de PNG y zlib, polinomio 0xEDB88320).
pub fn crc32(partes: &[&[u8]]) -> u32 {
    let mut crc = !0u32;
    for b in partes.iter().flat_map(|p| p.iter()) {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Un PNG de esas filas (cada una sin filtro): `profundidad` bits por muestra y `tipo` de color (0 =
/// grises, 2 = RGB). Las filas van con su byte de filtro (0) adelante.
fn png_de_filas(ancho: u16, alto: u16, profundidad: u8, tipo: u8, filas: &[u8], largo_fila: usize) -> Vec<u8> {
    let trozo = |salida: &mut Vec<u8>, tipo: &[u8; 4], datos: &[u8]| {
        salida.extend_from_slice(&(datos.len() as u32).to_be_bytes());
        salida.extend_from_slice(tipo);
        salida.extend_from_slice(datos);
        salida.extend_from_slice(&crc32(&[tipo, datos]).to_be_bytes());
    };
    let mut crudo = Vec::with_capacity((largo_fila + 1) * usize::from(alto));
    for fila in filas.chunks(largo_fila).take(usize::from(alto)) {
        crudo.push(0);
        crudo.extend_from_slice(fila);
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&u32::from(ancho).to_be_bytes());
    ihdr.extend_from_slice(&u32::from(alto).to_be_bytes());
    ihdr.extend_from_slice(&[profundidad, tipo, 0, 0, 0]);
    let mut salida = b"\x89PNG\r\n\x1a\n".to_vec();
    trozo(&mut salida, b"IHDR", &ihdr);
    trozo(&mut salida, b"IDAT", &compress_to_vec_zlib(&crudo, 6));
    trozo(&mut salida, b"IEND", &[]);
    salida
}

/// La imagen como viajó, en un PNG para guardar (sus píxeles tal cual: 1 bit, grises o RGB). `None` si
/// no se puede abrir.
pub fn png(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<Vec<u8>> {
    Some(match abrir(formato, ancho, alto, datos)? {
        // En un PNG en grises de 1 bit, 1 es blanco y el bit alto va primero: como viajó.
        Pixeles::UnBit(bits) => png_de_filas(ancho, alto, 1, 0, &bits, largo_fila(ancho)),
        Pixeles::Gris(luz) => png_de_filas(ancho, alto, 8, 0, &luz, usize::from(ancho)),
        Pixeles::Color(rgb) => png_de_filas(ancho, alto, 8, 2, &rgb, usize::from(ancho) * 3),
    })
}

/// Los píxeles de una imagen como viajó, de 8 bits por canal: grises (1 canal; en una de 1 bit, 0 o
/// 255) o RGB (3 canales). `None` si no se puede abrir.
pub fn pixeles_8bits(formato: u8, ancho: u16, alto: u16, datos: &[u8]) -> Option<(usize, Vec<u8>)> {
    Some(match abrir(formato, ancho, alto, datos)? {
        Pixeles::UnBit(bits) => {
            let mut luz = Vec::with_capacity(usize::from(ancho) * usize::from(alto));
            for y in 0..usize::from(alto) {
                for x in 0..usize::from(ancho) {
                    luz.push(if bit(&bits, ancho, x, y) { 255 } else { 0 });
                }
            }
            (1, luz)
        }
        Pixeles::Gris(luz) => (1, luz),
        Pixeles::Color(rgb) => (3, rgb),
    })
}

/// Un PNG de 8 bits por canal (1: grises, 3: RGB) con esos píxeles, sin filtro.
pub fn png_8bits(canales: usize, ancho: u16, alto: u16, px: &[u8]) -> Vec<u8> {
    png_de_filas(ancho, alto, 8, if canales == 3 { 2 } else { 0 }, px, usize::from(ancho) * canales)
}

/// ¿Esta versión sabe mostrar ese formato?
pub fn formato_conocido(formato: u8) -> bool {
    matches!(formato, FORMATO_1BIT | FORMATO_JPEG | FORMATO_JPEG_COLOR)
}

/// "512×384".
pub fn medidas(ancho: u16, alto: u16) -> String {
    format!("{ancho}×{alto}")
}

/// Lo que va a medir el marco de una imagen de 1 bit de `bytes` bytes (comprimidos) en esa sala.
/// `responde`: va como respuesta a otro mensaje. (En JPEG: `partes::largos`.)
pub fn largo_de_imagen(s: &SalaLocal, bytes: usize, responde: bool) -> usize {
    largo_de_marco(s, 5 + bytes, responde)
}

/// ¿Lo que el nodo dio por esa tx es la imagen de la entrada? Devuelve sus datos, como viajaron. Igual
/// que con las notas de voz (`audio::comprobar`): tiene que haber ido a la sala en ese tramo, desde la
/// wallet de la entrada, con su marca, abrir con la clave guardada del tramo, y ser una imagen con el
/// formato, las medidas y el largo de la entrada.
pub fn comprobar(recorrido: &Recorrido, e: &Entrada, tx: &EntradaTx) -> Result<Vec<u8>, Falla> {
    let foto = e.imagen.ok_or(Falla::Entrada)?;
    match cuerpo_de_tx(recorrido, e, tx)? {
        Cuerpo::Imagen { formato, ancho, alto, datos }
            if (formato, ancho, alto, datos.len()) == (foto.formato, foto.ancho, foto.alto, foto.bytes as usize) =>
        {
            Ok(datos)
        }
        _ => Err(Falla::Contenido),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL, MUCHO, Otro, billetera, cadena as nodo, esperar};
    use crate::modelo::{Carga, Clase, Foto, ahora};
    use crate::motor::con;
    use crate::vigia::pasada;
    use miniz_oxide::inflate::decompress_to_vec;

    const CARGA: Carga = Carga::Imagen { formato: FORMATO_1BIT, ancho: 96, alto: 64 };
    /// Ruido que se repite igual en cada corrida.
    fn ruido(largo: usize) -> Vec<u8> {
        let mut estado = 0x9e37_79b9_7f4a_7c15u64;
        (0..largo)
            .map(|_| {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                (estado >> 24) as u8
            })
            .collect()
    }
    /// Píxeles RGBA opacos con el gris que dé `f(x, y)`.
    fn grises(ancho: u16, alto: u16, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(usize::from(ancho) * usize::from(alto) * 4);
        for y in 0..usize::from(alto) {
            for x in 0..usize::from(ancho) {
                let g = f(x, y);
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        rgba
    }
    /// Cuántos píxeles claros hay en esas columnas.
    fn claros(bits: &[u8], ancho: u16, alto: u16, columnas: std::ops::Range<usize>) -> usize {
        (0..usize::from(alto)).map(|y| columnas.clone().filter(|x| bit(bits, ancho, *x, y)).count()).sum()
    }
    /// Una foto de mentira: un degradé de izquierda a derecha con un disco oscuro y un marco claro.
    fn foto_de_prueba(ancho: u16, alto: u16) -> Vec<u8> {
        let (w, h) = (usize::from(ancho), usize::from(alto));
        grises(ancho, alto, |x, y| {
            let (dx, dy) = (x as i64 - w as i64 / 2, y as i64 - h as i64 / 2);
            if x < 4 || y < 4 || x + 4 >= w || y + 4 >= h {
                255
            } else if dx * dx + dy * dy < (h as i64 / 4).pow(2) {
                20
            } else {
                (x * 255 / w.max(2)) as u8
            }
        })
    }
    /// Los datos de una imagen de prueba de 96 × 64 (cada `variante` da otra).
    fn datos_de(variante: u8) -> Vec<u8> {
        comprimir(&a_bits(&grises(96, 64, |x, y| ((x * 2 + y * usize::from(variante)) % 256) as u8), 96, 64))
    }
    /// La última imagen del historial de esa sala.
    fn imagen_de(id: u64) -> Entrada {
        con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.clase == Clase::Imagen).cloned()).unwrap()
    }
    /// Lo que un nodo honesto da por esa tx.
    fn del_nodo(hash: &str) -> EntradaTx {
        let c = nodo(ANVIL);
        let t = c.txs.iter().find(|t| t.hash == hash).unwrap();
        (Some(t.para), t.de, t.datos.clone())
    }
    fn marca_de(hash: &str) -> String {
        hex::encode(&del_nodo(hash).2[..8])
    }
    /// Lo que hay en un PNG de los que arma `png` (sin filtros): ancho, alto, tipo de color y las muestras.
    fn png_rgb(png: &[u8]) -> (u32, u32, u8, Vec<u8>) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let (mut i, mut ihdr, mut idat) = (8, vec![], vec![]);
        while i < png.len() {
            let largo = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
            let (tipo, datos) = (&png[i + 4..i + 8], &png[i + 8..i + 8 + largo]);
            assert_eq!(u32::from_be_bytes(png[i + 8 + largo..i + 12 + largo].try_into().unwrap()), crc32(&[tipo, datos]), "CRC");
            match tipo {
                b"IHDR" => ihdr = datos.to_vec(),
                b"IDAT" => idat.extend_from_slice(datos),
                _ => {}
            }
            i += 12 + largo;
        }
        let (w, h) = (u32::from_be_bytes(ihdr[..4].try_into().unwrap()), u32::from_be_bytes(ihdr[4..8].try_into().unwrap()));
        let crudo = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).unwrap();
        let fila = crudo.len() / h as usize;
        assert!(crudo.chunks(fila).all(|f| f[0] == 0), "sin filtro");
        (w, h, ihdr[9], crudo.chunks(fila).flat_map(|f| f[1..].to_vec()).collect())
    }
    #[test]
    fn reducir_a_512() {
        // Lo que ya entra queda igual: no se agranda.
        for medidas in [(1, 1), (100, 50), (512, 512), (512, 1), (3, 511)] {
            assert_eq!(reducir(medidas.0, medidas.1), (medidas.0 as u16, medidas.1 as u16));
        }
        // Lo demás entra en 512 × 512 con la misma proporción.
        assert_eq!(reducir(1024, 768), (512, 384));
        assert_eq!(reducir(4000, 3000), (512, 384));
        assert_eq!(reducir(3000, 4000), (384, 512));
        assert_eq!(reducir(513, 512), (512, 511));
        assert_eq!(reducir(600, 600), (512, 512));
        assert_eq!(reducir(1920, 1080), (512, 288));
        assert_eq!(reducir(1170, 2532), (237, 512));
        // Ningún lado baja de 1, por más alargada que sea; ni con medidas que no existen.
        assert_eq!(reducir(10_000, 1), (512, 1));
        assert_eq!(reducir(1, 10_000), (1, 512));
        assert_eq!(reducir(0, 0), (1, 1));
        assert_eq!(reducir(0, 2000), (1, 512));
        assert_eq!(reducir(u32::MAX, u32::MAX), (512, 512));
        assert_eq!(reducir(u32::MAX, 1), (512, 1));
        assert_eq!(reducir(u32::MAX, u32::MAX / 2), (512, 256));
    }
    #[test]
    fn filas_de_bits() {
        assert_eq!((largo_bits(1, 1), largo_bits(8, 1), largo_bits(9, 2), largo_bits(512, 512)), (1, 1, 4, 32_768));
        assert_eq!(medidas(512, 384), "512×384");
        // 10 × 2, sin grises: cada fila ocupa 2 bytes, el bit alto primero, 1 = claro; lo que sobra queda en 0.
        let rgba = grises(10, 2, |x, y| if (x + y) % 2 == 0 { 255 } else { 0 });
        let bits = a_bits(&rgba, 10, 2);
        assert_eq!(bits, [0b1010_1010, 0b1000_0000, 0b0101_0101, 0b0100_0000]);
        assert!(bit(&bits, 10, 0, 0) && !bit(&bits, 10, 1, 0) && bit(&bits, 10, 8, 0) && bit(&bits, 10, 9, 1));
        // Fuera de la imagen no hay nada.
        assert!(!bit(&bits, 10, 0, 2) && !bit(&bits, 10, 3, 99));
        // Un píxel: la luminancia pesa más el verde que el rojo, y el rojo más que el azul.
        let uno = |r, g, b, a| a_bits(&[r, g, b, a], 1, 1)[0] == 0x80;
        assert!(uno(255, 255, 255, 255) && !uno(0, 0, 0, 255));
        assert!(uno(0, 255, 0, 255) && !uno(255, 0, 0, 255) && !uno(0, 0, 255, 255));
        assert!(uno(127, 255, 0, 255) && !uno(255, 0, 255, 255));
        // Lo transparente va sobre blanco.
        assert!(uno(0, 0, 0, 0) && uno(0, 0, 0, 100) && !uno(0, 0, 0, 200));
        // Si faltan píxeles, lo que falta es blanco (y no revienta).
        assert_eq!(a_bits(&[0, 0, 0, 255], 2, 2), [0b0100_0000, 0b1100_0000]);
        assert_eq!(a_bits(&[], 8, 1), [0xff]);
    }
    #[test]
    fn tramado() {
        let (ancho, alto) = (64u16, 64u16);
        let total = usize::from(ancho) * usize::from(alto);
        let de = |gris: u8| a_bits(&grises(ancho, alto, |_, _| gris), ancho, alto);
        // Blanco y negro lisos quedan lisos.
        assert_eq!(claros(&de(255), ancho, alto, 0..64), total);
        assert_eq!(claros(&de(0), ancho, alto, 0..64), 0);
        // Un gris medio queda cerca de mitad y mitad, sin manchas: en cada franja hay de los dos.
        let medio = de(128);
        let n = claros(&medio, ancho, alto, 0..64);
        assert!((total * 2 / 5..=total * 3 / 5).contains(&n), "{n} de {total}");
        for franja in 0..8 {
            let n = claros(&medio, ancho, alto, franja * 8..franja * 8 + 8);
            assert!((100..=412).contains(&n), "franja {franja}: {n}");
        }
        // Más gris claro, más píxeles claros.
        let escala: Vec<usize> = [0u8, 40, 80, 128, 170, 210, 255].iter().map(|g| claros(&de(*g), ancho, alto, 0..64)).collect();
        assert!(escala.windows(2).all(|p| p[0] < p[1]), "{escala:?}");
        // Un degradé de oscuro a claro: cada cuarto tiene más claros que el anterior.
        let (ancho, alto) = (256u16, 32u16);
        let bits = a_bits(&grises(ancho, alto, |x, _| x as u8), ancho, alto);
        let cuartos: Vec<usize> = (0..4).map(|c| claros(&bits, ancho, alto, c * 64..c * 64 + 64)).collect();
        assert!(cuartos.windows(2).all(|p| p[0] < p[1]), "{cuartos:?}");
        assert!(cuartos[0] < 64 * 32 / 4 && cuartos[3] > 64 * 32 * 3 / 4, "{cuartos:?}");
        // Los bits de relleno de cada fila quedan en 0 aunque la imagen sea toda clara.
        assert_eq!(a_bits(&grises(3, 2, |_, _| 255), 3, 2), [0b1110_0000, 0b1110_0000]);
    }
    #[test]
    fn comprimir_y_volver() {
        // Una foto tramada, lo liso, lo más chico y lo que no se comprime.
        let foto = a_bits(&foto_de_prueba(512, 384), 512, 384);
        let lisa = vec![0xff; largo_bits(512, 512)];
        let ruidosa = ruido(largo_bits(512, 512));
        for (bits, ancho, alto) in [(&foto, 512u16, 384u16), (&lisa, 512, 512), (&ruidosa, 512, 512), (&vec![0x80], 1, 1), (&vec![0xaa, 0x80], 9, 1)] {
            let datos = comprimir(bits);
            assert!(!datos.is_empty() && datos.len() <= MAX_IMAGEN, "{ancho}×{alto}: {}", datos.len());
            assert_eq!(descomprimir(FORMATO_1BIT, ancho, alto, &datos).as_ref(), Some(bits), "{ancho}×{alto}");
        }
        // Lo liso no ocupa casi nada; una foto, bastante menos que sin comprimir.
        assert!(comprimir(&lisa).len() < 100);
        assert!(comprimir(&foto).len() < foto.len());
        // El ruido no se comprime: va guardado, con 5 bytes de más. Lo peor que puede pasar entra igual.
        assert_eq!(comprimir(&ruidosa).len(), 32_768 + 5);
        // Los bloques guardados son DEFLATE de verdad, también cuando hace falta más de uno.
        for largo in [0, 1, 0xffff, 0x10000, 70_000] {
            let bits = ruido(largo);
            let datos = guardado(&bits);
            assert_eq!(datos.len(), largo + 5 * largo.div_ceil(0xffff).max(1));
            assert_eq!(decompress_to_vec(&datos).ok(), Some(bits));
        }
    }
    #[test]
    fn datos_que_no_son_la_imagen() {
        let bits = a_bits(&foto_de_prueba(100, 60), 100, 60);
        let datos = comprimir(&bits);
        assert_eq!(descomprimir(FORMATO_1BIT, 100, 60, &datos), Some(bits.clone()));
        // Otro formato, o medidas que no valen.
        assert_eq!(descomprimir(2, 100, 60, &datos), None);
        assert_eq!(descomprimir(0, 100, 60, &datos), None);
        for (ancho, alto) in [(0, 60), (100, 0), (513, 60), (100, 513), (u16::MAX, u16::MAX)] {
            assert_eq!(descomprimir(FORMATO_1BIT, ancho, alto, &datos), None, "{ancho}×{alto}");
        }
        // Medidas que piden otro largo: de más o de menos, no es esa imagen.
        for (ancho, alto) in [(100, 61), (100, 59), (108, 60), (96, 60), (512, 512), (1, 1)] {
            assert_eq!(descomprimir(FORMATO_1BIT, ancho, alto, &datos), None, "{ancho}×{alto}");
        }
        // Las mismas filas con otro ancho que ocupa los mismos bytes sí abre (97 a 104 px son 13 bytes).
        assert!(descomprimir(FORMATO_1BIT, 104, 60, &datos).is_some());
        // Cortados, vacíos o basura.
        assert_eq!(descomprimir(FORMATO_1BIT, 100, 60, &datos[..datos.len() - 1]), None);
        assert_eq!(descomprimir(FORMATO_1BIT, 100, 60, &datos[..datos.len() / 2]), None);
        assert_eq!(descomprimir(FORMATO_1BIT, 100, 60, &[]), None);
        assert_eq!(descomprimir(FORMATO_1BIT, 100, 60, &ruido(500)), None);
        // Datos más largos que lo que puede viajar.
        assert_eq!(descomprimir(FORMATO_1BIT, 512, 512, &guardado(&vec![0; MAX_IMAGEN])), None);
        // Una bomba: unos pocos bytes que se abren en 20 MB. Nunca se descomprime más que lo que mide la imagen.
        let bomba = compress_to_vec(&vec![0u8; 20_000_000], 10);
        assert!(bomba.len() < MAX_IMAGEN, "{}", bomba.len());
        for (ancho, alto) in [(512, 512), (8, 8), (1, 1)] {
            assert_eq!(descomprimir(FORMATO_1BIT, ancho, alto, &bomba), None);
        }
        // Y un byte de más que el que mide tampoco pasa.
        assert_eq!(descomprimir(FORMATO_1BIT, 8, 8, &comprimir(&[0; 9])), None);
        assert_eq!(descomprimir(FORMATO_1BIT, 8, 8, &comprimir(&[0; 7])), None);
        assert!(descomprimir(FORMATO_1BIT, 8, 8, &comprimir(&[0; 8])).is_some());
    }
    #[test]
    fn bmp_de_un_bit() {
        // 10 × 3: cada fila son 2 bytes de la imagen y 4 del BMP.
        let bits = [0b1010_1010, 0b1000_0000, 0xff, 0xc0, 0x00, 0x00];
        let b = bmp(&bits, 10, 3);
        let u32_en = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let u16_en = |i: usize| u16::from_le_bytes(b[i..i + 2].try_into().unwrap());
        assert_eq!(&b[..2], b"BM");
        assert_eq!((u32_en(2) as usize, b.len()), (62 + 12, 62 + 12));
        assert_eq!((u32_en(6), u32_en(10)), (0, 62));
        // Cabecera de 40 bytes: ancho, alto (positivo: de abajo arriba), 1 plano, 1 bit, sin comprimir, 2 colores.
        assert_eq!((u32_en(14), u32_en(18), u32_en(22)), (40, 10, 3));
        assert_eq!((u16_en(26), u16_en(28), u32_en(30), u32_en(34)), (1, 1, 0, 12));
        assert_eq!((u32_en(46), u32_en(50)), (2, 2));
        // La paleta: el 0 es negro y el 1 blanco (sus colores de verdad, con cualquier tema), en azul-verde-rojo.
        assert_eq!(&b[54..62], &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0]);
        // Las filas, de abajo arriba y completadas a 4 bytes.
        assert_eq!(&b[62..], &[0x00, 0x00, 0, 0, 0xff, 0xc0, 0, 0, 0b1010_1010, 0b1000_0000, 0, 0]);
        // Anchos que ya ocupan 4 bytes justos, y el más grande.
        assert_eq!(bmp(&[1, 2, 3, 4], 32, 1)[62..], [1, 2, 3, 4]);
        assert_eq!(bmp(&[1, 2, 3, 4, 5], 33, 1)[62..], [1, 2, 3, 4, 5, 0, 0, 0]);
        assert_eq!(bmp(&vec![0; 32_768], 512, 512).len(), 62 + 32_768);
        // Si faltan bits no revienta: lo que falta queda oscuro.
        assert_eq!(bmp(&[0xff], 8, 2)[62..], [0, 0, 0, 0, 0xff, 0, 0, 0]);
        // La URI lleva ese BMP.
        let u = uri(&bits, 10, 3);
        let base = u.strip_prefix("data:image/bmp;base64,").unwrap();
        assert_eq!(Base64::decode_vec(base).unwrap(), b);
    }
    #[test]
    fn comprobar_la_imagen() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let datos = datos_de(1);
        let tx = ana.manda(CARGA, Some(&datos));
        esperar(pasada(ANVIL));
        let e = imagen_de(id);
        let ficha = Foto { formato: FORMATO_1BIT, ancho: 96, alto: 64, bytes: datos.len() as u32 };
        assert_eq!((e.tx.as_deref(), e.imagen, e.marca.clone(), e.texto.as_str()), (Some(tx.as_str()), Some(ficha), Some(marca_de(&tx)), ""));
        let probar = |e: &Entrada, tx: &EntradaTx| con(|m| comprobar(&m.ver(id).unwrap().recorrido, e, tx));
        let bien = del_nodo(&tx);
        assert_eq!(probar(&e, &bien), Ok(datos.clone()));
        assert_eq!(probar(&Entrada { marca: e.marca.as_ref().map(|m| m.to_uppercase()), ..e.clone() }, &bien), Ok(datos.clone()));

        // Otra dirección de destino (o ninguna), u otra wallet.
        assert_eq!(probar(&e, &(Some([9; 20]), bien.1, bien.2.clone())), Err(Falla::Destino));
        assert_eq!(probar(&e, &(None, bien.1, bien.2.clone())), Err(Falla::Destino));
        assert_eq!(probar(&e, &(bien.0, [9; 20], bien.2.clone())), Err(Falla::Remitente));
        // La misma imagen mandada por ceci, bajo su marca: no es la de ana.
        let mut ceci = Otro { m: crate::modelo::Modelo::default(), id: 0 };
        ceci.id = ceci.m.agregar("sala", crate::modelo::leer_invitacion(&ana.invitacion()).unwrap(), billetera(3)).unwrap();
        let de_ceci = ceci.manda(CARGA, Some(&datos));
        let con_su_marca = Entrada { marca: Some(marca_de(&de_ceci)), bloque: Some(102), ..e.clone() };
        assert_eq!(probar(&con_su_marca, &del_nodo(&de_ceci)), Err(Falla::Remitente));
        assert_eq!(probar(&Entrada { wallet: Some(billetera(3).0.direccion), ..con_su_marca.clone() }, &del_nodo(&de_ceci)), Ok(datos.clone()));
        // Otra marca: la entrada dice otra, o el nodo da otra imagen de la misma persona.
        assert_eq!(probar(&Entrada { marca: Some("00".repeat(8)), ..e.clone() }, &bien), Err(Falla::Marca));
        let otra = ana.manda(CARGA, Some(&datos_de(2)));
        assert_eq!(probar(&e, &del_nodo(&otra)), Err(Falla::Marca));
        assert_eq!(probar(&e, &(bien.0, bien.1, bien.2[..7].to_vec())), Err(Falla::Marca));
        // Otro formato, otras medidas u otro largo que los de la entrada.
        for cambiada in [
            Foto { formato: 2, ..ficha },
            Foto { ancho: 95, ..ficha },
            Foto { alto: 65, ..ficha },
            Foto { bytes: ficha.bytes + 1, ..ficha },
        ] {
            assert_eq!(probar(&Entrada { imagen: Some(cambiada), ..e.clone() }, &bien), Err(Falla::Contenido));
        }
        // Un marco de texto o una nota de voz bajo la misma marca.
        let texto = ana.dice("hola");
        assert_eq!(probar(&Entrada { marca: Some(marca_de(&texto)), ..e.clone() }, &del_nodo(&texto)), Err(Falla::Contenido));
        let nota = ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&datos));
        assert_eq!(probar(&Entrada { marca: Some(marca_de(&nota)), ..e.clone() }, &del_nodo(&nota)), Err(Falla::Contenido));
        // Y al revés: la imagen no pasa por nota de voz.
        let como_nota = Entrada { audio: Some(crate::modelo::NotaVoz { codec: 1, ds: 30, bytes: datos.len() as u32 }), ..e.clone() };
        assert_eq!(con(|m| crate::adjunto::comprobar_nota(&m.ver(id).unwrap().recorrido, &como_nota, &bien)), Err(Falla::Contenido));
        // Un byte cambiado después de la marca, el marco cortado, o un bloque de antes del tramo.
        let mut tocado = bien.clone();
        tocado.2[100] ^= 1;
        assert_eq!(probar(&e, &tocado), Err(Falla::Contenido));
        assert_eq!(probar(&e, &(bien.0, bien.1, bien.2[..200].to_vec())), Err(Falla::Contenido));
        assert_eq!(probar(&Entrada { bloque: Some(50), ..e.clone() }, &bien), Err(Falla::Contenido));
        // A la entrada le falta algo, o su tramo no está.
        for incompleta in [
            Entrada { imagen: None, ..e.clone() },
            Entrada { wallet: None, ..e.clone() },
            Entrada { marca: None, ..e.clone() },
            Entrada { bloque: None, ..e.clone() },
            Entrada { tramo: 7, ..e.clone() },
        ] {
            assert_eq!(probar(&incompleta, &bien), Err(Falla::Entrada));
        }
        banco::cerrar();
    }
    #[test]
    fn largo_del_marco() {
        // Lo que se estima es lo que después sale: quien todavía no anunció su llave y quien creó la sala
        // (no la anuncia).
        let (_registro, ajena, _ana) = banco::con_sala_de_otro(ANVIL);
        let propia = con(|m| m.crear_sala("mia", ANVIL, 100, billetera(7))).unwrap();
        nodo(ANVIL).saldos.insert(billetera(7).0.direccion, MUCHO);
        esperar(pasada(ANVIL));
        for id in [ajena, propia] {
            for largo in [1, 22, 23, 700, 9_000, 32_773, MAX_IMAGEN] {
                let datos = vec![7; largo];
                let estimado = con(|m| largo_de_imagen(m.ver(id).unwrap(), largo, false));
                let sellado = con(|m| {
                    let envio = m.preparar_envio(id, Carga::Imagen { formato: FORMATO_1BIT, ancho: 512, alto: 512 }, Some(&datos)).unwrap();
                    m.sellar_envio(&envio, Some(&datos), ahora()).unwrap().datos.len()
                });
                assert_eq!(estimado, sellado, "sala {id}, imagen de {largo}");
            }
        }
        // Como respuesta a otro mensaje: 16 bytes más de claro, y lo estimado sigue siendo lo que sale.
        for id in [ajena, propia] {
            let original = banco::confirmar_texto(id, "a esto");
            for largo in [1, 6, 7, 22, 23, 700, 9_000, 32_773, MAX_IMAGEN] {
                let datos = vec![7; largo];
                let estimado = con(|m| largo_de_imagen(m.ver(id).unwrap(), largo, true));
                let sellado = con(|m| {
                    let carga = Carga::Imagen { formato: FORMATO_1BIT, ancho: 512, alto: 512 };
                    let envio = m.preparar_respuesta(id, carga, Some(&datos), Some(&original)).unwrap();
                    m.sellar_envio(&envio, Some(&datos), ahora()).unwrap().datos.len()
                });
                assert_eq!(estimado, sellado, "sala {id}, imagen de {largo} que responde");
            }
        }
        banco::cerrar();
    }
    #[test]
    fn miniaturas_y_png() {
        // El cuadrado del medio, promediado: de 4 × 2 queda el 2 × 2 del centro, tal cual.
        let px = [0u8, 10, 20, 30, 40, 50, 60, 70];
        assert_eq!(recorte(&px, 1, 4, 2), (vec![10, 20, 50, 60], 2));
        // Una alta: el cuadrado del medio de arriba abajo.
        assert_eq!(recorte(&[1, 2, 3, 4, 5, 6], 1, 1, 6), (vec![3], 1));
        // Una grande se achica a MINIATURA, cada píxel el promedio de lo que cubre (acá, dos colores mitad y mitad).
        let (w, h) = (1024u16, 768u16);
        let rgb: Vec<u8> = (0..usize::from(w) * usize::from(h)).flat_map(|i| if (i % 1024) < 512 { [255, 0, 0] } else { [0, 0, 255] }).collect();
        let (m, n) = recorte(&rgb, 3, w, h);
        assert_eq!((n, m.len()), (MINIATURA, usize::from(MINIATURA) * usize::from(MINIATURA) * 3));
        assert_eq!((&m[..3], &m[m.len() - 3..]), (&[255, 0, 0][..], &[0, 0, 255][..]));
        // Las miniaturas de una en grises y una en color son cuadradas; la de 1 bit va entera.
        let gris = crate::jpeg::codificar(&crate::jpeg::pruebas::textura(800, 600), 800, 600, 80);
        let color = crate::jpeg::codificar_color(&crate::jpeg::pruebas::foto_color(600, 800), 600, 800, 80);
        let un_bit = comprimir(&a_bits(&foto_de_prueba(96, 64), 96, 64));
        let medidas_de = |u: String| {
            let b = Base64::decode_vec(u.strip_prefix("data:image/bmp;base64,").unwrap()).unwrap();
            let v = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            (v(18), v(22), u16::from_le_bytes([b[28], b[29]]))
        };
        assert_eq!(medidas_de(miniatura(FORMATO_JPEG, 800, 600, &gris).unwrap()), (384, 384, 8));
        assert_eq!(medidas_de(miniatura(FORMATO_JPEG_COLOR, 600, 800, &color).unwrap()), (384, 384, 24));
        assert_eq!(miniatura(FORMATO_1BIT, 96, 64, &un_bit), uri_de(FORMATO_1BIT, 96, 64, &un_bit));
        assert_eq!((miniatura(FORMATO_JPEG_COLOR, 800, 600, &gris), miniatura(9, 96, 64, &un_bit)), (None, None));
        // El PNG: los píxeles como viajaron. 1 bit (1 = blanco), grises y color.
        let bits = descomprimir(FORMATO_1BIT, 96, 64, &un_bit).unwrap();
        assert_eq!(png_rgb(&png(FORMATO_1BIT, 96, 64, &un_bit).unwrap()), (96, 64, 0, bits));
        assert_eq!(png_rgb(&png(FORMATO_JPEG, 800, 600, &gris).unwrap()), (800, 600, 0, crate::jpeg::decodificar(&gris, 800, 600).unwrap()));
        assert_eq!(png_rgb(&png(FORMATO_JPEG_COLOR, 600, 800, &color).unwrap()), (600, 800, 2, crate::jpeg::decodificar_color(&color, 600, 800).unwrap()));
        assert_eq!(png(FORMATO_JPEG, 800, 601, &gris), None);
        // El CRC de siempre: el del ejemplo de zlib ("123456789").
        assert_eq!(crc32(&[b"1234", b"56789"]), 0xcbf4_3926);
    }
    #[test]
    fn color_en_bmp() {
        // 3 × 2 en color: 24 bits, sin paleta, cada píxel en azul-verde-rojo, filas de abajo arriba y
        // completadas a 4 bytes (9 → 12).
        let rgb = [255, 0, 0, 0, 255, 0, 0, 0, 255, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let b = bmp_color(&rgb, 3, 2);
        let u32_en = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((&b[..2], u32_en(2), u32_en(10), u32_en(18), u32_en(22), u32_en(46)), (&b"BM"[..], 54 + 24, 54, 3, 2, 0));
        assert_eq!(u16::from_le_bytes([b[28], b[29]]), 24);
        assert_eq!(&b[54..], &[3, 2, 1, 6, 5, 4, 9, 8, 7, 0, 0, 0, 0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 0, 0]);
        // Lo que no es un JPEG en color de esas medidas no se muestra; uno en grises tampoco pasa por color.
        let gris = crate::jpeg::codificar(&[128; 64], 8, 8, 90);
        assert_eq!((uri_de(FORMATO_JPEG_COLOR, 8, 8, &gris), uri_de(FORMATO_JPEG_COLOR, 3, 2, &[1, 2, 3])), (None, None));
        assert!(uri_de(FORMATO_JPEG, 8, 8, &gris).is_some());
    }
    #[test]
    fn grises_en_bmp() {
        // 3 × 2: paleta de 256 grises del negro al blanco; filas de abajo arriba, completadas a 4 bytes.
        let b = bmp_gris(&[0, 128, 255, 10, 20, 30], 3, 2);
        let u32_en = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((&b[..2], u32_en(10), u32_en(18), u32_en(22), u32_en(46)), (&b"BM"[..], 1078, 3, 2, 256));
        assert_eq!(u16::from_le_bytes([b[28], b[29]]), 8);
        assert_eq!((&b[54..58], &b[54 + 128 * 4..58 + 128 * 4], &b[54 + 255 * 4..58 + 255 * 4]), (&[0, 0, 0, 0][..], &[128, 128, 128, 0][..], &[255, 255, 255, 0][..]));
        assert_eq!(&b[1078..], &[10, 20, 30, 0, 0, 128, 255, 0]);
        // Lo que no es un JPEG de esas medidas no se muestra.
        assert_eq!(uri_de(FORMATO_JPEG, 3, 2, &[1, 2, 3]), None);
        assert_eq!(uri_de(9, 3, 2, &[1, 2, 3]), None);
    }
}
