//! JPEG en grises (`FORMATO_JPEG`) y en color (`FORMATO_JPEG_COLOR`, desde 5.5): lo arma la app
//! (`codificar`, `codificar_color`) y lo abre la app (`decodificar`, `decodificar_color`), nunca el
//! sistema. Así se ve igual en todos lados, y una imagen armada para dañar no llega al decodificador
//! del sistema.
//!
//! - Codificar: JPEG de línea base (SOF0), 8 bits, con las tablas de cuantización de ejemplo del estándar
//!   (ITU T.81, anexo K), escaladas por `calidad` (1 a 100), y tablas de Huffman hechas para cada imagen
//!   (desde 6.4, como el anexo K.2: se cuentan los símbolos y se arma el código más corto, de hasta 16
//!   bits; un 5 a 10 % menos que con las de ejemplo, y cualquier decodificador las lee). En grises, un
//!   componente con las de luminancia. En color, YCbCr (las fórmulas de JFIF) con el color a la mitad de resolución en
//!   cada sentido (4:2:0: por cada 16 × 16 píxeles, cuatro bloques de luz y uno de cada color), la luz
//!   con las de luminancia y el color con las de crominancia. Escrito acá (unas 250 líneas): el
//!   codificador en Rust que hay (`jpeg-encoder`) trae código bajo la licencia de IJG.
//! - Decodificar: `zune-jpeg` (MIT, Apache-2.0 o Zlib; el que usa el crate `image`), con topes antes de
//!   tocar los píxeles: medidas iguales a las que dice el índice, de a lo sumo `MAX_LADO_ADJUNTO` por
//!   lado y `MAX_PIXELES` en total, línea base, y exactamente un componente (grises) o tres (color).
//!   Cualquier otra cosa: `None`.

use phunes_nucleo::sala5::{MAX_ADJUNTO, MAX_LADO_ADJUNTO};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// Lo más que se decodifica (píxeles): 2048 × 1024. La app manda hasta 1024 de lado.
pub const MAX_PIXELES: usize = 2 * 1024 * 1024;

/// Luminancia, ITU T.81 anexo K.1, en orden natural (filas).
const CUANTIZACION: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, //
    12, 12, 14, 19, 26, 58, 60, 55, //
    14, 13, 16, 24, 40, 57, 69, 56, //
    14, 17, 22, 29, 51, 87, 80, 62, //
    18, 22, 37, 56, 68, 109, 103, 77, //
    24, 35, 55, 64, 81, 104, 113, 92, //
    49, 64, 78, 87, 103, 121, 120, 101, //
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// Crominancia, ITU T.81 anexo K.1, en orden natural (filas).
const CUANTIZACION_COLOR: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, //
    18, 21, 26, 66, 99, 99, 99, 99, //
    24, 26, 56, 99, 99, 99, 99, 99, //
    47, 66, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// Posición natural de cada coeficiente, en el orden en zigzag.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49,
    56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Huffman de luminancia, anexo K.3: cuántos códigos de cada largo (1 a 16) y los símbolos.
const DC_LARGOS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_SIMBOLOS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LARGOS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_SIMBOLOS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91,
    0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a,
    0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53,
    0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79,
    0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9,
    0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2,
    0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

/// Huffman de crominancia, anexo K.3.
const DC_LARGOS_COLOR: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const AC_LARGOS_COLOR: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_SIMBOLOS_COLOR: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14,
    0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17,
    0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a,
    0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78,
    0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3,
    0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
    0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2,
    0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
];

/// Los códigos canónicos de una tabla: símbolo → (código, largo).
fn codigos(largos: &[u8; 16], simbolos: &[u8]) -> [(u16, u8); 256] {
    let mut t = [(0u16, 0u8); 256];
    let (mut codigo, mut k) = (0u16, 0usize);
    for (i, cuantos) in largos.iter().enumerate() {
        for _ in 0..*cuantos {
            t[usize::from(simbolos[k])] = (codigo, i as u8 + 1);
            codigo += 1;
            k += 1;
        }
        codigo <<= 1;
    }
    t
}

/// La tabla de cuantización para esa calidad (orden natural): la del anexo, escalada.
fn tabla(calidad: u8) -> [u8; 64] {
    tabla_de(&CUANTIZACION, calidad)
}

fn tabla_de(base: &[u16; 64], calidad: u8) -> [u8; 64] {
    let q = u32::from(calidad.clamp(1, 100));
    let escala = if q < 50 { 5000 / q } else { 200 - 2 * q };
    base.map(|b| ((u32::from(b) * escala + 50) / 100).clamp(1, 255) as u8)
}

/// Un bloque ya cuantizado: sus coeficientes (orden natural) y de qué componente es (su lugar en el scan).
struct Cuantizado {
    comp: usize,
    coef: [i16; 64],
}

/// Bits a bytes, con un 0 después de cada 0xFF.
struct Bits {
    salida: Vec<u8>,
    acumulado: u32,
    cuantos: u8,
}

impl Bits {
    fn poner(&mut self, valor: u16, largo: u8) {
        if largo == 0 {
            return;
        }
        self.acumulado = (self.acumulado << largo) | (u32::from(valor) & ((1 << largo) - 1));
        self.cuantos += largo;
        while self.cuantos >= 8 {
            let b = (self.acumulado >> (self.cuantos - 8)) as u8;
            self.salida.push(b);
            if b == 0xff {
                self.salida.push(0);
            }
            self.cuantos -= 8;
        }
        self.acumulado &= (1 << self.cuantos) - 1;
    }

