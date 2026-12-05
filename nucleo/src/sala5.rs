//! Salas (v5): una sala es una lista de tramos. Un tramo = número + lugar (cadena, dirección) + bloque
//! de inicio + secreto. Mudarse o cambiar la clave cierra el tramo `n` y abre el `n+1`.
//!
//! - Solo quien creó la sala (tiene la semilla de control, Ed25519) cambia su estado. Cada tramo lleva
//!   un certificado: su firma sobre (sala, clase, n, cadena, dirección, bloque, huella de la clave).
//! - Los mensajes van a la dirección del tramo; los marcos de control (MUDANZA, CLAVE) a una dirección
//!   de control sin clave, derivada de (sala, cadena, n).
//! - Marco = detector (8) || nonce (24) || XChaCha20-Poly1305, con los datos asociados atados a sala,
//!   tramo, cadena, destino y wallet que manda.
//! - CLAVE: secreto nuevo al azar, envuelto para la llave X25519 de cada wallet que se queda.
//! - Responder: un texto, una nota de voz o una imagen puede llevar los primeros 16 bytes del hash de
//!   la transacción del mensaje al que responde. Lo citado no viaja: cada uno lo busca en su historial.
//! - Zumbido: un marco sin cuerpo, a la dirección de la sala, para llamar la atención. No es un mensaje
//!   (qué hacer con él lo decide quien lo lee).
//! - Acuse de lectura (clase 10, desde 5.7): el cuerpo son los primeros 16 bytes del hash de la tx de un
//!   mensaje (como una respuesta). Dice "leí hasta acá": ese mensaje y todo lo anterior. Tampoco es un
//!   mensaje, y va en el marco más chico.
//! - Texto: hasta `MAX_TEXTO5` bytes, con sus saltos de línea (`limpiar_texto`).
//! - Texto comprimido (clase 12, desde 6.4): el mismo texto en DEFLATE crudo (RFC 1951), que al abrirse
//!   tiene que dar a lo sumo `MAX_TEXTO5` bytes. `sellar` lo usa solo cuando el marco queda más chico
//!   (un escalón de relleno menos, o más): los textos cortos siguen saliendo como TEXTO, byte por byte
//!   igual que antes, y una versión anterior los sigue leyendo; los largos ocupan entre un tercio y la
//!   mitad menos (y cuestan eso menos de gas). Comprimir antes de cifrar deja ver algo de cuánto se
//!   repite el texto en el largo del marco, dentro de los mismos escalones de relleno de siempre.
//! - Canal (desde 6.1): un tramo puede llevar autores, de 1 a `MAX_AUTORES` direcciones en orden. Solo
//!   cuenta el contenido cuya tx manda uno de ellos (`from` lo firma la cadena); lo demás se descarta antes
//!   de descifrar (C2b). Los autores van al final del certificado del tramo y de la invitación (cuenta (1)
//!   || direcciones; una sala no lleva nada, y sus certificados e invitaciones son los de siempre). Cambiar
//!   los autores abre un tramo nuevo en el mismo lugar (clase 3, marco de control AUTORES = 11) con el
//!   secreto derivado en un solo sentido, como la mudanza: los lectores lo siguen sin que nadie les mande
//!   nada. La mudanza conserva los autores. Un canal no cambia la clave (sus lectores nunca mandaron su llave).
//! - De a dos (desde 6.2, `Recorrido::directo`): una sala que nadie creó y que no tiene invitación, entre
//!   dos wallets. Su control, su id y su dirección salen de la cadena y de las dos direcciones (cualquiera
//!   que sepa las dos llega a la dirección); su secreto, del ECDH (secp256k1) de la clave privada de una
//!   con la clave pública de la otra: solo quien tiene una de las dos claves privadas lo arma. Es un
//!   canal con esas dos autoras (C2b), y su control es un hash, no la clave de nadie: ningún marco de
//!   control vale nunca, así que no se muda ni cambia de clave ni de autores. La clave pública de la
//!   otra wallet sale de la firma de cualquier tx suya a esa dirección.
//! - De a dos con FrodoKEM (desde 6.3; las de 6.2, `directo_v1`, siguen leyéndose): el secreto sale del
//!   ECDH y, junto con él, de un secreto de FrodoKEM-976 (`pq`), que no es de curvas elípticas: guardar
//!   hoy lo que está en la cadena no alcanza para leerlo el día que se rompa secp256k1. Se arma con dos
//!   tx a la vista en la dirección de la charla: el primer SALUDO que quede en la cadena (un byte 1 y la
//!   clave pública de FrodoKEM de quien saluda) y la primera RESPUESTA de la otra wallet después de él (un
//!   byte 2 y lo encapsulado para esa clave). La charla empieza en el bloque de la respuesta. Lo de Frodo
//!   de cada lado sale de una semilla al azar de cada dispositivo, nunca de la wallet.
//!
//! ## Adjuntos en varias transacciones (desde 5.4)
//!
//! Una nota de voz de más de `MAX_AUDIO` bytes, o una imagen que no es de 1 bit (`FORMATO_JPEG`, y desde
//! 5.5 `FORMATO_JPEG_COLOR`), va en un ÍNDICE y sus PARTES: un marco por transacción, cada uno un marco
//! de contenido como cualquier otro (mismo detector, claves, datos asociados y relleno), a la dirección
//! de la sala. Lo que entra en un marco con su formato de siempre (AUDIO, IMAGEN de 1 bit) sigue saliendo
//! igual, byte por byte. No es una lista enlazada: ninguna parte nombra a otra tx (el hash cambia si se
//! reenvía con otra comisión), se mandan seguidas sin esperar recibos y una que se pierde no arrastra a
//! las demás.
//!
//! El adjunto se parte en trozos de `TROZO` bytes (el último, lo que quede): el trozo `k` va en el
//! marco número `k`. `marcos` = ⌈total / TROZO⌉ (con `MAX_ADJUNTO` son 17; el tope es `MAX_MARCOS`).
//!
//! ```text
//! INDICE (clase 8; puede llevar respuesta, bit 6)
//!   qué (1)        3 = nota de voz, 6 = imagen (las clases de un marco suelto)
//!   ficha          nota: códec (1) || décimas de segundo (2, be)
//!                  imagen: formato (1) || ancho (2, be) || alto (2, be), cada lado de 1 a MAX_LADO_ADJUNTO
//!   total (4, be)  largo del adjunto: 1 a MAX_ADJUNTO
//!   marcos (1)     ⌈total / TROZO⌉, el índice incluido
//!   hash (32)      SHA-256 del adjunto entero
//!   id (16)        al azar, uno por adjunto
//!   trozo          el trozo 0: min(total, TROZO) bytes
//! PARTE (clase 9; sin respuesta)
//!   id (16) || número (1, de 1 a marcos − 1) || trozo (TROZO bytes; el último, lo que quede)
//! ```
//!
//! Al leer, una parte cuenta solo junto al índice de la MISMA wallet, en el MISMO tramo y con el mismo
//! id (`Llave`): el id no significa nada entre wallets. Las partes pueden llegar en cualquier orden y en
//! cualquier bloque, antes o después del índice (`juntador`). Rearmado, el adjunto tiene que dar su
//! largo y su hash; una parte repetida con otros bytes, o de otro largo, lo deja roto.

use anyhow::{Result, anyhow, bail, ensure};
use chacha20poly1305::{
    Key, XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{X25519_BASEPOINT_BYTES, x25519};
use zeroize::Zeroizing;

use crate::{Wallet, limpiar, pq};

pub const PREFIJO_SALA5: &str = "PHUNES:";
/// Máximo de bytes (UTF-8) de un texto.
pub const MAX_TEXTO5: usize = 16_000;
/// Máximo del nombre que puede llevar un marco (bytes).
pub const MAX_APODO: usize = 32;
/// Máximo de bytes de una nota de voz.
pub const MAX_AUDIO: usize = 60_000;
/// Máximo de bytes de los datos (comprimidos) de una imagen: 512 × 512 de 1 bit son 32 768 sin comprimir.
pub const MAX_IMAGEN: usize = 33_000;
/// Máximo de píxeles por lado de una imagen.
pub const MAX_LADO: u16 = 512;
/// Máximo de wallets en un cambio de clave.
pub const MAX_PLANTEL: usize = 200;
pub const MIN_DATOS: usize = 112;
/// 48 + relleno del marco más grande (nota de voz llena, con llave y apodo de 32; con una respuesta
/// entra en el mismo escalón).
pub const MAX_DATOS: usize = 61_488;
/// audio/webm;codecs=opus
pub const CODEC_OPUS: u8 = 1;
/// audio/mp4
pub const CODEC_MP4: u8 = 2;
/// Imagen de 1 bit por píxel: filas de arriba abajo, cada una completada a un byte, el bit alto
/// primero, 1 = claro; todo comprimido con DEFLATE crudo (RFC 1951).
pub const FORMATO_1BIT: u8 = 1;
/// Imagen en grises: un JPEG de línea base (SOF0), 8 bits, un solo componente. Solo en un ÍNDICE.
pub const FORMATO_JPEG: u8 = 2;
/// Imagen en color (desde 5.5): un JPEG de línea base (SOF0), 8 bits, tres componentes (YCbCr). Solo en
/// un ÍNDICE, como el de grises.
pub const FORMATO_JPEG_COLOR: u8 = 3;
/// Tope de un adjunto en varias transacciones (bytes).
pub const MAX_ADJUNTO: usize = 1_000_000;
/// Tope de marcos de un adjunto: el índice y sus partes.
pub const MAX_MARCOS: usize = 20;
/// Bytes del adjunto en cada marco. Con todo lo que puede ir delante (llave, respuesta, un apodo de
/// `MAX_APODO` y la cabeza del índice), el marco más grande es `MAX_DATOS`.
pub const TROZO: usize = 61_296;
/// Lado máximo de una imagen en varias transacciones (cada lado).
pub const MAX_LADO_ADJUNTO: u16 = 2048;
/// Bytes del id de un adjunto en varias transacciones.
pub const LARGO_ID: usize = 16;
/// Un canal tiene de 1 a `MAX_AUTORES` autores (las wallets que escriben).
pub const MAX_AUTORES: usize = 32;
/// Lo que se dice al intentar escribir en un canal sin ser autor.
pub const ERROR_SOLO_AUTORES: &str = "read-only channel";

// Etiqueta interna: conserva el nombre viejo (hexchat) a propósito; cambiarla cambiaría claves y marcos.
const DOM: &[u8] = b"hexchat/sala/v5";
const VERSION: u8 = 5;
/// La invitación de una sala. La de un canal lleva además, antes del control, la cuenta de autores (1)
/// y sus direcciones (20 cada una).
const LARGO_INVITACION: usize = 1 + 32 + 1 + 4 + 8 + 20 + 8 + 32 + 64 + 4;
/// Tope del texto que se acepta como invitación (una de verdad, con espacios de más, no llega a 500).
const MAX_INVITACION: usize = 4096;
const DETECTOR: usize = 8;
const NONCE: usize = 24;
const TAG: usize = 16;
const LARGO_MUDANZA: usize = 4 + 8 + 20 + 8 + 64;
const LARGO_SOBRE: usize = 32 + TAG;
/// Cuerpo de CLAVE sin los sobres: n, bloque, huella, certificado, efímera, cuenta y firma.
const BASE_CLAVE: usize = 4 + 8 + 16 + 64 + 32 + 1 + 64;
const LARGO_ENTRADA: usize = 20 + LARGO_SOBRE;

const TEXTO: u8 = 1;
const SALIDA: u8 = 2;
const AUDIO: u8 = 3;
const MUDANZA: u8 = 4;
const CLAVE: u8 = 5;
const IMAGEN: u8 = 6;
/// Zumbido: sin cuerpo (`L = 0`) y sin respuesta.
const ZUMBIDO: u8 = 7;
/// El primer marco de un adjunto en varias transacciones (puede llevar respuesta).
const INDICE: u8 = 8;
/// Otro marco de un adjunto en varias transacciones (sin respuesta).
const PARTE: u8 = 9;
/// Acuse de lectura (desde 5.7): el cuerpo es la referencia del mensaje leído (`LARGO_RESPUESTA` bytes,
/// justos), sin respuesta.
const ACUSE: u8 = 10;
/// Control (desde 6.1): los autores de un canal cambian. Cuerpo: n nuevo (4) || bloque (8) || cuenta (1)
/// || autores (20 cada uno, en orden) || certificado del tramo nuevo (64).
const AUTORES: u8 = 11;
/// Un texto en DEFLATE crudo (desde 6.4): como TEXTO (puede llevar respuesta), comprimido.
const TEXTO_Z: u8 = 12;
/// El nivel de DEFLATE de los textos: el más alto de miniz (y el mismo resultado en cada sistema).
const NIVEL_TEXTO: u8 = 10;
/// Lo que va antes de los datos en el cuerpo de IMAGEN: formato, ancho y alto.
const CABEZA_IMAGEN: usize = 1 + 2 + 2;
/// Lo que va antes del trozo en un ÍNDICE de imagen (el más largo): qué, ficha, total, marcos, hash e id.
const CABEZA_INDICE: usize = 1 + CABEZA_IMAGEN + 4 + 1 + 32 + LARGO_ID;
/// Lo que va antes del trozo en una PARTE: id y número.
const CABEZA_PARTE: usize = LARGO_ID + 1;
/// Bit 7 del tipo: el marco lleva la llave X25519 de quien manda.
const LLEVA_LLAVE: u8 = 0x80;
/// Bit 6 del tipo: el marco lleva una respuesta (después de la llave, antes del apodo). Solo en TEXTO,
/// AUDIO, IMAGEN e INDICE.
const LLEVA_RESPUESTA: u8 = 0x40;
/// Bits 4 y 5 del tipo: tienen que ser cero.
const RESERVADOS: u8 = 0x30;
/// Bytes de una respuesta: los primeros del hash de la transacción del mensaje al que se responde.
pub const LARGO_RESPUESTA: usize = 16;

const ERROR_INVITACION: &str = "invite has an error";
const ERROR_ADMIN: &str = "only the room creator can do that";
const ERROR_SELLAR: &str = "could not seal the message";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Lugar {
    pub chain_id: u64,
    #[serde(with = "hex20")]
    pub direccion: [u8; 20],
}

/// Posición (bloque, índice) del marco de control que cerró el tramo.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Fin {
    pub bloque: u64,
    pub indice: u64,
}

impl Fin {
    /// El tramo fue reemplazado por fuera de la cadena: su fin real se encuentra al releer.
    pub const DESCONOCIDO: Fin = Fin { bloque: u64::MAX, indice: u64::MAX };
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tramo {
    pub n: u32,
    /// 0 génesis, 1 mudanza, 2 clave, 3 autores (un canal cambió quiénes escriben).
    pub clase: u8,
    pub lugar: Lugar,
    /// El del certificado: desde acá se lee este tramo (todos los lectores, el mismo bloque).
    pub desde_bloque: u64,
    #[serde(with = "hex32z")]
    pub secreto: Zeroizing<[u8; 32]>,
    #[serde(with = "hex64")]
    pub cert: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fin: Option<Fin>,
    /// Canal (desde 6.1): las únicas wallets cuyo contenido cuenta en este tramo, en orden y sin
    /// repetir; van en el certificado. Vacío = sala (escribe cualquiera). Una mudanza los conserva.
    #[serde(default, with = "hex20_lista", skip_serializing_if = "Vec::is_empty")]
    pub autores: Vec<[u8; 20]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Bloqueo {
    pub n: u32,
    #[serde(with = "hex16")]
    pub huella: [u8; 16],
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Recorrido {
    #[serde(with = "hex16")]
    pub id_sala: [u8; 16],
    #[serde(with = "hex32")]
    pub control_pub: [u8; 32],
    /// Solo en el dispositivo de quien creó la sala.
    #[serde(default, with = "hex32z_opcional", skip_serializing_if = "Option::is_none")]
    pub semilla_control: Option<Zeroizing<[u8; 32]>>,
    /// Ordenados por `n` ascendente. Puede haber huecos (tramos que este cliente nunca tuvo).
    pub tramos: Vec<Tramo>,
    /// La clave cambió y a mi wallet no le llegó: el tramo `n` existe y no lo tengo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bloqueo: Option<Bloqueo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cuerpo {
    Texto(String),
    Salida,
    /// `ds` = duración en décimas de segundo.
    Audio {
        codec: u8,
        ds: u16,
        bytes: Vec<u8>,
    },
    /// `datos` va como llegó: acá no se descomprime. Un `formato` que no se conoce igual se devuelve.
    Imagen {
        formato: u8,
        ancho: u16,
        alto: u16,
        datos: Vec<u8>,
    },
    /// Un zumbido: llama la atención y no lleva nada. No es un mensaje del chat.
    Zumbido,
    /// El primer marco de un adjunto en varias transacciones.
    Indice(Indice),
    /// Otro marco de un adjunto en varias transacciones.
    Parte(Parte),
    /// Un acuse de lectura: la referencia del mensaje leído (los primeros 16 bytes del hash de su tx).
    /// Vale para ese mensaje y todo lo anterior. No es un mensaje del chat.
    Acuse([u8; LARGO_RESPUESTA]),
    /// Una clase de mensaje que esta versión no conoce (13–15).
    Desconocido(u8),
}

/// Qué es un adjunto en varias transacciones, con su ficha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjunto {
    /// `ds` = duración en décimas de segundo.
    Audio { codec: u8, ds: u16 },
    Imagen { formato: u8, ancho: u16, alto: u16 },
}

/// El ÍNDICE de un adjunto en varias transacciones: qué es, su largo, cuántos marcos son, su hash, su
/// id y el trozo 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indice {
    pub adjunto: Adjunto,
    /// El largo del adjunto entero.
    pub total: u32,
    /// Cuántos marcos son, el índice incluido: ⌈total / TROZO⌉.
    pub marcos: u8,
    /// SHA-256 del adjunto entero.
    pub hash: [u8; 32],
    pub id: [u8; LARGO_ID],
    pub trozo: Vec<u8>,
}

/// Una PARTE de un adjunto en varias transacciones: el trozo número `numero` (de 1 a `marcos - 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parte {
    pub id: [u8; LARGO_ID],
    pub numero: u8,
    pub trozo: Vec<u8>,
}

/// En cuántos marcos va un adjunto de `total` bytes (⌈total / TROZO⌉; 0 si no hay nada).
pub fn marcos_de(total: usize) -> usize {
    total.div_ceil(TROZO)
}

/// El trozo número `numero` de un adjunto: `None` si no hay tantos.
pub fn trozo_de(datos: &[u8], numero: usize) -> Option<&[u8]> {
    let desde = numero.checked_mul(TROZO)?;
    (desde < datos.len()).then(|| &datos[desde..datos.len().min(desde + TROZO)])
}

/// El largo que tiene que tener el trozo `numero` de un adjunto de `total` bytes (0 si no existe).
pub fn largo_de_trozo(total: usize, numero: usize) -> usize {
    numero.checked_mul(TROZO).map_or(0, |desde| total.saturating_sub(desde).min(TROZO))
}

fn adjunto_valido(adjunto: &Adjunto) -> bool {
    match adjunto {
        Adjunto::Audio { .. } => true,
        Adjunto::Imagen { ancho, alto, .. } => (1..=MAX_LADO_ADJUNTO).contains(ancho) && (1..=MAX_LADO_ADJUNTO).contains(alto),
    }
}

impl Indice {
    /// El índice de `datos` (el adjunto entero) con ese id.
    pub fn de(adjunto: Adjunto, datos: &[u8], id: [u8; LARGO_ID]) -> Result<Indice> {
        ensure!(!datos.is_empty(), "attachment is empty");
        ensure!(datos.len() <= MAX_ADJUNTO, "attachment is too large");
        ensure!(adjunto_valido(&adjunto), "image is too large");
        let marcos = marcos_de(datos.len());
        let trozo = trozo_de(datos, 0).unwrap_or_default().to_vec();
        Ok(Indice { adjunto, total: datos.len() as u32, marcos: marcos as u8, hash: Sha256::digest(datos).into(), id, trozo })
    }

    /// ¿Está bien formado? (lo mismo al sellar que al leer)
    fn valido(&self) -> bool {
        let total = self.total as usize;
        adjunto_valido(&self.adjunto)
            && (1..=MAX_ADJUNTO).contains(&total)
            && usize::from(self.marcos) == marcos_de(total)
            && usize::from(self.marcos) <= MAX_MARCOS
            && self.trozo.len() == largo_de_trozo(total, 0)
    }

    /// qué || ficha || total || marcos || hash || id || trozo.
    fn cuerpo(&self) -> Vec<u8> {
        let mut c = Vec::with_capacity(CABEZA_INDICE + self.trozo.len());
        match self.adjunto {
            Adjunto::Audio { codec, ds } => {
                c.push(AUDIO);
                c.push(codec);
                c.extend_from_slice(&ds.to_be_bytes());
            }
            Adjunto::Imagen { formato, ancho, alto } => {
                c.push(IMAGEN);
                c.push(formato);
                c.extend_from_slice(&ancho.to_be_bytes());
                c.extend_from_slice(&alto.to_be_bytes());
            }
        }
        c.extend_from_slice(&self.total.to_be_bytes());
        c.push(self.marcos);
        c.extend_from_slice(&self.hash);
        c.extend_from_slice(&self.id);
        c.extend_from_slice(&self.trozo);
        c
    }

    fn leer(cuerpo: &[u8]) -> Option<Indice> {
        let mut c = Cursor(cuerpo);
        let adjunto = match c.u8()? {
            AUDIO => Adjunto::Audio { codec: c.u8()?, ds: u16::from_be_bytes(c.fijo()?) },
            IMAGEN => Adjunto::Imagen { formato: c.u8()?, ancho: u16::from_be_bytes(c.fijo()?), alto: u16::from_be_bytes(c.fijo()?) },
            _ => return None,
        };
        let (total, marcos, hash, id) = (c.be32()?, c.u8()?, c.fijo::<32>()?, c.fijo::<LARGO_ID>()?);
        let indice = Indice { adjunto, total, marcos, hash, id, trozo: c.0.to_vec() };
        indice.valido().then_some(indice)
    }
}

impl Parte {
    /// La parte número `numero` (de 1 a marcos − 1) de `datos` (el adjunto entero) con ese id.
    pub fn de(datos: &[u8], id: [u8; LARGO_ID], numero: u8) -> Result<Parte> {
        ensure!(datos.len() <= MAX_ADJUNTO, "attachment is too large");
        ensure!(numero >= 1, "not a part");
        let trozo = trozo_de(datos, usize::from(numero)).ok_or_else(|| anyhow!("not a part"))?;
        Ok(Parte { id, numero, trozo: trozo.to_vec() })
    }

    fn valida(&self) -> bool {
        (1..MAX_MARCOS).contains(&usize::from(self.numero)) && (1..=TROZO).contains(&self.trozo.len())
    }

    fn cuerpo(&self) -> Vec<u8> {
        [&self.id[..], &[self.numero], &self.trozo].concat()
    }

    fn leer(cuerpo: &[u8]) -> Option<Parte> {
        let mut c = Cursor(cuerpo);
        let (id, numero) = (c.fijo::<LARGO_ID>()?, c.u8()?);
        let parte = Parte { id, numero, trozo: c.0.to_vec() };
        parte.valida().then_some(parte)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hecho {
    Nada,
    /// `responde`: los primeros 16 bytes del hash de la transacción del mensaje al que responde.
    Mensaje { apodo: String, llave: Option<[u8; 32]>, cuerpo: Cuerpo, responde: Option<[u8; LARGO_RESPUESTA]> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Nada,
    Mudanza { apodo: String, a: Lugar },
    Clave { apodo: String, quienes: Vec<[u8; 20]>, adentro: bool },
    /// Los autores de un canal cambiaron (tramo nuevo en el mismo lugar).
    Autores { apodo: String, autores: Vec<[u8; 20]> },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fusion {
    Igual,
    Avanza,
    Vieja,
    Rechazada,
}

/// Un marco listo para mandar: a qué tramo pertenece, a dónde va y sus datos.
pub struct Sellado {
    pub n: u32,
    pub para: Lugar,
    pub datos: Vec<u8>,
}

// ---------- claves y direcciones ----------

fn expandir<const N: usize>(sal: &[u8], ikm: &[u8], info: &[&[u8]]) -> Zeroizing<[u8; N]> {
    let mut k = Zeroizing::new([0u8; N]);
    Hkdf::<Sha256>::new(Some(sal), ikm).expand_multi_info(info, &mut k[..]).expect("HKDF-SHA256 da hasta 8160 bytes");
    k
}

/// Una clave del tramo `n`: `uso` es "/detector", "/mensajes", "/huella" o "/mudanza".
fn derivar<const N: usize>(secreto: &[u8; 32], uso: &[u8], id_sala: &[u8; 16], n: u32) -> Zeroizing<[u8; N]> {
    expandir(DOM, secreto, &[DOM, uso, id_sala, &n.to_be_bytes()])
}

fn huella_de(secreto: &[u8; 32], id_sala: &[u8; 16], n: u32) -> [u8; 16] {
    *derivar(secreto, b"/huella", id_sala, n)
}

/// El secreto del tramo `n_nuevo` después de una mudanza (de un solo sentido).
fn secreto_mudanza(secreto: &[u8; 32], id_sala: &[u8; 16], n_nuevo: u32) -> Zeroizing<[u8; 32]> {
    derivar(secreto, b"/mudanza", id_sala, n_nuevo)
}

/// El secreto del tramo `n_nuevo` después de un cambio de autores (de un solo sentido, como la mudanza:
/// los lectores lo siguen sin que nadie les mande nada).
fn secreto_autores(secreto: &[u8; 32], id_sala: &[u8; 16], n_nuevo: u32) -> Zeroizing<[u8; 32]> {
    derivar(secreto, b"/autores", id_sala, n_nuevo)
}

/// Una lista de autores bien formada: de 1 a `MAX_AUTORES`, en orden ascendente, sin repetir y sin la
/// dirección cero.
fn autores_validos(autores: &[[u8; 20]]) -> bool {
    (1..=MAX_AUTORES).contains(&autores.len())
        && autores.windows(2).all(|par| par[0] < par[1])
        && autores.iter().all(|a| *a != [0u8; 20])
}

/// Ordena y saca los repetidos; error si la lista que queda no sirve para un canal.
pub fn ordenar_autores(autores: &[[u8; 20]]) -> Result<Vec<[u8; 20]>> {
    let mut v = autores.to_vec();
    v.sort_unstable();
    v.dedup();
    ensure!(!v.is_empty(), "a channel needs at least one author");
    ensure!(v.len() <= MAX_AUTORES, "too many authors");
    ensure!(autores_validos(&v), "invalid address");
    Ok(v)
}

fn id_de(control_pub: &[u8; 32]) -> [u8; 16] {
    let h = Sha256::new().chain_update(DOM).chain_update(b"/id").chain_update(control_pub).finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&h[..16]);
    id
}

fn direccion_hash(uso: &[u8], id_sala: &[u8; 16], chain_id: u64, n: u32) -> [u8; 20] {
    use sha3::Keccak256;
    let h = Keccak256::new()
        .chain_update(DOM)
        .chain_update(uso)
        .chain_update(id_sala)
        .chain_update(chain_id.to_be_bytes())
        .chain_update(n.to_be_bytes())
        .finalize();
    let mut d = [0u8; 20];
    d.copy_from_slice(&h[12..]);
    d
}

/// La dirección por defecto del tramo `n` en esa cadena: un hash, nadie tiene su clave.
pub fn dir_sala(id_sala: &[u8; 16], chain_id: u64, n: u32) -> [u8; 20] {
    direccion_hash(b"/direccion", id_sala, chain_id, n)
}

fn dir_control_de(id_sala: &[u8; 16], chain_id: u64, n: u32) -> [u8; 20] {
    direccion_hash(b"/control", id_sala, chain_id, n)
}

/// (x, llave) de una wallet en una sala.
pub fn llave_de(clave_wallet: &[u8; 32], id_sala: &[u8; 16]) -> (Zeroizing<[u8; 32]>, [u8; 32]) {
    let x: Zeroizing<[u8; 32]> = expandir(&[DOM, b"/dh"].concat(), clave_wallet, &[id_sala]);
    let llave = x25519(*x, X25519_BASEPOINT_BYTES);
    (x, llave)
}

/// Rechaza los puntos de orden chico (con ellos el secreto compartido da cero).
pub fn llave_valida(llave: &[u8; 32]) -> bool {
    !iguales(&x25519([0x42; 32], *llave), &[0u8; 32])
}

/// Bloques de 64 hasta 2048 bytes; arriba, Padmé (a lo sumo 3,4 % de más).
pub fn largo_relleno(n: usize) -> usize {
    if n <= 64 {
        return 64;
    }
    let e = n.ilog2();
    let s = e.ilog2() + 1;
    let paso = (1usize << (e - s)).max(64);
    n.div_ceil(paso).saturating_mul(paso)
}

/// Comparación en tiempo constante.
fn iguales(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut d = 0u8;
    for (x, y) in a.iter().zip(b) {
        d |= x ^ y;
    }
    core::hint::black_box(d) == 0
}

fn al_azar<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut b = Zeroizing::new([0u8; N]);
    getrandom::getrandom(&mut b[..]).map_err(|_| anyhow!("no system randomness"))?;
    Ok(b)
}

/// El texto de un mensaje v5, como se sella y como se lee: con sus saltos de línea (`\r\n`, `\r`,
/// U+2028 y U+2029 pasan a `\n`), sin ningún otro carácter de control ni los de dirección de texto
/// (los mismos que saca `crate::limpiar`: van como un espacio), sin espacios al final de cada renglón
/// y con a lo sumo un renglón vacío seguido (tres saltos o más quedan en dos). Nunca alarga el texto.
pub fn limpiar_texto(texto: &str) -> String {
    // Lo que quedó en blanco al final del último renglón escrito.
    fn sin_blancos_al_final(limpio: &mut String) {
        limpio.truncate(limpio.trim_end_matches(|c: char| c != '\n' && c.is_whitespace()).len());
    }
    let mut limpio = String::with_capacity(texto.len());
    let mut letras = texto.chars().peekable();
    while let Some(c) = letras.next() {
        let c = match c {
            '\r' => {
                letras.next_if_eq(&'\n');
                '\n'
            }
            // Los separadores de línea y de párrafo de Unicode también son saltos.
            '\n' | '\u{2028}' | '\u{2029}' => '\n',
            c if c.is_control() => ' ',
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => ' ',
            c => c,
        };
        if c != '\n' {
            limpio.push(c);
            continue;
        }
        // Un renglón que era solo blancos queda vacío, y de los vacíos seguidos queda uno.
        sin_blancos_al_final(&mut limpio);
        if !limpio.ends_with("\n\n") {
            limpio.push('\n');
        }
    }
    sin_blancos_al_final(&mut limpio);
    limpio
}

// ---------- certificados ----------

/// Lo que firma el certificado de un tramo. En un canal, al final, la cuenta de autores y sus
/// direcciones (en una sala no va nada: sus certificados son los de siempre).
#[allow(clippy::too_many_arguments)]
fn descriptor(
    id_sala: &[u8; 16],
    clase: u8,
    n: u32,
    lugar: &Lugar,
    desde_bloque: u64,
    huella: &[u8; 16],
    autores: &[[u8; 20]],
) -> Vec<u8> {
    let mut d = [
        DOM,
        b"/tramo",
        id_sala,
        &[clase],
        &n.to_be_bytes(),
        &lugar.chain_id.to_be_bytes(),
        &lugar.direccion,
        &desde_bloque.to_be_bytes(),
        huella,
    ]
    .concat();
    if !autores.is_empty() {
        d.push(autores.len() as u8);
        for a in autores {
            d.extend_from_slice(a);
        }
    }
    d
}

fn firmar(semilla: &[u8; 32], mensaje: &[u8]) -> [u8; 64] {
    SigningKey::from_bytes(semilla).sign(mensaje).to_bytes()
}

fn verificar(control_pub: &[u8; 32], mensaje: &[u8], firma: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(control_pub).is_ok_and(|p| p.verify_strict(mensaje, &Signature::from_bytes(firma)).is_ok())
}

/// Lo que firma el admin en un marco CLAVE: el tramo en que va, la wallet que lo manda y el cuerpo.
fn firmado_clave(id_sala: &[u8; 16], n: u32, de: &[u8; 20], cuerpo: &[u8]) -> Vec<u8> {
    [DOM, b"/clave", id_sala, &n.to_be_bytes(), de, cuerpo].concat()
}

// ---------- marcos ----------

/// Lee bytes ajenos de a pedazos, sin índices sueltos.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn tomar(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn fijo<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.tomar(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        let [b] = self.fijo()?;
        Some(b)
    }

    fn be32(&mut self) -> Option<u32> {
        self.fijo().map(u32::from_be_bytes)
    }

    fn be64(&mut self) -> Option<u64> {
        self.fijo().map(u64::from_be_bytes)
    }
}

fn asociados(id_sala: &[u8; 16], n: u32, para: &Lugar, de: &[u8; 20]) -> Vec<u8> {
    [DOM, id_sala, &n.to_be_bytes(), &para.chain_id.to_be_bytes(), &para.direccion, de].concat()
}

fn detector(secreto: &[u8; 32], id_sala: &[u8; 16], n: u32, de: &[u8; 20], nonce: &[u8]) -> Hmac<Sha256> {
    Detector::de(secreto, id_sala, n).hmac(de, nonce)
}

/// La clave del detector de un tramo (C3, K2), aparte: para que quien lee descarte sin descifrar lo que
/// no es un marco de ese tramo para el remitente que dice la cadena, antes de hacer algo más caro.
pub struct Detector {
    k: Zeroizing<[u8; 32]>,
}

impl Detector {
    fn de(secreto: &[u8; 32], id_sala: &[u8; 16], n: u32) -> Self {
        Detector { k: derivar(secreto, b"/detector", id_sala, n) }
    }

    fn hmac(&self, de: &[u8; 20], nonce: &[u8]) -> Hmac<Sha256> {
        <Hmac<Sha256> as Mac>::new_from_slice(&self.k[..]).expect("HMAC acepta cualquier largo").chain_update(de).chain_update(nonce)
    }

    /// ¿Los datos tienen el largo de un marco v5 y el detector de este tramo para `de`?
    pub fn detecta(&self, de: &[u8; 20], datos: &[u8]) -> bool {
        if datos.len() < MIN_DATOS || datos.len() > MAX_DATOS {
            return false;
        }
        let mut c = Cursor(datos);
        let (Some(det), Some(nonce)) = (c.tomar(DETECTOR), c.tomar(NONCE)) else {
            return false;
        };
        self.hmac(de, nonce).verify_truncated_left(det).is_ok()
    }
}

/// ¿Esa clase de marco puede llevar una respuesta?
fn admite_respuesta(clase: u8) -> bool {
    matches!(clase, TEXTO | TEXTO_Z | AUDIO | IMAGEN | INDICE)
}

/// Lo que va en el cuerpo de un texto ya limpio (`limpiar_texto`), con `cabeza` bytes de claro antes del
/// cuerpo (tipo, llave, respuesta, apodo y largo): TEXTO tal cual o TEXTO_Z comprimido, lo que dé el
/// marco más chico. Si dan lo mismo, TEXTO (lo lee cualquier versión).
fn cuerpo_de_texto(limpio: &str, cabeza: usize) -> (u8, std::borrow::Cow<'_, [u8]>) {
    let crudo = limpio.as_bytes();
    // Lo que tiene menos de un escalón de relleno no puede bajar de escalón.
    if cabeza + crudo.len() <= 64 {
        return (TEXTO, crudo.into());
    }
    let comprimido = miniz_oxide::deflate::compress_to_vec(crudo, NIVEL_TEXTO);
    if largo_relleno(cabeza + comprimido.len()) < largo_relleno(cabeza + crudo.len()) {
        (TEXTO_Z, comprimido.into())
    } else {
        (TEXTO, crudo.into())
    }
}

/// Lo que mide el marco de ese texto como lo sella `sellar` (ya limpio o no: se limpia acá), con o sin la
/// llave X25519 y la referencia de una respuesta: para decir lo que va a costar antes de mandarlo.
pub fn largo_de_texto(texto: &str, con_llave: bool, responde: bool) -> usize {
    let cabeza = 1 + if con_llave { 32 } else { 0 } + if responde { LARGO_RESPUESTA } else { 0 } + 1 + 3;
    let limpio = limpiar_texto(texto);
    let (_, cuerpo) = cuerpo_de_texto(&limpio, cabeza);
    DETECTOR + NONCE + TAG + largo_relleno(cabeza + cuerpo.len())
}

/// Un texto comprimido (TEXTO_Z) abierto: a lo sumo `MAX_TEXTO5` bytes, o `None` (lo que no abre, o abre
/// en más que eso, no cuenta; nunca se descomprime más que el tope).
fn abrir_texto(comprimido: &[u8]) -> Option<String> {
    let claro = miniz_oxide::inflate::decompress_to_vec_with_limit(comprimido, MAX_TEXTO5).ok()?;
    Some(limpiar_texto(&String::from_utf8_lossy(&claro)))
}

/// tipo || [llave] || [respuesta] || largo del apodo || apodo || L (3 bytes) || cuerpo || ceros hasta el relleno.
fn armar_claro(
    clase: u8,
    llave: Option<&[u8; 32]>,
    responde: Option<&[u8; LARGO_RESPUESTA]>,
    apodo: &str,
    cuerpo: &[&[u8]],
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(apodo.len() <= MAX_APODO, "name is too long");
    ensure!(responde.is_none() || admite_respuesta(clase), "unsupported message");
    let largo = cuerpo.iter().fold(0usize, |suma, p| suma.saturating_add(p.len()));
    ensure!(largo <= MAX_DATOS, "message is too long");
    let total = 1 + llave.map_or(0, |l| l.len()) + responde.map_or(0, |r| r.len()) + 1 + apodo.len() + 3 + largo;
    let relleno = largo_relleno(total);
    ensure!(relleno <= MAX_DATOS - (DETECTOR + NONCE + TAG), "message is too long");
    let mut claro = Zeroizing::new(Vec::with_capacity(relleno));
    claro.push(clase | if llave.is_some() { LLEVA_LLAVE } else { 0 } | if responde.is_some() { LLEVA_RESPUESTA } else { 0 });
    if let Some(l) = llave {
        claro.extend_from_slice(l);
    }
    if let Some(r) = responde {
        claro.extend_from_slice(r);
    }
    claro.push(apodo.len() as u8);
    claro.extend_from_slice(apodo.as_bytes());
    claro.extend_from_slice(&(largo as u32).to_be_bytes()[1..]);
    for p in cuerpo {
        claro.extend_from_slice(p);
    }
    claro.resize(relleno, 0);
    Ok(claro)
}