    /// Completa el último byte con unos.
    fn cerrar(&mut self) {
        let falta = (8 - self.cuantos % 8) % 8;
        self.poner(0xff, falta);
    }
}

/// Cuántos bits tiene `v` (la categoría de un coeficiente) y esos bits como van (los negativos, menos uno).
fn categoria(v: i32) -> (u8, u16) {
    let largo = (32 - v.unsigned_abs().leading_zeros()) as u8;
    let bits = if v < 0 { (v - 1) as u16 } else { v as u16 };
    (largo, bits)
}

/// cos((2x + 1)uπ/16) · C(u) / 2, para la DCT de 8 × 8.
fn cosenos() -> [[f32; 8]; 8] {
    let mut c = [[0f32; 8]; 8];
    for (u, fila) in c.iter_mut().enumerate() {
        let cu = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        for (x, valor) in fila.iter_mut().enumerate() {
            *valor = cu / 2.0 * ((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0).cos();
        }
    }
    c
}

fn segmento(salida: &mut Vec<u8>, marca: u8, cuerpo: &[u8]) {
    salida.extend_from_slice(&[0xff, marca]);
    salida.extend_from_slice(&((cuerpo.len() + 2) as u16).to_be_bytes());
    salida.extend_from_slice(cuerpo);
}

/// La DCT de un bloque de 8 × 8 (`valores`: las muestras menos 128, por filas), cuantizada con `q` (orden
/// natural).
fn cuantizar(q: &[u8; 64], valores: &[[f32; 8]; 8], cos: &[[f32; 8]; 8]) -> [i16; 64] {
    // DCT por filas y después por columnas.
    let mut filas = [[0f32; 8]; 8];
    for (y, fila) in filas.iter_mut().enumerate() {
        for (u, f) in fila.iter_mut().enumerate() {
            *f = (0..8).map(|x| cos[u][x] * valores[y][x]).sum();
        }
    }
    let mut coef = [0i16; 64];
    for v in 0..8 {
        for u in 0..8 {
            let f: f32 = (0..8).map(|y| cos[v][y] * filas[y][u]).sum();
            coef[v * 8 + u] = (f / f32::from(q[v * 8 + u])).round() as i16;
        }
    }
    coef
}

/// Los símbolos de Huffman de un bloque, en orden, a `f(es_ac, símbolo, bits, cuántos bits)`. `anterior`:
/// el DC del bloque anterior del mismo componente (queda el de este).
fn simbolos(coef: &[i16; 64], anterior: &mut i32, mut f: impl FnMut(bool, u8, u16, u8)) {
    // DC: la diferencia con el bloque anterior del mismo componente.
    let (largo, valor) = categoria(i32::from(coef[0]) - *anterior);
    *anterior = i32::from(coef[0]);
    f(false, largo, valor, largo);
    // AC: (ceros antes, categoría), en zigzag; 0xF0 = 16 ceros, 0x00 = el resto son ceros.
    let mut ceros = 0u8;
    for i in ZIGZAG.iter().skip(1) {
        let v = i32::from(coef[*i]);
        if v == 0 {
            ceros += 1;
            continue;
        }
        while ceros >= 16 {
            f(true, 0xf0, 0, 0);
            ceros -= 16;
        }
        let (largo, valor) = categoria(v);
        f(true, ceros << 4 | largo, valor, largo);
        ceros = 0;
    }
    if ceros > 0 {
        f(true, 0x00, 0, 0);
    }
}

/// La tabla de Huffman más corta para esas frecuencias (símbolo → veces), con códigos de hasta 16 bits y
/// sin el de solo unos: el procedimiento del anexo K.2 de T.81 (el de libjpeg). Devuelve cuántos códigos
/// de cada largo (1 a 16) y los símbolos usados, de los más cortos a los más largos.
fn tabla_optima(frecuencias: &[u32; 256]) -> ([u8; 16], Vec<u8>) {
    // Un símbolo de más (el 256), con frecuencia 1: se lleva el código más largo, que es el de solo unos,
    // y al final se saca.
    let mut frec = [0u64; 257];
    for (f, n) in frec.iter_mut().zip(frecuencias) {
        *f = u64::from(*n);
    }
    frec[256] = 1;
    let mut largo = [0usize; 257];
    let mut siguiente = [usize::MAX; 257];
    loop {
        // Los dos de frecuencia más baja (con empate, el de número más alto primero).
        let menor = |salvo: usize| (0..257).filter(|i| frec[*i] > 0 && *i != salvo).min_by_key(|i| (frec[*i], std::cmp::Reverse(*i)));
        let Some(c1) = menor(usize::MAX) else { break };
        let Some(c2) = menor(c1) else { break };
        frec[c1] += frec[c2];
        frec[c2] = 0;
        // Cada uno de los dos árboles (una lista enlazada) baja un nivel, y el segundo va detrás del primero.
        let mut c = c1;
        largo[c] += 1;
        while siguiente[c] != usize::MAX {
            c = siguiente[c];
            largo[c] += 1;
        }
        siguiente[c] = c2;
        let mut c = c2;
        largo[c] += 1;
        while siguiente[c] != usize::MAX {
            c = siguiente[c];
            largo[c] += 1;
        }
    }
    let mut cuantos = [0usize; 258];
    for l in largo.iter().filter(|l| **l > 0) {
        cuantos[*l] += 1;
    }
    // Lo que pasa de 16 bits se acorta: de a dos códigos de un largo, uno sube al largo anterior y el otro
    // cuelga de uno más corto.
    for l in (17..cuantos.len()).rev() {
        while cuantos[l] > 0 {
            let mut j = l - 2;
            while cuantos[j] == 0 {
                j -= 1;
            }
            cuantos[l] -= 2;
            cuantos[l - 1] += 1;
            cuantos[j + 1] += 2;
            cuantos[j] -= 1;
        }
    }
    // Sin el código del símbolo de más (el más largo).
    let mut l = 16;
    while cuantos[l] == 0 {
        l -= 1;
    }
    cuantos[l] -= 1;
    let mut largos = [0u8; 16];
    for (k, n) in largos.iter_mut().enumerate() {
        *n = cuantos[k + 1] as u8;
    }
    // Los símbolos, del código más corto al más largo: por el largo que tenían antes de acortar y, con el
    // mismo, el más frecuente primero (así, al acortar, el código corto le toca al que más aparece).
    let mut usados: Vec<u8> = (0..256).filter(|s| largo[*s] > 0).map(|s| s as u8).collect();
    usados.sort_by_key(|s| (largo[usize::from(*s)], std::cmp::Reverse(frecuencias[usize::from(*s)]), *s));
    (largos, usados)
}

/// Con qué tablas de Huffman se codifica.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Huffman {
    /// Hechas para la imagen (lo que manda la app).
    Optimas,
    /// Las de ejemplo del anexo K.3 (las de antes de 6.4: para comparar).
    #[cfg_attr(not(test), allow(dead_code))]
    Ejemplo,
}