fn sellar_marco(
    secreto: &[u8; 32],
    id_sala: &[u8; 16],
    n: u32,
    para: &Lugar,
    de: &[u8; 20],
    nonce: &[u8; NONCE],
    claro: &[u8],
) -> Result<Vec<u8>> {
    let k: Zeroizing<[u8; 32]> = derivar(secreto, b"/mensajes", id_sala, n);
    let cifrado = XChaCha20Poly1305::new(Key::from_slice(&k[..]))
        .encrypt(XNonce::from_slice(nonce), Payload { msg: claro, aad: &asociados(id_sala, n, para, de) })
        .map_err(|_| anyhow!(ERROR_SELLAR))?;
    let det = detector(secreto, id_sala, n, de, nonce).finalize().into_bytes();
    let mut datos = Vec::with_capacity(DETECTOR + NONCE + cifrado.len());
    datos.extend_from_slice(&det[..DETECTOR]);
    datos.extend_from_slice(nonce);
    datos.extend_from_slice(&cifrado);
    Ok(datos)
}

/// ¿Los datos tienen el largo de un marco v5 y el detector de este tramo para `de`?
fn detecta(secreto: &[u8; 32], id_sala: &[u8; 16], n: u32, de: &[u8; 20], datos: &[u8]) -> bool {
    Detector::de(secreto, id_sala, n).detecta(de, datos)
}

/// El claro de un marco que ya pasó `detecta`. `None` si no es auténtico para ese destino y esa wallet.
fn descifrar(
    secreto: &[u8; 32],
    id_sala: &[u8; 16],
    n: u32,
    para: &Lugar,
    de: &[u8; 20],
    datos: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    if datos.len() > MAX_DATOS {
        return None;
    }
    let mut c = Cursor(datos);
    c.tomar(DETECTOR)?;
    let nonce = c.tomar(NONCE)?;
    let k: Zeroizing<[u8; 32]> = derivar(secreto, b"/mensajes", id_sala, n);
    XChaCha20Poly1305::new(Key::from_slice(&k[..]))
        .decrypt(XNonce::from_slice(nonce), Payload { msg: c.0, aad: &asociados(id_sala, n, para, de) })
        .ok()
        .map(Zeroizing::new)
}

struct Partes<'a> {
    clase: u8,
    llave: Option<[u8; 32]>,
    responde: Option<[u8; LARGO_RESPUESTA]>,
    apodo: String,
    cuerpo: &'a [u8],
}

/// Separa el claro. `None` si la estructura no cierra, tiene bits reservados o lleva una respuesta en
/// una clase que no la admite.
fn partir(claro: &[u8]) -> Option<Partes<'_>> {
    let mut c = Cursor(claro);
    let tipo = c.u8()?;
    let clase = tipo & 0x0f;
    if tipo & RESERVADOS != 0 || (tipo & LLEVA_RESPUESTA != 0 && !admite_respuesta(clase)) {
        return None;
    }
    let llave = if tipo & LLEVA_LLAVE != 0 { Some(c.fijo::<32>()?) } else { None };
    let responde = if tipo & LLEVA_RESPUESTA != 0 { Some(c.fijo::<LARGO_RESPUESTA>()?) } else { None };
    let largo_apodo = usize::from(c.u8()?);
    if largo_apodo > MAX_APODO {
        return None;
    }
    let apodo = limpiar(&String::from_utf8_lossy(c.tomar(largo_apodo)?));
    let [a, b, d] = c.fijo::<3>()?;
    let cuerpo = c.tomar(usize::from(a) << 16 | usize::from(b) << 8 | usize::from(d))?;
    Some(Partes { clase, llave, responde, apodo, cuerpo })
}

/// Regla C5 para las clases de contenido. `None` = no cuenta.
fn cuerpo_de(clase: u8, cuerpo: &[u8]) -> Option<Cuerpo> {
    match clase {
        TEXTO if cuerpo.len() <= MAX_TEXTO5 => Some(Cuerpo::Texto(limpiar_texto(&String::from_utf8_lossy(cuerpo)))),
        TEXTO_Z if cuerpo.len() <= MAX_TEXTO5 => abrir_texto(cuerpo).map(Cuerpo::Texto),
        SALIDA if cuerpo.is_empty() => Some(Cuerpo::Salida),
        AUDIO if cuerpo.len() <= 3 + MAX_AUDIO => {
            let mut c = Cursor(cuerpo);
            let codec = c.u8()?;
            let ds = u16::from_be_bytes(c.fijo()?);
            if c.0.is_empty() {
                return None;
            }
            Some(Cuerpo::Audio { codec, ds, bytes: c.0.to_vec() })
        }
        IMAGEN if cuerpo.len() <= CABEZA_IMAGEN + MAX_IMAGEN => {
            let mut c = Cursor(cuerpo);
            let formato = c.u8()?;
            let ancho = u16::from_be_bytes(c.fijo()?);
            let alto = u16::from_be_bytes(c.fijo()?);
            if c.0.is_empty() || !lado_valido(ancho) || !lado_valido(alto) {
                return None;
            }
            Some(Cuerpo::Imagen { formato, ancho, alto, datos: c.0.to_vec() })
        }
        ZUMBIDO if cuerpo.is_empty() => Some(Cuerpo::Zumbido),
        INDICE if cuerpo.len() <= CABEZA_INDICE + TROZO => Indice::leer(cuerpo).map(Cuerpo::Indice),
        PARTE if cuerpo.len() <= CABEZA_PARTE + TROZO => Parte::leer(cuerpo).map(Cuerpo::Parte),
        ACUSE => cuerpo.try_into().ok().map(Cuerpo::Acuse),
        // La 11 es de control (AUTORES): en la dirección de la sala no cuenta.
        13..=15 => Some(Cuerpo::Desconocido(clase)),
        _ => None,
    }
}

fn lado_valido(lado: u16) -> bool {
    (1..=MAX_LADO).contains(&lado)
}

fn validar(apodo: &str, cuerpo: &Cuerpo) -> Result<()> {
    ensure!(apodo.len() <= MAX_APODO, "name is too long");
    match cuerpo {
        Cuerpo::Texto(texto) => ensure!(texto.len() <= MAX_TEXTO5, "message is too long"),
        Cuerpo::Salida | Cuerpo::Zumbido | Cuerpo::Acuse(_) => {}
        Cuerpo::Audio { bytes, .. } => {
            ensure!(!bytes.is_empty(), "voice note is empty");
            ensure!(bytes.len() <= MAX_AUDIO, "voice note is too long");
        }
        Cuerpo::Imagen { ancho, alto, datos, .. } => {
            ensure!(!datos.is_empty() && *ancho > 0 && *alto > 0, "image is empty");
            ensure!(datos.len() <= MAX_IMAGEN && *ancho <= MAX_LADO && *alto <= MAX_LADO, "image is too large");
        }
        Cuerpo::Indice(indice) => {
            ensure!(indice.valido(), "attachment is too large");
        }
        Cuerpo::Parte(parte) => ensure!(parte.valida(), "attachment is too large"),
        Cuerpo::Desconocido(_) => bail!("unsupported message"),
    }
    Ok(())
}

// ---------- sobres (CLAVE) ----------

/// La clave que envuelve el secreto del tramo `n_nuevo` para una wallet.
fn clave_sobre(
    dh: &[u8; 32],
    id_sala: &[u8; 16],
    n_nuevo: u32,
    efimera_pub: &[u8; 32],
    llave: &[u8; 32],
    wallet: &[u8; 20],
    huella: &[u8; 16],
) -> Zeroizing<[u8; 32]> {
    expandir(&[DOM, b"/sobre"].concat(), dh, &[id_sala, &n_nuevo.to_be_bytes(), efimera_pub, llave, wallet, huella])
}

/// El cuerpo de un marco CLAVE (con su firma) y cuántos sobres lleva. No ordena ni recorta el plantel;
/// saltea las llaves cuyo secreto compartido da cero.
#[allow(clippy::too_many_arguments)]
fn armar_clave(
    semilla: &[u8; 32],
    id_sala: &[u8; 16],
    tramo: &Tramo,
    de: &[u8; 20],
    desde_bloque: u64,
    efimera: &[u8; 32],
    secreto: &[u8; 32],
    huella: &[u8; 16],
    plantel: &[([u8; 20], [u8; 32])],
) -> Result<(Vec<u8>, usize)> {
    let n_nuevo = tramo.n.checked_add(1).ok_or_else(|| anyhow!("room cannot change again"))?;
    let efimera_pub = x25519(*efimera, X25519_BASEPOINT_BYTES);
    let mut entradas = Vec::with_capacity(plantel.len().min(MAX_PLANTEL + 1).saturating_mul(LARGO_ENTRADA));
    let mut cuenta = 0usize;
    for (wallet, llave) in plantel {
        let dh = Zeroizing::new(x25519(*efimera, *llave));
        if iguales(&dh[..], &[0u8; 32]) {
            continue;
        }
        let k = clave_sobre(&dh, id_sala, n_nuevo, &efimera_pub, llave, wallet, huella);
        let sobre = XChaCha20Poly1305::new(Key::from_slice(&k[..]))
            .encrypt(XNonce::from_slice(&[0u8; NONCE]), Payload { msg: &secreto[..], aad: b"" })
            .map_err(|_| anyhow!(ERROR_SELLAR))?;
        entradas.extend_from_slice(wallet);
        entradas.extend_from_slice(&sobre);
        cuenta += 1;
    }
    let cuenta_u8 = u8::try_from(cuenta).map_err(|_| anyhow!("too many people for one key change"))?;
    let cert = firmar(semilla, &descriptor(id_sala, 2, n_nuevo, &tramo.lugar, desde_bloque, huella, &[]));
    let mut cuerpo =
        [&n_nuevo.to_be_bytes()[..], &desde_bloque.to_be_bytes(), huella, &cert, &efimera_pub, &[cuenta_u8], &entradas]
            .concat();
    let firma = firmar(semilla, &firmado_clave(id_sala, tramo.n, de, &cuerpo));
    cuerpo.extend_from_slice(&firma);
    Ok((cuerpo, cuenta))
}

/// Un marco CLAVE que pasó la regla K5.
struct ClaveLeida {
    n_nuevo: u32,
    desde_bloque: u64,
    huella: [u8; 16],
    cert: [u8; 64],
    efimera_pub: [u8; 32],
    sobres: Vec<([u8; 20], [u8; LARGO_SOBRE])>,
}

/// Lo que trae un marco de control válido.
enum Cambio {
    Mudanza { n_nuevo: u32, lugar: Lugar, desde_bloque: u64, secreto: Zeroizing<[u8; 32]>, cert: [u8; 64] },
    Clave(ClaveLeida),
    Autores { n_nuevo: u32, desde_bloque: u64, autores: Vec<[u8; 20]>, secreto: Zeroizing<[u8; 32]>, cert: [u8; 64] },
}

/// ¿Puede ser el largo (en bytes) de una invitación? La de una sala o la de un canal de 1 a `MAX_AUTORES`.
fn largo_invitacion_valido(largo: usize) -> bool {
    largo == LARGO_INVITACION
        || largo.checked_sub(LARGO_INVITACION + 1).is_some_and(|resto| resto % 20 == 0 && (1..=MAX_AUTORES).contains(&(resto / 20)))
}

/// Cuenta (1) || autores (20 cada uno). `None` si la lista no está bien formada (`autores_validos`).
fn leer_autores(c: &mut Cursor<'_>) -> Option<Vec<[u8; 20]>> {
    let cuenta = usize::from(c.u8()?);
    let mut autores = Vec::with_capacity(cuenta.min(MAX_AUTORES));
    for _ in 0..cuenta.min(MAX_AUTORES + 1) {
        autores.push(c.fijo::<20>()?);
    }
    autores_validos(&autores).then_some(autores)
}

/// El cuerpo del marco AUTORES de ese sucesor.
fn cuerpo_autores(sucesor: &Tramo) -> Vec<u8> {
    let mut cuerpo = Vec::with_capacity(4 + 8 + 1 + 20 * sucesor.autores.len() + 64);
    cuerpo.extend_from_slice(&sucesor.n.to_be_bytes());
    cuerpo.extend_from_slice(&sucesor.desde_bloque.to_be_bytes());
    cuerpo.push(sucesor.autores.len() as u8);
    for a in &sucesor.autores {
        cuerpo.extend_from_slice(a);
    }
    cuerpo.extend_from_slice(&sucesor.cert);
    cuerpo
}

impl Tramo {
    /// Cerrado en una posición conocida: `fin` es `Some` y no es `Fin::DESCONOCIDO`.
    pub fn cerrado(&self) -> bool {
        self.fin.is_some_and(|f| f != Fin::DESCONOCIDO)
    }
}

impl Recorrido {
    /// Sala nueva: semilla de control, id, secreto y certificado del tramo 0 en `dir_sala(chain_id, 0)`.
    pub fn nueva(chain_id: u64, desde_bloque: u64) -> Result<Self> {
        Self::nueva_con(al_azar()?, al_azar()?, chain_id, desde_bloque)
    }

    /// Canal nuevo: como `nueva`, y solo `autores` escriben (de 1 a `MAX_AUTORES`; se ordenan).
    pub fn nueva_canal(chain_id: u64, desde_bloque: u64, autores: &[[u8; 20]]) -> Result<Self> {
        Self::nueva_de(al_azar()?, al_azar()?, chain_id, desde_bloque, ordenar_autores(autores)?)
    }

    pub(crate) fn nueva_con(
        semilla: Zeroizing<[u8; 32]>,
        secreto: Zeroizing<[u8; 32]>,
        chain_id: u64,
        desde_bloque: u64,
    ) -> Result<Self> {
        Self::nueva_de(semilla, secreto, chain_id, desde_bloque, vec![])
    }

    /// `autores` ya ordenados (vacío = sala).
    fn nueva_de(
        semilla: Zeroizing<[u8; 32]>,
        secreto: Zeroizing<[u8; 32]>,
        chain_id: u64,
        desde_bloque: u64,
        autores: Vec<[u8; 20]>,
    ) -> Result<Self> {
        ensure!(chain_id != 0, "invalid chain");
        ensure!(autores.is_empty() || autores_validos(&autores), "invalid address");
        let control_pub = SigningKey::from_bytes(&semilla).verifying_key().to_bytes();
        let id_sala = id_de(&control_pub);
        let lugar = Lugar { chain_id, direccion: dir_sala(&id_sala, chain_id, 0) };
        let desde_bloque = desde_bloque.max(1);
        let huella = huella_de(&secreto, &id_sala, 0);
        let cert = firmar(&semilla, &descriptor(&id_sala, 0, 0, &lugar, desde_bloque, &huella, &autores));
        Ok(Recorrido {
            id_sala,
            control_pub,
            semilla_control: Some(semilla),
            tramos: vec![Tramo { n: 0, clase: 0, lugar, desde_bloque, secreto, cert, fin: None, autores }],
            bloqueo: None,
        })
    }

    /// `PHUNES:` y la invitación en hex (los espacios y las mayúsculas no cuentan). Un solo tramo.
    pub fn de_invitacion(texto: &str) -> Result<Self> {
        ensure!(texto.len() <= MAX_INVITACION, ERROR_INVITACION);
        let mut limpio = Zeroizing::new(String::with_capacity(texto.len()));
        limpio.extend(texto.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_uppercase()));
        if let Some(cuerpo) = limpio.strip_prefix(PREFIJO_SALA5) {
            ensure!(cuerpo.len() % 2 == 0 && largo_invitacion_valido(cuerpo.len() / 2), ERROR_INVITACION);
            let mut b = Zeroizing::new(vec![0u8; cuerpo.len() / 2]);
            hex::decode_to_slice(cuerpo, &mut b[..]).map_err(|_| anyhow!(ERROR_INVITACION))?;
            return Self::de_bytes(&b[..]).ok_or_else(|| anyhow!(ERROR_INVITACION));
        }
        bail!("not a Phunes invite")
    }

    /// Los bytes de una invitación v5 (174 la de una sala; la de un canal, 175 + 20 por autor), con
    /// todas sus comprobaciones.
    fn de_bytes(b: &[u8]) -> Option<Self> {
        if !largo_invitacion_valido(b.len()) {
            return None;
        }
        let (datos, control) = b.split_at_checked(b.len() - 4)?;
        let mut c = Cursor(datos);
        if c.u8()? != VERSION || !iguales(Sha256::digest(datos).get(..4)?, control) {
            return None;
        }
        let control_pub = c.fijo::<32>()?;
        VerifyingKey::from_bytes(&control_pub).ok()?;
        let clase = c.u8()?;
        let n = c.be32()?;
        let lugar = Lugar { chain_id: c.be64()?, direccion: c.fijo()? };
        let desde_bloque = c.be64()?;
        let secreto = Zeroizing::new(c.fijo::<32>()?);
        let cert = c.fijo::<64>()?;
        // Lo último antes del control: en un canal, sus autores; en una sala, nada.
        let autores = if c.0.is_empty() { vec![] } else { leer_autores(&mut c)? };
        if !c.0.is_empty() {
            return None;
        }
        // Un canal no cambia la clave (sus lectores nunca mandaron su llave); un tramo de autores es de canal.
        if clase > 3
            || (clase == 0) != (n == 0)
            || (clase == 2 && !autores.is_empty())
            || (clase == 3 && autores.is_empty())
            || desde_bloque == 0
            || lugar.chain_id == 0
            || lugar.direccion == [0u8; 20]
        {
            return None;
        }
        let id_sala = id_de(&control_pub);
        let huella = huella_de(&secreto, &id_sala, n);
        if !verificar(&control_pub, &descriptor(&id_sala, clase, n, &lugar, desde_bloque, &huella, &autores), &cert) {
            return None;
        }
        Some(Recorrido {
            id_sala,
            control_pub,
            semilla_control: None,
            tramos: vec![Tramo { n, clase, lugar, desde_bloque, secreto, cert, fin: None, autores }],
            bloqueo: None,
        })
    }

    /// La invitación del tramo vivo. `None` con bloqueo.
    pub fn invitacion(&self) -> Option<Zeroizing<String>> {
        self.invitacion_de(self.vivo()?)
    }

    /// La invitación del tramo `t` (índice en `tramos`), sea o no el vivo: con una por cada tramo que
    /// se tiene, en orden, se vuelve a armar la sala en otro lado (`de_invitacion` y después
    /// `fusionar`).
    pub fn invitacion_de(&self, t: usize) -> Option<Zeroizing<String>> {
        // Una charla de a dos no tiene invitación: su secreto es solo de sus dos wallets.
        if self.es_directo() {
            return None;
        }
        let tramo = self.tramos.get(t)?;
        let mut b = Zeroizing::new(Vec::with_capacity(LARGO_INVITACION + 1 + 20 * tramo.autores.len()));
        b.push(VERSION);
        b.extend_from_slice(&self.control_pub);
        b.push(tramo.clase);
        b.extend_from_slice(&tramo.n.to_be_bytes());
        b.extend_from_slice(&tramo.lugar.chain_id.to_be_bytes());
        b.extend_from_slice(&tramo.lugar.direccion);
        b.extend_from_slice(&tramo.desde_bloque.to_be_bytes());
        b.extend_from_slice(&tramo.secreto[..]);
        b.extend_from_slice(&tramo.cert);
        if !tramo.autores.is_empty() {
            b.push(tramo.autores.len() as u8);
            for a in &tramo.autores {
                b.extend_from_slice(a);
            }
        }
        let control = Sha256::digest(&b[..]);
        b.extend_from_slice(&control[..4]);
        let hexa = Zeroizing::new(hex::encode_upper(&b[..]));
        let mut texto = Zeroizing::new(String::with_capacity(PREFIJO_SALA5.len() + hexa.len()));
        texto.push_str(PREFIJO_SALA5);
        texto.push_str(&hexa);
        Some(texto)
    }

    /// Instala la semilla de control (la de un respaldo), solo si es la de esta sala: su clave pública
    /// tiene que ser `control_pub`. Con otra, no cambia nada.
    pub fn poner_semilla(&mut self, semilla: &[u8; 32]) -> Result<()> {
        ensure!(iguales(&SigningKey::from_bytes(semilla).verifying_key().to_bytes(), &self.control_pub), ERROR_ADMIN);
        self.semilla_control = Some(Zeroizing::new(*semilla));
        Ok(())
    }

    /// ¿Este dispositivo tiene la semilla de control?
    pub fn soy_admin(&self) -> bool {
        self.semilla_control.is_some()
    }

    /// ¿Es un canal (el último tramo tiene autores)?
    pub fn es_canal(&self) -> bool {
        !self.autores().is_empty()
    }

    /// Los autores del último tramo (vacío en una sala).
    pub fn autores(&self) -> &[[u8; 20]] {
        self.tramos.last().map_or(&[], |t| &t.autores)
    }

    /// ¿Esa wallet puede escribir en el tramo vivo? En una sala, cualquiera; en un canal, sus autores.
    pub fn puede_escribir(&self, wallet: &[u8; 20]) -> bool {
        self.vivo().and_then(|t| self.tramos.get(t)).is_some_and(|t| t.autores.is_empty() || t.autores.contains(wallet))
    }

    /// Índice del tramo vivo.
    pub fn vivo(&self) -> Option<usize> {
        if self.bloqueo.is_some() {
            return None;
        }
        let ultimo = self.tramos.len().checked_sub(1)?;
        self.tramos.get(ultimo)?.fin.is_none().then_some(ultimo)
    }

    /// Índice del tramo número `n`.
    pub fn tramo_n(&self, n: u32) -> Option<usize> {
        self.tramos.iter().position(|t| t.n == n)
    }

    /// El detector del tramo `t` (el mismo para su dirección y para la de control).
    pub fn detector(&self, t: usize) -> Option<Detector> {
        let tramo = self.tramos.get(t)?;
        Some(Detector::de(&tramo.secreto, &self.id_sala, tramo.n))
    }

    /// La dirección de control del tramo `t`.
    pub fn dir_control(&self, t: usize) -> Option<[u8; 20]> {
        let tramo = self.tramos.get(t)?;
        Some(dir_control_de(&self.id_sala, tramo.lugar.chain_id, tramo.n))
    }

    /// La dirección por defecto del tramo siguiente en esa cadena (para el formulario de mudanza).
    pub fn dir_siguiente(&self, chain_id: u64) -> Option<[u8; 20]> {
        let n = self.tramos.get(self.vivo()?)?.n.checked_add(1)?;
        Some(dir_sala(&self.id_sala, chain_id, n))
    }

    /// ¿La dirección del tramo `t` es un hash sin clave (`dir_sala`)?
    pub fn sin_dueno(&self, t: usize) -> bool {
        let Some(tramo) = self.tramos.get(t) else { return false };
        tramo.lugar.direccion == dir_sala(&self.id_sala, tramo.lugar.chain_id, tramo.n)
    }

    fn tramo_vivo(&self) -> Result<&Tramo> {
        self.vivo().and_then(|t| self.tramos.get(t)).ok_or_else(|| anyhow!("room is not ready to send"))
    }

    /// La semilla de control, si es la de esta sala.
    fn semilla(&self) -> Result<&Zeroizing<[u8; 32]>> {
        match &self.semilla_control {
            Some(s) if SigningKey::from_bytes(s).verifying_key().to_bytes() == self.control_pub => Ok(s),
            _ => bail!(ERROR_ADMIN),
        }
    }

    /// Reglas C1–C5.
    pub fn leer(&self, t: usize, de: &[u8; 20], datos: &[u8], pos: (u64, u64)) -> Hecho {
        let Some(tramo) = self.tramos.get(t) else {
            return Hecho::Nada;
        };
        // C1 y C2.
        if datos.len() < MIN_DATOS || pos.0 < tramo.desde_bloque || tramo.fin.is_some_and(|f| pos >= (f.bloque, f.indice)) {
            return Hecho::Nada;
        }
        // C2b: en un canal solo cuenta lo que manda un autor (la cadena firma `de`). Lo demás ni se mira.
        if !tramo.autores.is_empty() && !tramo.autores.contains(de) {
            return Hecho::Nada;
        }
        // C3.
        if !detecta(&tramo.secreto, &self.id_sala, tramo.n, de, datos) {
            return Hecho::Nada;
        }
        // C4 y C5.
        let Some(claro) = descifrar(&tramo.secreto, &self.id_sala, tramo.n, &tramo.lugar, de, datos) else {
            return Hecho::Nada;
        };
        let Some(partes) = partir(&claro) else {
            return Hecho::Nada;
        };
        match cuerpo_de(partes.clase, partes.cuerpo) {
            Some(cuerpo) => Hecho::Mensaje {
                apodo: partes.apodo,
                llave: partes.llave.filter(llave_valida),
                cuerpo,
                responde: partes.responde,
            },
            None => Hecho::Nada,
        }
    }

    /// Regla K4. Devuelve el secreto del tramo nuevo si la mudanza es válida.
    fn mudanza_valida(
        &self,
        tramo: &Tramo,
        n_nuevo: u32,
        lugar: &Lugar,
        desde_bloque: u64,
        cert: &[u8; 64],
    ) -> Option<Zeroizing<[u8; 32]>> {
        if Some(n_nuevo) != tramo.n.checked_add(1)
            || lugar.chain_id == 0
            || lugar.direccion == [0u8; 20]
            || desde_bloque == 0
            || *lugar == tramo.lugar
        {
            return None;
        }
        let secreto = secreto_mudanza(&tramo.secreto, &self.id_sala, n_nuevo);
        let huella = huella_de(&secreto, &self.id_sala, n_nuevo);
        verificar(&self.control_pub, &descriptor(&self.id_sala, 1, n_nuevo, lugar, desde_bloque, &huella, &tramo.autores), cert)
            .then_some(secreto)
    }

    /// Regla K8 (desde 6.1): un cambio de autores. Solo en un canal, con una lista bien formada y
    /// distinta, en el mismo lugar. Devuelve el cambio, con el secreto del tramo nuevo.
    fn autores_valida(&self, tramo: &Tramo, cuerpo: &[u8]) -> Option<Cambio> {
        if tramo.autores.is_empty() {
            return None;
        }
        let mut c = Cursor(cuerpo);
        let n_nuevo = c.be32()?;
        let desde_bloque = c.be64()?;
        let autores = leer_autores(&mut c)?;
        let cert = c.fijo::<64>()?;
        if !c.0.is_empty() || autores == tramo.autores || Some(n_nuevo) != tramo.n.checked_add(1) || desde_bloque == 0 {
            return None;
        }
        let secreto = secreto_autores(&tramo.secreto, &self.id_sala, n_nuevo);
        let huella = huella_de(&secreto, &self.id_sala, n_nuevo);
        verificar(&self.control_pub, &descriptor(&self.id_sala, 3, n_nuevo, &tramo.lugar, desde_bloque, &huella, &autores), &cert)
            .then_some(Cambio::Autores { n_nuevo, desde_bloque, autores, secreto, cert })
    }

    /// Regla K5.
    fn clave_valida(&self, tramo: &Tramo, de: &[u8; 20], cuerpo: &[u8]) -> Option<ClaveLeida> {
        // Un canal no cambia la clave.
        if !tramo.autores.is_empty() {
            return None;
        }
        let control_pub = self.control_pub;
        let mut c = Cursor(cuerpo);
        let n_nuevo = c.be32()?;
        let desde_bloque = c.be64()?;
        let huella = c.fijo::<16>()?;
        let cert = c.fijo::<64>()?;
        let efimera_pub = c.fijo::<32>()?;
        let cuenta = usize::from(c.u8()?);
        if cuenta == 0 || cuenta > MAX_PLANTEL || cuerpo.len() != BASE_CLAVE + LARGO_ENTRADA * cuenta {
            return None;
        }
        if Some(n_nuevo) != tramo.n.checked_add(1) || desde_bloque == 0 {
            return None;
        }
        let mut sobres: Vec<([u8; 20], [u8; LARGO_SOBRE])> = Vec::with_capacity(cuenta);
        for _ in 0..cuenta {
            let wallet = c.fijo::<20>()?;
            let sobre = c.fijo::<LARGO_SOBRE>()?;
            if sobres.last().is_some_and(|(anterior, _)| *anterior >= wallet) {
                return None;
            }
            sobres.push((wallet, sobre));
        }
        let firma = c.fijo::<64>()?;
        let firmado = cuerpo.get(..cuerpo.len().checked_sub(64)?)?;
        if !c.0.is_empty() || !verificar(&control_pub, &firmado_clave(&self.id_sala, tramo.n, de, firmado), &firma) {
            return None;
        }
        verificar(&control_pub, &descriptor(&self.id_sala, 2, n_nuevo, &tramo.lugar, desde_bloque, &huella, &[]), &cert)
            .then_some(ClaveLeida { n_nuevo, desde_bloque, huella, cert, efimera_pub, sobres })
    }

    /// Abre el sobre de mi wallet. `None` si no hay, no abre o el secreto no da la huella firmada.
    fn abrir_sobre(&self, yo: &Wallet, clave: &ClaveLeida) -> Option<Zeroizing<[u8; 32]>> {
        let (_, sobre) = clave.sobres.iter().find(|(wallet, _)| *wallet == yo.direccion)?;
        let (x, llave) = llave_de(&yo.clave, &self.id_sala);
        let dh = Zeroizing::new(x25519(*x, clave.efimera_pub));
        let k = clave_sobre(&dh, &self.id_sala, clave.n_nuevo, &clave.efimera_pub, &llave, &yo.direccion, &clave.huella);
        let claro = Zeroizing::new(
            XChaCha20Poly1305::new(Key::from_slice(&k[..]))
                .decrypt(XNonce::from_slice(&[0u8; NONCE]), Payload { msg: &sobre[..], aad: b"" })
                .ok()?,
        );
        let mut secreto = Zeroizing::new([0u8; 32]);
        if claro.len() != secreto.len() {
            return None;
        }
        secreto.copy_from_slice(&claro);
        iguales(&huella_de(&secreto, &self.id_sala, clave.n_nuevo), &clave.huella).then_some(secreto)
    }

    /// Reglas K1 a K5: lo que trae un marco de control válido de ese tramo, y el apodo con que vino.
    /// No mira si el tramo ya está cerrado (K7) ni cambia nada.
    fn cambio_en(&self, tramo: &Tramo, de: &[u8; 20], datos: &[u8], pos: (u64, u64)) -> Option<(Cambio, String)> {
        // Una charla de a dos no cambia nunca: nadie tiene la clave de su control (y ni se mira).
        if self.es_directo() {
            return None;
        }
        // K1.
        if pos.0 < tramo.desde_bloque {
            return None;
        }
        // K2.
        let para = Lugar {
            chain_id: tramo.lugar.chain_id,
            direccion: dir_control_de(&self.id_sala, tramo.lugar.chain_id, tramo.n),
        };
        if !detecta(&tramo.secreto, &self.id_sala, tramo.n, de, datos) {
            return None;
        }
        let claro = descifrar(&tramo.secreto, &self.id_sala, tramo.n, &para, de, datos)?;
        let partes = partir(&claro)?;
        // K3, K4 y K5.
        let cambio = match partes.clase {
            MUDANZA => {
                let mut c = Cursor(partes.cuerpo);
                let (n_nuevo, chain_id, direccion, desde_bloque, cert) = (c.be32()?, c.be64()?, c.fijo::<20>()?, c.be64()?, c.fijo::<64>()?);
                let lugar = Lugar { chain_id, direccion };
                if partes.cuerpo.len() != LARGO_MUDANZA {
                    return None;
                }
                let secreto = self.mudanza_valida(tramo, n_nuevo, &lugar, desde_bloque, &cert)?;
                Cambio::Mudanza { n_nuevo, lugar, desde_bloque, secreto, cert }
            }
            CLAVE => Cambio::Clave(self.clave_valida(tramo, de, partes.cuerpo)?),
            AUTORES => self.autores_valida(tramo, partes.cuerpo)?,
            _ => return None,
        };
        Some((cambio, partes.apodo))
    }

    /// Lo que dice el marco de control que cerró el tramo `t`, sin cambiar nada y aunque el tramo ya
    /// esté cerrado: para volver a armar el historial de una sala que se restauró con sus tramos ya
    /// puestos (ahí `leer_control` anota el fin y devuelve `Nada`, porque el tramo que sigue ya está).
    /// En `Clave`, `adentro` dice si este cliente tiene el tramo que ese cambio abrió.
    pub fn mirar_control(&self, t: usize, de: &[u8; 20], datos: &[u8], pos: (u64, u64)) -> Control {
        let Some((cambio, apodo)) = self.tramos.get(t).and_then(|tramo| self.cambio_en(tramo, de, datos, pos)) else {
            return Control::Nada;
        };
        match cambio {
            Cambio::Mudanza { lugar, .. } => Control::Mudanza { apodo, a: lugar },
            Cambio::Clave(clave) => Control::Clave {
                apodo,
                quienes: clave.sobres.iter().map(|(wallet, _)| *wallet).collect(),
                adentro: self.tramo_n(clave.n_nuevo).is_some(),
            },
            Cambio::Autores { autores, .. } => Control::Autores { apodo, autores },
        }
    }

    /// Reglas K1–K7.
    pub fn leer_control(&mut self, t: usize, yo: &Wallet, de: &[u8; 20], datos: &[u8], pos: (u64, u64)) -> Control {
        let Some(tramo) = self.tramos.get(t) else {
            return Control::Nada;
        };
        // K7 (K1 a K5: `cambio_en`).
        if tramo.cerrado() {
            return Control::Nada;
        }
        let Some((cambio, apodo)) = self.cambio_en(tramo, de, datos, pos) else {
            return Control::Nada;
        };
        // K6.
        let lugar_viejo = tramo.lugar;
        let era_desconocido = tramo.fin.is_some();
        let n_nuevo = match &cambio {
            Cambio::Mudanza { n_nuevo, .. } | Cambio::Autores { n_nuevo, .. } => *n_nuevo,
            Cambio::Clave(clave) => clave.n_nuevo,
        };
        let autores_viejos = tramo.autores.clone();
        if let Some(tramo) = self.tramos.get_mut(t) {
            tramo.fin = Some(Fin { bloque: pos.0, indice: pos.1 });
        }
        if era_desconocido || self.tramo_n(n_nuevo).is_some() {
            return Control::Nada;
        }
        let despues = t.saturating_add(1).min(self.tramos.len());
        match cambio {
            Cambio::Mudanza { n_nuevo, lugar, desde_bloque, secreto, cert } => {
                let nuevo = Tramo { n: n_nuevo, clase: 1, lugar, desde_bloque, secreto, cert, fin: None, autores: autores_viejos };
                self.tramos.insert(despues, nuevo);
                Control::Mudanza { apodo, a: lugar }
            }
            Cambio::Autores { n_nuevo, desde_bloque, autores, secreto, cert } => {
                let nuevo = Tramo { n: n_nuevo, clase: 3, lugar: lugar_viejo, desde_bloque, secreto, cert, fin: None, autores: autores.clone() };
                self.tramos.insert(despues, nuevo);
                Control::Autores { apodo, autores }
            }
            Cambio::Clave(clave) => {
                let quienes = clave.sobres.iter().map(|(wallet, _)| *wallet).collect();
                let adentro = match self.abrir_sobre(yo, &clave) {
                    Some(secreto) => {
                        let nuevo = Tramo {
                            n: n_nuevo,
                            clase: 2,
                            lugar: lugar_viejo,
                            desde_bloque: clave.desde_bloque,
                            secreto,
                            cert: clave.cert,
                            fin: None,
                            autores: vec![],
                        };
                        self.tramos.insert(despues, nuevo);
                        true
                    }
                    None => {
                        self.bloqueo = Some(Bloqueo { n: n_nuevo, huella: clave.huella });
                        false
                    }
                };
                Control::Clave { apodo, quienes, adentro }
            }
        }
    }

    /// Contenido para el tramo vivo. `responde`: los primeros 16 bytes del hash de la transacción del
    /// mensaje al que responde (solo un texto, una nota de voz o una imagen). El texto se sella ya
    /// limpio (`limpiar_texto`).
    pub fn sellar(
        &self,
        yo: &Wallet,
        apodo: &str,
        cuerpo: &Cuerpo,
        con_llave: bool,
        responde: Option<[u8; LARGO_RESPUESTA]>,
    ) -> Result<Sellado> {
        self.sellar_con(&*al_azar()?, yo, apodo, cuerpo, con_llave, responde)
    }

    /// Como `sellar`, con el nonce dado.
    pub(crate) fn sellar_con(
        &self,
        nonce: &[u8; NONCE],
        yo: &Wallet,
        apodo: &str,
        cuerpo: &Cuerpo,
        con_llave: bool,
        responde: Option<[u8; LARGO_RESPUESTA]>,
    ) -> Result<Sellado> {
        let tramo = self.tramo_vivo()?;
        ensure!(tramo.autores.is_empty() || tramo.autores.contains(&yo.direccion), ERROR_SOLO_AUTORES);
        validar(apodo, cuerpo)?;
        let llave = con_llave.then(|| llave_de(&yo.clave, &self.id_sala).1);
        let (llave, responde) = (llave.as_ref(), responde.as_ref());
        let claro = match cuerpo {
            // Va como se va a leer (limpiar no alarga: el tope ya se miró), comprimido si así es más chico.
            Cuerpo::Texto(texto) => {
                let limpio = limpiar_texto(texto);
                let cabeza = 1 + llave.map_or(0, |l| l.len()) + responde.map_or(0, |r| r.len()) + 1 + apodo.len() + 3;
                let (clase, cuerpo) = cuerpo_de_texto(&limpio, cabeza);
                armar_claro(clase, llave, responde, apodo, &[&cuerpo])
            }
            // Un aviso de salida no responde a nada: con respuesta, `armar_claro` no lo arma.
            Cuerpo::Salida => armar_claro(SALIDA, llave, responde, apodo, &[]),
            // Un zumbido tampoco.
            Cuerpo::Zumbido => armar_claro(ZUMBIDO, llave, responde, apodo, &[]),
            Cuerpo::Audio { codec, ds, bytes } => {
                armar_claro(AUDIO, llave, responde, apodo, &[&[*codec], &ds.to_be_bytes(), bytes])
            }
            Cuerpo::Imagen { formato, ancho, alto, datos } => {
                armar_claro(IMAGEN, llave, responde, apodo, &[&[*formato], &ancho.to_be_bytes(), &alto.to_be_bytes(), datos])
            }
            Cuerpo::Indice(indice) => armar_claro(INDICE, llave, responde, apodo, &[&indice.cuerpo()]),
            // Una parte no responde a nada: con respuesta, `armar_claro` no la arma.
            Cuerpo::Parte(parte) => armar_claro(PARTE, llave, responde, apodo, &[&parte.cuerpo()]),
            // Un acuse tampoco: lo que dice cuál es el mensaje va en su cuerpo.
            Cuerpo::Acuse(referencia) => armar_claro(ACUSE, llave, responde, apodo, &[referencia]),
            Cuerpo::Desconocido(_) => bail!("unsupported message"),
        }?;
        let datos = sellar_marco(&tramo.secreto, &self.id_sala, tramo.n, &tramo.lugar, &yo.direccion, nonce, &claro)?;
        Ok(Sellado { n: tramo.n, para: tramo.lugar, datos })
    }

    /// Un marco de control (sin llave) para la dirección de control del tramo.
    fn sellar_control(
        &self,
        nonce: &[u8; NONCE],
        tramo: &Tramo,
        yo: &Wallet,
        apodo: &str,
        clase: u8,
        cuerpo: &[u8],
    ) -> Result<Sellado> {
        let para = Lugar {
            chain_id: tramo.lugar.chain_id,
            direccion: dir_control_de(&self.id_sala, tramo.lugar.chain_id, tramo.n),
        };
        let claro = armar_claro(clase, None, None, apodo, &[cuerpo])?;
        let datos = sellar_marco(&tramo.secreto, &self.id_sala, tramo.n, &para, &yo.direccion, nonce, &claro)?;
        Ok(Sellado { n: tramo.n, para, datos })
    }

    /// Admin: el tramo n+1 firmado (clase 1, secreto derivado). No cambia el estado.
    pub fn preparar_mudanza(&self, a: Lugar, desde_bloque: u64) -> Result<Tramo> {
        let semilla = self.semilla()?;
        let tramo = self.tramo_vivo()?;
        ensure!(a.chain_id != 0, "invalid chain");
        ensure!(a.direccion != [0u8; 20], "invalid address");
        ensure!(a != tramo.lugar, "the room is already there");
        let n = tramo.n.checked_add(1).ok_or_else(|| anyhow!("room cannot change again"))?;
        let desde_bloque = desde_bloque.max(1);
        let secreto = secreto_mudanza(&tramo.secreto, &self.id_sala, n);
        let huella = huella_de(&secreto, &self.id_sala, n);
        let cert = firmar(semilla, &descriptor(&self.id_sala, 1, n, &a, desde_bloque, &huella, &tramo.autores));
        Ok(Tramo { n, clase: 1, lugar: a, desde_bloque, secreto, cert, fin: None, autores: tramo.autores.clone() })
    }

    /// Admin de un canal: el tramo n+1 firmado con otros autores (clase 3, mismo lugar, secreto
    /// derivado). No cambia el estado.
    pub fn preparar_autores(&self, autores: &[[u8; 20]], desde_bloque: u64) -> Result<Tramo> {
        let semilla = self.semilla()?;
        let tramo = self.tramo_vivo()?;
        ensure!(!tramo.autores.is_empty(), "not a channel");
        let autores = ordenar_autores(autores)?;
        ensure!(autores != tramo.autores, "nothing changed");
        let n = tramo.n.checked_add(1).ok_or_else(|| anyhow!("room cannot change again"))?;
        let desde_bloque = desde_bloque.max(1);
        let secreto = secreto_autores(&tramo.secreto, &self.id_sala, n);
        let huella = huella_de(&secreto, &self.id_sala, n);
        let cert = firmar(semilla, &descriptor(&self.id_sala, 3, n, &tramo.lugar, desde_bloque, &huella, &autores));
        Ok(Tramo { n, clase: 3, lugar: tramo.lugar, desde_bloque, secreto, cert, fin: None, autores })
    }

    /// Admin: el marco AUTORES de ese sucesor, para la dirección de control del tramo vivo.
    pub fn sellar_autores(&self, yo: &Wallet, apodo: &str, sucesor: &Tramo) -> Result<Sellado> {
        self.sellar_autores_con(&*al_azar()?, yo, apodo, sucesor)
    }

    pub(crate) fn sellar_autores_con(&self, nonce: &[u8; NONCE], yo: &Wallet, apodo: &str, sucesor: &Tramo) -> Result<Sellado> {
        self.semilla()?;
        let tramo = self.tramo_vivo()?;
        let cuerpo = cuerpo_autores(sucesor);
        ensure!(sucesor.clase == 3 && self.autores_valida(tramo, &cuerpo).is_some(), "not a change of this channel");
        self.sellar_control(nonce, tramo, yo, apodo, AUTORES, &cuerpo)
    }

    /// Admin: el marco MUDANZA de ese sucesor, para la dirección de control del tramo vivo.
    pub fn sellar_mudanza(&self, yo: &Wallet, apodo: &str, sucesor: &Tramo) -> Result<Sellado> {
        self.sellar_mudanza_con(&*al_azar()?, yo, apodo, sucesor)
    }

    pub(crate) fn sellar_mudanza_con(
        &self,
        nonce: &[u8; NONCE],
        yo: &Wallet,
        apodo: &str,
        sucesor: &Tramo,
    ) -> Result<Sellado> {
        self.semilla()?;
        let tramo = self.tramo_vivo()?;
        ensure!(
            sucesor.clase == 1
                && sucesor.autores == tramo.autores
                && self.mudanza_valida(tramo, sucesor.n, &sucesor.lugar, sucesor.desde_bloque, &sucesor.cert).is_some(),
            "not a move of this room"
        );
        let cuerpo = [
            &sucesor.n.to_be_bytes()[..],
            &sucesor.lugar.chain_id.to_be_bytes(),
            &sucesor.lugar.direccion,
            &sucesor.desde_bloque.to_be_bytes(),
            &sucesor.cert,
        ]
        .concat();
        self.sellar_control(nonce, tramo, yo, apodo, MUDANZA, &cuerpo)
    }

    /// Admin: el marco CLAVE. `quienes` = (wallet, llave) de los que se quedan, sin la propia; la propia se agrega sola.
    pub fn sellar_clave(
        &self,
        yo: &Wallet,
        apodo: &str,
        desde_bloque: u64,
        quienes: &[([u8; 20], [u8; 32])],
    ) -> Result<Sellado> {
        let (nonce, efimera, secreto) = (al_azar()?, al_azar::<32>()?, al_azar::<32>()?);
        self.sellar_clave_con(&nonce, &efimera, &secreto, yo, apodo, desde_bloque, quienes)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sellar_clave_con(
        &self,
        nonce: &[u8; NONCE],
        efimera: &[u8; 32],
        secreto: &[u8; 32],
        yo: &Wallet,
        apodo: &str,
        desde_bloque: u64,
        quienes: &[([u8; 20], [u8; 32])],
    ) -> Result<Sellado> {
        let semilla = self.semilla()?;
        let tramo = self.tramo_vivo()?;
        ensure!(tramo.autores.is_empty(), "a channel can't change its key: make a new channel");
        let n_nuevo = tramo.n.checked_add(1).ok_or_else(|| anyhow!("room cannot change again"))?;
        // La propia va primero: si `quienes` la repite, queda la derivada.
        let mut plantel = Vec::with_capacity(quienes.len().saturating_add(1));
        plantel.push((yo.direccion, llave_de(&yo.clave, &self.id_sala).1));
        plantel.extend(quienes.iter().filter(|(wallet, _)| *wallet != yo.direccion).copied());
        plantel.sort_by(|a, b| a.0.cmp(&b.0));
        plantel.dedup_by(|a, b| a.0 == b.0);
        let huella = huella_de(secreto, &self.id_sala, n_nuevo);
        let (cuerpo, cuenta) = armar_clave(
            semilla,
            &self.id_sala,
            tramo,
            &yo.direccion,
            desde_bloque.max(1),
            efimera,
            secreto,
            &huella,
            &plantel,
        )?;
        ensure!(cuenta <= MAX_PLANTEL, "too many people for one key change");
        self.sellar_control(nonce, tramo, yo, apodo, CLAVE, &cuerpo)
    }

    /// ¿El tramo trae un certificado de esta sala sobre sus propios datos?
    fn certificado(&self, tramo: &Tramo) -> bool {
        let huella = huella_de(&tramo.secreto, &self.id_sala, tramo.n);
        let bien_formado = match tramo.clase {
            0..=1 => tramo.autores.is_empty() || autores_validos(&tramo.autores),
            2 => tramo.autores.is_empty(),
            3 => autores_validos(&tramo.autores),
            _ => false,
        };
        let d = descriptor(&self.id_sala, tramo.clase, tramo.n, &tramo.lugar, tramo.desde_bloque, &huella, &tramo.autores);
        bien_formado && verificar(&self.control_pub, &d, &tramo.cert)
    }

    /// Regla 3 de 4.6: el tramo pasa a ser el último; el anterior queda con fin desconocido.
    fn avanzar(&mut self, mut tramo: Tramo) {
        if let Some(ultimo) = self.tramos.last_mut()
            && ultimo.fin.is_none()
        {
            ultimo.fin = Some(Fin::DESCONOCIDO);
        }
        tramo.fin = None;
        self.tramos.push(tramo);
        self.bloqueo = None;
    }

    /// Admin, "mudar igual": instala el sucesor firmado sin leerlo de la cadena.
    pub fn adoptar(&mut self, sucesor: Tramo) -> Result<()> {
        self.semilla()?;
        ensure!(self.certificado(&sucesor) && self.tramos.iter().all(|t| sucesor.n > t.n), "not a move of this room");
        self.avanzar(sucesor);
        Ok(())
    }

    /// Regla 4.6. `otra` tiene el mismo `id_sala` y un solo tramo.
    pub fn fusionar(&mut self, otra: &Recorrido) -> Fusion {
        let [nuevo] = otra.tramos.as_slice() else {
            return Fusion::Rechazada;
        };
        if otra.id_sala != self.id_sala || otra.control_pub != self.control_pub {
            return Fusion::Rechazada;
        }
        if self.tramo_n(nuevo.n).is_some() {
            return Fusion::Igual;
        }
        if !self.certificado(nuevo) {
            return Fusion::Rechazada;
        }
        if let Some(b) = self.bloqueo
            && nuevo.n == b.n
            && !iguales(&huella_de(&nuevo.secreto, &self.id_sala, nuevo.n), &b.huella)
        {
            return Fusion::Rechazada;
        }
        if self.tramos.iter().any(|t| nuevo.n < t.n) {
            return Fusion::Vieja;
        }
        self.avanzar(nuevo.clone());
        Fusion::Avanza
    }
}