/// Una tabla de Huffman: cuántos códigos de cada largo y los símbolos.
type Tabla = ([u8; 16], Vec<u8>);

/// Las del anexo K.3 de una clase (0 = luz, 1 = color): (DC, AC).
fn tablas_de_ejemplo(clase: usize) -> (Tabla, Tabla) {
    if clase == 0 {
        ((DC_LARGOS, DC_SIMBOLOS.to_vec()), (AC_LARGOS, AC_SIMBOLOS.to_vec()))
    } else {
        ((DC_LARGOS_COLOR, DC_SIMBOLOS.to_vec()), (AC_LARGOS_COLOR, AC_SIMBOLOS_COLOR.to_vec()))
    }
}

/// Los bloques ya cuantizados, en el orden del scan: una tabla DC y una AC por clase (`clase_de[comp]`;
/// 0 = luz, 1 = color). Con `Huffman::Optimas` cuenta los símbolos y arma las tablas para ellos. Escribe
/// la cabeza y codifica.
fn escribir(w: usize, h: usize, cuantizacion: &[(u8, &[u8; 64])], componentes: &[(u8, u8, u8)], clase_de: &[usize], bloques: &[Cuantizado], huffman_de: Huffman) -> Vec<u8> {
    let clases = clase_de.iter().max().map_or(1, |c| c + 1);
    let tablas: Vec<(Tabla, Tabla)> = match huffman_de {
        Huffman::Ejemplo => (0..clases).map(tablas_de_ejemplo).collect(),
        Huffman::Optimas => {
            let mut frec = vec![([0u32; 256], [0u32; 256]); clases];
            let mut anterior = vec![0i32; componentes.len()];
            for b in bloques {
                let f = &mut frec[clase_de[b.comp]];
                simbolos(&b.coef, &mut anterior[b.comp], |ac, simbolo, _, _| if ac { f.1[usize::from(simbolo)] += 1 } else { f.0[usize::from(simbolo)] += 1 });
            }
            frec.iter().map(|(dc, ac)| (tabla_optima(dc), tabla_optima(ac))).collect()
        }
    };
    let mut huffman = vec![];
    for (c, (dc, ac)) in tablas.iter().enumerate() {
        huffman.push((c as u8, &dc.0, &dc.1[..]));
        huffman.push((0x10 | c as u8, &ac.0, &ac.1[..]));
    }
    let scan: Vec<(u8, u8)> = componentes.iter().zip(clase_de).map(|((id, _, _), c)| (*id, (*c as u8) << 4 | *c as u8)).collect();
    let salida = cabeza(w, h, cuantizacion, componentes, &huffman, &scan);
    let codigos_de: Vec<_> = tablas.iter().map(|(dc, ac)| (codigos(&dc.0, &dc.1), codigos(&ac.0, &ac.1))).collect();
    let mut bits = Bits { salida, acumulado: 0, cuantos: 0 };
    let mut anterior = vec![0i32; componentes.len()];
    for b in bloques {
        let (dc, ac) = &codigos_de[clase_de[b.comp]];
        simbolos(&b.coef, &mut anterior[b.comp], |es_ac, simbolo, valor, largo| {
            let (codigo, n) = if es_ac { ac[usize::from(simbolo)] } else { dc[usize::from(simbolo)] };
            bits.poner(codigo, n);
            bits.poner(valor, largo);
        });
    }
    cerrar(bits)
}