// ---------- de a dos (desde 6.2; con FrodoKEM desde 6.3) ----------

/// Bytes de una clave pública de secp256k1 comprimida (SEC1: 02 o 03 y la x).
pub const LARGO_LLAVE_PUBLICA: usize = 33;
/// El primer byte de un saludo (después, la clave pública de FrodoKEM de quien saluda).
const SALUDO: u8 = 1;
/// El primer byte de una respuesta (después, lo que quien responde encapsuló para esa clave).
const RESPUESTA: u8 = 2;
/// Bytes de un saludo y de una respuesta.
pub const LARGO_SALUDO: usize = 1 + pq::LARGO_LLAVE_PQ;
pub const LARGO_RESPUESTA_PQ: usize = 1 + pq::LARGO_SOBRE_PQ;

/// Las dos direcciones en orden (la menor primero). Error si son la misma o alguna es la cero.
fn par_directo(a: &[u8; 20], b: &[u8; 20]) -> Result<([u8; 20], [u8; 20])> {
    ensure!(*a != [0u8; 20] && *b != [0u8; 20], "invalid address");
    ensure!(a != b, "that is your own wallet");
    Ok(if a < b { (*a, *b) } else { (*b, *a) })
}

/// La etiqueta de cada versión de las charlas de a dos: la 1 (6.2) es solo ECDH; la 2 (6.3) suma FrodoKEM.
/// Va en el control, así que cada versión tiene su id y su dirección: no se mezclan.
fn etiqueta_directo(version: u8) -> &'static [u8] {
    if version == 1 { b"/directo" } else { b"/directo2" }
}

/// El "control" de una charla de a dos: un hash de la cadena y de las dos direcciones (en orden). No es
/// la clave pública de nadie: nadie firma con ella, así que ningún certificado ni marco de control vale.
fn control_directo(version: u8, chain_id: u64, menor: &[u8; 20], mayor: &[u8; 20]) -> [u8; 32] {
    Sha256::new()
        .chain_update(DOM)
        .chain_update(etiqueta_directo(version))
        .chain_update(chain_id.to_be_bytes())
        .chain_update(menor)
        .chain_update(mayor)
        .finalize()
        .into()
}

/// Dónde está la charla de a dos entre esas dos wallets en esa cadena (en cualquier orden): un hash,
/// nadie tiene su clave. Cualquiera que sepa las dos direcciones llega acá, como con cualquier sala a la
/// que las dos escriben; lo que se dice no.
pub fn lugar_directo(chain_id: u64, a: &[u8; 20], b: &[u8; 20]) -> Result<Lugar> {
    ensure!(chain_id != 0, "invalid chain");
    let (menor, mayor) = par_directo(a, b)?;
    let id_sala = id_de(&control_directo(2, chain_id, &menor, &mayor));
    Ok(Lugar { chain_id, direccion: dir_sala(&id_sala, chain_id, 0) })
}

/// La dirección de una clave pública comprimida (02 o 03 y la x). `None` si no es eso o no es un punto de
/// la curva.
pub fn direccion_de_llave(llave: &[u8; LARGO_LLAVE_PUBLICA]) -> Option<[u8; 20]> {
    if !matches!(llave[0], 2 | 3) {
        return None;
    }
    let p = k256::ecdsa::VerifyingKey::from_sec1_bytes(llave).ok()?;
    Some(crate::direccion_de(&p))
}

/// La clave pública (comprimida) de una clave privada de wallet.
pub fn llave_publica(clave_wallet: &[u8; 32]) -> Result<[u8; LARGO_LLAVE_PUBLICA]> {
    let firmante = k256::ecdsa::SigningKey::from_slice(clave_wallet).map_err(|_| anyhow!("invalid wallet key"))?;
    firmante.verifying_key().to_encoded_point(true).as_bytes().try_into().map_err(|_| anyhow!("invalid wallet key"))
}

/// La x de (mi clave privada) × (su clave pública): la misma de los dos lados.
fn ecdh(clave_wallet: &[u8; 32], llave_otro: &[u8; LARGO_LLAVE_PUBLICA]) -> Result<Zeroizing<[u8; 32]>> {
    use k256::elliptic_curve::sec1::ToEncodedPoint;
    let mia = k256::SecretKey::from_slice(clave_wallet).map_err(|_| anyhow!("invalid wallet key"))?;
    let suya = k256::PublicKey::from_sec1_bytes(llave_otro).map_err(|_| anyhow!("invalid key"))?;
    let punto = (suya.to_projective() * *mia.to_nonzero_scalar()).to_affine();
    let codificado = punto.to_encoded_point(false);
    let x = codificado.x().ok_or_else(|| anyhow!("invalid key"))?;
    let mut compartido = Zeroizing::new([0u8; 32]);
    compartido.copy_from_slice(x);
    Ok(compartido)
}

/// Lo que se mandan las dos wallets, a la vista, a la dirección de una charla de a dos para armar su
/// secreto. No va cifrado (son claves públicas); de quién es cada uno lo dice la firma de su tx.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Apreton {
    /// La clave pública de FrodoKEM de quien saluda.
    Saludo(Vec<u8>),
    /// Lo que quien responde encapsuló para la clave de un saludo.
    Respuesta(Vec<u8>),
}

/// Un saludo: tu clave pública de FrodoKEM para esta charla (`pq::llave_pq`). De la firma de su tx sale,
/// además, la clave pública de tu wallet.
pub fn saludo(semilla: &[u8; pq::LARGO_SEMILLA_PQ]) -> Vec<u8> {
    [&[SALUDO][..], &pq::llave_pq(semilla)].concat()
}

/// La respuesta al saludo que trajo esa clave de FrodoKEM: lo encapsulado para ella (`pq::encapsular`).
pub fn respuesta_a_saludo(semilla: &[u8; pq::LARGO_SEMILLA_PQ], llave_pq: &[u8]) -> Result<Vec<u8>> {
    Ok([&[RESPUESTA][..], &pq::encapsular(semilla, llave_pq)?.0].concat())
}

/// Los datos de una tx a la dirección de la charla, si son un saludo o una respuesta (por su primer byte y
/// su largo, justos).
pub fn leer_apreton(datos: &[u8]) -> Option<Apreton> {
    match datos.split_first()? {
        (&SALUDO, llave) if llave.len() == pq::LARGO_LLAVE_PQ => Some(Apreton::Saludo(llave.to_vec())),
        (&RESPUESTA, sobre) if sobre.len() == pq::LARGO_SOBRE_PQ => Some(Apreton::Respuesta(sobre.to_vec())),
        _ => None,
    }
}

/// Lo que hace falta para el secreto de una charla de a dos: la clave pública de la otra wallet
/// (secp256k1, de la firma de una tx suya) y el secreto de FrodoKEM del saludo y su respuesta.
pub type LlavesDirecto<'a> = (&'a [u8; LARGO_LLAVE_PUBLICA], &'a [u8; pq::LARGO_SECRETO_PQ]);

impl Recorrido {
    /// La charla de a dos entre `yo` y `otro` en esa cadena, que se lee desde `desde_bloque`. Con las
    /// llaves (la clave pública de `otro`, que tiene que ser de esa dirección, y el secreto de FrodoKEM)
    /// lleva su secreto: HKDF del ECDH de las dos wallets y de ese secreto, los dos juntos (para abrirla
    /// hay que romper los dos). Sin ellas queda en espera: el mismo lugar y las mismas autoras, con un
    /// secreto al azar que no abre ni sella nada que valga (se lee la dirección para el saludo y su
    /// respuesta).
    pub fn directo(chain_id: u64, desde_bloque: u64, yo: &Wallet, otro: &[u8; 20], llaves: Option<LlavesDirecto<'_>>) -> Result<Self> {
        let secreto = match llaves {
            Some((llave, de_frodo)) => {
                let (menor, mayor) = par_directo(&yo.direccion, otro)?;
                ensure!(direccion_de_llave(llave) == Some(*otro), "that key is not of that address");
                let compartido = ecdh(&yo.clave, llave)?;
                let los_dos = Zeroizing::new([&compartido[..], &de_frodo[..]].concat());
                expandir(&[DOM, etiqueta_directo(2)].concat(), &los_dos[..], &[b"/secreto", &chain_id.to_be_bytes(), &menor, &mayor])
            }
            None => al_azar()?,
        };
        Self::directo_de(2, chain_id, desde_bloque, yo, otro, secreto)
    }

    /// Una charla de a dos de la versión 6.2 (solo el ECDH de las dos wallets, sin FrodoKEM), con la
    /// clave pública de `otro`: para volver a armar las que ya estaban. No se crean más.
    pub fn directo_v1(chain_id: u64, desde_bloque: u64, yo: &Wallet, otro: &[u8; 20], llave_otro: &[u8; LARGO_LLAVE_PUBLICA]) -> Result<Self> {
        let (menor, mayor) = par_directo(&yo.direccion, otro)?;
        ensure!(direccion_de_llave(llave_otro) == Some(*otro), "that key is not of that address");
        let compartido = ecdh(&yo.clave, llave_otro)?;
        let secreto = expandir(&[DOM, etiqueta_directo(1)].concat(), &compartido[..], &[b"/secreto", &chain_id.to_be_bytes(), &menor, &mayor]);
        Self::directo_de(1, chain_id, desde_bloque, yo, otro, secreto)
    }

    fn directo_de(version: u8, chain_id: u64, desde_bloque: u64, yo: &Wallet, otro: &[u8; 20], secreto: Zeroizing<[u8; 32]>) -> Result<Self> {
        ensure!(chain_id != 0, "invalid chain");
        let (menor, mayor) = par_directo(&yo.direccion, otro)?;
        let control_pub = control_directo(version, chain_id, &menor, &mayor);
        let id_sala = id_de(&control_pub);
        let lugar = Lugar { chain_id, direccion: dir_sala(&id_sala, chain_id, 0) };
        Ok(Recorrido {
            id_sala,
            control_pub,
            semilla_control: None,
            // Sin certificado: nadie lo firma ni lo necesita (no hay invitación).
            tramos: vec![Tramo {
                n: 0,
                clase: 0,
                lugar,
                desde_bloque: desde_bloque.max(1),
                secreto,
                cert: [0u8; 64],
                fin: None,
                autores: vec![menor, mayor],
            }],
            bloqueo: None,
        })
    }

    /// La versión de una charla de a dos: 1 (6.2, solo ECDH) o 2 (con FrodoKEM). `None` si no es una (su
    /// control es el hash de su versión, su cadena y sus dos autoras).
    pub fn version_directo(&self) -> Option<u8> {
        let (chain_id, [menor, mayor]) = self.tramos.first().map(|t| (t.lugar.chain_id, t.autores.as_slice()))? else { return None };
        [2, 1].into_iter().find(|v| iguales(&control_directo(*v, chain_id, menor, mayor), &self.control_pub))
    }

    /// ¿Es una charla de a dos?
    pub fn es_directo(&self) -> bool {
        self.version_directo().is_some()
    }
}

// ---------- serde: hex en minúscula; los secretos pasan por `Zeroizing<String>` ----------

fn a_hex<S: serde::Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&Zeroizing::new(hex::encode(b)))
}

fn de_hex<E: serde::de::Error, const N: usize>(texto: &str) -> Result<Zeroizing<[u8; N]>, E> {
    let mut b = Zeroizing::new([0u8; N]);
    hex::decode_to_slice(texto, &mut b[..]).map_err(|_| E::custom(format_args!("expected {N} bytes in hex")))?;
    Ok(b)
}

macro_rules! hex_fijo {
    ($nombre:ident, $n:literal) => {
        mod $nombre {
            use serde::{Deserialize, Deserializer, Serializer};

            pub fn serialize<S: Serializer>(b: &[u8; $n], s: S) -> Result<S::Ok, S::Error> {
                super::a_hex(b, s)
            }

            pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; $n], D::Error> {
                super::de_hex(&String::deserialize(d)?).map(|b| *b)
            }
        }
    };
}

hex_fijo!(hex16, 16);
hex_fijo!(hex20, 20);
hex_fijo!(hex32, 32);
hex_fijo!(hex64, 64);

mod hex20_lista {
    use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};

    pub fn serialize<S: Serializer>(v: &[[u8; 20]], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(v.len()))?;
        for a in v {
            seq.serialize_element(&hex::encode(a))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[u8; 20]>, D::Error> {
        Vec::<String>::deserialize(d)?.iter().map(|t| super::de_hex(t).map(|b| *b)).collect()
    }
}

mod hex32z {
    use serde::{Deserialize, Deserializer, Serializer};
    use zeroize::Zeroizing;

    pub fn serialize<S: Serializer>(b: &Zeroizing<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        super::a_hex(&b[..], s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Zeroizing<[u8; 32]>, D::Error> {
        super::de_hex(&Zeroizing::new(String::deserialize(d)?))
    }
}

mod hex32z_opcional {
    use serde::{Deserialize, Deserializer, Serializer};
    use zeroize::Zeroizing;

    pub fn serialize<S: Serializer>(b: &Option<Zeroizing<[u8; 32]>>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => super::a_hex(&b[..], s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Zeroizing<[u8; 32]>>, D::Error> {
        Option::<String>::deserialize(d)?.map(Zeroizing::new).map(|t| super::de_hex(&t)).transpose()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const CADENA: u64 = 8453;
    /// El marco de `vector_de_marco_respuesta`.
    const VECTOR_RESPUESTA: &str = "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657ada7470a0c53bf5efa60cab8737415fe22db98b8b852ad676601e013a04eabc97f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63c1910a61ae8e86f2fc3d0bfb2dcb1f17c";
    /// El marco de un zumbido (clase 7, sin nombre ni cuerpo), con el nonce de los otros vectores. Calculado aparte (Python).
    /// El ÍNDICE y la PARTE de `vector_de_indice_y_parte`. Calculados aparte (Python: HKDF, HMAC y
    /// XChaCha20-Poly1305 sobre el claro armado como dice el módulo).
    const VECTOR_INDICE: &str = "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657e407e6a8e0f118faddc98312d8d8ac514498b3c30f5797303b675d72720420a57325ff2d0ec2c0da11fe7d651043c4040f6df7620cb6b86c1ee33c882d18f823b7ea9ad8117e46ff7a981d042eaff87e68f0dd29b61c06c9d108f63741734ceb29e23c9c6eb9bd74af6d14457cabb57c814832741f73f76285f6e9ff60e80436953537f2b027799df7084abed15a7023";
    const VECTOR_PARTE: &str = "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657e507e6a8b4e70bea4edc7604cfc0a14a96c1ffc9d52bbc6a1475815bbb50afba7f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63c932242ce2c8ebd8a3b52bb7a766b70cf";
    const VECTOR_ACUSE: &str = "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657e607e6a8bf57bb5afe6cc6b47f7011fa26714f796528cc0b6601e47bcf22cac97f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63cf2834d3f4d5c5610c4e5a117e997cbf5";
    const VECTOR_ZUMBIDO: &str = "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657eb07e6a8aff71af85dc86312d8d8b8508ddde2d7ca28cc0b6601e47bcf22cac97f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63cea4f9aca7f22d579c01802fbf59859b5";
    /// Puntos de orden chico de Curve25519 (coordenada u): con ellos el secreto compartido da cero.
    const ORDEN_CHICO: [&str; 7] = [
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0100000000000000000000000000000000000000000000000000000000000000",
        "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
        "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    ];

    fn serie<const N: usize>(desde: u8) -> [u8; N] {
        core::array::from_fn(|i| desde + i as u8)
    }

    fn fijo<const N: usize>(hexa: &str) -> [u8; N] {
        hex::decode(hexa).unwrap().try_into().unwrap()
    }

    fn wallet(b: u8) -> Wallet {
        Wallet::desde_clave(&[b; 32]).unwrap()
    }

    /// La sala de los vectores (10.3).
    fn sala_fija() -> Recorrido {
        Recorrido::nueva_con(Zeroizing::new(serie(0xc0)), Zeroizing::new(serie(0)), CADENA, 99).unwrap()
    }

    /// Alguien que entra con la invitación del tramo vivo.
    fn invitado(r: &Recorrido) -> Recorrido {
        Recorrido::de_invitacion(&r.invitacion().unwrap()).unwrap()
    }

    fn par(w: &Wallet, r: &Recorrido) -> ([u8; 20], [u8; 32]) {
        (w.direccion, llave_de(&w.clave, &r.id_sala).1)
    }

    fn texto(t: &str) -> Cuerpo {
        Cuerpo::Texto(t.into())
    }

    /// `n` caracteres ASCII que no se repiten de ninguna forma que DEFLATE aproveche (para medir el
    /// relleno de un texto que sale tal cual, sin comprimir).
    fn sin_repetir(n: usize) -> String {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                char::from(b'!' + (x % 94) as u8)
            })
            .collect()
    }

    fn foto(ancho: u16, alto: u16, datos: Vec<u8>) -> Cuerpo {
        Cuerpo::Imagen { formato: FORMATO_1BIT, ancho, alto, datos }
    }

    fn mensaje(apodo: &str, cuerpo: Cuerpo) -> Hecho {
        Hecho::Mensaje { apodo: apodo.into(), llave: None, cuerpo, responde: None }
    }

    /// Un mensaje que responde a `a`.
    fn respuesta(apodo: &str, cuerpo: Cuerpo, a: [u8; 16]) -> Hecho {
        Hecho::Mensaje { apodo: apodo.into(), llave: None, cuerpo, responde: Some(a) }
    }

    fn mismo_tramo(a: &Tramo, b: &Tramo) -> bool {
        a.n == b.n
            && a.clase == b.clase
            && a.lugar == b.lugar
            && a.desde_bloque == b.desde_bloque
            && a.secreto == b.secreto
            && a.cert == b.cert
            && a.autores == b.autores
    }

    /// Mismos tramos (con su fin) y mismo bloqueo.
    fn mismo_estado(a: &Recorrido, b: &Recorrido) -> bool {
        a.id_sala == b.id_sala
            && a.control_pub == b.control_pub
            && a.bloqueo == b.bloqueo
            && a.tramos.len() == b.tramos.len()
            && a.tramos.iter().zip(&b.tramos).all(|(x, y)| mismo_tramo(x, y) && x.fin == y.fin)
    }

    /// Los tramos que tienen los dos coinciden (sin mirar el fin).
    fn tramos_en_comun_iguales(a: &Recorrido, b: &Recorrido) -> bool {
        a.tramos.iter().all(|x| b.tramo_n(x.n).is_none_or(|i| mismo_tramo(x, &b.tramos[i])))
    }

    fn lugar_control(r: &Recorrido, t: usize) -> Lugar {
        Lugar { chain_id: r.tramos[t].lugar.chain_id, direccion: r.dir_control(t).unwrap() }
    }

    /// Un claro armado a mano (para probar los que `armar_claro` no deja hacer).
    fn claro_crudo(tipo: u8, apodo: &[u8], largo: usize, cuerpo: &[u8]) -> Vec<u8> {
        let mut c = [&[tipo, apodo.len() as u8][..], apodo, &(largo as u32).to_be_bytes()[1..], cuerpo].concat();
        c.resize(largo_relleno(c.len()), 0);
        c
    }

    /// Un marco del tramo `t` con ese claro, mandado por `de` a `para`.
    fn marco(r: &Recorrido, t: usize, para: &Lugar, de: &Wallet, claro: &[u8]) -> Vec<u8> {
        let tramo = &r.tramos[t];
        sellar_marco(&tramo.secreto, &r.id_sala, tramo.n, para, &de.direccion, &serie(0x40), claro).unwrap()
    }

    /// El cuerpo de MUDANZA con el certificado firmado por `semilla` sobre esos datos (clase 1).
    fn cuerpo_mudanza(r: &Recorrido, semilla: &[u8; 32], clase: u8, n_nuevo: u32, lugar: Lugar, desde: u64) -> Vec<u8> {
        let secreto = secreto_mudanza(&r.tramos[0].secreto, &r.id_sala, n_nuevo);
        let huella = huella_de(&secreto, &r.id_sala, n_nuevo);
        let cert = firmar(semilla, &descriptor(&r.id_sala, clase, n_nuevo, &lugar, desde, &huella, &[]));
        [&n_nuevo.to_be_bytes()[..], &lugar.chain_id.to_be_bytes(), &lugar.direccion, &desde.to_be_bytes(), &cert].concat()
    }

    /// Un marco de control del tramo 0 con ese cuerpo.
    fn control(r: &Recorrido, de: &Wallet, clase: u8, cuerpo: &[u8]) -> Vec<u8> {
        r.sellar_control(&serie(0x40), &r.tramos[0], de, "x", clase, cuerpo).unwrap().datos
    }

    /// Vuelve a firmar un cuerpo de CLAVE retocado (la firma son sus últimos 64 bytes).
    fn refirmar(r: &Recorrido, semilla: &[u8; 32], de: &Wallet, cuerpo: &mut Vec<u8>) {
        cuerpo.truncate(cuerpo.len() - 64);
        let firma = firmar(semilla, &firmado_clave(&r.id_sala, 0, &de.direccion, cuerpo));
        cuerpo.extend_from_slice(&firma);
    }

    struct Tx {
        para: Lugar,
        de: [u8; 20],
        datos: Vec<u8>,
        pos: (u64, u64),
    }

    /// Una cadena de mentira: todas las transacciones, en orden.
    #[derive(Default)]
    struct Cadena {
        txs: Vec<Tx>,
        bloque: u64,
    }

    impl Cadena {
        fn en(&mut self, pos: (u64, u64), para: Lugar, de: &Wallet, datos: Vec<u8>) {
            self.txs.push(Tx { para, de: de.direccion, datos, pos });
            self.txs.sort_by_key(|t| t.pos);
            self.bloque = self.bloque.max(pos.0);
        }

        /// En el bloque siguiente.
        fn mandar(&mut self, de: &Wallet, s: Sellado) -> (u64, u64) {
            let pos = (self.bloque + 1, 0);
            self.en(pos, s.para, de, s.datos);
            pos
        }
    }

    /// Lee como el motor: tramo por tramo, primero su dirección de control y después el contenido.
    fn leer_todo(r: &mut Recorrido, yo: &Wallet, cadena: &Cadena) -> Vec<(u32, [u8; 20], Cuerpo)> {
        let mut vistos = Vec::new();
        let mut en = 0;
        while en < r.tramos.len() {
            let (n, lugar) = (r.tramos[en].n, r.tramos[en].lugar);
            if let Some(direccion) = r.dir_control(en) {
                let control = Lugar { chain_id: lugar.chain_id, direccion };
                for tx in cadena.txs.iter().filter(|tx| tx.para == control) {
                    r.leer_control(en, yo, &tx.de, &tx.datos, tx.pos);
                }
            }
            for tx in cadena.txs.iter().filter(|tx| tx.para == lugar) {
                if let Hecho::Mensaje { cuerpo, .. } = r.leer(en, &tx.de, &tx.datos, tx.pos) {
                    vistos.push((n, tx.de, cuerpo));
                }
            }
            en += 1;
        }
        vistos
    }

    #[test]
    fn vectores_de_claves() {
        let r = sala_fija();
        let s0: [u8; 32] = serie(0);
        assert_eq!(hex::encode(r.control_pub), "dde3bccec7f3a66a1115f45d720f4dc135c3ae7c4e22dca38fdb1efd6a495ff8");
        assert_eq!(hex::encode(r.id_sala), "24735af6edb9a13b3aa5542de6b2afb5");
        assert_eq!(hex::encode(dir_sala(&r.id_sala, CADENA, 0)), "e9d5c1111133892d93591d1d1a6a6e09d7bfc916");
        assert_eq!(r.tramos[0].lugar, Lugar { chain_id: CADENA, direccion: dir_sala(&r.id_sala, CADENA, 0) });
        assert_eq!(hex::encode(r.dir_control(0).unwrap()), "ab9ed0b34d42c021de73357b0139b2a08f7940cd");
        assert_eq!(
            hex::encode(&derivar::<32>(&s0, b"/detector", &r.id_sala, 0)[..]),
            "dc26f7e1319dbd57b1ee4ba144d8649f8562778c1a16d5045654cce34a8c2068"
        );
        assert_eq!(
            hex::encode(&derivar::<32>(&s0, b"/mensajes", &r.id_sala, 0)[..]),
            "3d19b8cd2e45cf58fe83dc4aac4123e926d370b5f8a29f2eb1398d3035bf3d70"
        );
        assert_eq!(hex::encode(huella_de(&s0, &r.id_sala, 0)), "78cecca2011d95303775355e08d84757");
        assert_eq!(
            hex::encode(r.tramos[0].cert),
            "70c0c2799e90fd7af950da7b4fefe6874dafa8dd5b8de11a18039c5ae2de711b4a64a540ca014d39205e41cc61cfd09404f0274aef70e78532a716aec5ab4109"
        );
        let s1 = secreto_mudanza(&s0, &r.id_sala, 1);
        assert_eq!(hex::encode(&s1[..]), "ec409f9e6f29b3b995d31b126c6d800f36b8d8715daa2e3785210d23a6dd686b");
        assert_eq!(hex::encode(huella_de(&s1, &r.id_sala, 1)), "e8f49e59768395c5b0c15b2957fd66c6");
        assert_eq!(hex::encode(dir_sala(&r.id_sala, 10, 1)), "07cbf63b8ed0a977c34841c4e416f9db0d90820e");
        assert_eq!(r.dir_siguiente(10), Some(dir_sala(&r.id_sala, 10, 1)));

        let yo = wallet(7);
        let (x, llave) = llave_de(&yo.clave, &r.id_sala);
        assert_eq!(hex::encode(yo.direccion), "4a62316623ad457f02cdc5d997ded67a383ec569");
        assert_eq!(hex::encode(&x[..]), "d9bf7dd618622f262a8f6bd6bfdc6ee54c95905a243679d6ee8207e519823b0b");
        assert_eq!(hex::encode(llave), "4c1f3e0ae6e86ff72ba57a2ce7fed2643245bded65b8737cdcb430fdb22df871");
    }

    #[test]
    fn vector_de_marco_texto() {
        let (r, yo) = (sala_fija(), wallet(7));
        let s = r.sellar_con(&serie(0x40), &yo, "zorzal", &texto("hola"), false, None).unwrap();
        assert_eq!((s.n, s.para), (0, r.tramos[0].lugar));
        assert_eq!(
            hex::encode(&s.datos),
            "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657ed019cc7dd8d7b945dc8677ab7b4d9508ddde2d7ca28cc0b6601e47bcf22cac97f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63cbe8d0868082994a78c0f465f885445a1"
        );
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("zorzal", texto("hola")));

        let s = r.sellar_con(&serie(0x40), &yo, "zorzal", &texto("hola"), true, None).unwrap();
        assert_eq!(
            hex::encode(&s.datos),
            "01e136bdd4576696404142434445464748494a4b4c4d4e4f50515253545556576d4bf996a511f297aae3c668f43f4682e9efa76a274d74781add504b3290e7310e0a694f160ae4b7148b631fcd0164f31f7ce57118a3ae7b06fa26933105e63ca38ab0af8777c9a9e4f41ac1246c1f2b"
        );
        assert_eq!(
            r.leer(0, &yo.direccion, &s.datos, (99, 0)),
            Hecho::Mensaje { apodo: "zorzal".into(), llave: Some(par(&yo, &r).1), cuerpo: texto("hola"), responde: None }
        );
    }

    /// El nombre puede viajar vacío (desde la versión 5.2 la app no lo manda: a cada uno lo nombra quien
    /// lee). El formato es el mismo: todos los marcos se sellan y se leen igual, con un apodo de largo 0.
    #[test]
    fn nombre_vacio() {
        let (r, yo) = (sala_fija(), wallet(7));
        let a: [u8; 16] = serie(0xa0);
        let nota = Cuerpo::Audio { codec: CODEC_OPUS, ds: 42, bytes: vec![0x5a; 300] };
        for (i, cuerpo) in [texto("hola"), nota, foto(40, 30, vec![7; 200]), Cuerpo::Salida, Cuerpo::Zumbido].into_iter().enumerate() {
            // Con y sin llave; y, lo que puede responder (todo menos el aviso de salida y el zumbido), con y sin respuesta.
            let sin_respuesta = matches!(cuerpo, Cuerpo::Salida | Cuerpo::Zumbido);
            let respuestas: &[Option<[u8; 16]>] = if sin_respuesta { &[None] } else { &[None, Some(a)] };
            for (con_llave, responde) in [false, true].into_iter().flat_map(|l| respuestas.iter().map(move |r| (l, *r))) {
                let s = r.sellar(&yo, "", &cuerpo, con_llave, responde).unwrap();
                let llave = con_llave.then(|| par(&yo, &r).1);
                let esperado = Hecho::Mensaje { apodo: String::new(), llave, cuerpo: cuerpo.clone(), responde };
                assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, i as u64)), esperado, "{cuerpo:?} {con_llave} {responde:?}");
            }
        }
        // El vector: el texto de `vector_de_marco_texto`, sin nombre. Mismo largo de marco (el relleno lo tapa).
        let s = r.sellar_con(&serie(0x40), &yo, "", &texto("hola"), false, None).unwrap();
        assert_eq!(s.datos.len(), 112);
        assert_eq!(
            hex::encode(&s.datos),
            "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657ed07e6a8ab9f75943cc86312d8d8b8508ddde2d7ca28cc0b6601e47bcf22cac97f0c1320647085db148b6777a26d05f31f7ce57118a3ae7b06fa26933105e63c6ac09454cdd49771ac4f373b75b51762"
        );
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("", texto("hola")));
        // Sin nombre, un texto (que no se comprime) de hasta 59 bytes entra en 112 (con llave, hasta 27).
        let largo = |t: usize, con_llave: bool| r.sellar(&yo, "", &texto(&sin_repetir(t)), con_llave, None).unwrap().datos.len();
        assert_eq!((largo(59, false), largo(60, false), largo(27, true), largo(28, true)), (112, 176, 112, 176));