/// SOI, las tablas de cuantización (`(id, tabla)`), el SOF0 con sus componentes (`(id, muestreo, tabla)`),
/// las de Huffman (`(clase e id, largos, símbolos)`) y el SOS (`(id, tablas DC y AC)`).
fn cabeza(w: usize, h: usize, cuantizacion: &[(u8, &[u8; 64])], componentes: &[(u8, u8, u8)], huffman: &[(u8, &[u8; 16], &[u8])], scan: &[(u8, u8)]) -> Vec<u8> {
    let mut salida = Vec::with_capacity(w * h / 4 + 1024);
    salida.extend_from_slice(&[0xff, 0xd8]);
    for (id, q) in cuantizacion {
        let mut dqt = vec![*id];
        dqt.extend(ZIGZAG.iter().map(|i| q[*i]));
        segmento(&mut salida, 0xdb, &dqt);
    }
    let [ah, al] = (h as u16).to_be_bytes();
    let [wh, wl] = (w as u16).to_be_bytes();
    let mut sof = vec![8, ah, al, wh, wl, componentes.len() as u8];
    for (id, muestreo, tabla) in componentes {
        sof.extend_from_slice(&[*id, *muestreo, *tabla]);
    }
    segmento(&mut salida, 0xc0, &sof);
    for (clase, largos, simbolos) in huffman {
        segmento(&mut salida, 0xc4, &[&[*clase][..], &largos[..], simbolos].concat());
    }
    let mut sos = vec![scan.len() as u8];
    for (id, tablas) in scan {
        sos.extend_from_slice(&[*id, *tablas]);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    segmento(&mut salida, 0xda, &sos);
    salida
}

fn cerrar(mut bits: Bits) -> Vec<u8> {
    bits.cerrar();
    let mut salida = bits.salida;
    salida.extend_from_slice(&[0xff, 0xd9]);
    salida
}

/// Un JPEG de línea base en grises de `luz` (un byte por píxel, filas de arriba abajo; lo que falte es
/// blanco) con esas medidas y esa calidad (1 a 100).
pub fn codificar(luz: &[u8], ancho: u16, alto: u16, calidad: u8) -> Vec<u8> {
    codificar_con(luz, ancho, alto, calidad, Huffman::Optimas)
}

fn codificar_con(luz: &[u8], ancho: u16, alto: u16, calidad: u8, huffman: Huffman) -> Vec<u8> {
    let (w, h) = (usize::from(ancho.max(1)), usize::from(alto.max(1)));
    let q = tabla(calidad);
    let cos = cosenos();
    // Los bordes se repiten hasta completar el bloque.
    let pixel = |x: usize, y: usize| f32::from(*luz.get(y.min(h - 1) * w + x.min(w - 1)).unwrap_or(&255)) - 128.0;
    let mut bloques = Vec::with_capacity(w.div_ceil(8) * h.div_ceil(8));
    for by in (0..h).step_by(8) {
        for bx in (0..w).step_by(8) {
            let valores: [[f32; 8]; 8] = std::array::from_fn(|y| std::array::from_fn(|x| pixel(bx + x, by + y)));
            bloques.push(Cuantizado { comp: 0, coef: cuantizar(&q, &valores, &cos) });
        }
    }
    escribir(w, h, &[(0, &q)], &[(1, 0x11, 0)], &[0], &bloques, huffman)
}

/// RGB a YCbCr (JFIF), cada uno ya menos 128: lo que entra en la DCT.
fn ycbcr(r: f32, g: f32, b: f32) -> [f32; 3] {
    [
        0.299 * r + 0.587 * g + 0.114 * b - 128.0,
        -0.168_736 * r - 0.331_264 * g + 0.5 * b,
        0.5 * r - 0.418_688 * g - 0.081_312 * b,
    ]
}

/// Un JPEG de línea base en color de `rgb` (tres bytes por píxel, filas de arriba abajo; lo que falte
/// es blanco) con esas medidas y esa calidad (1 a 100): YCbCr 4:2:0, la luz con las tablas de
/// luminancia y el color con las de crominancia.
pub fn codificar_color(rgb: &[u8], ancho: u16, alto: u16, calidad: u8) -> Vec<u8> {
    codificar_color_con(rgb, ancho, alto, calidad, Huffman::Optimas)
}

fn codificar_color_con(rgb: &[u8], ancho: u16, alto: u16, calidad: u8, huffman: Huffman) -> Vec<u8> {
    let (w, h) = (usize::from(ancho.max(1)), usize::from(alto.max(1)));
    let (ql, qc) = (tabla(calidad), tabla_de(&CUANTIZACION_COLOR, calidad));
    // Los tres planos a resolución completa (los bordes se repiten al leerlos).
    let (mut luz, mut azul, mut rojo) = (Vec::with_capacity(w * h), Vec::with_capacity(w * h), Vec::with_capacity(w * h));
    for i in 0..w * h {
        let p = |k: usize| f32::from(*rgb.get(i * 3 + k).unwrap_or(&255));
        let [y, cb, cr] = ycbcr(p(0), p(1), p(2));
        luz.push(y);
        azul.push(cb);
        rojo.push(cr);
    }
    let planos = [luz, azul, rojo];
    let muestra = |plano: &[f32], x: usize, y: usize| plano[y.min(h - 1) * w + x.min(w - 1)];
    let cos = cosenos();
    let mut bloques = Vec::with_capacity(w.div_ceil(16) * h.div_ceil(16) * 6);
    for my in (0..h).step_by(16) {
        for mx in (0..w).step_by(16) {
            // Cuatro bloques de luz, de izquierda a derecha y de arriba abajo.
            for (dx, dy) in [(0, 0), (8, 0), (0, 8), (8, 8)] {
                let valores = std::array::from_fn(|y| std::array::from_fn(|x| muestra(&planos[0], mx + dx + x, my + dy + y)));
                bloques.push(Cuantizado { comp: 0, coef: cuantizar(&ql, &valores, &cos) });
            }
            // Un bloque de cada color: el promedio de cada 2 × 2.
            for (k, plano) in planos.iter().enumerate().skip(1) {
                let valores = std::array::from_fn(|y| {
                    std::array::from_fn(|x| {
                        let (px, py) = (mx + 2 * x, my + 2 * y);
                        (muestra(plano, px, py) + muestra(plano, px + 1, py) + muestra(plano, px, py + 1) + muestra(plano, px + 1, py + 1)) / 4.0
                    })
                });
                bloques.push(Cuantizado { comp: k, coef: cuantizar(&qc, &valores, &cos) });
            }
        }
    }
    escribir(w, h, &[(0, &ql), (1, &qc)], &[(1, 0x22, 0), (2, 0x11, 1), (3, 0x11, 1)], &[0, 1, 1], &bloques, huffman)
}

/// Los píxeles (grises, un byte cada uno, filas de arriba abajo) de un JPEG que llegó y dice medir
/// `ancho` × `alto`. `None` si no es exactamente eso: otras medidas, más de lo que se acepta, no de
/// línea base, otra cantidad de componentes que uno, o datos que no abren.
pub fn decodificar(datos: &[u8], ancho: u16, alto: u16) -> Option<Vec<u8>> {
    abrir(datos, ancho, alto, 1)
}

/// Lo mismo para uno en color: sus píxeles en RGB (tres bytes cada uno, filas de arriba abajo). Tiene
/// que tener exactamente tres componentes.
pub fn decodificar_color(datos: &[u8], ancho: u16, alto: u16) -> Option<Vec<u8>> {
    abrir(datos, ancho, alto, 3)
}

fn abrir(datos: &[u8], ancho: u16, alto: u16, componentes: u8) -> Option<Vec<u8>> {
    let lado = |l: u16| (1..=MAX_LADO_ADJUNTO).contains(&l);
    let pixeles = usize::from(ancho) * usize::from(alto);
    if datos.len() > MAX_ADJUNTO || !lado(ancho) || !lado(alto) || pixeles > MAX_PIXELES {
        return None;
    }
    let salida = if componentes == 1 { ColorSpace::Luma } else { ColorSpace::RGB };
    let opciones = DecoderOptions::default()
        .set_max_width(usize::from(MAX_LADO_ADJUNTO))
        .set_max_height(usize::from(MAX_LADO_ADJUNTO))
        .set_strict_mode(true)
        .jpeg_set_max_scans(1)
        .jpeg_set_out_colorspace(salida);
    let mut d = JpegDecoder::new_with_options(ZCursor::new(datos), opciones);
    d.decode_headers().ok()?;
    let info = d.info()?;
    // Línea base: zune-jpeg no deja nombrar el tipo de su marca, pero su `Default` es `BaselineDct`.
    let base = info.sof == Default::default() && info.sof.is_sequential_dct();
    let largo = pixeles * usize::from(componentes);
    if (info.width, info.height, info.components) != (ancho, alto, componentes) || !base || d.output_buffer_size()? != largo {
        return None;
    }
    let mut px = vec![0u8; largo];
    d.decode_into(&mut px).ok()?;
    Some(px)
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;

    /// Una foto de mentira con textura: degradé, ondas y ruido.
    pub(crate) fn textura(ancho: u16, alto: u16) -> Vec<u8> {
        let mut estado = 0x9e37_79b9_7f4a_7c15u64;
        let mut luz = Vec::with_capacity(usize::from(ancho) * usize::from(alto));
        for y in 0..usize::from(alto) {
            for x in 0..usize::from(ancho) {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                let onda = ((x as f32 / 9.0).sin() + (y as f32 / 13.0).cos()) * 40.0;
                let v = 60.0 + 120.0 * x as f32 / f32::from(ancho) + onda + (estado % 40) as f32;
                luz.push(v.clamp(0.0, 255.0) as u8);
            }
        }
        luz
    }

    fn diferencia(a: &[u8], b: &[u8]) -> f64 {
        a.iter().zip(b).map(|(x, y)| (f64::from(*x) - f64::from(*y)).abs()).sum::<f64>() / a.len() as f64
    }

    #[test]
    fn tablas_del_estandar() {
        // Los símbolos AC son todos los (ceros, categoría) de línea base, más EOB y 16 ceros, una vez cada uno.
        let mut esperados: Vec<u8> = (0..16u8).flat_map(|r| (1..=10u8).map(move |s| r << 4 | s)).chain([0x00, 0xf0]).collect();
        esperados.sort();
        for (simbolos, largos, dc) in [(&AC_SIMBOLOS, &AC_LARGOS, &DC_LARGOS), (&AC_SIMBOLOS_COLOR, &AC_LARGOS_COLOR, &DC_LARGOS_COLOR)] {
            let mut tiene = simbolos.to_vec();
            tiene.sort();
            assert_eq!(tiene, esperados);
            assert_eq!(largos.iter().map(|n| usize::from(*n)).sum::<usize>(), 162);
            assert_eq!(dc.iter().map(|n| usize::from(*n)).sum::<usize>(), 12);
            // Códigos canónicos que nadie repite ni empieza con otro (un prefijo), y ninguno de solo unos.
            let t = codigos(largos, &simbolos[..]);
            let usados: Vec<(u16, u8)> = simbolos.iter().map(|s| t[usize::from(*s)]).collect();
            for (i, a) in usados.iter().enumerate() {
                assert!(a.1 >= 1 && u32::from(a.0) != (1u32 << a.1) - 1, "{a:?}");
                for b in &usados[i + 1..] {
                    let (corto, largo) = if a.1 <= b.1 { (a, b) } else { (b, a) };
                    assert_ne!(largo.0 >> (largo.1 - corto.1), corto.0, "{a:?} {b:?}");
                }
            }
        }
        // El zigzag recorre los 64 una vez.
        let mut z = ZIGZAG.to_vec();
        z.sort();
        assert_eq!(z, (0..64).collect::<Vec<_>>());
        // Calidad 50 = la tabla tal cual; 100 = todo 1; 1 = topada en 255.
        assert_eq!(tabla(50).map(u16::from), CUANTIZACION);
        assert_eq!(tabla_de(&CUANTIZACION_COLOR, 50).map(u16::from), CUANTIZACION_COLOR);
        assert_eq!((tabla(100), tabla_de(&CUANTIZACION_COLOR, 100)), ([1; 64], [1; 64]));
        assert!(tabla(1).iter().all(|q| *q == 255));
        assert_eq!((categoria(0), categoria(1), categoria(-1), categoria(5), categoria(-5), categoria(1023)), ((0, 0), (1, 1), (1, 0xfffe), (3, 5), (3, 0xfffa), (10, 1023)));
    }

    #[test]
    fn tablas_optimas() {
        // Códigos canónicos válidos (sin prefijos repetidos ni el de solo unos), de 1 a 16 bits, para
        // frecuencias de todo tipo: un solo símbolo, dos, todos, muy desparejas (que pedirían más de 16 bits).
        let mut fib = [0u32; 256];
        let (mut a, mut b) = (1u32, 1u32);
        for f in fib.iter_mut().take(40) {
            *f = a;
            (a, b) = (b, a.saturating_add(b));
        }
        let casos: Vec<[u32; 256]> = vec![
            std::array::from_fn(|i| u32::from(i == 0)),
            std::array::from_fn(|i| u32::from(i < 2) * 5),
            std::array::from_fn(|i| 1 + (i as u32 * 37) % 101),
            fib,
        ];
        for frec in casos {
            let (largos, usados) = tabla_optima(&frec);
            let mut esperados: Vec<u8> = (0..256).filter(|s| frec[*s] > 0).map(|s| s as u8).collect();
            let mut tiene = usados.clone();
            tiene.sort();
            esperados.sort();
            assert_eq!(tiene, esperados);
            assert_eq!(largos.iter().map(|n| usize::from(*n)).sum::<usize>(), usados.len());
            let t = codigos(&largos, &usados);
            let codigos_usados: Vec<(u16, u8)> = usados.iter().map(|s| t[usize::from(*s)]).collect();
            for (i, x) in codigos_usados.iter().enumerate() {
                assert!((1..=16).contains(&x.1) && u32::from(x.0) != (1u32 << x.1) - 1, "{x:?}");
                for y in &codigos_usados[i + 1..] {
                    let (corto, largo) = if x.1 <= y.1 { (x, y) } else { (y, x) };
                    assert_ne!(largo.0 >> (largo.1 - corto.1), corto.0, "{x:?} {y:?}");
                }
            }
            // Lo más frecuente nunca lleva un código más largo que lo menos frecuente.
            for (i, s) in usados.iter().enumerate() {
                for r in &usados[i + 1..] {
                    assert!(frec[usize::from(*s)] >= frec[usize::from(*r)] || t[usize::from(*s)].1 == t[usize::from(*r)].1);
                }
            }
        }
    }

    #[test]
    fn con_tablas_optimas_es_mas_chico() {
        // La misma imagen con las tablas de ejemplo y con las hechas para ella: se ve igual, y ocupa menos.
        let (ancho, alto) = (640u16, 480u16);
        let (luz, rgb) = (textura(ancho, alto), foto_color(ancho, alto));
        for calidad in [40u8, 75, 96] {
            let (antes, ahora) = (codificar_con(&luz, ancho, alto, calidad, Huffman::Ejemplo), codificar(&luz, ancho, alto, calidad));
            assert_eq!(decodificar(&antes, ancho, alto), decodificar(&ahora, ancho, alto), "q{calidad}");
            assert!(ahora.len() * 100 <= antes.len() * 97, "gris q{calidad}: {} → {}", antes.len(), ahora.len());
            let (antes, ahora) = (codificar_color_con(&rgb, ancho, alto, calidad, Huffman::Ejemplo), codificar_color(&rgb, ancho, alto, calidad));
            assert_eq!(decodificar_color(&antes, ancho, alto), decodificar_color(&ahora, ancho, alto), "q{calidad}");
            assert!(ahora.len() * 100 <= antes.len() * 97, "color q{calidad}: {} → {}", antes.len(), ahora.len());
        }
        // Y una imagen chica o lisa nunca sale más grande.
        for (w, h) in [(1u16, 1u16), (8, 8), (17, 9)] {
            assert!(codificar(&textura(w, h), w, h, 80).len() <= codificar_con(&textura(w, h), w, h, 80, Huffman::Ejemplo).len());
        }
        let liso = vec![200u8; 64 * 64 * 3];
        assert!(codificar_color(&liso, 64, 64, 80).len() <= codificar_color_con(&liso, 64, 64, 80, Huffman::Ejemplo).len());
    }

    #[test]
    fn ida_y_vuelta() {
        for (ancho, alto) in [(1, 1), (7, 9), (8, 8), (100, 61), (640, 480)] {
            let luz = textura(ancho, alto);
            let mut antes = usize::MAX;
            for calidad in [95u8, 80, 50, 20, 5] {
                let jpeg = codificar(&luz, ancho, alto, calidad);
                assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
                assert_eq!(&jpeg[jpeg.len() - 2..], &[0xff, 0xd9]);
                let vuelta = decodificar(&jpeg, ancho, alto).unwrap_or_else(|| panic!("{ancho}×{alto} q{calidad}"));
                assert_eq!(vuelta.len(), usize::from(ancho) * usize::from(alto));
                // Más calidad, más parecida y más grande (en una de pocos píxeles manda la cabeza, con sus
                // tablas hechas para ella: ahí no se mide el largo).
                let d = diferencia(&luz, &vuelta);
                assert!(d < f64::from(110 - calidad) / 3.0, "{ancho}×{alto} q{calidad}: {d}");
                assert!(jpeg.len() <= antes || ancho < 16, "{ancho}×{alto} q{calidad}");
                antes = jpeg.len();
            }
        }
        // Lo liso queda liso, exacto.
        let gris = vec![77u8; 64 * 48];
        assert_eq!(decodificar(&codificar(&gris, 64, 48, 90), 64, 48), Some(gris));
        // Lo que falta de `luz` es blanco.
        assert!(decodificar(&codificar(&[], 16, 16, 90), 16, 16).unwrap().iter().all(|p| *p >= 250));
    }

    #[test]
    fn lo_que_no_se_abre() {
        let jpeg = codificar(&textura(120, 80), 120, 80, 70);
        assert!(decodificar(&jpeg, 120, 80).is_some());
        // Otras medidas que las que dice el índice.
        for (ancho, alto) in [(80, 120), (121, 80), (120, 79), (0, 80), (120, 0), (MAX_LADO_ADJUNTO + 1, 80)] {
            assert_eq!(decodificar(&jpeg, ancho, alto), None, "{ancho}×{alto}");
        }
        // Más píxeles que el tope, aunque cada lado entre.
        let grande = codificar(&[], 2048, 1025, 10);
        assert_eq!(decodificar(&grande, 2048, 1025), None);
        assert!(decodificar(&codificar(&[], 2048, 1024, 10), 2048, 1024).is_some());
        // Cortado, vacío, basura.
        assert_eq!(decodificar(&jpeg[..jpeg.len() / 2], 120, 80), None);
        assert_eq!(decodificar(&[], 120, 80), None);
        assert_eq!(decodificar(&[0xff, 0xd8, 0xff, 0xd9], 120, 80), None);
        // Un SOF que dice otras medidas (aunque los datos sean los de antes).
        let mut otro = jpeg.clone();
        let sof = otro.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        otro[sof + 5..sof + 7].copy_from_slice(&60u16.to_be_bytes());
        assert_eq!(decodificar(&otro, 120, 80), None);
        // Progresivo o con más componentes: no.
        let mut progresivo = jpeg.clone();
        progresivo[sof + 1] = 0xc2;
        assert_eq!(decodificar(&progresivo, 120, 80), None);
        let mut color = jpeg.clone();
        color[sof + 9] = 3;
        assert_eq!(decodificar(&color, 120, 80), None);
        // Bytes cambiados al azar en cualquier lado: abre o no, nunca un pánico.
        let mut estado = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..3000 {
            let mut m = jpeg.clone();
            for _ in 0..1 + estado % 6 {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                let i = (estado as usize) % m.len();
                m[i] = (estado >> 32) as u8;
            }
            if estado.is_multiple_of(7) {
                m.truncate((estado >> 8) as usize % m.len());
            }
            if let Some(luz) = decodificar(&m, 120, 80) {
                assert_eq!(luz.len(), 120 * 80);
            }
        }
    }

    /// Una foto de mentira en color (RGB): cielo en degradé, follaje con ruido, una casa de bordes netos.
    pub(crate) fn foto_color(ancho: u16, alto: u16) -> Vec<u8> {
        let (w, h) = (usize::from(ancho), usize::from(alto));
        let luz = textura(ancho, alto);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let l = f32::from(luz[y * w + x]);
                let (fx, fy) = (x as f32 / w.max(1) as f32, y as f32 / h.max(1) as f32);
                let p = if fy < 0.4 {
                    [90.0 + 60.0 * fy + l * 0.2, 140.0 + 40.0 * fy + l * 0.2, 230.0 - l * 0.1]
                } else if (0.6..0.85).contains(&fx) && fy < 0.8 {
                    [200.0, 190.0 - 40.0 * ((y / 6) % 2) as f32, 180.0]
                } else {
                    [l * 0.4, 40.0 + l * 0.7, l * 0.25]
                };
                rgb.extend(p.map(|v| v.clamp(0.0, 255.0) as u8));
            }
        }
        rgb
    }

    /// PSNR (dB) entre dos imágenes del mismo largo.
    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a.iter().zip(b).map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2)).sum::<f64>() / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
    }

    /// Lo que dice el SOF0 de un JPEG: (componentes, muestreo de cada uno).
    fn sof(jpeg: &[u8]) -> (u8, Vec<u8>) {
        let i = jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let n = jpeg[i + 9];
        (n, (0..usize::from(n)).map(|k| jpeg[i + 11 + 3 * k]).collect())
    }

    #[test]
    fn color_ida_y_vuelta() {
        // Medidas impares, más chicas que un bloque, que no llenan un MCU de 16, y la más grande que manda la app.
        for (ancho, alto) in [(1, 1), (2, 2), (7, 9), (16, 16), (17, 33), (100, 61), (640, 480), (1024, 1024)] {
            let rgb = foto_color(ancho, alto);
            let mut antes = usize::MAX;
            for calidad in [95u8, 80, 50, 20] {
                let jpeg = codificar_color(&rgb, ancho, alto, calidad);
                assert_eq!((&jpeg[..2], &jpeg[jpeg.len() - 2..]), (&[0xff, 0xd8][..], &[0xff, 0xd9][..]));
                // Tres componentes: la luz entera (2 × 2) y el color a la mitad (1 × 1).
                assert_eq!(sof(&jpeg), (3, vec![0x22, 0x11, 0x11]));
                let vuelta = decodificar_color(&jpeg, ancho, alto).unwrap_or_else(|| panic!("{ancho}×{alto} q{calidad}"));
                assert_eq!(vuelta.len(), usize::from(ancho) * usize::from(alto) * 3);
                // Más calidad, más parecida y más grande. El color va a la mitad: pierde más que la luz (en
                // una imagen de menos de un bloque, cada 2 × 2 de colores distintos queda en uno: ahí no se mide).
                let d = if ancho < 16 || alto < 16 { f64::INFINITY } else { psnr(&rgb, &vuelta) };
                // (En las chicas pesan más el ruido y los bordes de color; en las de verdad, la calidad.)
                let piso = match (ancho.min(alto) < 64, calidad) {
                    (true, _) => 19.0,
                    (_, 95) => 32.0,
                    (_, 80) => 30.0,
                    (_, 50) => 29.0,
                    _ => 27.0,
                };
                assert!(d > piso, "{ancho}×{alto} q{calidad}: {d:.1} dB");
                assert!(jpeg.len() <= antes || ancho < 16 || alto < 16, "{ancho}×{alto} q{calidad}");
                antes = jpeg.len();
                // En grises no abre: tiene tres componentes.
                assert_eq!(decodificar(&jpeg, ancho, alto), None);
            }
        }
        // Un color liso queda casi igual (el redondeo de YCbCr mueve a lo sumo un par de pasos).
        for color in [[255u8, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [128, 64, 200], [0, 0, 0], [255, 255, 255]] {
            let liso: Vec<u8> = (0..40 * 24).flat_map(|_| color).collect();
            let vuelta = decodificar_color(&codificar_color(&liso, 40, 24, 95), 40, 24).unwrap();
            assert!(vuelta.chunks(3).all(|p| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 3)), "{color:?}: {:?}", &vuelta[..3]);
        }
        // Lo que falta de `rgb` es blanco.
        assert!(decodificar_color(&codificar_color(&[], 16, 16, 90), 16, 16).unwrap().iter().all(|p| *p >= 250));
        // Una imagen gris en color sigue gris: el color no inventa tintes.
        let luz = textura(64, 48);
        let gris: Vec<u8> = luz.iter().flat_map(|l| [*l; 3]).collect();
        let vuelta = decodificar_color(&codificar_color(&gris, 64, 48, 90), 64, 48).unwrap();
        assert!(vuelta.chunks(3).all(|p| p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3));
    }

    #[test]
    fn color_contra_grises() {
        // La misma foto, a la misma medida y calidad: en color ocupa algo más, no el triple (el color va a
        // la mitad de resolución y se cuantiza más).
        let (ancho, alto) = (1024u16, 768u16);
        let rgb = foto_color(ancho, alto);
        let luz: Vec<u8> = rgb.chunks(3).map(|p| ((299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) + 500) / 1000) as u8).collect();
        for calidad in [40u8, 75, 96] {
            let (g, c) = (codificar(&luz, ancho, alto, calidad).len(), codificar_color(&rgb, ancho, alto, calidad).len());
            assert!(c > g && c < g * 2, "q{calidad}: gray {g}, color {c}");
        }
    }

    #[test]
    fn color_que_no_se_abre() {
        let jpeg = codificar_color(&foto_color(120, 80), 120, 80, 70);
        assert!(decodificar_color(&jpeg, 120, 80).is_some());
        // En color no abre uno de un componente, ni otras medidas, ni más de lo que se acepta.
        assert_eq!(decodificar_color(&codificar(&textura(120, 80), 120, 80, 70), 120, 80), None);
        for (ancho, alto) in [(80, 120), (121, 80), (120, 79), (0, 80), (MAX_LADO_ADJUNTO + 1, 80)] {
            assert_eq!(decodificar_color(&jpeg, ancho, alto), None, "{ancho}×{alto}");
        }
        assert_eq!(decodificar_color(&codificar_color(&[], 2048, 1025, 10), 2048, 1025), None);
        assert!(decodificar_color(&codificar_color(&[], 2048, 1024, 10), 2048, 1024).is_some());
        // Progresivo, o con dos o cuatro componentes: no.
        let sof = jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        let mut progresivo = jpeg.clone();
        progresivo[sof + 1] = 0xc2;
        assert_eq!(decodificar_color(&progresivo, 120, 80), None);
        for n in [2u8, 4] {
            let mut otro = jpeg.clone();
            otro[sof + 9] = n;
            assert_eq!(decodificar_color(&otro, 120, 80), None, "{n} componentes");
        }
        // Cortado, vacío, y bytes cambiados al azar: abre o no, nunca un pánico.
        assert_eq!(decodificar_color(&jpeg[..jpeg.len() / 2], 120, 80), None);
        assert_eq!(decodificar_color(&[], 120, 80), None);
        let mut estado = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            let mut m = jpeg.clone();
            for _ in 0..1 + estado % 6 {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                let i = (estado as usize) % m.len();
                m[i] = (estado >> 32) as u8;
            }
            if estado.is_multiple_of(7) {
                m.truncate((estado >> 8) as usize % m.len());
            }
            if let Some(px) = decodificar_color(&m, 120, 80) {
                assert_eq!(px.len(), 120 * 80 * 3);
            }
        }
    }
}