        // La mudanza y el cambio de clave.
        let (mut r, yo) = (sala_fija(), wallet(7));
        let lugar = Lugar { chain_id: 10, direccion: dir_sala(&r.id_sala, 10, 1) };
        let sucesor = r.preparar_mudanza(lugar, 5000).unwrap();
        let s = r.sellar_mudanza(&yo, "", &sucesor).unwrap();
        assert_eq!(r.leer_control(0, &yo, &yo.direccion, &s.datos, (100, 3)), Control::Mudanza { apodo: String::new(), a: lugar });
        let (mut r, yo) = (sala_fija(), wallet(7));
        let s = r.sellar_clave(&yo, "", 120, &[]).unwrap();
        assert_eq!(
            r.leer_control(0, &yo, &yo.direccion, &s.datos, (130, 1)),
            Control::Clave { apodo: String::new(), quienes: vec![yo.direccion], adentro: true }
        );
    }

    #[test]
    fn vector_de_mudanza() {
        let (mut r, yo) = (sala_fija(), wallet(7));
        let a = Lugar { chain_id: 10, direccion: dir_sala(&r.id_sala, 10, 1) };
        let sucesor = r.preparar_mudanza(a, 5000).unwrap();
        assert_eq!((sucesor.n, sucesor.clase, sucesor.lugar, sucesor.desde_bloque), (1, 1, a, 5000));
        assert!(sucesor.fin.is_none());
        assert_eq!(hex::encode(&sucesor.secreto[..]), "ec409f9e6f29b3b995d31b126c6d800f36b8d8715daa2e3785210d23a6dd686b");
        assert_eq!(
            hex::encode(sucesor.cert),
            "c12cb42ed9b36a4f85037035e271548764eb5c8e9fca7fbcf3375cb189d105b7465be95de5a0623439adb78f96d0b003bfa856c26e6c358223e84764a774cc04"
        );
        let s = r.sellar_mudanza_con(&serie(0x40), &yo, "zorzal", &sucesor).unwrap();
        assert_eq!((s.n, s.para), (0, lugar_control(&r, 0)));
        assert_eq!(s.datos.len(), 176);
        assert_eq!(
            hex::encode(&s.datos),
            "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657e8019cc7dd8d7b945dc80b12d8d8b9508ddde2d7ca28c60cadf7dff51f8bbd0a374dd7c472895ed684096977a26d05f31f6f6db0341780a2b59069163275d3deaedb65df9243bc40d183cb82778726d697db4441edf55b2c716ac20eecc4c37df9523f23c6ef7f1ac358966694ecd1dbf58436741f73f76285f6e9ff60e80436ff05f22c31969dfefbe1fd2965976397"
        );
        assert_eq!(
            r.leer_control(0, &yo, &yo.direccion, &s.datos, (100, 3)),
            Control::Mudanza { apodo: "zorzal".into(), a }
        );
        assert!(mismo_tramo(&r.tramos[1], &sucesor));
    }

    #[test]
    fn vector_de_sobre() {
        let (r, yo) = (sala_fija(), wallet(7));
        let (efimera, s1): ([u8; 32], [u8; 32]) = (serie(0x60), serie(0xa0));
        let (x, llave) = llave_de(&yo.clave, &r.id_sala);
        let efimera_pub = x25519(efimera, X25519_BASEPOINT_BYTES);
        assert_eq!(hex::encode(efimera_pub), "675dd574ed7789310b3d2e7681f3790b466c773b1521fecf36577958371ea52f");
        let huella = huella_de(&s1, &r.id_sala, 1);
        assert_eq!(hex::encode(huella), "c386587b7be326d98d8b1043bb7a75cf");
        let dh = x25519(efimera, llave);
        assert_eq!(hex::encode(dh), "095026b7d71275c94af63bbb11a3bdfd277519460bc689bb8a5cf8bbc2e36a15");
        assert_eq!(x25519(*x, efimera_pub), dh);
        let k = clave_sobre(&dh, &r.id_sala, 1, &efimera_pub, &llave, &yo.direccion, &huella);
        assert_eq!(hex::encode(&k[..]), "9df8ccb0ae0e5e984daa8b0303f4c924d61f0ca013367d5b78e58d25087259ba");
        // El sobre es lo que sigue a la wallet en la única entrada del cuerpo.
        let semilla: [u8; 32] = serie(0xc0);
        let (cuerpo, cuenta) = armar_clave(
            &semilla,
            &r.id_sala,
            &r.tramos[0],
            &yo.direccion,
            120,
            &efimera,
            &s1,
            &huella,
            &[(yo.direccion, llave)],
        )
        .unwrap();
        assert_eq!((cuenta, cuerpo.len()), (1, BASE_CLAVE + LARGO_ENTRADA));
        assert_eq!(cuerpo[125..145], yo.direccion);
        assert_eq!(
            hex::encode(&cuerpo[145..193]),
            "3609bbe6f37082680b48fa3df688225939e4fb7c76d4f1ff4b7e34f76c68eb7a35d6a250898342a6bbf4f9be281a6e35"
        );
    }

    #[test]
    fn vector_de_clave() {
        let (mut r, yo) = (sala_fija(), wallet(7));
        let s = r.sellar_clave_con(&serie(0x40), &serie(0x60), &serie(0xa0), &yo, "zorzal", 120, &[]).unwrap();
        assert_eq!((s.n, s.para), (0, lugar_control(&r, 0)));
        assert_eq!(s.datos.len(), 368);
        assert_eq!(
            hex::encode(&s.datos),
            "01e136bdd4576696404142434445464748494a4b4c4d4e4f5051525354555657e9019cc7dd8d7b945dc96212d8d8b9508ddde2d7ca28b4c8e0599f002c041344f41c509b1e054a081058d17e92915cbd6eda5bba2e452f6a947d1c3000ebfcae65859a9bf5a1281983ad473ae2068fd0dd335fcddf8990f505af2a312f90d40f176bcb56b05ab513f2b860a80b228477bc6644f5ec0afc24e981d2ea4116cb00eaa9eb4e7b59a5dcd8c75117647169c1b8d59d4cc3a8ee4358aa491902aeb17950fedb09e8c9c9de42afbe707577ca1a6f8c775655d78d5d6f90a0a6a3b8830e548e26d766c2f1b2096697d3bf6bcad55f981590a6796d646d0a678017e1213b2206828b9b7e5e26f4961422ab3734e5e1eec662128c0bd376da25c154bd448b1d3ff8d1163d91693ba14f6949e2599e3321cfb6b283e488c992849d31db5f5abf9a48022cc2465cea450aaa48927d6c54d56d4a4d57a92c5ea62761ede832d1d53c5ffb12a4c2577efc985658d1655f"
        );
        assert_eq!(
            r.leer_control(0, &yo, &yo.direccion, &s.datos, (130, 1)),
            Control::Clave { apodo: "zorzal".into(), quienes: vec![yo.direccion], adentro: true }
        );
        let nuevo = &r.tramos[1];
        assert_eq!((nuevo.n, nuevo.clase, nuevo.lugar, nuevo.desde_bloque), (1, 2, r.tramos[0].lugar, 120));
        assert_eq!(*nuevo.secreto, serie::<32>(0xa0));
        assert_eq!(
            hex::encode(nuevo.cert),
            "d304d3b60930fc594e71a6becb36e6811192873aa331ee1a92ba0a78208cbe1ac69851304ba2dd188f9bedacca6995963cd4a7dc066ee398e43e89f7cadee308"
        );
        // La firma del marco: los últimos 64 bytes del cuerpo.
        let claro = descifrar(&r.tramos[0].secreto, &r.id_sala, 0, &s.para, &yo.direccion, &s.datos).unwrap();
        let cuerpo = partir(&claro).unwrap().cuerpo;
        assert_eq!(cuerpo.len(), 189 + 68);
        assert_eq!(
            hex::encode(&cuerpo[cuerpo.len() - 64..]),
            "817c9b93a3ca745ad07aa17d7067246cf05c45a6879a9fcee1b2a0ccb2cdc84494ac45af62b2493762c05aee162ff2a1961775c3984f18337a2042b19df9f00d"
        );
    }

    #[test]
    fn vector_de_invitacion() {
        const INVITACION: &str = "PHUNES:05DDE3BCCEC7F3A66A1115F45D720F4DC135C3AE7C4E22DCA38FDB1EFD6A495FF800000000000000000000002105E9D5C1111133892D93591D1D1A6A6E09D7BFC9160000000000000063000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F70C0C2799E90FD7AF950DA7B4FEFE6874DAFA8DD5B8DE11A18039C5AE2DE711B4A64A540CA014D39205E41CC61CFD09404F0274AEF70E78532A716AEC5AB41093A723CD4";
        let r = sala_fija();
        assert_eq!(INVITACION.len(), 355);
        assert_eq!(r.invitacion().unwrap().as_str(), INVITACION);
        let otro = Recorrido::de_invitacion(INVITACION).unwrap();
        assert!(mismo_estado(&otro, &r));
        assert!(!otro.soy_admin() && otro.semilla_control.is_none());
    }

    #[test]
    fn relleno_tabla() {
        for (n, esperado) in [
            (0, 64),
            (64, 64),
            (65, 128),
            (128, 128),
            (129, 192),
            (1000, 1024),
            (1025, 1088),
            (2047, 2048),
            (2048, 2048),
            (2049, 2176),
            (5000, 5120),
            (60072, 61440),
            (61441, 63488),
        ] {
            assert_eq!(largo_relleno(n), esperado, "relleno de {n}");
        }
        assert_eq!(MAX_DATOS, 48 + largo_relleno(60_072));
        assert_eq!(MIN_DATOS, 48 + largo_relleno(0));
        // Nunca achica ni se desborda.
        assert!([usize::MAX, usize::MAX - 1, 1 << 40].into_iter().all(|n| largo_relleno(n) >= n));
    }

    #[test]
    fn largos() {
        let (r, yo) = (sala_fija(), wallet(7));
        let largo = |apodo: &str, t: &str, con_llave: bool| r.sellar(&yo, apodo, &texto(t), con_llave, None).unwrap().datos.len();
        assert_eq!(largo("zorzal", "hola", false), 112);
        assert_eq!(largo("a", "hola", false), largo("un apodo bastante largo", "chau, nos vemos", false));
        // apodo + texto (que no se comprime): hasta 59 bytes entra en 112; con llave, hasta 27.
        assert_eq!(largo("zorzal", &sin_repetir(53), false), 112);
        assert_eq!(largo("zorzal", &sin_repetir(54), false), 176);
        assert_eq!(largo("zorzal", &sin_repetir(21), true), 112);
        assert_eq!(largo("zorzal", &sin_repetir(22), true), 176);
        // La nota de voz más grande que se puede mandar.
        let nota = Cuerpo::Audio { codec: CODEC_OPUS, ds: 500, bytes: vec![7; MAX_AUDIO] };
        let lleno = r.sellar(&yo, &"n".repeat(MAX_APODO), &nota, true, None).unwrap();
        assert_eq!(lleno.datos.len(), MAX_DATOS);
        assert!(matches!(r.leer(0, &yo.direccion, &lleno.datos, (99, 0)), Hecho::Mensaje { cuerpo, .. } if cuerpo == nota));
        // Un cambio de clave para 5 (el admin y 4 más).
        let otros: Vec<_> = (1..=4u8).map(|i| ([i; 20], x25519([i; 32], X25519_BASEPOINT_BYTES))).collect();
        assert_eq!(r.sellar_clave(&yo, "zorzal", 1, &otros).unwrap().datos.len(), 624);
    }

    #[test]
    fn tipos_ida_y_vuelta() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let ida = |cuerpo: &Cuerpo| r.leer(0, &yo.direccion, &r.sellar(&yo, "pepa", cuerpo, false, None).unwrap().datos, (99, 0));
        for cuerpo in [
            texto("hola sala ñandú"),
            texto(""),
            texto(&"x".repeat(1000)),
            texto(&"x".repeat(MAX_TEXTO5)),
            Cuerpo::Salida,
            Cuerpo::Zumbido,
            Cuerpo::Acuse(serie(0xa0)),
            Cuerpo::Audio { codec: CODEC_OPUS, ds: 123, bytes: vec![1, 2, 3] },
            Cuerpo::Audio { codec: CODEC_MP4, ds: 0, bytes: vec![9] },
            // Un codec que no se conoce igual se guarda.
            Cuerpo::Audio { codec: 77, ds: u16::MAX, bytes: vec![0; 5000] },
            foto(1, 1, vec![0]),
            foto(512, 384, vec![0xa5; 9000]),
            foto(MAX_LADO, MAX_LADO, vec![7; MAX_IMAGEN]),
            // Un formato que no se conoce también; acá no se mira qué hay en los datos.
            Cuerpo::Imagen { formato: 77, ancho: 3, alto: 500, datos: vec![1, 2, 3] },
        ] {
            assert_eq!(ida(&cuerpo), mensaje("pepa", cuerpo));
        }
        // Lo que se lee pasa por `limpiar`.
        assert_eq!(ida(&texto("a\x1b[31mb")), mensaje("pepa", texto("a [31mb")));

        // Límites al sellar.
        let falla = |apodo: &str, cuerpo: Cuerpo| r.sellar(&yo, apodo, &cuerpo, false, None).is_err();
        assert!(falla("pepa", texto(&"x".repeat(MAX_TEXTO5 + 1))));
        assert!(falla("pepa", Cuerpo::Audio { codec: CODEC_OPUS, ds: 1, bytes: vec![] }));
        assert!(falla("pepa", Cuerpo::Audio { codec: CODEC_OPUS, ds: 1, bytes: vec![0; MAX_AUDIO + 1] }));
        assert!(falla(&"n".repeat(MAX_APODO + 1), texto("hola")));
        assert!(falla("pepa", Cuerpo::Desconocido(9)));
        assert!(!falla(&"n".repeat(MAX_APODO), Cuerpo::Audio { codec: CODEC_OPUS, ds: 1, bytes: vec![0; MAX_AUDIO] }));
        // Una imagen: ni vacía, ni de más de MAX_IMAGEN, ni con un lado en 0 o de más de MAX_LADO.
        let error = |cuerpo: Cuerpo| r.sellar(&yo, "pepa", &cuerpo, false, None).err().map(|e| e.to_string());
        assert_eq!(error(foto(8, 8, vec![])).as_deref(), Some("image is empty"));
        assert_eq!(error(foto(0, 8, vec![1])).as_deref(), Some("image is empty"));
        assert_eq!(error(foto(8, 0, vec![1])).as_deref(), Some("image is empty"));
        assert_eq!(error(foto(8, 8, vec![0; MAX_IMAGEN + 1])).as_deref(), Some("image is too large"));
        assert_eq!(error(foto(MAX_LADO + 1, 8, vec![1])).as_deref(), Some("image is too large"));
        assert_eq!(error(foto(8, MAX_LADO + 1, vec![1])).as_deref(), Some("image is too large"));
        assert_eq!(error(foto(MAX_LADO, MAX_LADO, vec![0; MAX_IMAGEN])), None);
        // La imagen más grande, con llave y el apodo más largo, entra en un marco.
        let llena = r.sellar(&yo, &"n".repeat(MAX_APODO), &foto(MAX_LADO, MAX_LADO, vec![7; MAX_IMAGEN]), true, None).unwrap();
        assert!(llena.datos.len() <= MAX_DATOS);

        // Los mismos límites al leer, con marcos auténticos armados a mano.
        let lee = |claro: &[u8]| r.leer(0, &yo.direccion, &marco(&r, 0, &lugar, &yo, claro), (99, 0));
        assert_eq!(lee(&claro_crudo(TEXTO, b"pepa", 4, b"hola")), mensaje("pepa", texto("hola")));
        assert_eq!(lee(&claro_crudo(TEXTO, b"pepa", MAX_TEXTO5 + 1, &[b'x'; MAX_TEXTO5 + 1])), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(SALIDA, b"pepa", 1, b"x")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(AUDIO, b"pepa", 3, &[1, 0, 5])), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(AUDIO, b"pepa", 3 + MAX_AUDIO + 1, &vec![1; 3 + MAX_AUDIO + 1])), Hecho::Nada);
        // IMAGEN: formato, ancho, alto y al menos un byte de datos.
        let cruda = |ancho: u16, alto: u16, datos: &[u8]| {
            let cuerpo = [&[FORMATO_1BIT][..], &ancho.to_be_bytes(), &alto.to_be_bytes(), datos].concat();
            lee(&claro_crudo(IMAGEN, b"pepa", cuerpo.len(), &cuerpo))
        };
        assert_eq!(cruda(8, 2, &[9]), mensaje("pepa", foto(8, 2, vec![9])));
        assert_eq!(cruda(MAX_LADO, MAX_LADO, &vec![9; MAX_IMAGEN]), mensaje("pepa", foto(MAX_LADO, MAX_LADO, vec![9; MAX_IMAGEN])));
        assert_eq!(cruda(8, 2, &[]), Hecho::Nada);
        assert_eq!(cruda(8, 2, &vec![9; MAX_IMAGEN + 1]), Hecho::Nada);
        for (ancho, alto) in [(0, 2), (8, 0), (MAX_LADO + 1, 2), (8, MAX_LADO + 1), (u16::MAX, u16::MAX)] {
            assert_eq!(cruda(ancho, alto, &[9]), Hecho::Nada, "{ancho}×{alto}");
        }
        // Un cuerpo más corto que la cabeza.
        for largo in 0..CABEZA_IMAGEN {
            assert_eq!(lee(&claro_crudo(IMAGEN, b"pepa", largo, &[1, 0, 8, 0, 2][..largo])), Hecho::Nada);
        }
        assert_eq!(lee(&claro_crudo(TEXTO, &[b'n'; MAX_APODO + 1], 4, b"hola")), Hecho::Nada);
        // Un largo que se pasa del claro.
        assert_eq!(lee(&claro_crudo(TEXTO, b"pepa", 500, b"hola")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(TEXTO, b"pepa", 0xff_ffff, b"hola")), Hecho::Nada);
        // Bits 4 y 5 prendidos: se ignora. (El 6 es "lleva respuesta": ver `respuestas`.)
        for bit in [0x10, 0x20, 0x30] {
            assert_eq!(lee(&claro_crudo(TEXTO | bit, b"pepa", 4, b"hola")), Hecho::Nada);
        }
        // ZUMBIDO: sin cuerpo. Con algo adentro no cuenta (ni como zumbido ni como clase desconocida).
        assert_eq!(lee(&claro_crudo(ZUMBIDO, b"pepa", 0, b"")), mensaje("pepa", Cuerpo::Zumbido));
        assert_eq!(lee(&claro_crudo(ZUMBIDO, b"", 0, b"")), mensaje("", Cuerpo::Zumbido));
        assert_eq!(lee(&claro_crudo(ZUMBIDO, b"pepa", 1, b"x")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(ZUMBIDO, b"pepa", 4, b"algo")), Hecho::Nada);
        // Clases que no se conocen (13–15): una línea, sin contenido. La 0 no existe. La 8 y la 9 (índice
        // y parte de un adjunto en varias transacciones) se conocen desde la 5.4, la 10 (acuse) desde
        // la 5.7, la 12 (texto comprimido) desde la 6.4: mal formadas no cuentan. La 11 (AUTORES, desde
        // 6.1) es de control: acá no cuenta.
        assert_eq!(lee(&claro_crudo(13, b"pepa", 4, b"algo")), mensaje("pepa", Cuerpo::Desconocido(13)));
        assert_eq!(lee(&claro_crudo(TEXTO_Z, b"pepa", 4, b"algo")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(AUTORES, b"pepa", 4, b"algo")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(ACUSE, b"pepa", 4, b"algo")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(15, b"pepa", 0, b"")), mensaje("pepa", Cuerpo::Desconocido(15)));
        assert_eq!(lee(&claro_crudo(INDICE, b"pepa", 4, b"algo")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(PARTE, b"pepa", 4, b"algo")), Hecho::Nada);
        assert_eq!(lee(&claro_crudo(0, b"pepa", 4, b"hola")), Hecho::Nada);
        // Una llave de orden chico no se devuelve; el mensaje sí.
        let mala: [u8; 32] = fijo(ORDEN_CHICO[2]);
        let claro = armar_claro(TEXTO, Some(&mala), None, "pepa", &[b"hola"]).unwrap();
        assert_eq!(lee(&claro), mensaje("pepa", texto("hola")));
        // Basura de cualquier largo.
        for largo in [0, 1, 47, 111, 112, 113, 5000, MAX_DATOS, MAX_DATOS + 1] {
            assert_eq!(r.leer(0, &yo.direccion, &vec![0xab; largo], (99, 0)), Hecho::Nada);
        }
        assert_eq!(r.leer(7, &yo.direccion, &[0; 112], (99, 0)), Hecho::Nada);
        // Un marco auténtico más largo que el máximo tampoco cuenta.
        let largo = marco(&r, 0, &lugar, &yo, &claro_crudo(TEXTO, b"pepa", 4, &[b'x'; MAX_DATOS]));
        assert!(largo.len() > MAX_DATOS);
        assert_eq!(r.leer(0, &yo.direccion, &largo, (99, 0)), Hecho::Nada);
    }

    /// Un miembro tiene la clave del tramo: puede mandar marcos auténticos con cualquier cosa adentro.
    #[test]
    fn basura_autentica_no_rompe() {
        let (r, yo) = (sala_fija(), wallet(7));
        let (sala, de_control) = (r.tramos[0].lugar, lugar_control(&r, 0));
        let mut estado = 0x9e37_79b9_7f4a_7c15u64;
        let mut azar = move || {
            estado ^= estado << 13;
            estado ^= estado >> 7;
            estado ^= estado << 17;
            estado
        };
        let mut copia = r.clone();
        for vuelta in 0..1500 {
            // Un claro con forma: tipo, llave, apodo y largo a veces bien y a veces no; después, recortado.
            let tipo = (azar() % 8) as u8
                | if azar() % 4 == 0 { LLEVA_LLAVE } else { 0 }
                | if azar() % 16 == 0 { 0x20 } else { 0 }
                | if azar() % 3 == 0 { LLEVA_RESPUESTA } else { 0 };
            let largo_apodo = (azar() % 40) as usize;
            let cuenta = (azar() % 4) as usize;
            let largo = match azar() % 5 {
                0 => LARGO_MUDANZA,
                1 => BASE_CLAVE + LARGO_ENTRADA * cuenta,
                2 => (azar() % 700) as usize,
                3 => 0xff_ffff,
                _ => (azar() % 8) as usize,
            };
            let mut claro = vec![tipo];
            if tipo & LLEVA_LLAVE != 0 {
                claro.extend((0..32).map(|_| azar() as u8));
            }
            // La respuesta que anuncia el tipo, casi siempre; a veces falta y lo que sigue se lee corrido.
            if tipo & LLEVA_RESPUESTA != 0 && azar() % 8 != 0 {
                claro.extend((0..LARGO_RESPUESTA).map(|_| azar() as u8));
            }
            claro.push(if azar() % 8 == 0 { largo_apodo as u8 } else { (largo_apodo % 33) as u8 });
            claro.extend((0..largo_apodo % 33).map(|_| azar() as u8));
            claro.extend_from_slice(&(largo as u32).to_be_bytes()[1..]);
            let mut cuerpo: Vec<u8> = (0..largo.min(900)).map(|_| azar() as u8).collect();
            if cuerpo.len() > 124 && azar() % 2 == 0 {
                cuerpo[..4].copy_from_slice(&1u32.to_be_bytes());
                cuerpo[124] = cuenta as u8;
            }
            claro.extend_from_slice(&cuerpo);
            if azar() % 3 == 0 {
                claro.truncate((azar() as usize) % (claro.len() + 1));
            }
            claro.resize(largo_relleno(claro.len()), 0);
            for para in [&sala, &de_control] {
                let datos = marco(&r, 0, para, &yo, &claro);
                // Las clases de contenido (1–3, 6 y 7) pueden dar un mensaje; lo demás, nada. Nunca un pánico.
                let _ = r.leer(0, &yo.direccion, &datos, (100, 0));
                assert_eq!(copia.leer_control(0, &yo, &yo.direccion, &datos, (100, 0)), Control::Nada, "vuelta {vuelta}");
                // Y el mismo marco cortado en cualquier lado.
                let corte = (azar() as usize) % datos.len();
                assert_eq!(r.leer(0, &yo.direccion, &datos[..corte], (100, 0)), Hecho::Nada);
                assert_eq!(copia.leer_control(0, &yo, &yo.direccion, &datos[..corte], (100, 0)), Control::Nada);
            }
            let letras = "PHUNES45:0123456789abcdefABCDEF #/\nñ".chars().collect::<Vec<_>>();
            let basura: String = (0..azar() % 400).map(|_| letras[(azar() as usize) % letras.len()]).collect();
            assert!(Recorrido::de_invitacion(&basura).is_err());
            assert!(Recorrido::de_invitacion(&format!("{PREFIJO_SALA5}{basura}")).is_err());
        }
        assert!(mismo_estado(&copia, &r));
    }

    /// Como `claro_crudo`, con lo que va entre el tipo y el largo del apodo (la llave, la respuesta) puesto a mano.
    fn claro_con(tipo: u8, medio: &[u8], apodo: &[u8], cuerpo: &[u8]) -> Vec<u8> {
        let mut c = [&[tipo][..], medio, &[apodo.len() as u8], apodo, &(cuerpo.len() as u32).to_be_bytes()[1..], cuerpo].concat();
        c.resize(largo_relleno(c.len()), 0);
        c
    }

    #[test]
    fn vector_de_marco_respuesta() {
        let (r, yo) = (sala_fija(), wallet(7));
        let a: [u8; 16] = serie(0xa0);
        // El claro: tipo con el bit 6, la respuesta, y después lo de siempre.
        let claro = armar_claro(TEXTO, None, Some(&a), "zorzal", &[b"hola"]).unwrap();
        assert_eq!(hex::encode(&claro[..31]), "41a0a1a2a3a4a5a6a7a8a9aaabacadaeaf067a6f727a616c000004686f6c61");
        assert!(claro.len() == 64 && claro[31..].iter().all(|b| *b == 0));
        // Con llave: tipo, llave, respuesta.
        let llave = par(&yo, &r).1;
        let claro = armar_claro(TEXTO, Some(&llave), Some(&a), "zorzal", &[b"hola"]).unwrap();
        assert_eq!(claro[0], TEXTO | LLEVA_LLAVE | LLEVA_RESPUESTA);
        assert_eq!((&claro[1..33], &claro[33..49], &claro[49..56]), (&llave[..], &a[..], &b"\x06zorzal"[..]));
        // El marco, con el mismo nonce que `vector_de_marco_texto`: mismo detector y mismo nonce, otro cifrado.
        let s = r.sellar_con(&serie(0x40), &yo, "zorzal", &texto("hola"), false, Some(a)).unwrap();
        assert_eq!((s.n, s.para), (0, r.tramos[0].lugar));
        let sin = r.sellar_con(&serie(0x40), &yo, "zorzal", &texto("hola"), false, None).unwrap();
        assert_eq!(s.datos.len(), sin.datos.len());
        assert_eq!(s.datos[..DETECTOR + NONCE], sin.datos[..DETECTOR + NONCE]);
        assert_ne!(s.datos[DETECTOR + NONCE..], sin.datos[DETECTOR + NONCE..]);
        assert_eq!(hex::encode(&s.datos), VECTOR_RESPUESTA);
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), respuesta("zorzal", texto("hola"), a));
    }

    /// Un adjunto de prueba: bytes que se repiten igual en cada corrida.
    fn adjunto_de(largo: usize, semilla: u64) -> Vec<u8> {
        let mut estado = semilla | 1;
        (0..largo)
            .map(|_| {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                (estado >> 24) as u8
            })
            .collect()
    }

    /// Los marcos (sellados) de un adjunto: el índice y sus partes.
    #[allow(clippy::too_many_arguments)]
    fn sellar_adjunto(r: &Recorrido, yo: &Wallet, apodo: &str, adjunto: Adjunto, datos: &[u8], id: [u8; 16], con_llave: bool, responde: Option<[u8; 16]>) -> Vec<Sellado> {
        let indice = Indice::de(adjunto, datos, id).unwrap();
        let mut v = vec![r.sellar(yo, apodo, &Cuerpo::Indice(indice.clone()), con_llave, responde).unwrap()];
        for k in 1..indice.marcos {
            v.push(r.sellar(yo, apodo, &Cuerpo::Parte(Parte::de(datos, id, k).unwrap()), false, None).unwrap());
        }
        v
    }

    /// El formato del ÍNDICE y de la PARTE, armado a mano byte por byte (módulo, "Adjuntos en varias
    /// transacciones"), y los marcos sellados con el nonce de los otros vectores.
    #[test]
    fn vector_de_indice_y_parte() {
        let (r, yo) = (sala_fija(), wallet(7));
        // Los datos del vector (conservan el nombre viejo: cambiarlos cambiaría el vector).
        let datos: Vec<u8> = b"hexchat adjunto!....".to_vec();
        let id: [u8; 16] = serie(0x10);
        let imagen = Adjunto::Imagen { formato: FORMATO_JPEG, ancho: 640, alto: 480 };
        let indice = Indice::de(imagen, &datos, id).unwrap();
        assert_eq!((indice.total, indice.marcos, indice.trozo.as_slice()), (20, 1, &datos[..]));
        assert_eq!(hex::encode(indice.hash), hex::encode(Sha256::digest(&datos)));
        // Cuerpo: qué (6 = imagen) || formato || ancho || alto || total || marcos || hash || id || trozo.
        let a_mano = [&[IMAGEN, FORMATO_JPEG, 0x02, 0x80, 0x01, 0xe0, 0, 0, 0, 20, 1][..], &indice.hash, &id, &datos].concat();
        assert_eq!(indice.cuerpo(), a_mano);
        assert_eq!(a_mano.len(), CABEZA_INDICE + 20);
        // El claro: tipo 8, apodo vacío, L = 79, cuerpo, ceros hasta 128.
        let claro = armar_claro(INDICE, None, None, "", &[&indice.cuerpo()]).unwrap();
        assert_eq!(claro[..5], [INDICE, 0, 0, 0, 79]);
        assert_eq!((&claro[5..84], claro.len()), (&a_mano[..], 128));
        assert!(claro[84..].iter().all(|b| *b == 0));
        let s = r.sellar_con(&serie(0x40), &yo, "", &Cuerpo::Indice(indice.clone()), false, None).unwrap();
        assert_eq!((s.n, s.para, s.datos.len()), (0, r.tramos[0].lugar, 176));
        assert_eq!(hex::encode(&s.datos), VECTOR_INDICE);
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("", Cuerpo::Indice(indice.clone())));
        // En color: lo mismo con el formato 3, y se lee igual.
        let color = Indice::de(Adjunto::Imagen { formato: FORMATO_JPEG_COLOR, ancho: 640, alto: 480 }, &datos, id).unwrap();
        assert_eq!(color.cuerpo()[..11], [IMAGEN, FORMATO_JPEG_COLOR, 0x02, 0x80, 0x01, 0xe0, 0, 0, 0, 20, 1]);
        let s3 = r.sellar_con(&serie(0x40), &yo, "", &Cuerpo::Indice(color.clone()), false, None).unwrap();
        assert_eq!(r.leer(0, &yo.direccion, &s3.datos, (99, 0)), mensaje("", Cuerpo::Indice(color)));
        // Una nota de voz: qué (3) || códec || décimas.
        let nota = Indice::de(Adjunto::Audio { codec: CODEC_MP4, ds: 1234 }, &datos, id).unwrap();
        assert_eq!(nota.cuerpo()[..9], [AUDIO, CODEC_MP4, 0x04, 0xd2, 0, 0, 0, 20, 1]);
        assert_eq!(nota.cuerpo().len(), CABEZA_INDICE - 2 + 20);
        // Con llave y respuesta: tipo 0xc8, llave, respuesta, y lo de siempre.
        let (llave, a) = (par(&yo, &r).1, serie::<16>(0xa0));
        let claro = armar_claro(INDICE, Some(&llave), Some(&a), "", &[&indice.cuerpo()]).unwrap();
        assert_eq!((claro[0], &claro[1..33], &claro[33..49], &claro[49..53]), (0xc8, &llave[..], &a[..], &[0, 0, 0, 79][..]));
        let s = r.sellar(&yo, "", &Cuerpo::Indice(indice.clone()), true, Some(a)).unwrap();
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), Hecho::Mensaje { apodo: String::new(), llave: Some(llave), cuerpo: Cuerpo::Indice(indice), responde: Some(a) });

        // PARTE: id || número || trozo.
        let parte = Parte { id, numero: 3, trozo: b"parte tres".to_vec() };
        assert_eq!(parte.cuerpo(), [&id[..], &[3], b"parte tres"].concat());
        let claro = armar_claro(PARTE, None, None, "", &[&parte.cuerpo()]).unwrap();
        assert_eq!((claro[..5].to_vec(), claro.len()), (vec![PARTE, 0, 0, 0, 27], 64));
        let s = r.sellar_con(&serie(0x40), &yo, "", &Cuerpo::Parte(parte.clone()), false, None).unwrap();
        assert_eq!((s.n, s.para, s.datos.len()), (0, r.tramos[0].lugar, MIN_DATOS));
        assert_eq!(hex::encode(&s.datos), VECTOR_PARTE);
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("", Cuerpo::Parte(parte.clone())));
        // Una parte no responde a nada.
        assert!(r.sellar(&yo, "", &Cuerpo::Parte(parte.clone()), false, Some(a)).is_err());
        assert_eq!(r.leer(0, &yo.direccion, &marco(&r, 0, &r.tramos[0].lugar, &yo, &claro_con(PARTE | LLEVA_RESPUESTA, &a, b"", &parte.cuerpo())), (99, 0)), Hecho::Nada);
    }

    /// Un adjunto se parte en marcos de a lo sumo `MAX_DATOS`, cada uno se lee, y juntos se rearman.
    #[test]
    fn adjuntos_ida_y_vuelta() {
        use crate::juntador::{Junta, Juntador, Llave};
        let (r, yo) = (sala_fija(), wallet(7));
        // Con todo lo que puede ir delante del trozo (llave, respuesta, el apodo más largo), el índice
        // más grande es justo el marco más grande.
        assert_eq!(1 + 32 + LARGO_RESPUESTA + 1 + MAX_APODO + 3 + CABEZA_INDICE + TROZO, MAX_DATOS - 48);
        assert_eq!((marcos_de(0), marcos_de(1), marcos_de(TROZO), marcos_de(TROZO + 1), marcos_de(MAX_ADJUNTO)), (0, 1, 1, 2, 17));
        assert!(marcos_de(MAX_ADJUNTO) <= MAX_MARCOS);
        let apodo = "n".repeat(MAX_APODO);
        let imagen = Adjunto::Imagen { formato: FORMATO_JPEG, ancho: MAX_LADO_ADJUNTO, alto: 1 };
        let nota = Adjunto::Audio { codec: CODEC_OPUS, ds: u16::MAX };
        for (largo, adjunto) in [(1, nota), (TROZO, imagen), (TROZO + 1, nota), (3 * TROZO + 5, imagen), (MAX_ADJUNTO, nota)] {
            let datos = adjunto_de(largo, largo as u64);
            let id: [u8; 16] = serie(largo as u8);
            let marcos = sellar_adjunto(&r, &yo, &apodo, adjunto, &datos, id, true, Some(serie(0xa0)));
            assert_eq!(marcos.len(), marcos_de(largo));
            let mut j: Juntador<()> = Juntador::new();
            let llave = Llave { n: 0, de: yo.direccion, id };
            let mut rearmado = None;
            // Las partes primero (de atrás para adelante) y el índice al final.
            for (k, s) in marcos.iter().enumerate().rev() {
                assert!(s.datos.len() <= MAX_DATOS && s.para == r.tramos[0].lugar, "{largo}: marco {k}");
                let Hecho::Mensaje { cuerpo, responde, llave: con_llave, .. } = r.leer(0, &yo.direccion, &s.datos, (99, k as u64)) else { panic!("{largo}: marco {k}") };
                let junta = match cuerpo {
                    Cuerpo::Indice(i) => {
                        assert_eq!((k, i.adjunto, i.total as usize, i.id, responde.is_some(), con_llave.is_some()), (0, adjunto, largo, id, true, true));
                        j.indice(llave, &i)
                    }
                    Cuerpo::Parte(p) => {
                        assert_eq!((usize::from(p.numero), p.id, p.trozo.as_slice(), responde, con_llave), (k, id, trozo_de(&datos, k).unwrap(), None, None));
                        j.parte(llave, &p, ())
                    }
                    otro => panic!("{otro:?}"),
                };
                if let Junta::Listo { datos, .. } = junta {
                    rearmado = Some(datos);
                }
            }
            assert_eq!(rearmado.as_ref(), Some(&datos), "{largo}");
        }
        // El más grande: MAX_ADJUNTO en 17 marcos, todos llenos menos el último.
        let datos = adjunto_de(MAX_ADJUNTO, 9);
        let marcos = sellar_adjunto(&r, &yo, "", nota, &datos, serie(1), false, None);
        assert_eq!(marcos.len(), 17);
        assert!(marcos[..16].iter().all(|s| s.datos.len() == 48 + largo_relleno(1 + 1 + 3 + CABEZA_INDICE - 2 + TROZO) || s.datos.len() == 48 + largo_relleno(1 + 1 + 3 + CABEZA_PARTE + TROZO)));
        // Topes al sellar: vacío, de más, un lado de 0 o de más, una parte que no existe.
        let error = |cuerpo: Cuerpo| r.sellar(&yo, "", &cuerpo, false, None).err().map(|e| e.to_string());
        assert!(Indice::de(nota, &[], serie(1)).is_err());
        assert!(Indice::de(nota, &vec![0; MAX_ADJUNTO + 1], serie(1)).is_err());
        for (ancho, alto) in [(0, 5), (5, 0), (MAX_LADO_ADJUNTO + 1, 5), (5, MAX_LADO_ADJUNTO + 1)] {
            assert!(Indice::de(Adjunto::Imagen { formato: FORMATO_JPEG, ancho, alto }, &[1], serie(1)).is_err());
        }
        assert!(Parte::de(&datos, serie(1), 0).is_err() && Parte::de(&datos, serie(1), 17).is_err() && Parte::de(&datos, serie(1), 16).is_ok());
        let mut mal = Indice::de(nota, &datos, serie(1)).unwrap();
        mal.marcos = 16;
        assert_eq!(error(Cuerpo::Indice(mal)).as_deref(), Some("attachment is too large"));
        assert_eq!(error(Cuerpo::Parte(Parte { id: serie(1), numero: 0, trozo: vec![1] })).as_deref(), Some("attachment is too large"));
        assert_eq!(error(Cuerpo::Parte(Parte { id: serie(1), numero: 1, trozo: vec![] })).as_deref(), Some("attachment is too large"));
        assert_eq!(error(Cuerpo::Parte(Parte { id: serie(1), numero: 1, trozo: vec![1; TROZO + 1] })).as_deref(), Some("attachment is too large"));
    }

    /// ÍNDICE y PARTE auténticos pero mal formados: no cuentan. Nunca un pánico.
    #[test]
    fn adjuntos_mal_formados() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let lee = |clase: u8, cuerpo: &[u8]| r.leer(0, &yo.direccion, &marco(&r, 0, &lugar, &yo, &claro_crudo(clase, b"", cuerpo.len(), cuerpo)), (99, 0));
        let datos = adjunto_de(TROZO + 100, 5);
        let bien = Indice::de(Adjunto::Imagen { formato: FORMATO_JPEG, ancho: 1024, alto: 768 }, &datos, serie(1)).unwrap();
        assert_eq!(lee(INDICE, &bien.cuerpo()), mensaje("", Cuerpo::Indice(bien.clone())));
        let cambiado = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut c = bien.cuerpo();
            f(&mut c);
            lee(INDICE, &c)
        };
        // Qué: ni texto, ni otra cosa que nota o imagen.
        for que in [0, TEXTO, SALIDA, MUDANZA, CLAVE, ZUMBIDO, INDICE, PARTE, 255] {
            assert_eq!(cambiado(&|c| c[0] = que), Hecho::Nada, "qué {que}");
        }
        // Lados: 0 o de más.
        assert_eq!(cambiado(&|c| c[2..4].copy_from_slice(&0u16.to_be_bytes())), Hecho::Nada);
        assert_eq!(cambiado(&|c| c[4..6].copy_from_slice(&(MAX_LADO_ADJUNTO + 1).to_be_bytes())), Hecho::Nada);
        // Total: 0, de más, o que no da los marcos o el largo del trozo 0.
        for total in [0u32, MAX_ADJUNTO as u32 + 1, u32::MAX, TROZO as u32, 3 * TROZO as u32] {
            assert_eq!(cambiado(&|c| c[6..10].copy_from_slice(&total.to_be_bytes())), Hecho::Nada, "total {total}");
        }
        for marcos in [0u8, 1, 3, MAX_MARCOS as u8 + 1, 255] {
            assert_eq!(cambiado(&|c| c[10] = marcos), Hecho::Nada, "marcos {marcos}");
        }
        // El trozo 0, uno de más o de menos.
        assert_eq!(cambiado(&|c| c.push(0)), Hecho::Nada);
        assert_eq!(cambiado(&|c| {
            c.pop();
        }), Hecho::Nada);
        // Cortado en cualquier lado.
        for corte in [0, 1, 5, 6, 10, 11, 42, CABEZA_INDICE, CABEZA_INDICE + 1] {
            assert_eq!(lee(INDICE, &bien.cuerpo()[..corte]), Hecho::Nada, "corte {corte}");
        }
        // PARTE: número de 1 a 19, trozo de 1 a TROZO bytes.
        let parte = |numero: u8, largo: usize| [&serie::<16>(1)[..], &[numero], &vec![7; largo]].concat();
        assert!(matches!(lee(PARTE, &parte(1, 100)), Hecho::Mensaje { cuerpo: Cuerpo::Parte(_), .. }));
        assert!(matches!(lee(PARTE, &parte(19, TROZO)), Hecho::Mensaje { cuerpo: Cuerpo::Parte(_), .. }));
        for (numero, largo) in [(0, 10), (20, 10), (255, 10), (1, 0), (1, TROZO + 1)] {
            assert_eq!(lee(PARTE, &parte(numero, largo)), Hecho::Nada, "{numero} {largo}");
        }
        for corte in 0..=LARGO_ID + 1 {
            assert_eq!(lee(PARTE, &parte(1, 5)[..corte]), Hecho::Nada, "corte {corte}");
        }

        // Basura con forma de índice o de parte, de cualquier largo, auténtica y cortada: nunca un pánico.
        let mut estado = 0x2545_f491_4f6c_dd1du64;
        let mut azar = move || {
            estado ^= estado << 13;
            estado ^= estado >> 7;
            estado ^= estado << 17;
            estado
        };
        for vuelta in 0..2000 {
            let clase = if azar() % 2 == 0 { INDICE } else { PARTE };
            let mut cuerpo = if clase == INDICE { bien.cuerpo() } else { parte((azar() % 22) as u8, (azar() % 300) as usize) };
            for _ in 0..(azar() % 4) {
                let i = (azar() as usize) % cuerpo.len().max(1);
                if let Some(b) = cuerpo.get_mut(i) {
                    *b = azar() as u8;
                }
            }
            if azar() % 3 == 0 {
                cuerpo.truncate((azar() as usize) % (cuerpo.len() + 1));
            }
            let tipo = clase | if azar() % 4 == 0 { LLEVA_RESPUESTA } else { 0 } | if azar() % 4 == 0 { LLEVA_LLAVE } else { 0 };
            let largo = if azar() % 5 == 0 { (azar() % 0xff_ffff) as usize } else { cuerpo.len() };
            let mut claro = vec![tipo];
            if tipo & LLEVA_LLAVE != 0 {
                claro.extend((0..32).map(|_| azar() as u8));
            }
            if tipo & LLEVA_RESPUESTA != 0 && azar() % 8 != 0 {
                claro.extend((0..LARGO_RESPUESTA).map(|_| azar() as u8));
            }
            claro.push(0);
            claro.extend_from_slice(&(largo as u32).to_be_bytes()[1..]);
            claro.extend_from_slice(&cuerpo);
            claro.resize(largo_relleno(claro.len()), 0);
            let datos = marco(&r, 0, &lugar, &yo, &claro);
            let _ = r.leer(0, &yo.direccion, &datos, (100, vuelta));
            let corte = (azar() as usize) % datos.len();
            assert_eq!(r.leer(0, &yo.direccion, &datos[..corte], (100, vuelta)), Hecho::Nada);
        }
    }

    /// El zumbido (clase 7): un marco sin cuerpo, del tamaño del más chico, a la dirección de la sala.
    #[test]
    fn zumbido() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        // El claro: el tipo, el apodo (vacío desde la 5.2) y un largo de cuerpo 0; lo demás, relleno.
        let claro = armar_claro(ZUMBIDO, None, None, "", &[]).unwrap();
        assert_eq!(hex::encode(&claro[..5]), "0700000000");
        assert!(claro.len() == 64 && claro[5..].iter().all(|b| *b == 0));
        let llave = par(&yo, &r).1;
        let claro = armar_claro(ZUMBIDO, Some(&llave), None, "", &[]).unwrap();
        assert_eq!((claro[0], &claro[1..33], &claro[33..37], claro.len()), (ZUMBIDO | LLEVA_LLAVE, &llave[..], &[0u8; 4][..], 64));
        // El marco, con el nonce de `vector_de_marco_texto`: mismo detector y mismo nonce, otro cifrado.
        let s = r.sellar_con(&serie(0x40), &yo, "", &Cuerpo::Zumbido, false, None).unwrap();
        let de_texto = r.sellar_con(&serie(0x40), &yo, "", &texto("hola"), false, None).unwrap();
        assert_eq!((s.n, s.para, s.datos.len()), (0, lugar, MIN_DATOS));
        assert_eq!(s.datos[..DETECTOR + NONCE], de_texto.datos[..DETECTOR + NONCE]);
        assert_ne!(s.datos[DETECTOR + NONCE..], de_texto.datos[DETECTOR + NONCE..]);
        assert_eq!(hex::encode(&s.datos), VECTOR_ZUMBIDO);
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("", Cuerpo::Zumbido));
        // Con llave (los primeros marcos de alguien en un tramo) y con un apodo, como cualquier otro.
        let s = r.sellar(&yo, "pepa", &Cuerpo::Zumbido, true, None).unwrap();
        assert_eq!(s.datos.len(), MIN_DATOS);
        assert_eq!(
            r.leer(0, &yo.direccion, &s.datos, (99, 0)),
            Hecho::Mensaje { apodo: "pepa".into(), llave: Some(llave), cuerpo: Cuerpo::Zumbido, responde: None }
        );
        // Va a la dirección de la sala: en la de control no es nada, y de otra wallet tampoco.
        let mut copia = r.clone();
        let en_control = marco(&r, 0, &lugar_control(&r, 0), &yo, &claro_crudo(ZUMBIDO, b"", 0, b""));
        assert_eq!(copia.leer_control(0, &yo, &yo.direccion, &en_control, (100, 0)), Control::Nada);
        assert_eq!(r.leer(0, &yo.direccion, &en_control, (100, 0)), Hecho::Nada);
        assert!(mismo_estado(&copia, &r));
        assert_eq!(r.leer(0, &wallet(8).direccion, &s.datos, (99, 0)), Hecho::Nada);
        // No lleva respuesta, ni al sellar ni al leer.
        let a: [u8; 16] = serie(0xa0);
        assert!(r.sellar(&yo, "", &Cuerpo::Zumbido, false, Some(a)).is_err());
        let con_bit = marco(&r, 0, &lugar, &yo, &claro_con(ZUMBIDO | LLEVA_RESPUESTA, &a, b"", b""));
        assert_eq!(r.leer(0, &yo.direccion, &con_bit, (99, 0)), Hecho::Nada);
        // Con cuerpo no es un zumbido.
        let con_cuerpo = marco(&r, 0, &lugar, &yo, &claro_crudo(ZUMBIDO, b"", 1, b"x"));
        assert_eq!(r.leer(0, &yo.direccion, &con_cuerpo, (99, 0)), Hecho::Nada);
    }

    /// El acuse de lectura (clase 10): la referencia de un mensaje como cuerpo, en el marco más chico.
    #[test]
    fn acuse() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let a: [u8; 16] = serie(0xa0);
        // El claro: el tipo, el apodo vacío, un largo de 16 y la referencia; lo demás, relleno.
        let claro = armar_claro(ACUSE, None, None, "", &[&a]).unwrap();
        assert_eq!(hex::encode(&claro[..5]), "0a00000010");
        assert_eq!(claro[5..21], a);
        assert!(claro.len() == 64 && claro[21..].iter().all(|b| *b == 0));
        // Con la llave también entra en el más chico.
        let llave = par(&yo, &r).1;
        assert_eq!(armar_claro(ACUSE, Some(&llave), None, "", &[&a]).unwrap().len(), 64);
        // El marco, con el nonce de `vector_de_marco_texto`.
        let s = r.sellar_con(&serie(0x40), &yo, "", &Cuerpo::Acuse(a), false, None).unwrap();
        assert_eq!((s.n, s.para, s.datos.len()), (0, lugar, MIN_DATOS));
        assert_eq!(hex::encode(&s.datos), VECTOR_ACUSE);
        assert_eq!(r.leer(0, &yo.direccion, &s.datos, (99, 0)), mensaje("", Cuerpo::Acuse(a)));
        let s = r.sellar(&yo, "pepa", &Cuerpo::Acuse(a), true, None).unwrap();
        assert_eq!(s.datos.len(), MIN_DATOS);
        assert_eq!(
            r.leer(0, &yo.direccion, &s.datos, (99, 0)),
            Hecho::Mensaje { apodo: "pepa".into(), llave: Some(llave), cuerpo: Cuerpo::Acuse(a), responde: None }
        );
        // De otra wallet, o en la dirección de control, no es nada.
        assert_eq!(r.leer(0, &wallet(8).direccion, &s.datos, (99, 0)), Hecho::Nada);
        let en_control = marco(&r, 0, &lugar_control(&r, 0), &yo, &claro_crudo(ACUSE, b"", 16, &a));
        assert_eq!(r.leer(0, &yo.direccion, &en_control, (100, 0)), Hecho::Nada);
        // Al leer: 16 bytes justos.
        let lee = |claro: &[u8]| r.leer(0, &yo.direccion, &marco(&r, 0, &lugar, &yo, claro), (99, 0));
        assert_eq!(lee(&claro_crudo(ACUSE, b"", 16, &a)), mensaje("", Cuerpo::Acuse(a)));
        for largo in [0, 1, 15, 17, 32] {
            assert_eq!(lee(&claro_crudo(ACUSE, b"", largo, &vec![7; largo])), Hecho::Nada, "largo {largo}");
        }
        // No lleva respuesta, ni al sellar ni al leer.
        assert!(r.sellar(&yo, "", &Cuerpo::Acuse(a), false, Some(a)).is_err());
        assert_eq!(lee(&claro_con(ACUSE | LLEVA_RESPUESTA, &a, b"", &a)), Hecho::Nada);
    }

    #[test]
    fn respuestas() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let a: [u8; 16] = serie(0xa0);
        let lee = |datos: &[u8]| r.leer(0, &yo.direccion, datos, (99, 0));
        let nota = Cuerpo::Audio { codec: CODEC_OPUS, ds: 42, bytes: vec![1, 2, 3, 4] };
        let imagen = foto(512, 384, vec![0xa5; 9000]);
        // Ida y vuelta en las tres clases que la admiten, sin llave y con llave.
        for cuerpo in [texto("dale"), texto(""), texto(&"x".repeat(1000)), texto(&"x".repeat(MAX_TEXTO5)), nota.clone(), imagen.clone()] {
            let s = r.sellar(&yo, "pepa", &cuerpo, false, Some(a)).unwrap();
            assert_eq!(lee(&s.datos), respuesta("pepa", cuerpo.clone(), a));
            let s = r.sellar(&yo, "pepa", &cuerpo, true, Some(a)).unwrap();
            assert_eq!(
                lee(&s.datos),
                Hecho::Mensaje { apodo: "pepa".into(), llave: Some(par(&yo, &r).1), cuerpo, responde: Some(a) }
            );
        }
        // Cualquier referencia vale (también ceros): acá no se sabe a qué apunta.
        for a in [[0u8; 16], [0xff; 16]] {
            assert_eq!(lee(&r.sellar(&yo, "pepa", &texto("dale"), false, Some(a)).unwrap().datos), respuesta("pepa", texto("dale"), a));
        }
        // Sin respuesta, lo de siempre.
        assert_eq!(lee(&r.sellar(&yo, "pepa", &texto("dale"), false, None).unwrap().datos), mensaje("pepa", texto("dale")));
        // Un aviso de salida no responde.
        assert!(r.sellar(&yo, "pepa", &Cuerpo::Salida, false, Some(a)).is_err());
        assert!(armar_claro(SALIDA, None, Some(&a), "pepa", &[]).is_err());
        // Un zumbido tampoco.
        assert!(r.sellar(&yo, "pepa", &Cuerpo::Zumbido, false, Some(a)).is_err());
        assert!(armar_claro(ZUMBIDO, None, Some(&a), "pepa", &[]).is_err());
        assert!(armar_claro(MUDANZA, None, Some(&a), "pepa", &[&[0; LARGO_MUDANZA]]).is_err());

        // Lo mismo al leer, con marcos auténticos armados a mano.
        let leido = |claro: &[u8]| lee(&marco(&r, 0, &lugar, &yo, claro));
        assert_eq!(leido(&claro_con(TEXTO | LLEVA_RESPUESTA, &a, b"pepa", b"hola")), respuesta("pepa", texto("hola"), a));
        let cuerpo_nota = [1, 0, 42, 9, 9];
        assert_eq!(
            leido(&claro_con(AUDIO | LLEVA_RESPUESTA, &a, b"pepa", &cuerpo_nota)),
            respuesta("pepa", Cuerpo::Audio { codec: 1, ds: 42, bytes: vec![9, 9] }, a)
        );
        let cuerpo_foto = [FORMATO_1BIT, 0, 8, 0, 2, 7];
        assert_eq!(leido(&claro_con(IMAGEN | LLEVA_RESPUESTA, &a, b"pepa", &cuerpo_foto)), respuesta("pepa", foto(8, 2, vec![7]), a));
        // El bit en una clase que no la admite: el marco no cuenta (aunque lo demás esté bien).
        assert_eq!(leido(&claro_con(SALIDA, &[], b"pepa", b"")), mensaje("pepa", Cuerpo::Salida));
        assert_eq!(leido(&claro_con(SALIDA | LLEVA_RESPUESTA, &a, b"pepa", b"")), Hecho::Nada);
        assert_eq!(leido(&claro_con(13, &[], b"pepa", b"algo")), mensaje("pepa", Cuerpo::Desconocido(13)));
        for clase in [0, SALIDA, MUDANZA, CLAVE, ZUMBIDO, PARTE, ACUSE, AUTORES, 13, 15] {
            assert_eq!(leido(&claro_con(clase | LLEVA_RESPUESTA, &a, b"pepa", b"")), Hecho::Nada, "clase {clase}");
            assert_eq!(leido(&claro_con(clase | LLEVA_RESPUESTA | LLEVA_LLAVE, &[7; 48], b"pepa", b"")), Hecho::Nada, "clase {clase}");
        }
        // Con el bit 4 o el 5, tampoco.
        for bit in [0x10, 0x20, 0x30] {
            assert_eq!(leido(&claro_con(TEXTO | LLEVA_RESPUESTA | bit, &a, b"pepa", b"hola")), Hecho::Nada);
            assert_eq!(leido(&claro_con(AUDIO | LLEVA_RESPUESTA | bit, &a, b"pepa", &cuerpo_nota)), Hecho::Nada);
        }
        // Los límites de cada clase siguen valiendo con respuesta.
        assert_eq!(leido(&claro_con(TEXTO | LLEVA_RESPUESTA, &a, b"pepa", &[b'x'; MAX_TEXTO5 + 1])), Hecho::Nada);
        assert_eq!(leido(&claro_con(AUDIO | LLEVA_RESPUESTA, &a, b"pepa", &[1, 0, 5])), Hecho::Nada);
        assert_eq!(leido(&claro_con(TEXTO | LLEVA_RESPUESTA, &a, &[b'n'; MAX_APODO + 1], b"hola")), Hecho::Nada);

        // Un marco que anuncia una respuesta y se corta antes, en ella o después: nada, sin pánico.
        let entero = claro_con(TEXTO | LLEVA_RESPUESTA | LLEVA_LLAVE, &[[7u8; 32].as_slice(), &a].concat(), b"pepa", b"hola");
        let fin = 1 + 32 + 16 + 1 + 4 + 3 + 4;
        assert!(matches!(leido(&entero), Hecho::Mensaje { responde: Some(x), .. } if x == a));
        for corte in 0..fin {
            assert!(partir(&entero[..corte]).is_none(), "corte {corte}");
        }
        assert!(partir(&entero[..fin]).is_some());
        let sin_llave = claro_con(TEXTO | LLEVA_RESPUESTA, &a, b"pepa", b"hola");
        for corte in 0..1 + 16 + 1 + 4 + 3 + 4 {
            assert!(partir(&sin_llave[..corte]).is_none(), "corte {corte}");
        }
        // Lo mismo dentro de un marco auténtico. Uno más corto que el mínimo (cualquier claro de menos
        // de 64 bytes) ni se mira.
        let mut corto = vec![TEXTO | LLEVA_RESPUESTA];
        corto.extend_from_slice(&a[..15]);
        for claro in [&corto[..], &[TEXTO | LLEVA_RESPUESTA], &[IMAGEN | LLEVA_RESPUESTA | LLEVA_LLAVE], &entero[..fin - 1]] {
            assert!(marco(&r, 0, &lugar, &yo, claro).len() < MIN_DATOS);
            assert_eq!(leido(claro), Hecho::Nada);
        }
        // Y uno de 64 bytes justos (sin relleno) que se queda sin lugar: el apodo dice 32 y hay 14; el
        // largo del cuerpo dice más de lo que queda.
        let mut justo = [&[TEXTO | LLEVA_RESPUESTA | LLEVA_LLAVE][..], &[7; 32], &a, &[32], &[b'n'; 14]].concat();
        assert_eq!((justo.len(), leido(&justo)), (64, Hecho::Nada));
        justo[49] = 8;
        justo[58..61].copy_from_slice(&[0, 0, 4]);
        assert_eq!(leido(&justo), Hecho::Nada);
        justo[58..61].copy_from_slice(&[0, 0, 3]);
        assert!(matches!(leido(&justo), Hecho::Mensaje { responde: Some(x), cuerpo: Cuerpo::Texto(t), .. } if x == a && t == "nnn"));
        // Un claro con el bit y lo demás en cero (el relleno es de ceros, así que no se distingue de uno
        // cortado después del tipo): la respuesta son ceros y el apodo y el texto quedan vacíos. Es un
        // mensaje vacío, no un error ni un pánico.
        let mut ceros = vec![0u8; 64];
        ceros[0] = TEXTO | LLEVA_RESPUESTA;
        assert_eq!(leido(&ceros), respuesta("", texto(""), [0; 16]));
        let mut con_ceros = [0u8; 16];
        con_ceros[..5].copy_from_slice(&a[..5]);
        assert_eq!(leido(&claro_con(TEXTO | LLEVA_RESPUESTA, &a[..5], b"", b"")), respuesta("", texto(""), con_ceros));

        // En la dirección de control, un marco con el bit no es control (ni con una mudanza bien hecha adentro).
        let mut copia = r.clone();
        let sucesor = r.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap();
        let cuerpo = cuerpo_mudanza(&r, &serie::<32>(0xc0), 1, 1, sucesor.lugar, 5);
        let de_control = lugar_control(&r, 0);
        let bien = marco(&r, 0, &de_control, &yo, &claro_con(MUDANZA, &[], b"pepa", &cuerpo));
        let con_bit = marco(&r, 0, &de_control, &yo, &claro_con(MUDANZA | LLEVA_RESPUESTA, &a, b"pepa", &cuerpo));
        assert_eq!(copia.leer_control(0, &yo, &yo.direccion, &con_bit, (100, 0)), Control::Nada);
        assert!(mismo_estado(&copia, &r));
        assert!(matches!(copia.leer_control(0, &yo, &yo.direccion, &bien, (100, 0)), Control::Mudanza { .. }));
    }

    #[test]
    fn largos_con_respuesta() {
        let (r, yo) = (sala_fija(), wallet(7));
        let a = Some([9u8; 16]);
        let largo = |apodo: &str, t: &str, con_llave: bool, responde| {
            r.sellar(&yo, apodo, &texto(t), con_llave, responde).unwrap().datos.len()
        };
        // Una respuesta corta cuesta lo mismo que un mensaje corto: el marco más chico (112 bytes).
        assert_eq!(largo("zorzal", "hola", false, a), MIN_DATOS);
        assert_eq!(largo("zorzal", "hola", false, a), largo("zorzal", "hola", false, None));
        // Son 16 bytes menos de lugar: apodo + texto (que no se comprime) hasta 43 bytes entra en 112 (sin
        // respuesta, 59).
        assert_eq!(largo("zorzal", &sin_repetir(37), false, a), 112);
        assert_eq!(largo("zorzal", &sin_repetir(38), false, a), 176);
        assert_eq!(largo("zorzal", &sin_repetir(53), false, None), 112);
        // Con la llave (los primeros mensajes de alguien en un tramo): hasta 11 bytes; después, 176.
        assert_eq!(largo("zorzal", &sin_repetir(5), true, a), 112);
        assert_eq!(largo("zorzal", &sin_repetir(6), true, a), 176);
        assert_eq!(largo("zorzal", &sin_repetir(69), true, a), 176);
        assert_eq!(largo("zorzal", &sin_repetir(70), true, a), 240);
        // Hasta 2 KiB (escalones de 64), nunca más que un escalón por encima del mismo mensaje sin respuesta;
        // arriba (Padmé), nunca menos.
        for n in [0, 1, 37, 38, 100, 101, 500, 1000] {
            let (con, sin) = (largo("zorzal", &sin_repetir(n), false, a), largo("zorzal", &sin_repetir(n), false, None));
            assert!(con == sin || con == sin + 64, "{n}: {sin} → {con}");
        }
        let (con, sin) = (largo("zorzal", &sin_repetir(MAX_TEXTO5), false, a), largo("zorzal", &sin_repetir(MAX_TEXTO5), false, None));
        assert!(con >= sin, "{sin} → {con}");
        // La nota de voz y la imagen más grandes, con llave, respuesta y el apodo más largo, entran en un marco.
        let nota = Cuerpo::Audio { codec: CODEC_OPUS, ds: 500, bytes: vec![7; MAX_AUDIO] };
        let llena = r.sellar(&yo, &"n".repeat(MAX_APODO), &nota, true, a).unwrap();
        assert_eq!(llena.datos.len(), MAX_DATOS);
        assert!(matches!(r.leer(0, &yo.direccion, &llena.datos, (99, 0)), Hecho::Mensaje { cuerpo, responde, .. } if cuerpo == nota && responde == a));
        let llena = r.sellar(&yo, &"n".repeat(MAX_APODO), &foto(MAX_LADO, MAX_LADO, vec![7; MAX_IMAGEN]), true, a).unwrap();
        assert!(llena.datos.len() <= MAX_DATOS);
        assert!(matches!(r.leer(0, &yo.direccion, &llena.datos, (99, 0)), Hecho::Mensaje { responde, .. } if responde == a));
    }

    #[test]
    fn atado_a_sala_tramo_lugar_y_wallet() {
        let (r, yo, otro) = (sala_fija(), wallet(7), wallet(8));
        let tramo = &r.tramos[0];
        let claro = armar_claro(TEXTO, None, None, "pepa", &[b"hola"]).unwrap();
        let con = |id_sala: &[u8; 16], n: u32, para: Lugar, de: &Wallet| {
            sellar_marco(&tramo.secreto, id_sala, n, &para, &de.direccion, &serie(0x40), &claro).unwrap()
        };
        let abre = |datos: &[u8]| r.leer(0, &yo.direccion, datos, (99, 0)) != Hecho::Nada;
        let bueno = con(&r.id_sala, 0, tramo.lugar, &yo);
        assert!(abre(&bueno));
        assert!(!abre(&con(&[9; 16], 0, tramo.lugar, &yo)));
        assert!(!abre(&con(&r.id_sala, 1, tramo.lugar, &yo)));
        // Otra cadena u otra dirección: el detector coincide (no entran en las claves), el descifrado no.
        let otra_cadena = con(&r.id_sala, 0, Lugar { chain_id: 10, ..tramo.lugar }, &yo);
        let otra_direccion = con(&r.id_sala, 0, Lugar { direccion: [5; 20], ..tramo.lugar }, &yo);
        for datos in [&otra_cadena, &otra_direccion] {
            assert!(detecta(&tramo.secreto, &r.id_sala, 0, &yo.direccion, datos));
            assert!(!abre(datos));
        }
        // Copiado desde otra wallet.
        assert_eq!(r.leer(0, &otro.direccion, &bueno, (99, 0)), Hecho::Nada);
        assert!(!abre(&con(&r.id_sala, 0, tramo.lugar, &otro)));
        // Otra sala con el mismo secreto y la misma dirección.
        let mut otra = Recorrido::nueva_con(Zeroizing::new([1; 32]), tramo.secreto.clone(), CADENA, 99).unwrap();
        otra.tramos[0].lugar = tramo.lugar;
        assert_eq!(otra.leer(0, &yo.direccion, &bueno, (99, 0)), Hecho::Nada);
        // Un bit cambiado en cualquier byte.
        for i in 0..bueno.len() {
            let mut tocado = bueno.clone();
            tocado[i] ^= 1;
            assert!(!abre(&tocado), "byte {i}");
        }
    }

    #[test]
    fn control_solo_en_su_direccion() {
        let (mut r, yo) = (sala_fija(), wallet(7));
        let (sala, de_control) = (r.tramos[0].lugar, lugar_control(&r, 0));
        let pos = (100, 0);
        let sucesor = r.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap();
        let bien = r.sellar_mudanza(&yo, "pepa", &sucesor).unwrap();
        assert_eq!(bien.para, de_control);
        // La misma mudanza, sellada para la dirección de la sala.
        let claro = descifrar(&r.tramos[0].secreto, &r.id_sala, 0, &de_control, &yo.direccion, &bien.datos).unwrap();
        let en_sala = marco(&r, 0, &sala, &yo, &claro);
        assert_eq!(r.leer(0, &yo.direccion, &en_sala, pos), Hecho::Nada);
        assert_eq!(r.leer_control(0, &yo, &yo.direccion, &en_sala, pos), Control::Nada);
        // El marco de control no es contenido.
        assert_eq!(r.leer(0, &yo.direccion, &bien.datos, pos), Hecho::Nada);
        // Un texto sellado para la dirección de control.
        let en_control = marco(&r, 0, &de_control, &yo, &armar_claro(TEXTO, None, None, "pepa", &[b"hola"]).unwrap());
        assert_eq!(r.leer_control(0, &yo, &yo.direccion, &en_control, pos), Control::Nada);
        assert_eq!(r.leer(0, &yo.direccion, &en_control, pos), Hecho::Nada);
        // Y un texto bien mandado tampoco es control.
        let texto_bien = r.sellar(&yo, "pepa", &texto("hola"), false, None).unwrap();
        assert_eq!(texto_bien.para, sala);
        assert_eq!(r.leer_control(0, &yo, &yo.direccion, &texto_bien.datos, pos), Control::Nada);
        assert!(r.tramos.len() == 1 && r.tramos[0].fin.is_none());
        // La mudanza, en su dirección, sí.
        assert!(matches!(r.leer_control(0, &yo, &yo.direccion, &bien.datos, pos), Control::Mudanza { .. }));
    }

    /// Una invitación v5 con esos campos, con la suma bien calculada.
    fn invitacion_cruda(control_pub: &[u8; 32], t: &Tramo, cert: &[u8; 64]) -> String {
        let mut b = [
            &[VERSION][..],
            control_pub,
            &[t.clase],
            &t.n.to_be_bytes(),
            &t.lugar.chain_id.to_be_bytes(),
            &t.lugar.direccion,
            &t.desde_bloque.to_be_bytes(),
            &t.secreto[..],
            cert,
        ]
        .concat();
        let control = Sha256::digest(&b);
        b.extend_from_slice(&control[..4]);
        format!("{PREFIJO_SALA5}{}", hex::encode_upper(b))
    }

    /// Como `invitacion_cruda`, con el certificado firmado por `semilla` sobre esos mismos campos.
    fn invitacion_firmada(semilla: &[u8; 32], t: &Tramo) -> String {
        let control_pub = SigningKey::from_bytes(semilla).verifying_key().to_bytes();
        let id_sala = id_de(&control_pub);
        let huella = huella_de(&t.secreto, &id_sala, t.n);
        let cert = firmar(semilla, &descriptor(&id_sala, t.clase, t.n, &t.lugar, t.desde_bloque, &huella, &t.autores));
        invitacion_cruda(&control_pub, t, &cert)
    }

    #[test]
    fn invitacion5_ida_y_vuelta() {
        let r = Recorrido::nueva(CADENA, 99).unwrap();
        let texto = r.invitacion().unwrap();
        assert!(texto.starts_with(PREFIJO_SALA5) && texto.len() == 355);
        let partida = format!("  {}\n{}\t{} ", &texto[..40], &texto[40..200], &texto[200..]);
        for variante in [texto.to_string(), texto.to_lowercase(), partida] {
            let otro = Recorrido::de_invitacion(&variante).unwrap();
            assert!(mismo_estado(&otro, &r));
            assert!(otro.semilla_control.is_none() && !otro.soy_admin() && otro.vivo() == Some(0));
            assert_eq!(otro.invitacion().unwrap(), texto);
        }

        let falla = |t: &str| Recorrido::de_invitacion(t).err().expect("tiene que fallar").to_string();
        // Cortada, con un carácter de más, con algo que no es hex.
        assert_eq!(falla(&texto[..texto.len() - 1]), ERROR_INVITACION);
        assert_eq!(falla(&texto[..texto.len() - 2]), ERROR_INVITACION);
        assert_eq!(falla(&format!("{}00", texto.as_str())), ERROR_INVITACION);
        assert_eq!(falla(&format!("{}ZZ", &texto[..texto.len() - 2])), ERROR_INVITACION);
        assert_eq!(falla(PREFIJO_SALA5), ERROR_INVITACION);
        assert_eq!(falla("hola"), "not a Phunes invite");
        // Otro prefijo parecido, tampoco; ni con algo delante (un link: ya no hay).
        assert_eq!(falla(&format!("PHUNES4:04{}", "00".repeat(52))), "not a Phunes invite");
        assert_eq!(falla(&format!("https://example.org/#{}", texto.as_str())), "not a Phunes invite");
        assert_eq!(falla(&format!("x{}", texto.as_str())), "not a Phunes invite");
        assert_eq!(falla(""), "not a Phunes invite");
        assert_eq!(falla(&"A".repeat(MAX_INVITACION + 1)), ERROR_INVITACION);
        // Un carácter cambiado en cualquier lugar: no pasa la suma.
        for i in (PREFIJO_SALA5.len()..texto.len()).step_by(7) {
            let mut mal = texto.to_string();
            mal.replace_range(i..i + 1, if &mal[i..i + 1] == "0" { "1" } else { "0" });
            assert_eq!(falla(&mal), ERROR_INVITACION, "carácter {i}");
        }

        // Con la suma bien: lo que decide es el certificado.
        let semilla = r.semilla_control.clone().unwrap();
        let (publica, tramo) = (r.control_pub, r.tramos[0].clone());
        assert_eq!(invitacion_cruda(&publica, &tramo, &tramo.cert), texto.as_str());
        assert_eq!(invitacion_firmada(&semilla, &tramo), texto.as_str());
        let mut cert = tramo.cert;
        cert[10] ^= 1;
        assert_eq!(falla(&invitacion_cruda(&publica, &tramo, &cert)), ERROR_INVITACION);
        // Cualquier campo cambiado bajo el mismo certificado.
        let cambiado = |f: fn(&mut Tramo)| {
            let mut t = tramo.clone();
            f(&mut t);
            t
        };
        for t in [
            cambiado(|t| t.lugar.chain_id = 10),
            cambiado(|t| t.lugar.direccion[0] ^= 1),
            cambiado(|t| t.desde_bloque = 98),
            cambiado(|t| t.secreto[0] ^= 1),
            cambiado(|t| (t.n, t.clase) = (1, 1)),
            cambiado(|t| (t.n, t.clase) = (1, 2)),
        ] {
            assert_eq!(falla(&invitacion_cruda(&publica, &t, &tramo.cert)), ERROR_INVITACION);
            // Firmado por el admin, ese mismo tramo sí entra.
            assert!(Recorrido::de_invitacion(&invitacion_firmada(&semilla, &t)).is_ok());
        }
        // El certificado de otra sala (mismo secreto, lugar y bloque), y la clave de otra con el nuestro.
        let otra = Recorrido::nueva_con(Zeroizing::new([1; 32]), tramo.secreto.clone(), CADENA, 99).unwrap();
        let mut copia = otra.tramos[0].clone();
        copia.lugar = tramo.lugar;
        assert_eq!(falla(&invitacion_cruda(&publica, &tramo, &otra.tramos[0].cert)), ERROR_INVITACION);
        assert_eq!(falla(&invitacion_cruda(&otra.control_pub, &tramo, &tramo.cert)), ERROR_INVITACION);
        assert_eq!(falla(&invitacion_cruda(&publica, &copia, &copia.cert)), ERROR_INVITACION);
        // Bien firmadas, pero con campos que no se aceptan.
        for t in [
            cambiado(|t| t.desde_bloque = 0),
            cambiado(|t| t.lugar.chain_id = 0),
            cambiado(|t| t.lugar.direccion = [0; 20]),
            cambiado(|t| t.clase = 1),
            cambiado(|t| t.clase = 3),
            cambiado(|t| t.n = 1),
            cambiado(|t| (t.n, t.clase) = (2, 3)),
        ] {
            assert_eq!(falla(&invitacion_firmada(&semilla, &t)), ERROR_INVITACION);
        }
        // Otra versión, y una clave pública que no es un punto de la curva.
        let mut b = hex::decode(&texto[PREFIJO_SALA5.len()..]).unwrap();
        b[0] = 6;
        let n = b.len() - 4;
        let suma = Sha256::digest(&b[..n]);
        b[n..].copy_from_slice(&suma[..4]);
        assert_eq!(falla(&format!("{PREFIJO_SALA5}{}", hex::encode(&b))), ERROR_INVITACION);
        let no_punto = (0u8..=255).map(|i| [i; 32]).find(|p| VerifyingKey::from_bytes(p).is_err()).unwrap();
        assert_eq!(falla(&invitacion_cruda(&no_punto, &tramo, &tramo.cert)), ERROR_INVITACION);
        // Verificación estricta: con el punto neutro como clave, la firma (neutro, 0) vale para cualquier
        // mensaje en la verificación común de Ed25519. Acá no vale, ni sola ni en una invitación.
        let (mut neutro, mut firma_neutra) = ([0u8; 32], [0u8; 64]);
        (neutro[0], firma_neutra[0]) = (1, 1);
        let comun = VerifyingKey::from_bytes(&neutro).unwrap();
        assert!(ed25519_dalek::Verifier::verify(&comun, b"x", &Signature::from_bytes(&firma_neutra)).is_ok());
        assert!(!verificar(&neutro, b"x", &firma_neutra));
        assert_eq!(falla(&invitacion_cruda(&neutro, &tramo, &firma_neutra)), ERROR_INVITACION);
    }

    #[test]
    fn texto_limpio() {
        // Los saltos de línea quedan; `\r\n`, `\r` y los separadores de Unicode pasan a `\n`.
        assert_eq!(limpiar_texto("uno\ndos"), "uno\ndos");
        assert_eq!(limpiar_texto("uno\r\ndos\rtres\u{2028}cuatro\u{2029}cinco"), "uno\ndos\ntres\ncuatro\ncinco");
        // Los demás caracteres de control y los de dirección de texto, como en `limpiar`: un espacio.
        assert_eq!(limpiar_texto("a\x1b[31mb\u{202E}c\td\0e\u{7f}f\u{85}g"), "a [31mb c d e f g");
        assert_eq!(limpiar_texto("a\u{200E}b\u{200F}c\u{2066}d\u{2069}e"), "a b c d e");
        // Sin blancos al final de cada renglón (los de adelante quedan: la sangría de un bloque de código).
        assert_eq!(limpiar_texto("uno  \n  dos\t\n tres \u{a0}"), "uno\n  dos\n tres");
        // A lo sumo un renglón vacío seguido; uno que era solo blancos cuenta como vacío.
        assert_eq!(limpiar_texto("a\n\nb"), "a\n\nb");
        assert_eq!(limpiar_texto("a\n\n\nb\n\n\n\n\nc"), "a\n\nb\n\nc");
        assert_eq!(limpiar_texto("a\n \n\t\n  \nb"), "a\n\nb");
        assert_eq!(limpiar_texto("a\r\n\r\n\r\nb"), "a\n\nb");
        assert_eq!(limpiar_texto("\n\n\n\na\n\n\n"), "\n\na\n\n");
        assert_eq!(limpiar_texto(""), "");
        assert_eq!(limpiar_texto(" \n \n "), "\n\n");
        // Lo demás no se toca, y limpiar dos veces da lo mismo.
        let comun = "hola ñandú 🙂 **negrita** `código` > cita\n- uno\n- dos";
        assert_eq!(limpiar_texto(comun), comun);
        for t in ["a\r\n\r\n\r\nb  \n", "x\u{202E}y\n\n\n\n", " \n \n ", "uno\ndos"] {
            let limpio = limpiar_texto(t);
            assert_eq!(limpiar_texto(&limpio), limpio);
            assert!(limpio.len() <= t.len(), "limpiar no alarga");
        }
        // `limpiar` (los nombres) sigue igual: todo en un renglón.
        assert_eq!(limpiar("uno\ndos\r\ntres"), "uno dos  tres");
    }

    #[test]
    fn texto_largo_y_con_renglones() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let ida = |t: &str| r.leer(0, &yo.direccion, &r.sellar(&yo, "", &texto(t), false, None).unwrap().datos, (99, 0));
        // Los saltos de línea van y vuelven.
        let varios = "uno\ndos\n\ntres\n  con sangría";
        assert_eq!(ida(varios), mensaje("", texto(varios)));
        // Lo que se sella ya va limpio: quien lee recibe lo mismo que ve quien lo mandó.
        assert_eq!(ida("uno\r\ndos  \n\n\n\ntres\x07"), mensaje("", texto("uno\ndos\n\ntres")));
        let s = r.sellar_con(&serie(0x40), &yo, "", &texto("uno\r\ndos  "), false, None).unwrap();
        assert_eq!(s.datos, r.sellar_con(&serie(0x40), &yo, "", &texto("uno\ndos"), false, None).unwrap().datos);
        // Un marco armado a mano con saltos de más y controles: se lee limpio.
        let crudo = b"a\r\n\r\n\r\n\r\nb\x1b[2J\rc";
        let lee = |claro: &[u8]| r.leer(0, &yo.direccion, &marco(&r, 0, &lugar, &yo, claro), (99, 0));
        assert_eq!(lee(&claro_crudo(TEXTO, b"", crudo.len(), crudo)), mensaje("", texto("a\n\nb [2J\nc")));

        // El tope: 16 000 bytes (no caracteres). Justo entra, uno más no; al sellar y al leer.
        assert_eq!(MAX_TEXTO5, 16_000);
        let lleno = "ñ".repeat(MAX_TEXTO5 / 2);
        assert_eq!(lleno.len(), MAX_TEXTO5);
        assert_eq!(ida(&lleno), mensaje("", texto(&lleno)));
        let renglones = "0123456789abcde\n".repeat(MAX_TEXTO5 / 16);
        assert_eq!(renglones.len(), MAX_TEXTO5);
        // (Lo último es un salto de línea: queda.)
        assert_eq!(ida(&renglones), mensaje("", texto(&renglones)));
        for de_mas in [format!("{lleno}x"), "x".repeat(MAX_TEXTO5 + 1), "x".repeat(MAX_DATOS)] {
            let error = r.sellar(&yo, "", &texto(&de_mas), false, None).err().map(|e| e.to_string());
            assert_eq!(error.as_deref(), Some("message is too long"));
            assert_eq!(r.sellar(&yo, "", &texto(&de_mas), true, Some(serie(0xa0))).err().map(|e| e.to_string()).as_deref(), Some("message is too long"));
        }
        assert_eq!(lee(&claro_crudo(TEXTO, b"", MAX_TEXTO5, &[b'x'; MAX_TEXTO5])), mensaje("", texto(&"x".repeat(MAX_TEXTO5))));
        assert_eq!(lee(&claro_crudo(TEXTO, b"", MAX_TEXTO5 + 1, &[b'x'; MAX_TEXTO5 + 1])), Hecho::Nada);
        // El marco más grande de un texto (con llave, respuesta y el apodo más largo): sin comprimir (si
        // comprimido no fuera más chico) mediría esto, lejos del tope de un marco, que no cambia. Nunca más.
        assert_eq!(48 + largo_relleno(1 + 32 + 16 + 1 + MAX_APODO + 3 + MAX_TEXTO5), 16_432);
        let sin_comprimir = sin_repetir(MAX_TEXTO5);
        let mayor = r.sellar(&yo, &"n".repeat(MAX_APODO), &texto(&sin_comprimir), true, Some(serie(0xa0))).unwrap();
        assert!(mayor.datos.len() <= 16_432);
        assert_eq!(ida(&sin_comprimir), mensaje("", texto(&sin_comprimir)));
        assert_eq!((MAX_DATOS, MIN_DATOS), (61_488, 112));
        // Uno que se repite, comprimido: mucho menos.
        let comprimido = r.sellar(&yo, &"n".repeat(MAX_APODO), &texto(&lleno), true, Some(serie(0xa0))).unwrap();
        assert!(comprimido.datos.len() < 1000, "{}", comprimido.datos.len());
        // Un texto nunca mide más que sin comprimir.
        assert!(r.sellar(&yo, "", &texto(&sin_repetir(1000)), false, None).unwrap().datos.len() <= 48 + largo_relleno(1 + 1 + 3 + 1000));
    }

    #[test]
    fn llave_por_wallet_y_sala() {
        let (r, yo) = (sala_fija(), wallet(7));
        let (x, llave) = llave_de(&yo.clave, &r.id_sala);
        assert_eq!(llave_de(&yo.clave, &r.id_sala).1, llave);
        assert_eq!(x25519(*x, X25519_BASEPOINT_BYTES), llave);
        assert!(llave_valida(&llave));
        assert_ne!(llave_de(&yo.clave, &[9; 16]).1, llave);
        assert_ne!(llave_de(&wallet(8).clave, &r.id_sala).1, llave);
        assert_ne!(*x, *yo.clave);
        for punto in ORDEN_CHICO {
            assert!(!llave_valida(&fijo(punto)), "{punto}");
        }
    }

    #[test]
    fn mudanza_sigue() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let (mut m1, mut m2) = (invitado(&admin), invitado(&admin));
        let a = Lugar { chain_id: 10, direccion: admin.dir_siguiente(10).unwrap() };
        let sucesor = admin.preparar_mudanza(a, 0).unwrap();
        // Preparar no cambia nada; el bloque 0 pasa a 1.
        assert!(admin.tramos.len() == 1 && admin.vivo() == Some(0) && sucesor.desde_bloque == 1);
        let s = admin.sellar_mudanza(&admin_w, "ana", &sucesor).unwrap();
        assert_eq!((s.n, s.para), (0, lugar_control(&admin, 0)));
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1), (&mut m2, &w2)] {
            assert_eq!(
                r.leer_control(0, yo, &admin_w.direccion, &s.datos, (150, 4)),
                Control::Mudanza { apodo: "ana".into(), a }
            );
            assert_eq!(r.tramos.len(), 2);
            assert!(mismo_tramo(&r.tramos[1], &sucesor) && r.tramos[1].fin.is_none());
            assert_eq!(r.tramos[0].fin, Some(Fin { bloque: 150, indice: 4 }));
            assert!(r.tramos[0].cerrado() && !r.tramos[1].cerrado());
            assert_eq!(r.vivo(), Some(1));
            assert!(r.sin_dueno(0) && r.sin_dueno(1));
            assert_eq!(r.dir_control(1), Some(dir_control_de(&r.id_sala, 10, 1)));
        }
        assert_eq!(m1.invitacion(), admin.invitacion());
        assert_eq!(m2.invitacion(), admin.invitacion());
        // Se siguen leyendo en el tramo nuevo, y lo que se sella va para allá.
        let s = m1.sellar(&w1, "uno", &texto("llegué"), true, None).unwrap();
        assert_eq!((s.n, s.para), (1, a));
        assert!(
            matches!(m2.leer(1, &w1.direccion, &s.datos, (1, 0)), Hecho::Mensaje { cuerpo, .. } if cuerpo == texto("llegué"))
        );
        assert_eq!(m2.leer(0, &w1.direccion, &s.datos, (120, 0)), Hecho::Nada);
        // Una dirección elegida a mano no es "sin dueño".
        let s = admin.sellar_mudanza(
            &admin_w,
            "ana",
            &admin.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 9).unwrap(),
        );
        assert!(matches!(m1.leer_control(1, &w1, &admin_w.direccion, &s.unwrap().datos, (9, 0)), Control::Mudanza { .. }));
        assert!(!m1.sin_dueno(2) && !m1.sin_dueno(3));
    }

    #[test]
    fn mudanza_invalida() {
        let (r, yo) = (sala_fija(), wallet(7));
        let semilla: [u8; 32] = serie(0xc0);
        let (aca, alla) = (r.tramos[0].lugar, Lugar { chain_id: 10, direccion: [3; 20] });
        let intenta = |cuerpo: &[u8], pos: (u64, u64)| {
            let mut copia = r.clone();
            let c = copia.leer_control(0, &yo, &yo.direccion, &control(&r, &yo, MUDANZA, cuerpo), pos);
            assert!(
                c != Control::Nada || (copia.tramos.len() == 1 && copia.tramos[0].fin.is_none() && copia.vivo() == Some(0))
            );
            c
        };
        let bien = cuerpo_mudanza(&r, &semilla, 1, 1, alla, 5);
        for (caso, cuerpo) in [
            ("otro n", cuerpo_mudanza(&r, &semilla, 1, 2, alla, 5)),
            ("n = 0", cuerpo_mudanza(&r, &semilla, 1, 0, alla, 5)),
            ("mismo lugar", cuerpo_mudanza(&r, &semilla, 1, 1, aca, 5)),
            ("dirección cero", cuerpo_mudanza(&r, &semilla, 1, 1, Lugar { chain_id: 10, direccion: [0; 20] }, 5)),
            ("cadena cero", cuerpo_mudanza(&r, &semilla, 1, 1, Lugar { chain_id: 0, direccion: [3; 20] }, 5)),
            ("bloque cero", cuerpo_mudanza(&r, &semilla, 1, 1, alla, 0)),
            ("otra clave", cuerpo_mudanza(&r, &[1; 32], 1, 1, alla, 5)),
            ("certificado de CLAVE", cuerpo_mudanza(&r, &semilla, 2, 1, alla, 5)),
            ("certificado de génesis", cuerpo_mudanza(&r, &semilla, 0, 1, alla, 5)),
            ("un byte de más", [&bien[..], &[0]].concat()),
            ("un byte de menos", bien[..bien.len() - 1].to_vec()),
            ("vacío", vec![]),
        ] {
            assert_eq!(intenta(&cuerpo, (100, 0)), Control::Nada, "{caso}");
        }
        // Un campo cambiado después de firmar.
        for i in [0, 3, 4, 11, 12, 31, 32, 39, 40, 103] {
            let mut tocado = bien.clone();
            tocado[i] ^= 1;
            assert_eq!(intenta(&tocado, (100, 0)), Control::Nada, "byte {i}");
        }
        // Antes del bloque de inicio del tramo no cuenta (K1); desde ahí, sí.
        assert_eq!(intenta(&bien, (98, 9)), Control::Nada);
        assert_eq!(intenta(&bien, (99, 0)), Control::Mudanza { apodo: "x".into(), a: alla });
    }

    #[test]
    fn clave_adentro_y_afuera() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let (mut m1, mut m2) = (invitado(&admin), invitado(&admin));
        let s = admin.sellar_clave(&admin_w, "ana", 300, &[par(&w1, &admin)]).unwrap();
        assert_eq!((s.n, s.para), (0, lugar_control(&admin, 0)));
        let mut quienes = vec![admin_w.direccion, w1.direccion];
        quienes.sort();
        let pos = (310, 2);
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1)] {
            assert_eq!(
                r.leer_control(0, yo, &admin_w.direccion, &s.datos, pos),
                Control::Clave { apodo: "ana".into(), quienes: quienes.clone(), adentro: true }
            );
            assert!(r.tramos.len() == 2 && r.bloqueo.is_none() && r.vivo() == Some(1));
        }
        assert_eq!(
            m2.leer_control(0, &w2, &admin_w.direccion, &s.datos, pos),
            Control::Clave { apodo: "ana".into(), quienes, adentro: false }
        );
        // Adentro: el mismo tramo, en el mismo lugar, con un secreto que no sale del anterior.
        let nuevo = &admin.tramos[1];
        assert!(mismo_tramo(nuevo, &m1.tramos[1]));
        assert_eq!((nuevo.n, nuevo.clase, nuevo.lugar, nuevo.desde_bloque), (1, 2, admin.tramos[0].lugar, 300));
        assert!(nuevo.secreto != admin.tramos[0].secreto);
        assert!(nuevo.secreto != secreto_mudanza(&admin.tramos[0].secreto, &admin.id_sala, 1));
        assert!(admin.certificado(nuevo));
        // Afuera: bloqueo con el número y la huella del tramo que no tiene.
        assert_eq!(m2.bloqueo, Some(Bloqueo { n: 1, huella: huella_de(&nuevo.secreto, &admin.id_sala, 1) }));
        assert!(m2.tramos.len() == 1 && m2.vivo().is_none() && m2.invitacion().is_none());
        assert!(m2.sellar(&w2, "dos", &texto("hola"), false, None).is_err());
        assert_eq!(m2.dir_siguiente(CADENA), None);
        // Todos cierran el tramo en la misma posición.
        for r in [&admin, &m1, &m2] {
            assert_eq!(r.tramos[0].fin, Some(Fin { bloque: 310, indice: 2 }));
        }
        // Lo nuevo no lo lee el que quedó afuera (ni con las claves del tramo viejo).
        let s = m1.sellar(&w1, "uno", &texto("entre nosotros"), false, None).unwrap();
        assert!(matches!(admin.leer(1, &w1.direccion, &s.datos, (311, 0)), Hecho::Mensaje { .. }));
        m2.tramos[0].fin = None;
        assert_eq!(m2.leer(0, &w1.direccion, &s.datos, (311, 0)), Hecho::Nada);
        // La invitación nueva lo vuelve a meter.
        m2.tramos[0].fin = Some(Fin { bloque: 310, indice: 2 });
        assert_eq!(m2.fusionar(&invitado(&admin)), Fusion::Avanza);
        assert!(mismo_estado(&m2, &m1));
    }

    #[test]
    fn clave_invalida() {
        let (r, yo, otro) = (sala_fija(), wallet(7), wallet(8));
        let semilla: [u8; 32] = serie(0xc0);
        let (efimera, s1): ([u8; 32], [u8; 32]) = (serie(0x60), serie(0xa0));
        let huella = huella_de(&s1, &r.id_sala, 1);
        let (yo_par, otro_par) = (par(&yo, &r), par(&otro, &r));
        let mut plantel = vec![yo_par, otro_par];
        plantel.sort();
        let arma = |semilla: &[u8; 32], plantel: &[([u8; 20], [u8; 32])]| {
            armar_clave(semilla, &r.id_sala, &r.tramos[0], &yo.direccion, 120, &efimera, &s1, &huella, plantel).unwrap().0
        };
        let intenta = |de: &Wallet, cuerpo: &[u8]| {
            let mut copia = r.clone();
            let c = copia.leer_control(0, &yo, &de.direccion, &control(&r, de, CLAVE, cuerpo), (130, 0));
            let intacto = copia.tramos.len() == 1 && copia.tramos[0].fin.is_none() && copia.bloqueo.is_none();
            assert!(c != Control::Nada || intacto);
            c
        };
        let bien = arma(&semilla, &plantel);
        assert_eq!(bien.len(), 189 + 68 * 2);
        let sin_firma = bien[..bien.len() - 64].to_vec();

        // Sin firma, con la firma en cero, con la firma de otra clave (certificado bueno).
        assert_eq!(intenta(&yo, &sin_firma), Control::Nada);
        assert_eq!(intenta(&yo, &[&sin_firma[..], &[0; 64]].concat()), Control::Nada);
        let mut ajena = bien.clone();
        refirmar(&r, &[1; 32], &yo, &mut ajena);
        assert_eq!(intenta(&yo, &ajena), Control::Nada);
        // Todo firmado por otra clave.
        assert_eq!(intenta(&yo, &arma(&[1; 32], &plantel)), Control::Nada);
        // El plantel cambiado después de firmar: una wallet, un sobre, la efímera, la cuenta.
        for i in [125, 144, 145, 192, 193, 260, 92, 123, 124] {
            let mut tocado = bien.clone();
            tocado[i] ^= 1;
            assert_eq!(intenta(&yo, &tocado), Control::Nada, "byte {i}");
        }
        // Una entrada sacada o agregada sin volver a firmar.
        let recortado = [&bien[..124], &[1], &bien[125..193], &bien[bien.len() - 64..]].concat();
        assert_eq!(intenta(&yo, &recortado), Control::Nada);
        // Firmadas por el admin, pero mal formadas: wallets repetidas o desordenadas, cuenta 0, largo.
        assert_eq!(intenta(&yo, &arma(&semilla, &[yo_par, yo_par])), Control::Nada);
        assert_eq!(intenta(&yo, &arma(&semilla, &[plantel[1], plantel[0]])), Control::Nada);
        assert_eq!(intenta(&yo, &arma(&semilla, &[])), Control::Nada);
        let mut cuenta_de_mas = arma(&semilla, &[yo_par]);
        cuenta_de_mas[124] = 2;
        refirmar(&r, &semilla, &yo, &mut cuenta_de_mas);
        assert_eq!(intenta(&yo, &cuenta_de_mas), Control::Nada);
        let mut cuenta_de_menos = bien.clone();
        cuenta_de_menos[124] = 1;
        refirmar(&r, &semilla, &yo, &mut cuenta_de_menos);
        assert_eq!(intenta(&yo, &cuenta_de_menos), Control::Nada);
        let mut con_cola = [&sin_firma[..], &[0], &[0; 64]].concat();
        refirmar(&r, &semilla, &yo, &mut con_cola);
        assert_eq!(intenta(&yo, &con_cola), Control::Nada);
        assert_eq!(intenta(&yo, &[]), Control::Nada);
        assert_eq!(intenta(&yo, &bien[..100]), Control::Nada);
        // Otro n, bloque 0 u otra huella, vueltos a firmar: no los cubre el certificado.
        for (i, valor) in [(3, 2), (11, 0), (12, 0xff)] {
            let mut tocado = bien.clone();
            tocado[i] = valor;
            if i == 11 {
                tocado[4..12].fill(0);
            }
            refirmar(&r, &semilla, &yo, &mut tocado);
            assert_eq!(intenta(&yo, &tocado), Control::Nada, "byte {i}");
        }
        // Bien firmados de punta a punta, pero para el bloque 0 o para un n que no es el siguiente.
        let (bloque_cero, _) =
            armar_clave(&semilla, &r.id_sala, &r.tramos[0], &yo.direccion, 0, &efimera, &s1, &huella, &plantel).unwrap();
        assert_eq!(intenta(&yo, &bloque_cero), Control::Nada);
        let mut otro_n = bien.clone();
        otro_n[..4].copy_from_slice(&2u32.to_be_bytes());
        otro_n[28..92].copy_from_slice(&firmar(&semilla, &descriptor(&r.id_sala, 2, 2, &r.tramos[0].lugar, 120, &huella, &[])));
        refirmar(&r, &semilla, &yo, &mut otro_n);
        assert_eq!(intenta(&yo, &otro_n), Control::Nada);
        // Un certificado de mudanza (clase 1) sobre los mismos datos.
        let mut de_mudanza = bien.clone();
        de_mudanza[28..92]
            .copy_from_slice(&firmar(&semilla, &descriptor(&r.id_sala, 1, 1, &r.tramos[0].lugar, 120, &huella, &[])));
        refirmar(&r, &semilla, &yo, &mut de_mudanza);
        assert_eq!(intenta(&yo, &de_mudanza), Control::Nada);
        // El mismo cuerpo, mandado desde otra wallet que tiene la clave del tramo.
        assert_eq!(intenta(&otro, &bien), Control::Nada);
        // Bien hecho, entra.
        let mut quienes = vec![yo.direccion, otro.direccion];
        quienes.sort();
        assert_eq!(intenta(&yo, &bien), Control::Clave { apodo: "x".into(), quienes, adentro: true });
    }

    #[test]
    fn huella_distinta_me_deja_afuera() {
        let (mut r, yo) = (sala_fija(), wallet(7));
        let semilla: [u8; 32] = serie(0xc0);
        let (efimera, envuelto, firmado): ([u8; 32], [u8; 32], [u8; 32]) = (serie(0x60), serie(0xa0), serie(0x20));
        // El certificado y los sobres dicen la huella de un secreto; adentro del sobre va otro.
        let huella = huella_de(&firmado, &r.id_sala, 1);
        let yo_par = par(&yo, &r);
        let (cuerpo, _) =
            armar_clave(&semilla, &r.id_sala, &r.tramos[0], &yo.direccion, 120, &efimera, &envuelto, &huella, &[yo_par])
                .unwrap();
        // El sobre abre bien con la clave de mi wallet.
        let efimera_pub = x25519(efimera, X25519_BASEPOINT_BYTES);
        let dh = x25519(*llave_de(&yo.clave, &r.id_sala).0, efimera_pub);
        let k = clave_sobre(&dh, &r.id_sala, 1, &efimera_pub, &yo_par.1, &yo.direccion, &huella);
        let abierto = XChaCha20Poly1305::new(Key::from_slice(&k[..]))
            .decrypt(XNonce::from_slice(&[0u8; NONCE]), Payload { msg: &cuerpo[145..193], aad: b"" })
            .unwrap();
        assert_eq!(abierto, envuelto);
        // Pero el tramo no se instala: quedo afuera, con la huella firmada.
        let datos = control(&r, &yo, CLAVE, &cuerpo);
        assert_eq!(
            r.leer_control(0, &yo, &yo.direccion, &datos, (130, 0)),
            Control::Clave { apodo: "x".into(), quienes: vec![yo.direccion], adentro: false }
        );
        assert_eq!(r.bloqueo, Some(Bloqueo { n: 1, huella }));
        assert!(r.tramos.len() == 1 && r.tramos[0].cerrado() && r.vivo().is_none());
    }

    #[test]
    fn no_admin_no_controla() {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let admin = Recorrido::nueva(CADENA, 100).unwrap();
        let mut m1 = invitado(&admin);
        let alla = Lugar { chain_id: 10, direccion: [3; 20] };
        let sucesor = admin.preparar_mudanza(alla, 5).unwrap();
        // Por la API: no hay semilla.
        assert!(!m1.soy_admin());
        assert!(m1.preparar_mudanza(alla, 5).is_err());
        assert!(m1.sellar_mudanza(&w1, "uno", &sucesor).is_err());
        assert!(m1.sellar_clave(&w1, "uno", 5, &[]).is_err());
        assert!(m1.clone().adoptar(sucesor.clone()).is_err());
        // Con una semilla propia puesta a mano tampoco: no es la de la sala.
        let propia = [1u8; 32];
        m1.semilla_control = Some(Zeroizing::new(propia));
        assert!(m1.preparar_mudanza(alla, 5).is_err());
        assert!(m1.sellar_mudanza(&w1, "uno", &sucesor).is_err());
        assert!(m1.sellar_clave(&w1, "uno", 5, &[]).is_err());
        assert!(m1.clone().adoptar(sucesor).is_err());
        // Armando los marcos a mano con el secreto del tramo y su propia firma: nadie los acepta.
        let mudanza = control(&m1, &w1, MUDANZA, &cuerpo_mudanza(&m1, &propia, 1, 1, alla, 5));
        let secreto = [5u8; 32];
        let huella = huella_de(&secreto, &m1.id_sala, 1);
        let plantel = [par(&w1, &m1)];
        let (cuerpo, _) =
            armar_clave(&propia, &m1.id_sala, &m1.tramos[0], &w1.direccion, 120, &[6; 32], &secreto, &huella, &plantel)
                .unwrap();
        let clave = control(&m1, &w1, CLAVE, &cuerpo);
        for (mut r, yo) in [(admin.clone(), &admin_w), (invitado(&admin), &w1), (invitado(&admin), &wallet(9))] {
            for datos in [&mudanza, &clave] {
                assert_eq!(r.leer_control(0, yo, &w1.direccion, datos, (130, 0)), Control::Nada);
            }
            assert!(mismo_estado(&r, &invitado(&admin)));
        }
    }

    #[test]
    fn gana_el_primer_control() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let admin = Recorrido::nueva(CADENA, 100).unwrap();
        let alla = Lugar { chain_id: 10, direccion: [3; 20] };
        let mudanza = admin.sellar_mudanza(&admin_w, "ana", &admin.preparar_mudanza(alla, 5).unwrap()).unwrap().datos;
        let clave = admin.sellar_clave(&admin_w, "ana", 120, &[par(&w1, &admin)]).unwrap().datos;
        let de = &admin_w.direccion;
        for (primera, segunda) in [((200, 1), (200, 2)), ((200, 9), (201, 0))] {
            for (yo, adentro) in [(&admin_w, true), (&w1, true), (&w2, false)] {
                let nuevo = || {
                    if yo.direccion == admin_w.direccion { admin.clone() } else { invitado(&admin) }
                };
                // Primero la mudanza: la clave que llega después no cambia nada.
                let mut r = nuevo();
                assert!(matches!(r.leer_control(0, yo, de, &mudanza, primera), Control::Mudanza { .. }));
                let foto = r.clone();
                assert_eq!(r.leer_control(0, yo, de, &clave, segunda), Control::Nada);
                assert_eq!(r.leer_control(0, yo, de, &mudanza, segunda), Control::Nada);
                assert!(mismo_estado(&r, &foto));
                assert!(r.tramos.len() == 2 && r.tramos[1].clase == 1 && r.bloqueo.is_none());
                assert_eq!(r.tramos[0].fin, Some(Fin { bloque: primera.0, indice: primera.1 }));
                // Primero la clave: la mudanza que llega después no cambia nada.
                let mut r = nuevo();
                assert!(
                    matches!(r.leer_control(0, yo, de, &clave, primera), Control::Clave { adentro: a, .. } if a == adentro)
                );
                let foto = r.clone();
                assert_eq!(r.leer_control(0, yo, de, &mudanza, segunda), Control::Nada);
                assert_eq!(r.leer_control(0, yo, de, &clave, segunda), Control::Nada);
                assert!(mismo_estado(&r, &foto));
                assert_eq!(r.tramos.len(), if adentro { 2 } else { 1 });
                assert_eq!(r.bloqueo.is_some(), !adentro);
                assert!(r.tramos.iter().all(|t| t.clase != 1));
                assert_eq!(r.tramos[0].fin, Some(Fin { bloque: primera.0, indice: primera.1 }));
            }
        }
    }

    #[test]
    fn marco_tardio_no_cuenta() {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let m1 = invitado(&admin);
        let s = m1.sellar(&w1, "uno", &texto("hola"), false, None).unwrap();
        let lee = |r: &Recorrido, pos| r.leer(0, &w1.direccion, &s.datos, pos) != Hecho::Nada;
        // Antes del bloque de inicio no cuenta.
        assert!(!lee(&admin, (99, 5)) && lee(&admin, (100, 0)) && lee(&admin, (u64::MAX, u64::MAX)));
        let mudanza = admin.sellar_mudanza(
            &admin_w,
            "ana",
            &admin.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap(),
        );
        admin.leer_control(0, &admin_w, &admin_w.direccion, &mudanza.unwrap().datos, (200, 5));
        // Antes del marco de control cuenta (también en el mismo bloque, con índice menor).
        assert!(lee(&admin, (100, 0)) && lee(&admin, (199, 99)) && lee(&admin, (200, 0)) && lee(&admin, (200, 4)));
        // En su posición o después, no.
        assert!(!lee(&admin, (200, 5)) && !lee(&admin, (200, 6)) && !lee(&admin, (201, 0)) && !lee(&admin, (u64::MAX, 0)));
        // Con el fin desconocido todavía se lee todo.
        let mut m2 = invitado(&m1);
        assert_eq!(m2.fusionar(&invitado(&admin)), Fusion::Avanza);
        assert!(m2.tramos[0].fin == Some(Fin::DESCONOCIDO) && lee(&m2, (200, 6)) && lee(&m2, (u64::MAX, 0)));
    }

    #[test]
    fn vuelta_al_mismo_lugar() {
        let yo = wallet(7);
        let mut r = Recorrido::nueva(CADENA, 100).unwrap();
        let (a, b) = (r.tramos[0].lugar, Lugar { chain_id: 10, direccion: [3; 20] });
        let en_a_antes = r.sellar(&yo, "ana", &texto("primera estadía"), false, None).unwrap();
        let control_antes = r.sellar_mudanza(&yo, "ana", &r.preparar_mudanza(b, 50).unwrap()).unwrap();
        assert!(matches!(r.leer_control(0, &yo, &yo.direccion, &control_antes.datos, (200, 0)), Control::Mudanza { .. }));
        let vuelta = r.sellar_mudanza(&yo, "ana", &r.preparar_mudanza(a, 300).unwrap()).unwrap();
        assert!(matches!(r.leer_control(1, &yo, &yo.direccion, &vuelta.datos, (60, 0)), Control::Mudanza { .. }));
        assert!(r.tramos.len() == 3 && r.tramos[2].lugar == a && r.vivo() == Some(2));
        let en_a_despues = r.sellar(&yo, "ana", &texto("segunda estadía"), false, None).unwrap();
        assert_eq!((en_a_antes.para, en_a_despues.para), (a, a));
        // Misma dirección, otro tramo: nada de una estadía abre en la otra.
        assert_eq!(r.leer(0, &yo.direccion, &en_a_antes.datos, (150, 0)), mensaje("ana", texto("primera estadía")));
        assert_eq!(r.leer(2, &yo.direccion, &en_a_despues.datos, (300, 0)), mensaje("ana", texto("segunda estadía")));
        assert_eq!(r.leer(2, &yo.direccion, &en_a_antes.datos, (300, 0)), Hecho::Nada);
        assert_eq!(r.leer(0, &yo.direccion, &en_a_despues.datos, (150, 0)), Hecho::Nada);
        // Tampoco el control: otra dirección y otras claves; la mudanza vieja no se repite.
        assert_ne!(r.dir_control(0), r.dir_control(2));
        assert_eq!(r.leer_control(2, &yo, &yo.direccion, &control_antes.datos, (300, 0)), Control::Nada);
        let viejo = descifrar(&r.tramos[0].secreto, &r.id_sala, 0, &control_antes.para, &yo.direccion, &control_antes.datos)
            .unwrap();
        let reusado = marco(&r, 2, &lugar_control(&r, 2), &yo, &viejo);
        assert_eq!(r.leer_control(2, &yo, &yo.direccion, &reusado, (300, 0)), Control::Nada);
        assert!(r.tramos.len() == 3 && r.tramos[2].fin.is_none());
    }

    /// Dos cambios de clave y dos mudanzas, con mensajes en cada tramo. Devuelve la cadena, la
    /// invitación del génesis y los estados del admin (wallet 7) y de un miembro continuo (wallet 8).
    fn historia() -> (Cadena, Zeroizing<String>, Recorrido, Recorrido) {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let genesis = admin.invitacion().unwrap();
        let mut m1 = Recorrido::de_invitacion(&genesis).unwrap();
        let mut cadena = Cadena { bloque: 100, ..Default::default() };
        let mut llave_vista = None;
        for paso in 0..5 {
            // Cada uno manda un mensaje en el tramo vivo; el miembro anuncia su llave.
            cadena.mandar(&admin_w, admin.sellar(&admin_w, "ana", &texto(&format!("ana {paso}")), false, None).unwrap());
            let s = m1.sellar(&w1, "uno", &texto(&format!("uno {paso}")), true, None).unwrap();
            if let Hecho::Mensaje { llave: Some(l), .. } =
                admin.leer(admin.vivo().unwrap(), &w1.direccion, &s.datos, (cadena.bloque + 1, 0))
            {
                llave_vista = Some(l);
            }
            cadena.mandar(&w1, s);
            let cabeza = cadena.bloque;
            let control = match paso {
                0 | 2 => admin.sellar_clave(&admin_w, "ana", cabeza, &[(w1.direccion, llave_vista.unwrap())]).unwrap(),
                1 => {
                    let a = Lugar { chain_id: 10, direccion: admin.dir_siguiente(10).unwrap() };
                    admin.sellar_mudanza(&admin_w, "ana", &admin.preparar_mudanza(a, cabeza).unwrap()).unwrap()
                }
                3 => {
                    let a = Lugar { chain_id: 1, direccion: [0x33; 20] };
                    admin.sellar_mudanza(&admin_w, "ana", &admin.preparar_mudanza(a, cabeza).unwrap()).unwrap()
                }
                _ => break,
            };
            cadena.mandar(&admin_w, control);
            leer_todo(&mut admin, &admin_w, &cadena);
            leer_todo(&mut m1, &w1, &cadena);
            assert_eq!((admin.vivo(), m1.vivo()), (Some(paso + 1), Some(paso + 1)));
        }
        assert_eq!(llave_vista, Some(par(&w1, &admin).1));
        (cadena, genesis, admin, m1)
    }

    #[test]
    fn invitacion_vieja_misma_wallet_recupera() {
        let (cadena, genesis, mut admin, mut m1) = historia();
        let w1 = wallet(8);
        assert!(mismo_estado(&admin, &m1));
        assert_eq!(m1.tramos.iter().map(|t| t.clase).collect::<Vec<_>>(), [0, 2, 1, 2, 1]);
        assert!(m1.tramos[..4].iter().all(Tramo::cerrado) && m1.vivo() == Some(4));
        // Reinstalación: la invitación del génesis y la misma clave de wallet.
        let mut vuelve = Recorrido::de_invitacion(&genesis).unwrap();
        let vistos = leer_todo(&mut vuelve, &w1, &cadena);
        assert!(mismo_estado(&vuelve, &m1));
        assert_eq!(vuelve.invitacion(), m1.invitacion());
        // Y lee lo mismo que el que estuvo siempre: diez mensajes, dos por tramo.
        assert_eq!(vistos, leer_todo(&mut m1, &w1, &cadena));
        assert_eq!(vistos, leer_todo(&mut admin, &wallet(7), &cadena));
        assert_eq!(vistos.len(), 10);
        for (i, (n, _, cuerpo)) in vistos.iter().enumerate() {
            let quien = if i % 2 == 0 { "ana" } else { "uno" };
            assert_eq!((*n, cuerpo), ((i / 2) as u32, &texto(&format!("{quien} {}", i / 2))));
        }
    }

    #[test]
    fn invitacion_vieja_otra_wallet_queda_en_bloqueo() {
        let (cadena, genesis, admin, _) = historia();
        let mut otro = Recorrido::de_invitacion(&genesis).unwrap();
        let vistos = leer_todo(&mut otro, &wallet(9), &cadena);
        // Lee su tramo y se queda en el primer cambio de clave.
        assert_eq!(vistos.len(), 2);
        assert_eq!(otro.tramos.len(), 1);
        assert_eq!(otro.tramos[0].fin, admin.tramos[0].fin);
        assert_eq!(otro.bloqueo, Some(Bloqueo { n: 1, huella: huella_de(&admin.tramos[1].secreto, &admin.id_sala, 1) }));
        assert!(otro.vivo().is_none() && otro.invitacion().is_none());
        // Con la invitación del tramo 2 (después de la mudanza): sigue hasta el próximo cambio de clave.
        let mut medio = admin.clone();
        medio.tramos.truncate(3);
        medio.tramos[2].fin = None;
        let mut otro = invitado(&medio);
        let vistos = leer_todo(&mut otro, &wallet(9), &cadena);
        assert_eq!(vistos.iter().map(|v| v.0).collect::<Vec<_>>(), [2, 2]);
        assert_eq!(otro.tramos[0].fin, admin.tramos[2].fin);
        assert_eq!(otro.bloqueo, Some(Bloqueo { n: 3, huella: huella_de(&admin.tramos[3].secreto, &admin.id_sala, 3) }));
        // Con la del tramo 1: sigue la mudanza al 2 y ahí se queda.
        medio.tramos.truncate(2);
        medio.tramos[1].fin = None;
        let mut otro = invitado(&medio);
        let vistos = leer_todo(&mut otro, &wallet(9), &cadena);
        assert_eq!(vistos.iter().map(|v| v.0).collect::<Vec<_>>(), [1, 1, 2, 2]);
        assert!(otro.tramos.len() == 2 && tramos_en_comun_iguales(&otro, &admin));
        assert_eq!(otro.bloqueo.map(|b| b.n), Some(3));
    }

    #[test]
    fn invitacion_nueva_no_lee_lo_anterior() {
        let (cadena, _, admin, _) = historia();
        // Entra con la invitación del tramo `n` (abierto por una CLAVE en 1 y 3, por una MUDANZA en 2 y 4).
        for n in 1..=4usize {
            let mut medio = admin.clone();
            medio.tramos.truncate(n + 1);
            medio.tramos[n].fin = None;
            let mut nuevo = invitado(&medio);
            assert!(nuevo.tramos.len() == 1 && nuevo.tramos[0].n == n as u32);
            // Ningún marco anterior abre con lo que trae, esté donde esté y diga lo que diga la posición.
            for tx in &cadena.txs {
                let anterior = admin.tramos[..n].iter().any(|t| {
                    tx.para == t.lugar
                        && t.fin.is_some_and(|f| tx.pos < (f.bloque, f.indice))
                        && admin.leer(admin.tramo_n(t.n).unwrap(), &tx.de, &tx.datos, tx.pos) != Hecho::Nada
                });
                if anterior {
                    assert_eq!(nuevo.leer(0, &tx.de, &tx.datos, (u64::MAX, 0)), Hecho::Nada);
                }
            }
            // Del secreto nuevo no sale el anterior (ni al revés, si fue una CLAVE).
            let (antes, ahora) = (&admin.tramos[n - 1], &admin.tramos[n]);
            assert!(ahora.secreto != antes.secreto);
            assert_eq!(ahora.clase == 1, ahora.secreto == secreto_mudanza(&antes.secreto, &admin.id_sala, ahora.n));
            // Leyendo la cadena solo ve de su tramo en adelante.
            let vistos = leer_todo(&mut nuevo, &wallet(9), &cadena);
            assert!(!vistos.is_empty() && vistos.iter().all(|v| v.0 >= n as u32));
            assert!(nuevo.tramo_n(n as u32 - 1).is_none());
        }
    }

    #[test]
    fn fusionar() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let genesis = invitado(&admin);
        let mut m1 = genesis.clone();
        let mut afuera = genesis.clone();
        let mut dormido = genesis.clone();

        // Igual: un tramo que ya está.
        assert_eq!(m1.fusionar(&genesis), Fusion::Igual);
        assert!(mismo_estado(&m1, &genesis));
        assert!(!m1.tramos[0].cerrado());

        // Cambio de clave sin `afuera`; `dormido` no lee nada todavía.
        let clave = admin.sellar_clave(&admin_w, "ana", 200, &[par(&w1, &admin)]).unwrap().datos;
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1), (&mut afuera, &w2)] {
            r.leer_control(0, yo, &admin_w.direccion, &clave, (210, 3));
        }
        let invitacion1 = invitado(&admin);
        assert_eq!(afuera.bloqueo.map(|b| b.n), Some(1));
        // Se queda en bloqueo hasta que la sala esté en el tramo 2 (más abajo).
        let mut rezagado = afuera.clone();

        // Rechazada: para el n del bloqueo, bien firmada, pero sobre otra huella (un sucesor que
        // perdió en la cadena). Nada cambia.
        let mut perdedor = Recorrido::de_invitacion(&admin.invitacion().unwrap()).unwrap();
        perdedor.semilla_control = admin.semilla_control.clone();
        perdedor.tramos = genesis.tramos.clone();
        perdedor.adoptar(perdedor.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap()).unwrap();
        let invitacion_perdedora = invitado(&perdedor);
        assert_eq!(invitacion_perdedora.tramos[0].n, 1);
        let foto = afuera.clone();
        assert_eq!(afuera.fusionar(&invitacion_perdedora), Fusion::Rechazada);
        assert!(mismo_estado(&afuera, &foto) && afuera.bloqueo.is_some());
        // El que ya tiene ese n no se entera: Igual.
        assert_eq!(m1.fusionar(&invitacion_perdedora), Fusion::Igual);
        assert!(mismo_estado(&m1, &admin));

        // Avanza desde el bloqueo: lo saca, y el fin que ya se conocía queda.
        assert_eq!(afuera.fusionar(&invitacion1), Fusion::Avanza);
        assert!(mismo_estado(&afuera, &m1) && afuera.bloqueo.is_none() && afuera.vivo() == Some(1));
        assert!(afuera.tramos[0].cerrado());
        assert_eq!(afuera.fusionar(&invitacion1), Fusion::Igual);

        // Avanza sin haber leído el control: el tramo anterior queda con fin desconocido...
        assert_eq!(dormido.fusionar(&invitacion1), Fusion::Avanza);
        assert_eq!(dormido.tramos[0].fin, Some(Fin::DESCONOCIDO));
        assert!(!dormido.tramos[0].cerrado() && dormido.vivo() == Some(1) && dormido.tramos.len() == 2);
        assert!(mismo_tramo(&dormido.tramos[1], &m1.tramos[1]));
        // ...hasta que lo lee: se anota el fin real y no se agrega nada.
        assert_eq!(dormido.leer_control(0, &w2, &admin_w.direccion, &clave, (210, 3)), Control::Nada);
        assert!(dormido.tramos[0].cerrado() && mismo_estado(&dormido, &m1));
        assert_eq!(dormido.leer_control(0, &w2, &admin_w.direccion, &clave, (211, 0)), Control::Nada);
        assert!(mismo_estado(&dormido, &m1));

        // Vieja: una invitación anterior a lo que se tiene, de un tramo que no se tiene.
        let mudanza = admin.sellar_mudanza(
            &admin_w,
            "ana",
            &admin.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap(),
        );
        admin.leer_control(1, &admin_w, &admin_w.direccion, &mudanza.unwrap().datos, (220, 0));
        let mut reciente = invitado(&admin);
        let foto = reciente.clone();
        assert_eq!(reciente.fusionar(&genesis), Fusion::Vieja);
        assert_eq!(reciente.fusionar(&invitacion1), Fusion::Vieja);
        assert!(mismo_estado(&reciente, &foto));
        // Con un hueco en el medio (0 y 2): la del 1 también es vieja.
        let mut con_hueco = genesis.clone();
        assert_eq!(con_hueco.fusionar(&invitado(&admin)), Fusion::Avanza);
        assert_eq!(con_hueco.tramos.iter().map(|t| t.n).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(con_hueco.fusionar(&invitacion1), Fusion::Vieja);
        assert_eq!(con_hueco.tramos.len(), 2);
        // Al leer el control del tramo 0 se cierra, sin agregar el 1.
        assert_eq!(con_hueco.leer_control(0, &w1, &admin_w.direccion, &clave, (210, 3)), Control::Nada);
        assert!(con_hueco.tramos[0].cerrado() && con_hueco.tramos.len() == 2 && con_hueco.bloqueo.is_none());
        // En bloqueo por el 1 y llega la invitación del 2: la regla 2 solo mira el n del bloqueo, así
        // que avanza, sale del bloqueo y el fin que ya conocía queda.
        assert_eq!(rezagado.bloqueo.map(|b| b.n), Some(1));
        assert_eq!(rezagado.fusionar(&invitado(&admin)), Fusion::Avanza);
        assert!(rezagado.bloqueo.is_none() && rezagado.vivo() == Some(1));
        assert_eq!(rezagado.tramos.iter().map(|t| t.n).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(rezagado.tramos[0].fin, Some(Fin { bloque: 210, indice: 3 }));
        assert!(mismo_tramo(&rezagado.tramos[1], &admin.tramos[2]));

        // Un tramo abierto cuyo sucesor ya está en la lista: el control lo cierra y no agrega nada.
        let mut repetido = m1.clone();
        repetido.tramos[0].fin = None;
        assert_eq!(repetido.leer_control(0, &w1, &admin_w.direccion, &clave, (210, 3)), Control::Nada);
        assert!(mismo_estado(&repetido, &m1));
        // Con bloqueo no hay tramo vivo, aunque el último esté abierto.
        let mut bloqueado = genesis.clone();
        bloqueado.bloqueo = Some(Bloqueo { n: 1, huella: [0; 16] });
        assert!(bloqueado.vivo().is_none() && bloqueado.invitacion().is_none());
        assert!(bloqueado.sellar(&w1, "uno", &texto("hola"), false, None).is_err());

        // Lo que no es de esta sala, o no trae certificado, no entra.
        let foto = m1.clone();
        assert_eq!(m1.fusionar(&invitado(&Recorrido::nueva(CADENA, 100).unwrap())), Fusion::Rechazada);
        let mut trucha = invitado(&admin);
        trucha.tramos[0].secreto = Zeroizing::new([9; 32]);
        assert_eq!(m1.fusionar(&trucha), Fusion::Rechazada);
        trucha.tramos.clear();
        assert_eq!(m1.fusionar(&trucha), Fusion::Rechazada);
        assert!(mismo_estado(&m1, &foto));
    }

    #[test]
    fn adoptar_es_lo_mismo_que_leer() {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let admin = Recorrido::nueva(CADENA, 100).unwrap();
        let sucesor = admin.preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5).unwrap();
        let marco = admin.sellar_mudanza(&admin_w, "ana", &sucesor).unwrap().datos;
        let (mut adopta, mut lee, mut miembro) = (admin.clone(), admin.clone(), invitado(&admin));
        adopta.adoptar(sucesor.clone()).unwrap();
        lee.leer_control(0, &admin_w, &admin_w.direccion, &marco, (150, 2));
        miembro.leer_control(0, &w1, &admin_w.direccion, &marco, (150, 2));
        // El mismo tramo por los dos caminos; lo único distinto es el fin del anterior.
        assert!(mismo_tramo(&adopta.tramos[1], &lee.tramos[1]) && mismo_tramo(&adopta.tramos[1], &miembro.tramos[1]));
        assert!(adopta.tramos[1].fin.is_none() && adopta.vivo() == Some(1) && adopta.bloqueo.is_none());
        assert_eq!(adopta.tramos[0].fin, Some(Fin::DESCONOCIDO));
        assert_eq!(adopta.invitacion(), lee.invitacion());
        // Si el marco aparece después, queda todo igual.
        assert_eq!(adopta.leer_control(0, &admin_w, &admin_w.direccion, &marco, (150, 2)), Control::Nada);
        assert!(mismo_estado(&adopta, &lee) && mismo_estado(&adopta, &miembro));
        // Quien recibe la invitación del que adoptó llega al mismo tramo.
        let mut invitado_a_mano = invitado(&admin);
        assert_eq!(invitado_a_mano.fusionar(&invitado(&adopta)), Fusion::Avanza);
        assert!(mismo_tramo(&invitado_a_mano.tramos[1], &sucesor));
        // No se adopta dos veces, ni un tramo retocado, ni el de otra sala.
        assert!(adopta.adoptar(sucesor.clone()).is_err());
        let mut retocado = sucesor.clone();
        retocado.desde_bloque += 1;
        assert!(admin.clone().adoptar(retocado).is_err());
        let ajeno = Recorrido::nueva(CADENA, 100).unwrap().preparar_mudanza(Lugar { chain_id: 10, direccion: [3; 20] }, 5);
        assert!(admin.clone().adoptar(ajeno.unwrap()).is_err());
    }

    #[test]
    fn convergen() {
        let (admin_w, wc, wx) = (wallet(7), wallet(8), wallet(9));
        let mut admin = Recorrido::nueva(CADENA, 100).unwrap();
        let genesis = admin.invitacion().unwrap();
        let mut continuo = Recorrido::de_invitacion(&genesis).unwrap();
        let mut equis = Recorrido::de_invitacion(&genesis).unwrap();
        let mut cadena = Cadena { bloque: 100, ..Default::default() };

        // Tramo 0: mensajes de los tres.
        cadena.mandar(&admin_w, admin.sellar(&admin_w, "ana", &texto("uno"), false, None).unwrap());
        cadena.mandar(&wc, continuo.sellar(&wc, "caro", &texto("dos"), true, None).unwrap());
        cadena.mandar(&wx, equis.sellar(&wx, "equis", &texto("tres"), true, None).unwrap());
        // Basura en la dirección de control: bytes sueltos y un texto auténtico de un miembro.
        let control0 = lugar_control(&admin, 0);
        cadena.en((104, 0), control0, &wx, vec![0xab; 176]);
        let basura = marco(&equis, 0, &control0, &wx, &armar_claro(TEXTO, None, None, "equis", &[b"no es control"]).unwrap());
        cadena.en((105, 0), control0, &wx, basura);
        // La mudanza y, en su mismo bloque, un mensaje antes y otro después.
        let a = Lugar { chain_id: 10, direccion: admin.dir_siguiente(10).unwrap() };
        let mudanza = admin.sellar_mudanza(&admin_w, "ana", &admin.preparar_mudanza(a, 200).unwrap()).unwrap();
        let antes = continuo.sellar(&wc, "caro", &texto("justo antes"), false, None).unwrap();
        let tarde = equis.sellar(&wx, "equis", &texto("tarde"), false, None).unwrap();
        cadena.en((106, 1), antes.para, &wc, antes.datos);
        cadena.en((106, 2), mudanza.para, &admin_w, mudanza.datos);
        cadena.en((106, 5), tarde.para, &wx, tarde.datos);
        cadena.bloque = 200;
        leer_todo(&mut admin, &admin_w, &cadena);
        leer_todo(&mut continuo, &wc, &cadena);
        leer_todo(&mut equis, &wx, &cadena);

        // Tramo 1: mensajes de los tres y un cambio de clave que deja afuera a equis.
        cadena.mandar(&admin_w, admin.sellar(&admin_w, "ana", &texto("cuatro"), false, None).unwrap());
        cadena.mandar(&wc, continuo.sellar(&wc, "caro", &texto("cinco"), true, None).unwrap());
        cadena.mandar(&wx, equis.sellar(&wx, "equis", &texto("seis"), true, None).unwrap());
        let clave = admin.sellar_clave(&admin_w, "ana", cadena.bloque, &[par(&wc, &admin)]).unwrap();
        let tarde = equis.sellar(&wx, "equis", &texto("tarde otra vez"), false, None).unwrap();
        cadena.mandar(&admin_w, clave);
        cadena.mandar(&wx, tarde);
        leer_todo(&mut admin, &admin_w, &cadena);
        leer_todo(&mut continuo, &wc, &cadena);
        leer_todo(&mut equis, &wx, &cadena);

        // Tramo 2: siguen los que quedaron.
        cadena.mandar(&admin_w, admin.sellar(&admin_w, "ana", &texto("siete"), false, None).unwrap());
        cadena.mandar(&wc, continuo.sellar(&wc, "caro", &texto("ocho"), false, None).unwrap());
        assert!(equis.sellar(&wx, "equis", &texto("nueve"), false, None).is_err());

        let vistos_admin = leer_todo(&mut admin, &admin_w, &cadena);
        let vistos_continuo = leer_todo(&mut continuo, &wc, &cadena);
        let vistos_equis = leer_todo(&mut equis, &wx, &cadena);
        // Entra con la invitación del génesis y la wallet que quedó; y otro con la última invitación.
        let mut del_genesis = Recorrido::de_invitacion(&genesis).unwrap();
        let vistos_genesis = leer_todo(&mut del_genesis, &wc, &cadena);
        let mut ultimo = invitado(&admin);
        let vistos_ultimo = leer_todo(&mut ultimo, &wallet(10), &cadena);

        // Lo que se aceptó: ni los marcos tardíos ni la basura.
        let esperado: Vec<(u32, [u8; 20], Cuerpo)> = [
            (0, &admin_w, "uno"),
            (0, &wc, "dos"),
            (0, &wx, "tres"),
            (0, &wc, "justo antes"),
            (1, &admin_w, "cuatro"),
            (1, &wc, "cinco"),
            (1, &wx, "seis"),
            (2, &admin_w, "siete"),
            (2, &wc, "ocho"),
        ]
        .into_iter()
        .map(|(n, w, t)| (n, w.direccion, texto(t)))
        .collect();
        assert_eq!(vistos_admin, esperado);
        assert_eq!(vistos_continuo, esperado);
        assert_eq!(vistos_genesis, esperado);
        let desde = |n: u32| esperado.iter().filter(|v| v.0 >= n).cloned().collect::<Vec<_>>();
        assert_eq!(vistos_ultimo, desde(2));
        assert_eq!(vistos_equis, esperado.iter().filter(|v| v.0 < 2).cloned().collect::<Vec<_>>());

        // Mismos descriptores para cada n que comparten, y mismo cierre de cada tramo.
        assert!(mismo_estado(&admin, &continuo) && mismo_estado(&del_genesis, &continuo));
        assert_eq!(continuo.tramos.iter().map(|t| (t.n, t.clase)).collect::<Vec<_>>(), [(0, 0), (1, 1), (2, 2)]);
        assert_eq!(continuo.tramos[0].fin, Some(Fin { bloque: 106, indice: 2 }));
        assert!(ultimo.tramos.len() == 1 && mismo_tramo(&ultimo.tramos[0], &continuo.tramos[2]));
        assert!(equis.tramos.len() == 2 && tramos_en_comun_iguales(&equis, &continuo));
        assert_eq!((equis.tramos[0].fin, equis.tramos[1].fin), (continuo.tramos[0].fin, continuo.tramos[1].fin));
        assert_eq!(equis.bloqueo, Some(Bloqueo { n: 2, huella: huella_de(&continuo.tramos[2].secreto, &admin.id_sala, 2) }));
        for r in [&admin, &del_genesis, &ultimo, &equis] {
            assert!(tramos_en_comun_iguales(r, &continuo) && tramos_en_comun_iguales(&continuo, r));
        }
        // Con la última invitación, equis vuelve y queda como los demás (sin el tramo que no tuvo... que acá no hay).
        assert_eq!(equis.fusionar(&ultimo), Fusion::Avanza);
        assert!(mismo_estado(&equis, &continuo));
    }

    /// Lo que hace un respaldo: una invitación por cada tramo que se tiene, y con ellas (y la semilla de
    /// control, si es la suya) la sala se vuelve a armar en otro lado.
    #[test]
    fn invitacion_de_cada_tramo() {
        let (cadena, genesis, admin, m1) = historia();
        let (admin_w, w1) = (wallet(7), wallet(8));
        // La de cada tramo abre ese tramo y nada más; la del vivo es la de siempre.
        let todas: Vec<Zeroizing<String>> = (0..5).map(|t| m1.invitacion_de(t).unwrap()).collect();
        assert_eq!(todas[0], genesis);
        assert_eq!(Some(&todas[4]), m1.invitacion().as_ref());
        assert!(m1.invitacion_de(5).is_none());
        for (t, texto) in todas.iter().enumerate() {
            let una = Recorrido::de_invitacion(texto).unwrap();
            assert!(una.tramos.len() == 1 && mismo_tramo(&una.tramos[0], &m1.tramos[t]));
            assert!(una.tramos[0].fin.is_none() && !una.soy_admin() && una.id_sala == m1.id_sala);
        }
        // La primera y después cada una de las que siguen, en orden: los mismos tramos, los de antes con
        // fin desconocido hasta que se lean.
        let mut vuelve = Recorrido::de_invitacion(&todas[0]).unwrap();
        for texto in &todas[1..] {
            assert_eq!(vuelve.fusionar(&Recorrido::de_invitacion(texto).unwrap()), Fusion::Avanza);
        }
        assert!(tramos_en_comun_iguales(&vuelve, &m1) && vuelve.tramos.len() == 5 && vuelve.vivo() == Some(4));
        assert!(vuelve.tramos[..4].iter().all(|t| t.fin == Some(Fin::DESCONOCIDO)));
        // Fuera de orden no avanza (y no cambia nada).
        let mut mal = Recorrido::de_invitacion(&todas[2]).unwrap();
        assert_eq!(mal.fusionar(&Recorrido::de_invitacion(&todas[1]).unwrap()), Fusion::Vieja);
        assert_eq!(mal.fusionar(&Recorrido::de_invitacion(&todas[2]).unwrap()), Fusion::Igual);
        assert_eq!(mal.tramos.len(), 1);
        // Al leer la cadena queda como el que estuvo siempre, y lee lo mismo.
        let vistos = leer_todo(&mut vuelve, &w1, &cadena);
        assert!(mismo_estado(&vuelve, &m1));
        assert_eq!(vistos, leer_todo(&mut m1.clone(), &w1, &cadena));
        assert_eq!(vistos.len(), 10);
        // Con huecos (solo los tramos 1 y 3) también: cada invitación trae su certificado.
        let mut salteado = Recorrido::de_invitacion(&todas[1]).unwrap();
        assert_eq!(salteado.fusionar(&Recorrido::de_invitacion(&todas[3]).unwrap()), Fusion::Avanza);
        assert_eq!(salteado.tramos.iter().map(|t| t.n).collect::<Vec<_>>(), [1, 3]);
        // Quien quedó afuera no tiene invitación que dar, pero la de los tramos que tiene sí sale.
        let mut afuera = Recorrido::de_invitacion(&genesis).unwrap();
        leer_todo(&mut afuera, &wallet(9), &cadena);
        assert!(afuera.bloqueo.is_some() && afuera.invitacion().is_none());
        assert_eq!(afuera.invitacion_de(0), Some(genesis.clone()));
        // El admin tiene las mismas (la semilla no va en ninguna).
        assert_eq!((0..5).map(|t| admin.invitacion_de(t).unwrap()).collect::<Vec<_>>(), todas);
        let _ = admin_w;
    }

    #[test]
    fn poner_semilla_solo_la_suya() {
        let (cadena, _, admin, m1) = historia();
        let (admin_w, w1) = (wallet(7), wallet(8));
        let semilla = admin.semilla_control.clone().unwrap();
        // La sala armada de nuevo con sus invitaciones no es de nadie hasta que entra la semilla.
        let mut vuelve = Recorrido::de_invitacion(&admin.invitacion_de(0).unwrap()).unwrap();
        for t in 1..5 {
            assert_eq!(vuelve.fusionar(&Recorrido::de_invitacion(&admin.invitacion_de(t).unwrap()).unwrap()), Fusion::Avanza);
        }
        assert!(!vuelve.soy_admin());
        assert!(vuelve.preparar_mudanza(Lugar { chain_id: 10, direccion: [5; 20] }, 9).is_err());
        // Otra semilla (la de otra sala, una cualquiera) no entra y no cambia nada.
        let otra = Recorrido::nueva(CADENA, 100).unwrap().semilla_control.unwrap();
        for mala in [&*otra, &[0u8; 32], &[0xff; 32]] {
            assert!(vuelve.poner_semilla(mala).is_err());
            assert!(!vuelve.soy_admin() && vuelve.semilla_control.is_none());
        }
        // La suya sí: desde ahí firma, y los demás siguen sus cambios.
        vuelve.poner_semilla(&semilla).unwrap();
        assert!(vuelve.soy_admin());
        vuelve.poner_semilla(&semilla).unwrap();
        leer_todo(&mut vuelve, &admin_w, &cadena);
        let s = vuelve.sellar_clave(&admin_w, "ana", 900, &[par(&w1, &vuelve)]).unwrap();
        let mut miembro = m1.clone();
        let Control::Clave { quienes, adentro, .. } = miembro.leer_control(4, &w1, &admin_w.direccion, &s.datos, (901, 0)) else {
            panic!("el miembro no siguió el cambio de clave");
        };
        assert!(adentro && quienes.len() == 2 && miembro.tramos.len() == 6 && miembro.vivo() == Some(5));
        // Una que ya tiene la suya no la cambia por otra.
        let mut dueno = admin.clone();
        assert!(dueno.poner_semilla(&otra).is_err());
        assert_eq!(dueno.semilla_control, Some(semilla.clone()));
    }

    /// Una sala armada de nuevo ya tiene los tramos: el marco que cerró cada uno solo anota su fin.
    /// `mirar_control` dice igual qué fue (a dónde se mudó, quiénes se quedaron), sin tocar nada.
    #[test]
    fn mirar_control_no_cambia() {
        let (cadena, _, admin, m1) = historia();
        let (admin_w, w1) = (wallet(7), wallet(8));
        let mut vuelve = Recorrido::de_invitacion(&m1.invitacion_de(0).unwrap()).unwrap();
        for t in 1..5 {
            assert_eq!(vuelve.fusionar(&Recorrido::de_invitacion(&m1.invitacion_de(t).unwrap()).unwrap()), Fusion::Avanza);
        }
        let de_control = |r: &Recorrido, t: usize| {
            let para = lugar_control(r, t);
            cadena.txs.iter().find(|tx| tx.para == para).map(|tx| (tx.de, tx.datos.clone(), tx.pos)).unwrap()
        };
        let mut vistos = Vec::new();
        for t in 0..4 {
            let (de, datos, pos) = de_control(&vuelve, t);
            let foto = vuelve.clone();
            let visto = vuelve.mirar_control(t, &de, &datos, pos);
            assert!(mismo_estado(&vuelve, &foto), "mirar no cambia nada");
            // `leer_control` anota el fin y no dice nada: el tramo que sigue ya estaba.
            assert_eq!(vuelve.leer_control(t, &w1, &de, &datos, pos), Control::Nada);
            assert_eq!(vuelve.tramos[t].fin, Some(Fin { bloque: pos.0, indice: pos.1 }));
            // Con el tramo ya cerrado, mirar sigue diciendo lo mismo.
            assert_eq!(vuelve.mirar_control(t, &de, &datos, pos), visto);
            // Antes del bloque del tramo, con otro remitente, en otro tramo o con otros datos: nada.
            assert_eq!(vuelve.mirar_control(t, &de, &datos, (vuelve.tramos[t].desde_bloque - 1, 0)), Control::Nada);
            assert_eq!(vuelve.mirar_control(t, &w1.direccion, &datos, pos), Control::Nada);
            assert_eq!(vuelve.mirar_control(t + 1, &de, &datos, pos), Control::Nada);
            assert_eq!(vuelve.mirar_control(t, &de, &datos[..datos.len() - 1], pos), Control::Nada);
            vistos.push(visto);
        }
        assert!(mismo_estado(&vuelve, &m1));
        let ordenadas = {
            let mut ws = vec![admin_w.direccion, w1.direccion];
            ws.sort();
            ws
        };
        assert_eq!(vistos[0], Control::Clave { apodo: "ana".into(), quienes: ordenadas.clone(), adentro: true });
        assert_eq!(vistos[1], Control::Mudanza { apodo: "ana".into(), a: admin.tramos[2].lugar });
        assert_eq!(vistos[2], Control::Clave { apodo: "ana".into(), quienes: ordenadas, adentro: true });
        assert_eq!(vistos[3], Control::Mudanza { apodo: "ana".into(), a: admin.tramos[4].lugar });
        // Quien no tiene el tramo que abrió un cambio de clave: `adentro` lo dice.
        let solo = Recorrido::de_invitacion(&m1.invitacion_de(0).unwrap()).unwrap();
        let (de, datos, pos) = de_control(&solo, 0);
        assert!(matches!(solo.mirar_control(0, &de, &datos, pos), Control::Clave { adentro: false, .. }));
        // Fuera de rango: nada.
        assert_eq!(solo.mirar_control(3, &de, &datos, pos), Control::Nada);
    }

    #[test]
    fn estado_json_ida_y_vuelta() {
        let (cadena, _, mut admin, _) = historia();
        // Varios tramos, con fines conocidos, uno desconocido, bloqueo y semilla de control.
        admin.tramos[3].fin = Some(Fin::DESCONOCIDO);
        admin.tramos.remove(1);
        admin.bloqueo = Some(Bloqueo { n: 5, huella: [0xab; 16] });
        let json = serde_json::to_string(&admin).unwrap();
        let vuelta: Recorrido = serde_json::from_str(&json).unwrap();
        assert!(mismo_estado(&vuelta, &admin));
        assert_eq!(vuelta.semilla_control, admin.semilla_control);
        assert!(vuelta.soy_admin() && vuelta.semilla().is_ok());
        assert_eq!(vuelta.tramos[2].fin, Some(Fin::DESCONOCIDO));
        assert!(vuelta.tramos[0].cerrado() && !vuelta.tramos[2].cerrado() && vuelta.tramos[3].fin.is_none());
        assert_eq!(serde_json::to_string(&vuelta).unwrap(), json);
        // Hex en minúscula, y lo que se leía antes se sigue leyendo.
        assert!(json.contains(&format!("\"id_sala\":\"{}\"", hex::encode(admin.id_sala))));
        assert!(json.contains(&format!("\"secreto\":\"{}\"", hex::encode(&admin.tramos[0].secreto[..]))));
        assert!(json.contains(&format!("\"direccion\":\"{}\"", hex::encode(admin.tramos[0].lugar.direccion))));
        assert!(json.contains("\"fin\":{\"bloque\":18446744073709551615,\"indice\":18446744073709551615}"));
        assert!(json.contains("\"bloqueo\":{\"n\":5,\"huella\":\"abababababababababababababababab\"}"));
        let tx = cadena.txs.iter().find(|tx| tx.para == admin.tramos[0].lugar).unwrap();
        assert_eq!(vuelta.leer(0, &tx.de, &tx.datos, tx.pos), admin.leer(0, &tx.de, &tx.datos, tx.pos));
        assert_ne!(vuelta.leer(0, &tx.de, &tx.datos, tx.pos), Hecho::Nada);

        // Un miembro: los campos opcionales no aparecen.
        let miembro = invitado(&Recorrido::nueva(CADENA, 100).unwrap());
        let json = serde_json::to_string(&miembro).unwrap();
        assert!(!json.contains("semilla_control") && !json.contains("bloqueo") && !json.contains("fin"));
        assert!(mismo_estado(&serde_json::from_str(&json).unwrap(), &miembro));

        // Largos equivocados o algo que no es hex: error, no pánico.
        let json = serde_json::to_string(&miembro).unwrap();
        let id = hex::encode(miembro.id_sala);
        for mal in [&id[2..], &format!("{id}00"), &format!("zz{}", &id[2..]), ""] {
            assert!(serde_json::from_str::<Recorrido>(&json.replace(&id, mal)).is_err());
        }
        let secreto = hex::encode(&miembro.tramos[0].secreto[..]);
        assert!(serde_json::from_str::<Recorrido>(&json.replace(&secreto, &secreto[2..])).is_err());
    }

    #[test]
    fn sobres() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let admin = Recorrido::nueva(CADENA, 100).unwrap();
        let lee = |yo: &Wallet, datos: &[u8]| {
            let mut r = if yo.direccion == admin_w.direccion { admin.clone() } else { invitado(&admin) };
            match r.leer_control(0, yo, &admin_w.direccion, datos, (130, 0)) {
                Control::Clave { quienes, adentro, .. } => (quienes, adentro, r),
                otro => panic!("no es un cambio de clave: {otro:?}"),
            }
        };
        let ordenadas = |mut ws: Vec<[u8; 20]>| {
            ws.sort();
            ws
        };

        // El destinatario abre su sobre; otra wallet, no.
        let s = admin.sellar_clave(&admin_w, "ana", 120, &[par(&w1, &admin)]).unwrap();
        let (quienes, adentro, del_admin) = lee(&admin_w, &s.datos);
        assert!(adentro && quienes == ordenadas(vec![admin_w.direccion, w1.direccion]));
        let (_, adentro, de_w1) = lee(&w1, &s.datos);
        assert!(adentro && de_w1.tramos[1].secreto == del_admin.tramos[1].secreto);
        let (_, adentro, de_w2) = lee(&w2, &s.datos);
        assert!(!adentro && de_w2.tramos.len() == 1);
        // Con la llave de otro en la lista, el sobre de w1 no le abre a w1.
        let s = admin.sellar_clave(&admin_w, "ana", 120, &[(w1.direccion, par(&w2, &admin).1)]).unwrap();
        assert!(!lee(&w1, &s.datos).1 && !lee(&w2, &s.datos).1 && lee(&admin_w, &s.datos).1);
        // La llave de una sala no sirve en otra.
        let s = admin.sellar_clave(&admin_w, "ana", 120, &[(w1.direccion, llave_de(&w1.clave, &[9; 16]).1)]).unwrap();
        assert!(!lee(&w1, &s.datos).1);

        // El admin entra siempre: solo, o aunque `quienes` lo traiga con otra llave.
        let s = admin.sellar_clave(&admin_w, "ana", 120, &[]).unwrap();
        assert_eq!(lee(&admin_w, &s.datos).0, vec![admin_w.direccion]);
        let s = admin.sellar_clave(&admin_w, "ana", 120, &[(admin_w.direccion, [5; 32]), par(&w1, &admin)]).unwrap();
        let (quienes, adentro, _) = lee(&admin_w, &s.datos);
        assert!(adentro && quienes == ordenadas(vec![admin_w.direccion, w1.direccion]));

        // Repetidos fuera; las llaves de orden chico se saltean.
        let mut lista = vec![par(&w1, &admin), par(&w2, &admin), par(&w1, &admin), (w2.direccion, [5; 32])];
        lista.extend(ORDEN_CHICO.iter().enumerate().map(|(i, p)| ([0xe0 + i as u8; 20], fijo(p))));
        let s = admin.sellar_clave(&admin_w, "ana", 120, &lista).unwrap();
        let (quienes, _, _) = lee(&admin_w, &s.datos);
        assert_eq!(quienes, ordenadas(vec![admin_w.direccion, w1.direccion, w2.direccion]));
        assert!(lee(&w1, &s.datos).1 && lee(&w2, &s.datos).1);
        // El bloque 0 pasa a 1.
        let s = admin.sellar_clave(&admin_w, "ana", 0, &[]).unwrap();
        assert_eq!(lee(&admin_w, &s.datos).2.tramos[1].desde_bloque, 1);

        // Hasta MAX_PLANTEL contando al admin; uno más, falla.
        let muchos: Vec<_> = (0..MAX_PLANTEL as u16)
            .map(|i| {
                let b = i.to_be_bytes();
                ([b[0], b[1], 0xcc].repeat(7)[..20].try_into().unwrap(), x25519([b[1] | 1; 32], X25519_BASEPOINT_BYTES))
            })
            .collect();
        assert!(admin.sellar_clave(&admin_w, "ana", 120, &muchos).is_err());
        let s = admin.sellar_clave(&admin_w, "ana", 120, &muchos[1..]).unwrap();
        assert!(s.datos.len() <= MAX_DATOS);
        let (quienes, adentro, _) = lee(&admin_w, &s.datos);
        assert!(adentro && quienes.len() == MAX_PLANTEL && quienes.is_sorted());
        // Un marco firmado por el admin con uno de más tampoco se acepta al leer.
        let mut de_mas = muchos.clone();
        de_mas.push(par(&admin_w, &admin));
        de_mas.sort();
        let (secreto, semilla) = ([5u8; 32], admin.semilla_control.clone().unwrap());
        let huella = huella_de(&secreto, &admin.id_sala, 1);
        let (cuerpo, cuenta) = armar_clave(
            &semilla,
            &admin.id_sala,
            &admin.tramos[0],
            &admin_w.direccion,
            120,
            &[6; 32],
            &secreto,
            &huella,
            &de_mas,
        )
        .unwrap();
        assert_eq!(cuenta, MAX_PLANTEL + 1);
        let mut r = admin.clone();
        assert_eq!(
            r.leer_control(0, &admin_w, &admin_w.direccion, &control(&admin, &admin_w, CLAVE, &cuerpo), (130, 0)),
            Control::Nada
        );
        assert!(r.tramos.len() == 1 && r.tramos[0].fin.is_none());
        // Y con uno menos, el mismo armado entra: lo que lo frenaba era la cuenta.
        let (cuerpo, _) = armar_clave(
            &semilla,
            &admin.id_sala,
            &admin.tramos[0],
            &admin_w.direccion,
            120,
            &[6; 32],
            &secreto,
            &huella,
            &de_mas[1..],
        )
        .unwrap();
        assert!(matches!(
            r.leer_control(0, &admin_w, &admin_w.direccion, &control(&admin, &admin_w, CLAVE, &cuerpo), (130, 0)),
            Control::Clave { .. }
        ));
    }

    // ---------- canales (desde 6.1) ----------

    /// Un canal nuevo con esos autores.
    fn canal_de(autores: &[&Wallet]) -> Recorrido {
        let lista: Vec<[u8; 20]> = autores.iter().map(|w| w.direccion).collect();
        Recorrido::nueva_canal(CADENA, 100, &lista).unwrap()
    }

    /// El cuerpo de AUTORES con el certificado firmado por `semilla` (clase 3) sobre esos datos.
    fn cuerpo_autores_con(r: &Recorrido, semilla: &[u8; 32], n_nuevo: u32, desde: u64, autores: &[[u8; 20]]) -> Vec<u8> {
        let secreto = secreto_autores(&r.tramos[0].secreto, &r.id_sala, n_nuevo);
        let huella = huella_de(&secreto, &r.id_sala, n_nuevo);
        let cert = firmar(semilla, &descriptor(&r.id_sala, 3, n_nuevo, &r.tramos[0].lugar, desde, &huella, autores));
        let tramo = Tramo {
            n: n_nuevo,
            clase: 3,
            lugar: r.tramos[0].lugar,
            desde_bloque: desde,
            secreto,
            cert,
            fin: None,
            autores: autores.to_vec(),
        };
        cuerpo_autores(&tramo)
    }

    #[test]
    fn canal_solo_cuentan_los_autores() {
        let (autor, lector, intruso) = (wallet(7), wallet(8), wallet(9));
        let admin = canal_de(&[&autor]);
        assert!(admin.es_canal() && admin.autores() == [autor.direccion]);
        assert!(!Recorrido::nueva(CADENA, 100).unwrap().es_canal());
        let l = invitado(&admin);
        assert!(l.es_canal() && l.puede_escribir(&autor.direccion) && !l.puede_escribir(&lector.direccion));
        // Lo del autor se lee.
        let s = l.sellar(&autor, "", &texto("hola"), false, None).unwrap();
        assert_eq!(l.leer(0, &autor.direccion, &s.datos, (100, 0)), mensaje("", texto("hola")));
        // Un lector no puede sellar…
        assert_eq!(l.sellar(&lector, "", &texto("eh"), false, None).map(|_| ()).unwrap_err().to_string(), ERROR_SOLO_AUTORES);
        // …y un marco armado a mano por otra wallet, con el secreto verdadero, no cuenta para nadie: ni
        // con `de` propio ni diciendo ser el autor (la cadena dice quién lo mandó).
        let claro = armar_claro(TEXTO, None, None, "", &[b"falso"]).unwrap();
        let propio = marco(&l, 0, &l.tramos[0].lugar, &intruso, &claro);
        let como_autor = marco(&l, 0, &l.tramos[0].lugar, &autor, &claro);
        for r in [&admin, &l] {
            assert_eq!(r.leer(0, &intruso.direccion, &propio, (101, 0)), Hecho::Nada);
            assert_eq!(r.leer(0, &intruso.direccion, &como_autor, (101, 0)), Hecho::Nada);
        }
        // Sin el control, lo de cualquier wallet sería un mensaje (en una sala, lo es).
        let mut sala = l.clone();
        sala.tramos[0].autores.clear();
        assert_eq!(sala.leer(0, &intruso.direccion, &propio, (101, 0)), mensaje("", texto("falso")));
    }

    #[test]
    fn canal_cambio_de_autores() {
        let (admin_w, w1, w2) = (wallet(7), wallet(8), wallet(9));
        let semilla = Zeroizing::new([0xc0u8; 32]);
        let admin = Recorrido::nueva_de(semilla.clone(), Zeroizing::new([3; 32]), CADENA, 100, vec![admin_w.direccion]).unwrap();
        let (mut m1, mut m2) = (invitado(&admin), invitado(&admin));
        let mut nuevos = vec![admin_w.direccion, w1.direccion];
        nuevos.sort();
        // Sin la firma de control: un miembro no prepara ni sella, y un cuerpo firmado con otra clave no cuenta.
        assert!(m1.preparar_autores(&nuevos, 120).is_err());
        let falso = cuerpo_autores_con(&admin, &[1; 32], 1, 120, &nuevos);
        let mut copia = m1.clone();
        assert_eq!(copia.leer_control(0, &w1, &w1.direccion, &control(&admin, &w1, AUTORES, &falso), (130, 0)), Control::Nada);
        assert!(copia.tramos.len() == 1 && copia.tramos[0].fin.is_none() && copia.autores() == [admin_w.direccion]);
        // Bytes tocados, otro n, misma lista, bloque cero o lista desordenada: tampoco.
        let bien = cuerpo_autores_con(&admin, &semilla, 1, 120, &nuevos);
        let desordenados = [nuevos[1], nuevos[0]];
        for (caso, cuerpo) in [
            ("otro n", cuerpo_autores_con(&admin, &semilla, 2, 120, &nuevos)),
            ("misma lista", cuerpo_autores_con(&admin, &semilla, 1, 120, &[admin_w.direccion])),
            ("bloque cero", cuerpo_autores_con(&admin, &semilla, 1, 0, &nuevos)),
            ("desordenados", cuerpo_autores_con(&admin, &semilla, 1, 120, &desordenados)),
            ("vacía", cuerpo_autores_con(&admin, &semilla, 1, 120, &[])),
            ("un byte de más", [&bien[..], &[0]].concat()),
            ("un byte de menos", bien[..bien.len() - 1].to_vec()),
        ] {
            let mut copia = m1.clone();
            assert_eq!(copia.leer_control(0, &w1, &w1.direccion, &control(&admin, &w1, AUTORES, &cuerpo), (130, 0)), Control::Nada, "{caso}");
        }
        for i in [0, 4, 12, 13, 33, 53, bien.len() - 1] {
            let mut tocado = bien.clone();
            tocado[i] ^= 1;
            let mut copia = m1.clone();
            assert_eq!(copia.leer_control(0, &w1, &w1.direccion, &control(&admin, &w1, AUTORES, &tocado), (130, 0)), Control::Nada, "byte {i}");
        }
        // En una sala, un cambio de autores no existe.
        let sala = Recorrido::nueva_con(semilla.clone(), Zeroizing::new([3; 32]), CADENA, 100).unwrap();
        assert!(sala.preparar_autores(&nuevos, 120).is_err());
        let mut copia = invitado(&sala);
        let cuerpo = cuerpo_autores_con(&sala, &semilla, 1, 120, &nuevos);
        assert_eq!(copia.leer_control(0, &w1, &w1.direccion, &control(&sala, &w1, AUTORES, &cuerpo), (130, 0)), Control::Nada);
        // Con la firma: todos pasan al tramo 1, en el mismo lugar y con los autores nuevos.
        let sucesor = admin.preparar_autores(&[w1.direccion, admin_w.direccion, w1.direccion], 120).unwrap();
        assert!(sucesor.clase == 3 && sucesor.autores == nuevos && sucesor.lugar == admin.tramos[0].lugar);
        let s = admin.sellar_autores(&admin_w, "", &sucesor).unwrap();
        assert_eq!((s.n, s.para), (0, lugar_control(&admin, 0)));
        // El cuerpo armado a mano con la semilla es el mismo que sella el admin.
        assert_eq!(cuerpo_autores(&sucesor), cuerpo_autores_con(&admin, &semilla, 1, 120, &nuevos));
        let mut admin = admin;
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1), (&mut m2, &w2)] {
            assert_eq!(r.leer_control(0, yo, &admin_w.direccion, &s.datos, (130, 2)), Control::Autores { apodo: "".into(), autores: nuevos.clone() });
            assert!(r.tramos.len() == 2 && mismo_tramo(&r.tramos[1], &sucesor) && r.vivo() == Some(1));
            assert_eq!(r.tramos[0].fin, Some(Fin { bloque: 130, indice: 2 }));
            assert_eq!(r.autores(), &nuevos[..]);
        }
        assert_eq!(m1.invitacion(), admin.invitacion());
        // w1 ahora escribe y m2 lo lee; w2 sigue sin poder.
        let s = m1.sellar(&w1, "", &texto("ya puedo"), false, None).unwrap();
        assert_eq!((s.n, s.para), (1, admin.tramos[0].lugar));
        assert_eq!(m2.leer(1, &w1.direccion, &s.datos, (131, 0)), mensaje("", texto("ya puedo")));
        assert!(m2.sellar(&w2, "", &texto("yo no"), false, None).is_err());
        // Sacar a alguien: lo suyo en el tramo nuevo ya no cuenta, lo de antes sí.
        let antes = m1.sellar(&w1, "", &texto("de antes"), false, None).unwrap();
        let sin_w1 = admin.preparar_autores(&[admin_w.direccion], 140).unwrap();
        let s = admin.sellar_autores(&admin_w, "", &sin_w1).unwrap();
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1), (&mut m2, &w2)] {
            assert!(matches!(r.leer_control(1, yo, &admin_w.direccion, &s.datos, (150, 0)), Control::Autores { .. }));
        }
        assert_eq!(m2.leer(1, &w1.direccion, &antes.datos, (145, 0)), mensaje("", texto("de antes")));
        assert!(m1.sellar(&w1, "", &texto("ya no"), false, None).is_err());
        let claro = armar_claro(TEXTO, None, None, "", &[b"ya no"]).unwrap();
        let tarde = marco(&m1, 2, &m1.tramos[2].lugar, &w1, &claro);
        assert_eq!(m2.leer(2, &w1.direccion, &tarde, (151, 0)), Hecho::Nada);
    }

    #[test]
    fn canal_sin_clave_y_con_mudanza() {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let mut admin = canal_de(&[&admin_w]);
        let mut m1 = invitado(&admin);
        // Cambiar la clave: no se arma, y uno armado igual (con la semilla) no cuenta.
        assert!(admin.sellar_clave(&admin_w, "", 120, &[par(&w1, &admin)]).is_err());
        let semilla = admin.semilla_control.clone().unwrap();
        let secreto = [5u8; 32];
        let huella = huella_de(&secreto, &admin.id_sala, 1);
        let plantel = [par(&admin_w, &admin), par(&w1, &admin)];
        let (cuerpo, _) = armar_clave(&semilla, &admin.id_sala, &admin.tramos[0], &admin_w.direccion, 120, &[6; 32], &secreto, &huella, &plantel).unwrap();
        let mut copia = m1.clone();
        assert_eq!(copia.leer_control(0, &w1, &admin_w.direccion, &control(&admin, &admin_w, CLAVE, &cuerpo), (130, 0)), Control::Nada);
        assert!(copia.tramos.len() == 1 && copia.tramos[0].fin.is_none());
        // Mudarse sí: los lectores siguen y los autores quedan.
        let a = Lugar { chain_id: 10, direccion: admin.dir_siguiente(10).unwrap() };
        let sucesor = admin.preparar_mudanza(a, 5).unwrap();
        assert_eq!(sucesor.autores, [admin_w.direccion]);
        let s = admin.sellar_mudanza(&admin_w, "", &sucesor).unwrap();
        for (r, yo) in [(&mut admin, &admin_w), (&mut m1, &w1)] {
            assert_eq!(r.leer_control(0, yo, &admin_w.direccion, &s.datos, (130, 0)), Control::Mudanza { apodo: "".into(), a });
            assert!(r.tramos.len() == 2 && r.tramos[1].autores == [admin_w.direccion] && r.es_canal());
        }
        let s = admin.sellar(&admin_w, "", &texto("allá"), false, None).unwrap();
        assert_eq!(m1.leer(1, &admin_w.direccion, &s.datos, (6, 0)), mensaje("", texto("allá")));
        assert!(m1.sellar(&w1, "", &texto("no"), false, None).is_err());
        // Un sucesor de mudanza con otros autores no se sella ni se adopta.
        let mut otro = admin.preparar_mudanza(Lugar { chain_id: 11, direccion: [4; 20] }, 5).unwrap();
        otro.autores = vec![w1.direccion];
        assert!(admin.sellar_mudanza(&admin_w, "", &otro).is_err());
        assert!(admin.clone().adoptar(otro).is_err());
    }

    #[test]
    fn canal_invitacion_ida_y_vuelta() {
        let autores: Vec<Wallet> = (1..=3u8).map(wallet).collect();
        let r = canal_de(&autores.iter().collect::<Vec<_>>());
        let inv = r.invitacion().unwrap();
        // 7 del prefijo + 2 × (174 + 1 + 20 × 3).
        assert_eq!(inv.len(), PREFIJO_SALA5.len() + 2 * (LARGO_INVITACION + 1 + 20 * 3));
        assert_eq!(canal_de(&[&autores[0]]).invitacion().unwrap().len(), 397);
        assert_eq!(Recorrido::nueva(CADENA, 100).unwrap().invitacion().unwrap().len(), 355);
        let otro = Recorrido::de_invitacion(&inv).unwrap();
        assert!(mismo_estado(&otro, &r) && otro.es_canal() && !otro.soy_admin());
        let mut ordenados: Vec<[u8; 20]> = autores.iter().map(|w| w.direccion).collect();
        ordenados.sort();
        assert_eq!(otro.autores(), &ordenados[..]);
        // Cada byte tocado (con el control de nuevo bien) rompe la firma o la forma.
        let mut b = hex::decode(&inv[PREFIJO_SALA5.len()..]).unwrap();
        let rearmar = |b: &mut Vec<u8>| {
            let largo = b.len();
            let control = Sha256::digest(&b[..largo - 4]);
            b[largo - 4..].copy_from_slice(&control[..4]);
            format!("{PREFIJO_SALA5}{}", hex::encode(&b))
        };
        for i in [LARGO_INVITACION - 4, LARGO_INVITACION - 3, LARGO_INVITACION + 16, b.len() - 5] {
            let mut tocado = b.clone();
            tocado[i] ^= 1;
            assert!(Recorrido::de_invitacion(&rearmar(&mut tocado)).is_err(), "byte {i}");
        }
        // Sin los autores (una "sala" con el certificado del canal) no pasa.
        let mut sin = [&b[..LARGO_INVITACION - 4], &[0; 4]].concat();
        assert!(Recorrido::de_invitacion(&rearmar(&mut sin)).is_err());
        // Largos que no cierran, cuenta que no coincide: error, no pánico.
        b[LARGO_INVITACION - 4] = 2;
        assert!(Recorrido::de_invitacion(&rearmar(&mut b)).is_err());
        let mut corto = b[..b.len() - 5].to_vec();
        assert!(Recorrido::de_invitacion(&rearmar(&mut corto)).is_err());
        assert!(Recorrido::nueva_canal(CADENA, 1, &[]).is_err());
        assert!(Recorrido::nueva_canal(CADENA, 1, &[[0; 20]]).is_err());
        let muchos: Vec<[u8; 20]> = (0..=MAX_AUTORES as u8).map(|i| [i + 1; 20]).collect();
        assert!(Recorrido::nueva_canal(CADENA, 1, &muchos).is_err());
        let r = Recorrido::nueva_canal(CADENA, 1, &muchos[..MAX_AUTORES]).unwrap();
        assert!(mismo_estado(&invitado(&r), &r));
        // Como estado guardado: los autores van en hex y vuelven igual.
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains(&format!("\"autores\":[\"{}\"", hex::encode([1u8; 20]))));
        assert!(mismo_estado(&serde_json::from_str(&json).unwrap(), &r));
    }

    #[test]
    fn canal_fusionar_invitacion_nueva() {
        let (admin_w, w1) = (wallet(7), wallet(8));
        let mut admin = canal_de(&[&admin_w]);
        let mut viejo = invitado(&admin);
        // El admin cambia los autores y se muda; el que quedó atrás pega la invitación nueva.
        let sucesor = admin.preparar_autores(&[admin_w.direccion, w1.direccion], 120).unwrap();
        let s = admin.sellar_autores(&admin_w, "", &sucesor).unwrap();
        admin.leer_control(0, &admin_w, &admin_w.direccion, &s.datos, (130, 0));
        let a = Lugar { chain_id: 10, direccion: admin.dir_siguiente(10).unwrap() };
        let mudanza = admin.preparar_mudanza(a, 5).unwrap();
        admin.adoptar(mudanza).unwrap();
        let nueva = invitado(&admin);
        assert_eq!(viejo.fusionar(&nueva), Fusion::Avanza);
        assert_eq!(viejo.autores(), admin.autores());
        assert!(viejo.puede_escribir(&w1.direccion));
        assert_eq!(viejo.invitacion(), admin.invitacion());
        assert_eq!(viejo.fusionar(&nueva), Fusion::Igual);
        // La invitación del tramo de autores (más vieja) ya no avanza; la de otro canal se rechaza.
        let t1 = Recorrido::de_invitacion(&admin.invitacion_de(1).unwrap()).unwrap();
        assert_eq!(viejo.fusionar(&t1), Fusion::Vieja);
        assert_eq!(viejo.fusionar(&invitado(&canal_de(&[&admin_w]))), Fusion::Rechazada);
        // Un tramo con los autores cambiados a mano no pasa el certificado.
        let mut trucho = nueva.clone();
        trucho.tramos[0].autores = vec![w1.direccion];
        let mut atras = Recorrido::de_invitacion(&admin.invitacion_de(0).unwrap()).unwrap();
        assert_eq!(atras.fusionar(&trucho), Fusion::Rechazada);
        assert_eq!(atras.tramos.len(), 1);
    }

    // ---------- de a dos (desde 6.2; con FrodoKEM desde 6.3) ----------

    const SEMILLA_ANA: [u8; 32] = [0xa1; 32];
    const SEMILLA_BETO: [u8; 32] = [0xb2; 32];

    /// Ana saluda y Beto responde: el secreto de FrodoKEM, como lo arma cada uno.
    fn frodo_de_los_dos() -> (Zeroizing<[u8; 24]>, Zeroizing<[u8; 24]>) {
        let Some(Apreton::Saludo(llave)) = leer_apreton(&saludo(&SEMILLA_ANA)) else { panic!("no es un saludo") };
        let Some(Apreton::Respuesta(sobre)) = leer_apreton(&respuesta_a_saludo(&SEMILLA_BETO, &llave).unwrap()) else { panic!("no es una respuesta") };
        (pq::decapsular(&SEMILLA_ANA, &sobre).unwrap(), pq::encapsular(&SEMILLA_BETO, &llave).unwrap().1)
    }

    /// La charla de a dos de `yo` con `otro`, con la clave pública de `otro` y ese secreto de FrodoKEM.
    fn directo_de(yo: &Wallet, otro: &Wallet, desde: u64, frodo: &[u8; 24]) -> Recorrido {
        let llave = llave_publica(&otro.clave).unwrap();
        Recorrido::directo(CADENA, desde, yo, &otro.direccion, Some((&llave, frodo))).unwrap()
    }

    #[test]
    fn directo_los_dos_arman_la_misma() {
        let (ana, beto) = (wallet(7), wallet(8));
        let (frodo_ana, frodo_beto) = frodo_de_los_dos();
        assert_eq!(*frodo_ana, *frodo_beto);
        let de_ana = directo_de(&ana, &beto, 100, &frodo_ana);
        // Beto la arma por su lado (desde otro bloque): mismo id, mismo lugar, mismo secreto, mismas autoras.
        let de_beto = directo_de(&beto, &ana, 250, &frodo_beto);
        assert_eq!((de_ana.id_sala, de_ana.control_pub), (de_beto.id_sala, de_beto.control_pub));
        assert_eq!(de_ana.tramos[0].lugar, de_beto.tramos[0].lugar);
        assert_eq!(de_ana.tramos[0].secreto, de_beto.tramos[0].secreto);
        let mut autoras = [ana.direccion, beto.direccion];
        autoras.sort();
        assert_eq!(de_ana.autores(), autoras);
        assert!(de_ana.es_directo() && de_beto.es_directo() && de_ana.es_canal());
        assert_eq!((de_ana.version_directo(), de_beto.version_directo()), (Some(2), Some(2)));
        assert_eq!((de_ana.tramos[0].desde_bloque, de_beto.tramos[0].desde_bloque), (100, 250));
        // El lugar se sabe sin ninguna clave: con las dos direcciones, en cualquier orden.
        assert_eq!(lugar_directo(CADENA, &ana.direccion, &beto.direccion).unwrap(), de_ana.tramos[0].lugar);
        assert_eq!(lugar_directo(CADENA, &beto.direccion, &ana.direccion).unwrap(), de_ana.tramos[0].lugar);
        assert_eq!(de_ana.tramos[0].lugar.direccion, dir_sala(&de_ana.id_sala, CADENA, 0));
        // Otra cadena, otro par: otro lugar y otro secreto.
        let llave_beto = llave_publica(&beto.clave).unwrap();
        let otra_cadena = Recorrido::directo(10, 1, &ana, &beto.direccion, Some((&llave_beto, &frodo_ana))).unwrap();
        assert_ne!(otra_cadena.tramos[0].lugar, de_ana.tramos[0].lugar);
        assert_ne!(otra_cadena.tramos[0].secreto, de_ana.tramos[0].secreto);
        let carla = wallet(9);
        let ana_carla = directo_de(&ana, &carla, 100, &frodo_ana);
        assert_ne!(ana_carla.id_sala, de_ana.id_sala);
        assert_ne!(ana_carla.tramos[0].secreto, de_ana.tramos[0].secreto);
        // Lo que dice una se lee del otro lado, y al revés.
        let s = de_ana.sellar(&ana, "", &texto("hola"), false, None).unwrap();
        assert_eq!(s.para, de_beto.tramos[0].lugar);
        assert_eq!(de_beto.leer(0, &ana.direccion, &s.datos, (300, 0)), mensaje("", texto("hola")));
        let r = de_beto.sellar(&beto, "", &texto("chau"), false, None).unwrap();
        assert_eq!(de_ana.leer(0, &beto.direccion, &r.datos, (301, 0)), mensaje("", texto("chau")));
        // Como estado guardado, vuelve igual.
        let json = serde_json::to_string(&de_ana).unwrap();
        let vuelta: Recorrido = serde_json::from_str(&json).unwrap();
        assert!(mismo_estado(&vuelta, &de_ana) && vuelta.es_directo());
    }

    #[test]
    fn directo_hacen_falta_los_dos_secretos() {
        let (ana, beto) = (wallet(7), wallet(8));
        let (frodo, _) = frodo_de_los_dos();
        let de_ana = directo_de(&ana, &beto, 100, &frodo);
        let s = de_ana.sellar(&ana, "", &texto("hola"), false, None).unwrap();
        // Quien rompió secp256k1 tiene las claves privadas de las dos wallets (salen de sus claves
        // públicas, que están en la cadena), el saludo y la respuesta. Sin la semilla de ninguna de las
        // dos, el secreto de FrodoKEM que arme es otro, y la charla no abre.
        let llave = pq::llave_pq(&SEMILLA_ANA);
        let sobre = pq::encapsular(&SEMILLA_BETO, &llave).unwrap().0;
        for semilla_del_atacante in [[0u8; 32], [1; 32]] {
            let adivinado = pq::decapsular(&semilla_del_atacante, &sobre).unwrap();
            let suya = directo_de(&beto, &ana, 100, &adivinado);
            assert_eq!(suya.id_sala, de_ana.id_sala, "llega al lugar…");
            assert_ne!(suya.tramos[0].secreto, de_ana.tramos[0].secreto);
            assert_eq!(suya.leer(0, &ana.direccion, &s.datos, (300, 0)), Hecho::Nada, "…y no lee nada");
        }
        // Y al revés: con el secreto de FrodoKEM pero sin la clave privada de ninguna de las dos wallets,
        // tampoco (el ECDH de un tercero con cualquiera de las dos da otra cosa).
        let carla = wallet(9);
        for otra in [&ana, &beto] {
            assert_ne!(directo_de(&carla, otra, 100, &frodo).tramos[0].secreto, de_ana.tramos[0].secreto);
        }
        // El secreto de la versión 6.2 (solo ECDH) no es el de esta, ni su lugar.
        let vieja = Recorrido::directo_v1(CADENA, 100, &ana, &beto.direccion, &llave_publica(&beto.clave).unwrap()).unwrap();
        assert_ne!(vieja.tramos[0].secreto, de_ana.tramos[0].secreto);
        assert_ne!(vieja.tramos[0].lugar, de_ana.tramos[0].lugar);
    }

    #[test]
    fn directo_saludo_y_respuesta() {
        let s = saludo(&SEMILLA_ANA);
        assert_eq!((s.len(), s[0]), (LARGO_SALUDO, SALUDO));
        let Some(Apreton::Saludo(llave)) = leer_apreton(&s) else { panic!("no es un saludo") };
        assert_eq!(llave, pq::llave_pq(&SEMILLA_ANA));
        // El saludo de una semilla es siempre el mismo (se puede repetir sin cambiar nada).
        assert_eq!(saludo(&SEMILLA_ANA), s);
        let r = respuesta_a_saludo(&SEMILLA_BETO, &llave).unwrap();
        assert_eq!((r.len(), r[0]), (LARGO_RESPUESTA_PQ, RESPUESTA));
        assert!(matches!(leer_apreton(&r), Some(Apreton::Respuesta(sobre)) if sobre.len() == pq::LARGO_SOBRE_PQ));
        // Entran en un marco, y lo que no tiene ese primer byte y ese largo justos no es nada de esto.
        assert!(s.len() <= MAX_DATOS && r.len() <= MAX_DATOS);
        for datos in [&s[..s.len() - 1], &r[..r.len() - 1], &[][..], &[SALUDO][..], &[0x42; 112][..]] {
            assert_eq!(leer_apreton(datos), None);
        }
        let mut cambiado = s.clone();
        cambiado[0] = RESPUESTA;
        assert_eq!(leer_apreton(&cambiado), None);
        assert!(respuesta_a_saludo(&SEMILLA_BETO, &llave[1..]).is_err());
        // Ni un saludo ni una respuesta son marcos de la charla.
        let (ana, beto) = (wallet(7), wallet(8));
        let de_beto = directo_de(&beto, &ana, 100, &frodo_de_los_dos().1);
        assert_eq!(de_beto.leer(0, &ana.direccion, &s, (101, 0)), Hecho::Nada);
        assert_eq!(de_beto.leer(0, &beto.direccion, &r, (101, 1)), Hecho::Nada);
    }

    #[test]
    fn directo_solo_las_dos() {
        let (ana, beto, carla) = (wallet(7), wallet(8), wallet(9));
        let (frodo, _) = frodo_de_los_dos();
        let de_ana = directo_de(&ana, &beto, 100, &frodo);
        // Una tercera wallet no sella, y un marco suyo con el secreto verdadero tampoco cuenta (C2b).
        assert_eq!(de_ana.sellar(&carla, "", &texto("eh"), false, None).map(|_| ()).unwrap_err().to_string(), ERROR_SOLO_AUTORES);
        let claro = armar_claro(TEXTO, None, None, "", &[b"falso"]).unwrap();
        let suyo = marco(&de_ana, 0, &de_ana.tramos[0].lugar, &carla, &claro);
        assert_eq!(de_ana.leer(0, &carla.direccion, &suyo, (101, 0)), Hecho::Nada);
        // Sin invitación: no se arma ninguna.
        assert!(de_ana.invitacion().is_none() && de_ana.invitacion_de(0).is_none());
        // Nadie es admin, y ningún marco de control vale: ni firmado con cualquier semilla ni de las autoras.
        assert!(!de_ana.soy_admin());
        assert!(de_ana.preparar_mudanza(Lugar { chain_id: 10, direccion: [5; 20] }, 1).is_err());
        assert!(de_ana.preparar_autores(&[ana.direccion, carla.direccion], 1).is_err());
        let mut autoras = vec![ana.direccion, beto.direccion, carla.direccion];
        autoras.sort();
        for semilla in [[0u8; 32], [1; 32], de_ana.control_pub] {
            let cuerpo = cuerpo_autores_con(&de_ana, &semilla, 1, 120, &autoras);
            let mut copia = de_ana.clone();
            for de in [&ana, &beto] {
                let datos = control(&de_ana, de, AUTORES, &cuerpo);
                assert_eq!(copia.mirar_control(0, &de.direccion, &datos, (130, 0)), Control::Nada);
                assert_eq!(copia.leer_control(0, de, &de.direccion, &datos, (130, 0)), Control::Nada);
            }
            assert!(mismo_estado(&copia, &de_ana));
        }
        // Una sala o un canal comunes no son de a dos.
        assert!(!Recorrido::nueva(CADENA, 1).unwrap().es_directo());
        assert!(!canal_de(&[&ana, &beto]).es_directo());
        assert_eq!(canal_de(&[&ana, &beto]).version_directo(), None);
    }

    #[test]
    fn directo_en_espera_y_errores() {
        let (ana, beto) = (wallet(7), wallet(8));
        let (frodo, _) = frodo_de_los_dos();
        let de_beto = directo_de(&beto, &ana, 100, &frodo);
        // Sin las llaves, Ana espera: mismo lugar y mismas autoras, otro secreto (que no abre nada).
        let espera = Recorrido::directo(CADENA, 100, &ana, &beto.direccion, None).unwrap();
        assert!(espera.es_directo());
        assert_eq!((espera.id_sala, espera.tramos[0].lugar, espera.autores()), (de_beto.id_sala, de_beto.tramos[0].lugar, de_beto.autores()));
        assert_ne!(espera.tramos[0].secreto, de_beto.tramos[0].secreto);
        let s = de_beto.sellar(&beto, "", &texto("hola"), false, None).unwrap();
        assert_eq!(espera.leer(0, &beto.direccion, &s.datos, (101, 0)), Hecho::Nada);
        // La clave pública sale de la wallet y da su dirección; una que no es de esa dirección no sirve.
        let llave = llave_publica(&beto.clave).unwrap();
        assert_eq!(direccion_de_llave(&llave), Some(beto.direccion));
        let ajena = llave_publica(&wallet(9).clave).unwrap();
        assert!(Recorrido::directo(CADENA, 100, &ana, &beto.direccion, Some((&ajena, &frodo))).is_err());
        assert!(Recorrido::directo_v1(CADENA, 100, &ana, &beto.direccion, &ajena).is_err());
        for primero in [0x00, 0x04, 0x05] {
            let mut rota = llave;
            rota[0] = primero;
            assert_eq!(direccion_de_llave(&rota), None);
            assert!(Recorrido::directo(CADENA, 100, &ana, &beto.direccion, Some((&rota, &frodo))).is_err());
        }
        // Una x que no es de la curva (x = 5 no tiene y en secp256k1).
        let mut fuera = [0u8; LARGO_LLAVE_PUBLICA];
        (fuera[0], fuera[32]) = (2, 5);
        assert_eq!(direccion_de_llave(&fuera), None);
        // Consigo misma, con la dirección cero o sin cadena: no.
        assert!(Recorrido::directo(CADENA, 100, &ana, &ana.direccion, None).is_err());
        assert!(Recorrido::directo(CADENA, 100, &ana, &[0; 20], None).is_err());
        assert!(Recorrido::directo(0, 100, &ana, &beto.direccion, None).is_err());
        assert!(lugar_directo(CADENA, &ana.direccion, &ana.direccion).is_err());
        // El bloque cero se lee como 1, como en las otras salas.
        assert_eq!(Recorrido::directo(CADENA, 0, &ana, &beto.direccion, None).unwrap().tramos[0].desde_bloque, 1);
    }

    #[test]
    fn directo_de_la_version_anterior() {
        // Una charla de 6.2 (solo ECDH): los dos la arman igual, se leen, y sigue siendo de a dos (v1).
        let (ana, beto) = (wallet(7), wallet(8));
        let de_ana = Recorrido::directo_v1(CADENA, 100, &ana, &beto.direccion, &llave_publica(&beto.clave).unwrap()).unwrap();
        let de_beto = Recorrido::directo_v1(CADENA, 250, &beto, &ana.direccion, &llave_publica(&ana.clave).unwrap()).unwrap();
        assert_eq!((de_ana.id_sala, &de_ana.tramos[0].secreto), (de_beto.id_sala, &de_beto.tramos[0].secreto));
        assert_eq!((de_ana.version_directo(), de_ana.es_directo()), (Some(1), true));
        let s = de_ana.sellar(&ana, "", &texto("hola"), false, None).unwrap();
        assert_eq!(de_beto.leer(0, &ana.direccion, &s.datos, (300, 0)), mensaje("", texto("hola")));
        assert!(de_ana.invitacion().is_none() && !de_ana.soy_admin());
        // El secreto de 6.2 que quedó guardado: el del HKDF del ECDH con la etiqueta de siempre.
        let x = ecdh(&ana.clave, &llave_publica(&beto.clave).unwrap()).unwrap();
        let mut par = [ana.direccion, beto.direccion];
        par.sort();
        let esperado: Zeroizing<[u8; 32]> = expandir(&[DOM, b"/directo"].concat(), &x[..], &[b"/secreto", &CADENA.to_be_bytes(), &par[0], &par[1]]);
        assert_eq!(de_ana.tramos[0].secreto, esperado);
    }

    #[test]
    fn directo_ecdh_conocido() {
        // Cuentas 0 y 1 de anvil: el ECDH de los dos lados da lo mismo, y es el de la curva (calculado
        // aparte, en Python: x de k0 · K1).
        let k0: [u8; 32] = fijo("ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80");
        let k1: [u8; 32] = fijo("59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d");
        let (p0, p1) = (llave_publica(&k0).unwrap(), llave_publica(&k1).unwrap());
        let x: [u8; 32] = fijo("eeaec6bd520b571fcf896dfd9e35148c23c5f11d0d107f3bc3281cbbe0236574");
        assert_eq!(*ecdh(&k0, &p1).unwrap(), x);
        assert_eq!(*ecdh(&k1, &p0).unwrap(), x);
        assert_eq!(hex::encode(direccion_de_llave(&p1).unwrap()), "70997970c51812dc3a010c7d01b50e0d17dc79c8");
    }

    // ---------- textos comprimidos (desde 6.4) ----------

    /// Un texto largo con forma de chat (se repite como se repite un texto de verdad).
    fn texto_largo(bytes: usize) -> String {
        let base = "Resumen de la reunión del martes: el presupuesto quedó aprobado, falta definir el **proveedor** y \
                    la próxima reunión es el jueves a las diez. Cualquier cosa me avisan por acá.\n";
        let mut t = base.repeat(bytes / base.len() + 1);
        let mut corte = bytes;
        while !t.is_char_boundary(corte) {
            corte -= 1;
        }
        t.truncate(corte);
        t
    }

    /// La clase del claro de un marco ya sellado (abierto con el secreto del tramo).
    fn clase_de(r: &Recorrido, de: &Wallet, datos: &[u8]) -> u8 {
        let t = &r.tramos[0];
        let claro = descifrar(&t.secreto, &r.id_sala, t.n, &t.lugar, &de.direccion, datos).unwrap();
        claro[0] & 0x0f
    }

    #[test]
    fn textos_largos_viajan_comprimidos() {
        let (r, yo) = (sala_fija(), wallet(7));
        for bytes in [300, 1000, 4000, MAX_TEXTO5 - 10] {
            let t = texto_largo(bytes);
            let s = r.sellar(&yo, "", &texto(&t), false, None).unwrap();
            assert_eq!(clase_de(&r, &yo, &s.datos), TEXTO_Z, "{bytes} bytes");
            // Más chico que como iba antes, y lo que dice `largo_de_texto`.
            let antes = DETECTOR + NONCE + TAG + largo_relleno(1 + 1 + 3 + t.len());
            assert!(s.datos.len() * 2 < antes || bytes < 1000, "{bytes}: {} de {antes}", s.datos.len());
            assert!(s.datos.len() < antes);
            assert_eq!(s.datos.len(), largo_de_texto(&t, false, false));
            // Se lee igual que el texto de siempre.
            assert_eq!(r.leer(0, &yo.direccion, &s.datos, (100, 0)), mensaje("", texto(&limpiar_texto(&t))));
        }
        // Con llave y como respuesta, también (y `largo_de_texto` lo sabe).
        let t = texto_largo(2000);
        let s = r.sellar(&yo, "", &texto(&t), true, Some([5; 16])).unwrap();
        assert_eq!(clase_de(&r, &yo, &s.datos), TEXTO_Z);
        assert_eq!(s.datos.len(), largo_de_texto(&t, true, true));
        let Hecho::Mensaje { cuerpo, responde, llave, .. } = r.leer(0, &yo.direccion, &s.datos, (100, 0)) else { panic!("no se leyó") };
        assert_eq!((cuerpo, responde, llave.is_some()), (texto(&limpiar_texto(&t)), Some([5; 16]), true));
    }

    #[test]
    fn textos_cortos_salen_como_siempre() {
        let (r, yo) = (sala_fija(), wallet(7));
        // Lo que no baja un escalón de relleno sale como TEXTO, tal cual (lo lee cualquier versión).
        for t in ["hola", "dale, nos vemos a las 8", "jaja sí, después te paso la dirección"] {
            let s = r.sellar(&yo, "", &texto(t), false, None).unwrap();
            assert_eq!(clase_de(&r, &yo, &s.datos), TEXTO, "{t}");
            assert_eq!(s.datos.len(), largo_de_texto(t, false, false));
        }
        // Uno de algo más de un escalón que se repite un poco ya baja al marco más chico.
        let medio = "jajajaja ".repeat(9);
        let s = r.sellar(&yo, "", &texto(&medio), false, None).unwrap();
        assert_eq!((clase_de(&r, &yo, &s.datos), s.datos.len()), (TEXTO_Z, MIN_DATOS));
        // El vector de siempre sigue siendo el mismo (un texto corto no cambió de formato).
        let s = r.sellar_con(&serie(0x40), &yo, "", &texto("hola"), false, None).unwrap();
        assert_eq!(s.datos.len(), MIN_DATOS);
    }

    #[test]
    fn textos_comprimidos_mal_formados() {
        let (r, yo) = (sala_fija(), wallet(7));
        let lugar = r.tramos[0].lugar;
        let leido = |cuerpo: &[u8]| {
            let claro = armar_claro(TEXTO_Z, None, None, "", &[cuerpo]).unwrap();
            r.leer(0, &yo.direccion, &marco(&r, 0, &lugar, &yo, &claro), (100, 0))
        };
        // Bien formado: se lee.
        let bien = miniz_oxide::deflate::compress_to_vec("hola **che**".as_bytes(), 10);
        assert_eq!(leido(&bien), mensaje("", texto("hola **che**")));
        // Lo que no es DEFLATE, o está cortado: no cuenta.
        assert_eq!(leido(b"algo"), Hecho::Nada);
        assert_eq!(leido(&bien[..bien.len() - 2]), Hecho::Nada);
        assert_eq!(leido(&[]), Hecho::Nada);
        // Una bomba (20 MB de ceros en unos pocos KB) o algo que abre en un byte más del tope: no cuenta, y
        // no se descomprime más que el tope.
        let bomba = miniz_oxide::deflate::compress_to_vec(&vec![b'a'; 12_000_000], 10);
        assert!(bomba.len() <= MAX_TEXTO5);
        assert_eq!(leido(&bomba), Hecho::Nada);
        let justo = miniz_oxide::deflate::compress_to_vec(&vec![b'a'; MAX_TEXTO5], 10);
        assert_eq!(leido(&justo), mensaje("", texto(&"a".repeat(MAX_TEXTO5))));
        let de_mas = miniz_oxide::deflate::compress_to_vec(&vec![b'a'; MAX_TEXTO5 + 1], 10);
        assert_eq!(leido(&de_mas), Hecho::Nada);
        // Lo que abre se limpia como cualquier texto (sin controles ni caracteres de dirección).
        let sucio = miniz_oxide::deflate::compress_to_vec("a\u{202E}b\x07c".as_bytes(), 10);
        assert_eq!(leido(&sucio), mensaje("", texto("a b c")));
    }
}
