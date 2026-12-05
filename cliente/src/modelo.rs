//! El estado de la app y dónde se guarda: lo guardado de la plataforma (un archivo en
//! la app y en el MCP), cifrado con una clave que sale de tu contraseña (Argon2id). Salas, claves, tus
//! wallets e historial quedan solo en este dispositivo ("este dispositivo", en lo que sigue).
//!
//! Quién sos y quiénes son los demás se decide acá y no viaja: tus wallets tienen el nombre que les
//! ponés (`Almacen::wallets`; cada sala usa una), y a los demás los nombra quien lee, en su agenda
//! (`Almacen::agenda`). Los mensajes no llevan nombre (`SIN_NOMBRE`), y el que traiga uno no se mira.
//!
//! Una sala guarda su recorrido (los tramos, `nucleo::sala5`), por dónde va leyendo y su historial.
//! Acá está también la parte sin red de leer la cadena (aplicar lo que trae una revisión) y de mandar
//! (cuándo se puede, sellar a último momento, un solo cambio de sala o de clave por vez).
//!
//! El respaldo ("export chats" / "import chats") está en `respaldo`: las claves, no los mensajes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use argon2::{Algorithm, Argon2, Params, Version};
use base64ct::{Base64, Encoding};
use chacha20poly1305::{
    Key, XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use phunes_nucleo::{
    Wallet,
    juntador::{Junta, Juntador, Llave},
    pq::{self, LARGO_SECRETO_PQ, LARGO_SEMILLA_PQ},
    sala5::{
        Adjunto, Apreton, Control, Cuerpo, Detector, ERROR_SOLO_AUTORES, Fin, Fusion, Hecho, Indice, LARGO_ID, LARGO_RESPUESTA, Lugar, MAX_AUDIO, MAX_IMAGEN,
        LARGO_LLAVE_PUBLICA, MAX_LADO, MAX_PLANTEL, MAX_TEXTO5, Recorrido, Tramo, largo_de_trozo,
    },
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::cadena::{self, Carta, Huella, Lectura, NoSalio, R, Revision};
use crate::red::Lector;

mod respaldo;
pub use respaldo::{Importado, MAX_RESPALDO, NO_ES_RESPALDO, PREFIJO_RESPALDO, Respaldo, Sobre, crear_de_respaldo, leer_sobre};

/// Las cadenas de fábrica (nombre, chain id, nodo público, índice): las de la app y el MCP.
pub use phunes_nucleo::medios::MEDIOS;

pub fn nombre_medio(cadena: u64) -> String {
    MEDIOS.iter().find(|m| m.1 == cadena).map(|m| m.0.to_string()).unwrap_or_else(|| format!("chain {cadena}"))
}

// Los códigos de `Entrada::error` (la pantalla pone el texto). Cualquier otro valor es el texto del nodo.
/// El tramo cerró antes de que el mensaje entrara: no cuenta.
pub const CAMBIO: &str = "cambio";
pub const REVIRTIO: &str = "revirtio";
/// Tres minutos sin recibo.
pub const SIN_CONFIRMAR: &str = "sin_confirmar";
/// La sala no llegó a estar al día para sellar.
pub const SIN_SINCRONIZAR: &str = "sin_sincronizar";
/// Se cerró la app antes de que saliera.
pub const CERRADA: &str = "cerrada";

/// S1: lo que dura "al día" después de la última revisión de control (segundos).
const FRESCO: u64 = 20;
/// S8: lo que un cambio de sala o de clave se considera en vuelo después de mandarlo (segundos).
const EN_VUELO: u64 = 180;
/// §7.3 paso 9: un tramo viejo se saltea después de fallar todo este tiempo y estas pasadas.
const MUERTO_SEGUNDOS: u64 = 600;
const MUERTO_PASADAS: u32 = 20;

const SIN_SALA: &str = "room is gone";
const SIN_WALLET: &str = "wallet is gone";
/// El nombre que va en cada marco: ninguno. El campo sigue en el formato (lo de antes se sigue
/// leyendo), pero viaja vacío: a cada uno lo nombra quien lee (`Almacen::agenda`).
pub const SIN_NOMBRE: &str = "";
const ERROR_INVITACION: &str = "invite has an error";
/// El mensaje al que se quería responder no está, o todavía no se puede responder.
pub const SIN_ORIGINAL: &str = "can't reply to that message";
/// El mensaje que se quería marcar como leído no está, es propio o todavía no está en la cadena.
pub const NO_ACUSABLE: &str = "can't mark that message";
/// Ese mensaje (o uno posterior) ya está marcado como leído.
pub const YA_ACUSADO: &str = "already marked read";
/// En un canal no hay zumbidos, acuses de lectura ni avisos de salida.
pub const NO_EN_CANAL: &str = "not in a channel";
/// La sala vino de un respaldo y se está leyendo de nuevo: todavía no se le cambia la clave.
pub const SINCRONIZANDO: &str = "syncing";
/// Un zumbido se hace notar solo si es de ahora: hasta estos segundos después de la hora de su bloque…
pub const ZUMBIDO_SEGUNDOS: u64 = 120;
/// …o, si el nodo no dio la hora de ese bloque, hasta estos bloques de la cabeza de la cadena.
pub const ZUMBIDO_BLOQUES: u64 = 20;
/// Cuántos zumbidos ya notados se recuerdan (para que leer de nuevo no los repita).
const ZUMBIDOS_VISTOS: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum De {
    Yo,
    Otro,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Estado {
    Enviando,
    Enviado,
    Confirmado,
    Fallo,
    Recibido,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum Clase {
    #[default]
    Texto,
    Audio,
    Mudanza,
    Clave,
    /// La sala avanzó por una invitación pegada (o por "mudar igual").
    Enlace,
    /// Un tramo viejo que no se pudo leer.
    Hueco,
    /// Una clase de mensaje que esta versión no conoce.
    Otro,
    // Se guarda por nombre: lo nuevo va al final y lo ya guardado se sigue leyendo igual.
    Imagen,
    /// Los autores de un canal cambiaron (`quienes`: los de ahora).
    Autores,
    /// Una charla de a dos: llegó la clave de la otra wallet (`wallet`), y desde ahí se puede escribir.
    Directo,
}

/// Lo que queda de una nota de voz en el historial (los bytes se vuelven a pedir por su tx).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct NotaVoz {
    pub codec: u8,
    /// Duración en décimas de segundo.
    pub ds: u16,
    pub bytes: u32,
}

/// Lo que queda de una imagen en el historial (los datos se vuelven a pedir por su tx).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Foto {
    pub formato: u8,
    pub ancho: u16,
    pub alto: u16,
    /// El largo de los datos comprimidos, como viajaron.
    pub bytes: u32,
}

/// Un marco de un adjunto en varias transacciones (`sala5`: el 0 es el ÍNDICE, los demás PARTES): dónde
/// está en la cadena y, si es propio, cómo va su envío. Los bytes no se guardan: se vuelven a pedir por su tx.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Pieza {
    #[serde(rename = "x", default, skip_serializing_if = "Option::is_none")]
    pub tx: Option<String>,
    #[serde(rename = "b", default, skip_serializing_if = "Option::is_none")]
    pub bloque: Option<u64>,
    /// La marca de su marco (los primeros 8 bytes, hex): con ella se comprueba al volver a pedirlo.
    #[serde(rename = "m", default, skip_serializing_if = "Option::is_none")]
    pub marca: Option<String>,
    /// SHA-256 de su trozo (8 bytes, hex): la misma parte con otros bytes deja roto el adjunto.
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub huella: Option<String>,
    /// Solo en lo propio: cómo va su envío (`Entrada::estado` resume los de todos).
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub estado: Option<Estado>,
    #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Lo que queda en el historial de un adjunto en varias transacciones: la entrada es la del índice
/// (su tx, su marca y su bloque son los del marco 0) y acá van su id, su hash y cada marco.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Partes {
    /// El id del adjunto (16 bytes, hex).
    #[serde(rename = "i")]
    pub id: String,
    /// SHA-256 del adjunto entero (hex).
    #[serde(rename = "h")]
    pub hash: String,
    /// Uno por marco, el índice primero.
    #[serde(rename = "p")]
    pub piezas: Vec<Pieza>,
    /// Una parte repetida con otros bytes, o el adjunto no dio su hash: no se puede ver ni escuchar.
    #[serde(rename = "r", default, skip_serializing_if = "std::ops::Not::not")]
    pub rota: bool,
}

impl Partes {
    /// Cuántos marcos ya están en la cadena (leídos; en lo propio, salidos).
    pub fn llegadas(&self) -> usize {
        self.piezas.iter().filter(|p| p.tx.is_some()).count()
    }

    /// ¿Están todos los marcos en la cadena, con su bloque y su marca (para volver a pedirlos)?
    pub fn completas(&self) -> bool {
        self.piezas.iter().all(|p| p.tx.is_some() && p.bloque.is_some() && p.marca.is_some())
    }
}

/// La huella de un trozo (`Pieza::huella`).
fn huella_de(trozo: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(trozo)[..8])
}

mod hex20 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(a: &[u8; 20], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::cadena::hex_dir(a))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 20], D::Error> {
        crate::cadena::parsear_dir(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}

mod hex20_opcional {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(a: &Option<[u8; 20]>, s: S) -> Result<S::Ok, S::Error> {
        match a {
            Some(a) => s.serialize_some(&crate::cadena::hex_dir(a)),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 20]>, D::Error> {
        Ok(Option::<String>::deserialize(d)?.and_then(|t| crate::cadena::parsear_dir(&t).ok()))
    }
}

/// 32 bytes en hex: sirve para `[u8; 32]` y para `Zeroizing<[u8; 32]>`.
mod hex32 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use zeroize::Zeroizing;
    pub fn serialize<S: Serializer, T: AsRef<[u8]>>(a: &T, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&Zeroizing::new(hex::encode(a.as_ref())))
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: From<[u8; 32]>>(d: D) -> Result<T, D::Error> {
        let t = Zeroizing::new(String::deserialize(d)?);
        let mut a = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(&*t, &mut a[..]).map_err(|_| D::Error::custom("expected 32 bytes in hex"))?;
        Ok(T::from(*a))
    }
}

mod hex_bytes {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(a: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(a))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        hex::decode(String::deserialize(d)?).map_err(D::Error::custom)
    }
}

mod hex32_opcional {
    use serde::{Deserialize, Deserializer, Serializer};
    use zeroize::Zeroizing;
    pub fn serialize<S: Serializer>(a: &Option<Zeroizing<[u8; 32]>>, s: S) -> Result<S::Ok, S::Error> {
        match a {
            Some(b) => s.serialize_some(&*Zeroizing::new(hex::encode(&b[..]))),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Zeroizing<[u8; 32]>>, D::Error> {
        let Some(texto) = Option::<Zeroizing<String>>::deserialize(d)? else { return Ok(None) };
        let mut b = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(texto.as_str(), &mut b[..]).map_err(serde::de::Error::custom)?;
        Ok(Some(b))
    }
}

mod hex_opcional {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(a: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match a {
            Some(a) => s.serialize_some(&hex::encode(a)),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?.map(|t| hex::decode(t).map_err(D::Error::custom)).transpose()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entrada {
    #[serde(rename = "d")]
    pub de: De,
    #[serde(rename = "w", default, with = "hex20_opcional", skip_serializing_if = "Option::is_none")]
    pub wallet: Option<[u8; 20]>,
    #[serde(rename = "t", default, skip_serializing_if = "String::is_empty")]
    pub texto: String,
    #[serde(rename = "h")]
    pub hora: u64,
    #[serde(rename = "e")]
    pub estado: Estado,
    /// Mientras el mensaje propio está pendiente, y siempre en las notas de voz y en las imágenes.
    #[serde(rename = "m", default, skip_serializing_if = "Option::is_none")]
    pub marca: Option<String>,
    #[serde(rename = "b", default, skip_serializing_if = "Option::is_none")]
    pub bloque: Option<u64>,
    #[serde(rename = "x", default, skip_serializing_if = "Option::is_none")]
    pub tx: Option<String>,
    /// Un código (`cambio`, `revirtio`, `sin_confirmar`, `sin_sincronizar`, `cerrada`) o el texto del nodo.
    #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(rename = "s", default, skip_serializing_if = "std::ops::Not::not")]
    pub salida: bool,
    /// Número de tramo (`Tramo::n`).
    #[serde(rename = "n", default)]
    pub tramo: u32,
    #[serde(rename = "c", default)]
    pub clase: Clase,
    #[serde(rename = "v", default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<NotaVoz>,
    #[serde(rename = "f", default, skip_serializing_if = "Option::is_none")]
    pub imagen: Option<Foto>,
    /// En `Clase::Clave`: las wallets que se quedaron (hex).
    #[serde(rename = "q", default, skip_serializing_if = "Vec::is_empty")]
    pub quienes: Vec<String>,
    /// En `Clase::Mudanza`: a dónde.
    #[serde(rename = "l", default, skip_serializing_if = "Option::is_none")]
    pub lugar: Option<Lugar>,
    /// Id local de un mensaje propio hasta que se confirma.
    #[serde(rename = "i", default, skip_serializing_if = "Option::is_none")]
    pub local: Option<u64>,
    /// El mensaje al que responde: su referencia (`referencia_de`), 32 dígitos hex en minúscula. Lo
    /// citado no se guarda acá: se busca en el historial (`SalaLocal::respondido`).
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub responde: Option<String>,
    /// Una nota de voz o una imagen en varias transacciones (`audio` o `imagen` dice qué es; su `bytes`,
    /// el largo del adjunto entero).
    #[serde(rename = "z", default, skip_serializing_if = "Option::is_none")]
    pub partes: Option<Partes>,
}

/// La referencia con que se responde a un mensaje: los primeros 16 bytes del hash de su transacción,
/// en hex (el comienzo de `tx`, sin el `0x`). `None` si eso no es un hash en minúscula.
pub fn referencia_de(tx: &str) -> Option<&str> {
    let hexa = tx.strip_prefix("0x")?;
    let entera = hexa.len() == 64 && hexa.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if entera { hexa.get(..2 * LARGO_RESPUESTA) } else { None }
}

/// La referencia de una entrada guardada (`Entrada::responde`) como va en el marco.
fn referencia_cruda(referencia: &str) -> Option<[u8; LARGO_RESPUESTA]> {
    let mut cruda = [0u8; LARGO_RESPUESTA];
    hex::decode_to_slice(referencia, &mut cruda).ok()?;
    Some(cruda)
}

impl Entrada {
    fn nueva(de: De, clase: Clase, estado: Estado) -> Self {
        Entrada {
            de,
            wallet: None,
            texto: String::new(),
            hora: ahora(),
            estado,
            marca: None,
            bloque: None,
            tx: None,
            error: None,
            salida: false,
            tramo: 0,
            clase,
            audio: None,
            imagen: None,
            quienes: vec![],
            lugar: None,
            local: None,
            responde: None,
            partes: None,
        }
    }

    /// Un adjunto en varias transacciones que todavía no está entero en la cadena: (cuántos marcos
    /// llegaron, cuántos son). `None` en todo lo demás (y en uno roto).
    pub fn progreso(&self) -> Option<(usize, usize)> {
        let p = self.partes.as_ref().filter(|p| !p.rota && !p.completas())?;
        Some((p.llegadas(), p.piezas.len()))
    }

    /// Qué es su adjunto en varias transacciones (de su nota de voz o de su imagen).
    pub fn adjunto(&self) -> Option<Adjunto> {
        match (self.clase, self.audio, self.imagen) {
            (Clase::Audio, Some(v), _) => Some(Adjunto::Audio { codec: v.codec, ds: v.ds }),
            (Clase::Imagen, _, Some(f)) => Some(Adjunto::Imagen { formato: f.formato, ancho: f.ancho, alto: f.alto }),
            _ => None,
        }
    }

    /// ¿Se le puede responder? Un texto, una nota de voz o una imagen que ya está en la cadena (con
    /// su tx y leído o confirmado por la lectura).
    pub fn respondible(&self) -> bool {
        self.citable() && matches!(self.estado, Estado::Confirmado | Estado::Recibido)
    }

    /// ¿Se puede marcar como leído? Uno de otra persona que se puede responder.
    pub fn acusable(&self) -> bool {
        self.de == De::Otro && self.respondible()
    }

    /// ¿Puede ser el mensaje al que otro responde? Un texto, una nota de voz o una imagen con su tx. No
    /// mira el estado: a uno propio le pueden responder antes de que la lectura de acá lo confirme.
    fn citable(&self) -> bool {
        matches!(self.clase, Clase::Texto | Clase::Audio | Clase::Imagen) && !self.salida && self.referencia().is_some()
    }

    /// La referencia con que otro mensaje le responde a este (`referencia_de` su tx).
    pub fn referencia(&self) -> Option<&str> {
        referencia_de(self.tx.as_deref()?)
    }

    /// Propia y todavía sin confirmar por la lectura.
    pub fn pendiente(&self) -> bool {
        self.de == De::Yo && self.estado != Estado::Confirmado
    }

    /// Un cambio de sala, de clave o de autores (leído de la cadena o propio y pendiente).
    pub fn es_control(&self) -> bool {
        matches!(self.clase, Clase::Mudanza | Clase::Clave | Clase::Autores)
    }

    /// Un cambio de sala o de clave que ya se leyó de la cadena.
    fn control_aplicado(&self) -> bool {
        self.es_control() && matches!(self.estado, Estado::Confirmado | Estado::Recibido)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LlaveVista {
    #[serde(with = "hex20")]
    pub wallet: [u8; 20],
    #[serde(with = "hex32")]
    pub llave: [u8; 32],
    /// Última actividad.
    pub hora: u64,
}

/// El último acuse de lectura de una wallet en la sala: el mensaje hasta el que leyó (su referencia,
/// `referencia_de`). Vale para ese mensaje y todo lo anterior del historial.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acuse {
    #[serde(rename = "w", with = "hex20")]
    pub wallet: [u8; 20],
    #[serde(rename = "r")]
    pub referencia: String,
}

/// El único cambio de sala o de clave que el admin preparó para ese `n` y todavía no se aplicó (regla S8).
#[derive(Clone, Serialize, Deserialize)]
pub struct Intento {
    /// 1 mudanza, 2 clave, 3 autores (canal).
    pub clase: u8,
    /// El tramo que abriría.
    pub n: u32,
    /// Mudanza y autores: el tramo firmado.
    #[serde(default)]
    pub sucesor: Option<Tramo>,
    /// Solo clave: los que se quedan.
    #[serde(default)]
    pub quienes: Vec<LlaveVista>,
    /// El marco ya sellado. `None` = nunca se selló (se puede cancelar). `Some` = cuenta como público;
    /// reintentar manda estos mismos bytes.
    #[serde(default, with = "hex_opcional", skip_serializing_if = "Option::is_none")]
    pub datos: Option<Vec<u8>>,
    #[serde(default)]
    pub tx: Option<String>,
    pub hora: u64,
    #[serde(default)]
    pub error: Option<String>,
}

impl Intento {
    /// Su tx salió hace menos de 3 minutos y no falló: mientras tanto no sale nada más en la sala.
    pub fn en_vuelo(&self, ahora: u64) -> bool {
        self.tx.is_some() && self.error.is_none() && ahora.saturating_sub(self.hora) < EN_VUELO
    }
}

/// Lo que se dice al intentar escribir en una charla de a dos antes de que esté armada (el saludo y su
/// respuesta).
pub const ESPERANDO_CLAVE: &str = "waiting for their key";

/// Lo que dice una charla de a dos de la versión 6.2 que quedó sin armar: ya no se saluda como antes.
pub const DIRECTO_VIEJO: &str = "made with an older version: delete it and create it again";

/// El primer saludo que quedó en la cadena de una charla de a dos que espera: de quién es y su clave
/// pública de FrodoKEM. Quien no saludó primero, responde a este.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inicio {
    #[serde(with = "hex20")]
    pub de: [u8; 20],
    #[serde(with = "hex_bytes")]
    pub llave_pq: Vec<u8>,
    pub bloque: u64,
    pub indice: u64,
}

/// Una charla de a dos (`Recorrido::directo`): con qué wallet, y lo que hace falta para su secreto.
/// Desde 6.3 son dos cosas: la clave pública de la otra wallet (de la firma de una tx suya) y el secreto
/// de FrodoKEM, que sale del primer saludo de la cadena y de la respuesta de la otra wallet a ese saludo.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directo {
    /// La otra wallet (la que escribiste al crearla).
    #[serde(with = "hex20")]
    pub otro: [u8; 20],
    /// Su clave pública (secp256k1 comprimida, en hex), sacada de la firma de una tx suya a la dirección
    /// de la charla.
    #[serde(default, with = "hex_opcional", skip_serializing_if = "Option::is_none")]
    pub llave: Option<Vec<u8>>,
    /// La tx de tu último saludo, si ya saludaste (para decir que salió; se puede saludar de nuevo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saludo: Option<String>,
    /// Tu semilla de FrodoKEM para esta charla (`pq`): al azar, de este dispositivo y de sus respaldos; no
    /// sale de la wallet. `None`: una charla de la versión 6.2 (solo ECDH).
    #[serde(default, with = "hex32_opcional", skip_serializing_if = "Option::is_none")]
    pub semilla: Option<Zeroizing<[u8; LARGO_SEMILLA_PQ]>>,
    /// El secreto de FrodoKEM, cuando ya están el saludo y su respuesta: con `llave`, la charla está armada.
    #[serde(default, with = "hex_opcional", skip_serializing_if = "Option::is_none")]
    pub pq: Option<Vec<u8>>,
    /// Mientras espera: el primer saludo que se vio en la cadena.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inicio: Option<Inicio>,
    /// La tx de tu respuesta al saludo de la otra wallet, si ya salió.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respuesta: Option<String>,
    /// El saludo o la respuesta de tu wallet que quedó en la cadena no es de la semilla de este
    /// dispositivo: la charla se armó en otro, y acá no se puede abrir sin su respaldo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub de_otro_dispositivo: bool,
}

/// En qué va el saludo de una charla de a dos que espera (lo que la pantalla ofrece).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasoSaludo {
    /// Nadie saludó todavía: se puede saludar.
    Saludar,
    /// Tu saludo o tu respuesta está saliendo.
    Saliendo,
    /// Saludaste (`en_cadena`: ya es el primer saludo de la cadena): falta que la otra wallet responda.
    Saludaste { en_cadena: bool },
    /// La otra wallet saludó primero: falta tu respuesta.
    Responder,
    /// Respondiste: falta leer tu respuesta de la cadena.
    Respondiste,
    /// La charla se armó en otro dispositivo con tu wallet: acá hace falta su respaldo.
    OtroDispositivo,
    /// Una charla de 6.2 que quedó sin armar.
    Vieja,
}

impl Directo {
    /// Una charla nueva (con su semilla al azar), que espera.
    fn nueva(otro: [u8; 20]) -> R<Self> {
        let mut semilla = Zeroizing::new([0u8; LARGO_SEMILLA_PQ]);
        getrandom::getrandom(&mut semilla[..]).map_err(|_| "no system randomness")?;
        Ok(Directo { otro, llave: None, saludo: None, semilla: Some(semilla), pq: None, inicio: None, respuesta: None, de_otro_dispositivo: false })
    }

    /// La clave pública de la otra wallet, si ya está (y tiene el largo de una).
    pub fn llave(&self) -> Option<[u8; LARGO_LLAVE_PUBLICA]> {
        self.llave.as_deref()?.try_into().ok()
    }

    /// El secreto de FrodoKEM, si ya está.
    fn secreto_pq(&self) -> Option<Zeroizing<[u8; LARGO_SECRETO_PQ]>> {
        Some(Zeroizing::new(self.pq.as_deref()?.try_into().ok()?))
    }

    /// ¿Es de la versión 6.2 (solo ECDH, sin FrodoKEM)?
    pub fn clasica(&self) -> bool {
        self.semilla.is_none()
    }

    /// ¿Ya tiene todo lo de su secreto? (una de 6.2: la clave de la otra wallet; desde 6.3, además, el
    /// secreto de FrodoKEM)
    pub fn armada(&self) -> bool {
        self.llave().is_some() && (self.clasica() || self.secreto_pq().is_some())
    }
}

/// Una persona de la sala.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Persona {
    pub wallet: [u8; 20],
    /// Solo lo sabe el admin: ¿anunció su llave (entra en un cambio de clave)?
    pub con_llave: bool,
}

#[derive(Serialize, Deserialize)]
pub struct SalaLocal {
    pub id: u64,
    /// Cómo la llamás vos (local).
    pub nombre: String,
    pub recorrido: Recorrido,
    /// Índice (en `recorrido.tramos`) del tramo que se está leyendo.
    pub en: usize,
    /// Contenido leído hasta este bloque (del tramo `en`).
    pub escaneado_hasta: u64,
    #[serde(default)]
    pub huella_vista: Option<Huella>,
    /// Control leído hasta este bloque (del tramo `en`).
    #[serde(default)]
    pub control_hasta: u64,
    #[serde(default)]
    pub control_visto: Option<u128>,
    /// Las llaves que anunció cada wallet. Solo el admin la llena.
    #[serde(default)]
    pub llaves: Vec<LlaveVista>,
    /// El tramo en que la cadena ya mostró mi llave.
    #[serde(default)]
    pub anunciada: Option<u32>,
    #[serde(default)]
    pub intento: Option<Intento>,
    /// Tu wallet para esta sala: una de `Almacen::wallets`.
    #[serde(with = "hex20")]
    pub mi_wallet: [u8; 20],
    #[serde(with = "hex32")]
    pub mi_clave: Zeroizing<[u8; 32]>,
    /// La frase semilla de tu wallet (si salió de una): para exportarla a Rabby o MetaMask.
    #[serde(default)]
    pub frase: Option<Zeroizing<String>>,
    pub no_leidos: u32,
    pub historial: Vec<Entrada>,
    /// El último acuse de lectura de cada wallet que mandó alguno (la tuya también), leído de la cadena.
    /// No deja entradas en el historial: se ve en lo propio (`leida_por`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acuses: Vec<Acuse>,
    /// Cuándo entró la sala a este dispositivo: ordena la lista mientras no hay mensajes.
    #[serde(default)]
    pub creada: u64,
    /// Vino de un respaldo (o recibió de uno la clave de quien la creó) y todavía se está leyendo de
    /// nuevo desde la cadena. Mientras tanto no cuenta no leídos ni avisa, y quien la creó no cambia
    /// la clave: a quiénes les llega sale del historial, que está a medio leer. Se apaga sola cuando
    /// la lectura llega a la cabeza en el último tramo (`Modelo::fin_de_restauracion`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restaurando: bool,
    /// Una charla de a dos (desde 6.2): con quién. `None` en una sala o un canal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directo: Option<Directo>,
}

impl SalaLocal {
    /// El tramo que se está leyendo.
    pub fn tramo(&self) -> Option<&Tramo> {
        self.recorrido.tramos.get(self.en)
    }

    /// El tramo vivo (donde se escribe). `None` con bloqueo.
    pub fn vivo(&self) -> Option<&Tramo> {
        self.recorrido.tramos.get(self.recorrido.vivo()?)
    }

    /// Dónde está la sala ahora: el lugar del último tramo.
    pub fn lugar(&self) -> Option<Lugar> {
        self.recorrido.tramos.last().map(|t| t.lugar)
    }

    /// Las cadenas por las que pasó la sala (para retirar lo que quedó en cada una).
    pub fn cadenas(&self) -> Vec<u64> {
        let mut v: Vec<u64> = vec![];
        for t in self.recorrido.tramos.iter().rev() {
            if !v.contains(&t.lugar.chain_id) {
                v.push(t.lugar.chain_id);
            }
        }
        v
    }

    fn yo(&self) -> Wallet {
        Wallet { clave: self.mi_clave.clone(), direccion: self.mi_wallet }
    }

    /// El mensaje al que apunta una referencia (`Entrada::responde`): el texto, la nota de voz o la
    /// imagen cuya tx empieza con esos 16 bytes. `None` si este dispositivo no lo tiene.
    pub fn respondido(&self, referencia: &str) -> Option<&Entrada> {
        self.historial.iter().find(|e| e.citable() && e.referencia() == Some(referencia))
    }

    /// Todos los mensajes a los que responde alguno del historial, por su referencia, en una pasada
    /// (para dibujar la lista sin buscar uno por uno).
    pub fn respondidos(&self) -> HashMap<&str, &Entrada> {
        let buscadas: HashSet<&str> = self.historial.iter().filter_map(|e| e.responde.as_deref()).collect();
        let mut hallados = HashMap::new();
        if buscadas.is_empty() {
            return hallados;
        }
        for e in self.historial.iter().filter(|e| e.citable()) {
            if let Some(r) = e.referencia().filter(|r| buscadas.contains(r)) {
                hallados.entry(r).or_insert(e);
            }
        }
        hallados
    }

    /// Dónde está en el historial el mensaje con esa referencia (uno que se puede citar).
    pub fn posicion(&self, referencia: &str) -> Option<usize> {
        self.historial.iter().position(|e| e.citable() && e.referencia() == Some(referencia))
    }

    /// Hasta qué mensaje leyó esa wallet según su último acuse (su posición en el historial).
    pub fn leido_hasta(&self, wallet: &[u8; 20]) -> Option<usize> {
        self.acuses.iter().find(|a| a.wallet == *wallet).and_then(|a| self.posicion(&a.referencia))
    }

    /// Un acuse de lectura de `de` leído de la cadena. Queda solo si el mensaje está en el historial y va
    /// más adelante que el último acuse de esa wallet (marcar uno anterior no desmarca nada). Devuelve
    /// si cambió algo.
    fn anotar_acuse(&mut self, de: [u8; 20], referencia: &str) -> bool {
        let Some(nueva) = self.posicion(referencia) else { return false };
        if self.leido_hasta(&de).is_some_and(|vieja| vieja >= nueva) {
            return false;
        }
        self.acuses.retain(|a| a.wallet != de);
        self.acuses.push(Acuse { wallet: de, referencia: referencia.to_string() });
        true
    }

    /// Quién leyó cada mensaje, según los acuses de los demás: una lista por entrada del historial, en el
    /// mismo orden. Solo en lo propio que ya está en la cadena; lo ajeno va vacío.
    pub fn leida_por(&self) -> Vec<Vec<[u8; 20]>> {
        let mut por = vec![vec![]; self.historial.len()];
        for a in self.acuses.iter().filter(|a| a.wallet != self.mi_wallet) {
            let Some(hasta) = self.posicion(&a.referencia) else { continue };
            for (i, e) in self.historial.iter().enumerate().take(hasta + 1) {
                if e.de == De::Yo && e.respondible() {
                    por[i].push(a.wallet);
                }
            }
        }
        por
    }

    pub fn ultima_actividad(&self) -> u64 {
        self.historial.last().map_or(0, |e| e.hora).max(self.creada)
    }

    /// Cuándo se usó por última vez tu wallet en la sala: cuando entró, o tu último envío.
    pub fn ultimo_uso(&self) -> u64 {
        self.historial.iter().filter(|e| e.de == De::Yo).map(|e| e.hora).max().unwrap_or(0).max(self.creada)
    }

    /// Las personas de la sala, repasando el historial en orden: un aviso de salida saca a esa wallet,
    /// un cambio de clave ya aplicado deja solo a las que se quedaron, y cualquier otra entrada con
    /// wallet la pone. El orden no cambia con cada mensaje: primero vos, después las demás como fueron
    /// apareciendo. Cómo se llama cada una lo dice quien mira (`Almacen::quien`).
    ///
    /// Lo de un tramo que ya cerró un cambio de clave no cambia quién está, aunque aparezca después
    /// en el historial (un mensaje viejo leído tarde): no vuelve a poner a una wallet que se sacó ni
    /// saca a una que sigue.
    pub fn personas(&self) -> Vec<Persona> {
        let mut v: Vec<[u8; 20]> = vec![];
        let mut cerrado: Option<u32> = None;
        for e in &self.historial {
            if e.clase == Clase::Clave {
                // Un cambio de clave propio que no se confirmó no pasó.
                if !e.control_aplicado() {
                    continue;
                }
                let quedan: Vec<[u8; 20]> = e.quienes.iter().filter_map(|q| cadena::parsear_dir(q).ok()).collect();
                v.retain(|x| quedan.contains(x));
                cerrado = Some(cerrado.map_or(e.tramo, |c| c.max(e.tramo)));
            } else if cerrado.is_some_and(|c| e.tramo <= c) {
                continue;
            }
            let Some(w) = e.wallet else { continue };
            match v.iter().position(|x| *x == w) {
                Some(i) if e.salida => {
                    v.remove(i);
                }
                None if !e.salida => v.push(w),
                _ => {}
            }
        }
        match v.iter().position(|x| *x == self.mi_wallet) {
            Some(i) => v[..=i].rotate_right(1),
            None => v.insert(0, self.mi_wallet),
        }
        let admin = self.recorrido.soy_admin();
        v.into_iter()
            .map(|wallet| Persona {
                wallet,
                con_llave: admin && (wallet == self.mi_wallet || self.llaves.iter().any(|l| l.wallet == wallet)),
            })
            .collect()
    }

    /// S6: a quiénes les llegaría un cambio de clave, sin contar la wallet propia (que va siempre): las
    /// personas con llave anunciada, menos `sin`. Si no entran, quedan las de actividad más reciente.
    pub fn plantel(&self, sin: Option<[u8; 20]>) -> Vec<LlaveVista> {
        let gente = self.personas();
        let mut v: Vec<LlaveVista> = self
            .llaves
            .iter()
            .filter(|l| l.wallet != self.mi_wallet && Some(l.wallet) != sin && gente.iter().any(|p| p.wallet == l.wallet))
            .cloned()
            .collect();
        v.sort_by_key(|l| std::cmp::Reverse(l.hora));
        v.truncate(MAX_PLANTEL - 1);
        v
    }

    /// S7, lo que se revisa sin red del destino de una mudanza: la dirección se entiende, no es la
    /// cero ni el lugar actual, y si no es la de fábrica, no es una dirección chica (precompilados,
    /// `0x…dEaD`) ni la wallet de alguien de la sala. Devuelve el lugar y si es la de fábrica (si no
    /// lo es, falta revisar que no tenga código).
    pub fn destino(&self, chain_id: u64, direccion: &str) -> R<(Lugar, bool)> {
        let dir = cadena::parsear_dir(direccion)?;
        let vivo = self.vivo().ok_or("room is not ready")?;
        let a = Lugar { chain_id, direccion: dir };
        if chain_id == 0 {
            return Err("invalid chain".into());
        }
        if a == vivo.lugar {
            return Err("the room is already there".into());
        }
        let de_fabrica = self.recorrido.dir_siguiente(chain_id) == Some(dir);
        if !de_fabrica {
            if dir[..18].iter().all(|b| *b == 0) {
                return Err("invalid address".into());
            }
            if dir == self.mi_wallet || self.personas().iter().any(|p| p.wallet == dir) {
                return Err("that address is a wallet of this room".into());
            }
        }
        Ok((a, de_fabrica))
    }

    fn entrada_local(&mut self, local: u64) -> Option<&mut Entrada> {
        self.historial.iter_mut().rev().find(|e| e.local == Some(local))
    }

    /// Orden del historial: una entrada de contenido del tramo `n` va antes de lo primero que ya es
    /// de más adelante: el cambio (ya aplicado) o el hueco que cerró ese tramo, o cualquier entrada de
    /// un tramo posterior (también la línea de una invitación pegada o de "mudar igual", que no dejan
    /// un cambio en el tramo que cierran), o una entrada de ese mismo tramo que ya está en la cadena en
    /// un bloque posterior (lo que aparece al leer de nuevo para atrás queda en su lugar, no al final).
    /// Si no hay nada de eso, al final.
    fn empujar(&mut self, e: Entrada) {
        let mas_adelante = |x: &Entrada| !x.pendiente() && matches!((x.bloque, e.bloque), (Some(suyo), Some(este)) if suyo > este);
        let despues =
            |x: &Entrada| x.tramo > e.tramo || (x.tramo == e.tramo && (x.control_aplicado() || x.clase == Clase::Hueco || mas_adelante(x)));
        match self.historial.iter().position(despues) {
            Some(i) => self.historial.insert(i, e),
            None => self.historial.push(e),
        }
    }

    /// A leer el tramo `i` desde su inicio.
    fn pasar_a(&mut self, i: usize) {
        let desde = self.recorrido.tramos.get(i).map_or(0, |t| t.desde_bloque.saturating_sub(1));
        self.en = i;
        self.escaneado_hasta = desde;
        self.control_hasta = desde;
        self.huella_vista = None;
        self.control_visto = None;
    }

    /// Los mensajes propios ya sellados (en el tramo `n`, o en cualquiera) que siguen sin confirmar no
    /// entraron: `Fallo("cambio")`. Vale también para el que falló con una tx que quizá siga pendiente
    /// (`sin_confirmar`, un error del nodo después de firmar): ese tramo no se lee más, así que nadie
    /// lo va a confirmar y preguntar por su tx no sirve. Devuelve si cambió alguno.
    fn caducar(&mut self, n: Option<u32>) -> bool {
        let mut cambio = false;
        for e in &mut self.historial {
            // En varias transacciones, marco por marco.
            if let Some(p) = e.partes.as_mut().filter(|_| e.de == De::Yo && n.is_none_or(|n| e.tramo == n)) {
                for x in &mut p.piezas {
                    let Some(estado) = x.estado else { continue };
                    let en_camino = matches!(estado, Estado::Enviando | Estado::Enviado) && x.marca.is_some();
                    let quiza_pendiente = decidir_reintento(estado, x.error.as_deref(), x.tx.is_some()) == Decision::Consultar;
                    if en_camino || quiza_pendiente {
                        x.estado = Some(Estado::Fallo);
                        x.error = Some(CAMBIO.into());
                        cambio = true;
                    }
                }
                resumir(e);
                continue;
            }
            if e.partes.is_some() {
                continue;
            }
            let en_camino = matches!(e.estado, Estado::Enviando | Estado::Enviado) && e.marca.is_some();
            let quiza_pendiente = decidir_reintento(e.estado, e.error.as_deref(), e.tx.is_some()) == Decision::Consultar;
            if e.de == De::Yo && (en_camino || quiza_pendiente) && n.is_none_or(|n| e.tramo == n) {
                e.estado = Estado::Fallo;
                e.error = Some(CAMBIO.into());
                cambio = true;
            }
        }
        cambio
    }

    /// S5: lo que el admin aprende de un mensaje de esa wallet. Devuelve si cambió algo.
    fn anotar_llave(&mut self, wallet: [u8; 20], llave: Option<[u8; 32]>, hora: u64) -> bool {
        match (self.llaves.iter_mut().find(|l| l.wallet == wallet), llave) {
            (Some(l), llave) => {
                let antes = (l.llave, l.hora);
                l.hora = l.hora.max(hora);
                if let Some(k) = llave {
                    l.llave = k;
                }
                antes != (l.llave, l.hora)
            }
            (None, Some(llave)) => {
                self.llaves.push(LlaveVista { wallet, llave, hora });
                true
            }
            (None, None) => false,
        }
    }

    /// La entrada propia y pendiente del cambio de sala o de clave en curso.
    fn entrada_de_intento(&self) -> Option<usize> {
        let clase = clase_de_intento(self.intento.as_ref()?.clase);
        self.historial.iter().rposition(|e| e.pendiente() && e.clase == clase)
    }

    /// ¿Es un canal (solo sus autores escriben)? Una charla de a dos no cuenta como canal: las dos
    /// escriben, con zumbidos, acuses y avisos de salida, como en una sala.
    pub fn es_canal(&self) -> bool {
        self.recorrido.es_canal() && !self.es_directo()
    }

    /// ¿Es una charla de a dos?
    pub fn es_directo(&self) -> bool {
        self.directo.is_some() && self.recorrido.es_directo()
    }

    /// S4: ¿lo próximo que se selle acá lleva tu llave X25519? Hasta que la cadena la muestre en el tramo
    /// vivo; nunca quien creó la sala (no la anuncia), ni en un canal o una charla de a dos (no cambian la
    /// clave).
    pub fn lleva_llave(&self) -> bool {
        !self.recorrido.soy_admin() && !self.recorrido.es_canal() && self.vivo().is_some_and(|t| self.anunciada != Some(t.n))
    }

    /// La otra wallet de una charla de a dos (`None` en una sala o un canal).
    pub fn con_quien(&self) -> Option<[u8; 20]> {
        self.directo.as_ref().filter(|_| self.es_directo()).map(|d| d.otro)
    }

    /// La otra wallet de una charla de a dos que todavía no está armada (no se puede escribir).
    pub fn esperando(&self) -> Option<[u8; 20]> {
        self.directo.as_ref().filter(|d| !d.armada()).map(|d| d.otro)
    }

    /// ¿Tu wallet puede escribir acá? En una sala, sí; en un canal, si es autora; en una charla de a dos,
    /// cuando ya está la clave de la otra wallet.
    pub fn puedo_escribir(&self) -> bool {
        if self.directo.is_some() {
            return self.es_directo() && self.esperando().is_none();
        }
        !self.recorrido.es_canal() || self.recorrido.autores().contains(&self.mi_wallet)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Avisos {
    pub sistema: bool,
    /// Apagado de fábrica: el sistema guarda los avisos y el texto quedaría en claro.
    pub texto: bool,
    pub sonido: bool,
}

impl Default for Avisos {
    fn default() -> Self {
        Avisos { sistema: true, texto: false, sonido: true }
    }
}

/// Una wallet tuya: una identidad. Las salas usan una de estas (`SalaLocal::mi_wallet`).
#[derive(Clone, Serialize, Deserialize)]
pub struct WalletLocal {
    /// Cómo la llamás vos (local: no sale de este dispositivo).
    pub nombre: String,
    #[serde(with = "hex20")]
    pub direccion: [u8; 20],
    #[serde(with = "hex32")]
    pub clave: Zeroizing<[u8; 32]>,
    /// Su frase semilla (si salió de una): para exportarla a Rabby o MetaMask.
    #[serde(default)]
    pub frase: Option<Zeroizing<String>>,
    /// Cuándo entró a este dispositivo.
    #[serde(default)]
    pub creada: u64,
}

/// Una wallet suelta (recién hecha o recién leída de una frase o de una clave): sin nombre todavía.
impl From<(Wallet, Option<Zeroizing<String>>)> for WalletLocal {
    fn from((wallet, frase): (Wallet, Option<Zeroizing<String>>)) -> Self {
        WalletLocal { nombre: String::new(), direccion: wallet.direccion, clave: wallet.clave, frase, creada: 0 }
    }
}

/// Con qué wallet se entra a una sala.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Eleccion {
    /// Una de la lista, por su dirección.
    Lista([u8; 20]),
    /// Una nueva, con ese nombre (vacío = "wallet N").
    Nueva(String),
}

#[derive(Serialize, Deserialize, Default)]
pub struct Almacen {
    /// 5.
    pub version: u8,
    pub proximo_id: u64,
    #[serde(default)]
    pub proximo_local: u64,
    #[serde(deserialize_with = "salas_que_se_leen")]
    pub salas: Vec<SalaLocal>,
    pub avisos: Avisos,
    /// Tus wallets. La de cada sala está acá (entra con la sala: `Modelo::agregar`).
    #[serde(default)]
    pub wallets: Vec<WalletLocal>,
    /// Cómo agendaste a los demás: wallet (hex en minúscula) → nombre. Local: vale en todas las salas
    /// y no sale de este dispositivo.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agenda: BTreeMap<String, String>,
    /// chain id → URL de un nodo propio (pisa al de fábrica).
    pub nodos: BTreeMap<u64, String>,
    /// Los temas importados: su JSON tal como lo escribe `Tema::json` (ya revisado, y se revisa de nuevo
    /// al usarlo). El elegido queda aparte, sin cifrar (`tema::LLAVE`): lo necesita la pantalla de la
    /// contraseña.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub temas: Vec<String>,
}

impl Almacen {
    /// Los temas importados que se pueden usar.
    pub fn temas(&self) -> Vec<crate::tema::Tema> {
        self.temas.iter().filter_map(|t| crate::tema::leer(t).ok()).collect()
    }

    /// Suma un tema importado (si ya hay uno con ese nombre, lo reemplaza). Devuelve si es nuevo. Uno con
    /// el nombre de uno de fábrica no entra.
    pub fn sumar_tema(&mut self, t: &crate::tema::Tema) -> Result<bool, String> {
        if crate::tema::es_de_fabrica(&t.nombre) {
            return Err("name is built in".into());
        }
        let antes = self.temas.len();
        self.temas.retain(|x| crate::tema::leer(x).is_ok_and(|x| x.nombre != t.nombre));
        if self.temas.len() >= crate::tema::MAX_TEMAS {
            return Err("too many themes".into());
        }
        self.temas.push(t.json());
        Ok(self.temas.len() > antes)
    }

    /// Saca el tema importado con ese nombre. Devuelve si estaba.
    pub fn quitar_tema(&mut self, nombre: &str) -> bool {
        let antes = self.temas.len();
        self.temas.retain(|x| crate::tema::leer(x).is_ok_and(|x| x.nombre != nombre));
        self.temas.len() != antes
    }

    /// La wallet de la lista con esa dirección.
    pub fn wallet(&self, direccion: &[u8; 20]) -> Option<&WalletLocal> {
        self.wallets.iter().find(|w| w.direccion == *direccion)
    }

    /// Cómo agendaste a esa wallet, si la agendaste.
    pub fn agendado(&self, wallet: &[u8; 20]) -> Option<&str> {
        self.agenda.get(&cadena::hex_dir(wallet)).map(String::as_str)
    }

    /// Cómo se muestra una wallet, en todos lados: las tuyas, "you"; las demás, como las agendaste o,
    /// si no, su dirección corta. Lo que una wallet diga de sí misma no cuenta.
    pub fn quien(&self, wallet: &[u8; 20]) -> String {
        if self.wallet(wallet).is_some() {
            return VOS.into();
        }
        self.agendado(wallet).map_or_else(|| corto(wallet), str::to_string)
    }

    /// Quién mandó esa entrada, para mostrar.
    pub fn quien_de(&self, e: &Entrada) -> String {
        match e.wallet {
            _ if e.de == De::Yo => VOS.into(),
            Some(w) => self.quien(&w),
            None => "?".into(),
        }
    }

    /// Cuántas salas usan esa wallet.
    pub fn salas_de(&self, wallet: &[u8; 20]) -> usize {
        self.salas.iter().filter(|s| s.mi_wallet == *wallet).count()
    }

    /// La wallet que se usó último: la de la sala más nueva o la del último envío propio (una wallet
    /// recién agregada también cuenta). Es la que viene elegida al crear una sala o entrar a una.
    pub fn wallet_reciente(&self) -> Option<[u8; 20]> {
        // (último uso, si ese uso fue en una sala). Los tiempos van en segundos: con el mismo segundo, un mensaje
        // mandado gana a una wallet recién creada o importada.
        let uso = |w: &WalletLocal| {
            let de_salas = self.salas.iter().filter(|s| s.mi_wallet == w.direccion).map(SalaLocal::ultimo_uso).max().unwrap_or(0);
            (de_salas.max(w.creada), de_salas >= w.creada)
        };
        // Con el mismo uso, la que está más abajo en la lista (la más nueva).
        self.wallets.iter().enumerate().max_by_key(|(i, w)| (uso(w), *i)).map(|(_, w)| w.direccion)
    }

    /// El primer "wallet N" que no está usado.
    fn nombre_de_wallet(&self) -> String {
        (1usize..).map(|n| format!("wallet {n}")).find(|n| self.wallets.iter().all(|w| w.nombre != *n)).unwrap_or_default()
    }

    /// Un nombre de sala que no esté usado acá: ese mismo, o "nombre (2)", "nombre (3)"…
    fn nombre_de_sala_libre(&self, base: &str) -> String {
        let mut nombre = base.to_string();
        let mut i = 2;
        while self.salas.iter().any(|x| x.nombre == nombre) {
            nombre = format!("{} ({i})", base.chars().take(27).collect::<String>());
            i += 1;
        }
        nombre
    }

    /// Pone una wallet en la lista (sin nombre = "wallet N"). Si ya está, queda la que estaba.
    fn anotar_wallet(&mut self, mut w: WalletLocal, ahora: u64) {
        if self.wallet(&w.direccion).is_some() {
            return;
        }
        if w.nombre.is_empty() {
            w.nombre = self.nombre_de_wallet();
        }
        if w.creada == 0 {
            w.creada = ahora;
        }
        self.wallets.push(w);
    }
}

/// Las salas de lo guardado. Una que esta versión no sabe leer (una sala v4, de antes de la 5.6: sin
/// clave de control ni certificados) se deja de lado, y las demás entran. Cada una se lee de su pedazo
/// del texto ya descifrado, sin copiarlo.
fn salas_que_se_leen<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<SalaLocal>, D::Error> {
    let crudas = Vec::<&'de serde_json::value::RawValue>::deserialize(d)?;
    Ok(crudas.into_iter().filter_map(|c| serde_json::from_str(c.get()).ok()).collect())
}

/// Cómo se muestra lo propio.
pub const VOS: &str = "you";

/// La clase de la entrada de un cambio pendiente (`Intento::clase`).
pub fn clase_de_intento(clase: u8) -> Clase {
    match clase {
        1 => Clase::Mudanza,
        3 => Clase::Autores,
        _ => Clase::Clave,
    }
}

/// La carga del envío de un cambio pendiente (`Intento::clase`).
fn carga_de_intento(clase: u8) -> Carga {
    match clase {
        1 => Carga::Mudanza,
        3 => Carga::Autores,
        _ => Carga::Clave,
    }
}

/// Lo que lleva un envío en cola: el claro, no el marco (se sella al salir). `Mudanza`, `Clave` y
/// `Autores` se sellan desde el `intento` de la sala.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Carga {
    Texto(String),
    /// Los bytes los tiene quien grabó (`audio::pendientes`, por `local`).
    Audio {
        codec: u8,
        ds: u16,
    },
    /// Los datos los tiene quien la eligió (`imagen::pendientes`, por `local`).
    Imagen {
        formato: u8,
        ancho: u16,
        alto: u16,
    },
    Salida,
    Mudanza,
    Clave,
    /// Los autores de un canal cambian.
    Autores,
    /// Un zumbido: como el aviso de salida, no deja entrada en el historial.
    Zumbido,
    /// Un acuse de lectura hasta el mensaje con esa referencia (`referencia_de`). Tampoco deja entrada.
    Acuse(String),
    /// Un saludo en una charla de a dos que espera la clave de la otra wallet (`sala5::saludo`): bytes al
    /// azar, para que la otra tenga la tuya. No deja entrada (queda en `Directo::saludo`).
    Saludo,
    /// El marco número `k` (0 = el índice) de la nota de voz o la imagen en varias transacciones de la
    /// entrada: qué es y su id están en ella; los bytes, en memoria (`audio::pendientes` o `imagen::pendientes`).
    Trozo(u8),
}

/// Un envío en la cola de su wallet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envio {
    pub id: u64,
    pub local: u64,
    pub carga: Carga,
}

/// Un marco sellado, listo para `cadena::mandar`.
pub struct Despacho {
    pub chain_id: u64,
    pub para: [u8; 20],
    pub datos: Vec<u8>,
    pub de: [u8; 20],
    pub clave: Zeroizing<[u8; 32]>,
}

/// ¿Se puede sellar ya en esa sala? (S1)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lista {
    Si,
    /// Todavía no está al día (o hay un cambio en vuelo): probar de nuevo en un rato.
    Espera,
    /// No va a salir: el motivo, para mostrar.
    No(String),
}

/// Qué hacer con el botón de reenviar de un mensaje propio que falló.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reintento {
    /// Ya está en cola de nuevo: se sella otra vez.
    Encolar(Envio),
    /// Su tx puede seguir pendiente: preguntarle al nodo de esa cadena (`cadena::conoce_tx`) y pasar la
    /// respuesta, con esa misma tx, a `Modelo::reintentar_consultado`.
    Consultar { cadena: u64, tx: String },
    /// Un adjunto en varias transacciones: los marcos que ya volvieron a la cola (`encolar`) y los que
    /// pueden seguir pendientes (preguntarle al nodo de `cadena` por cada tx; los que no conoce, a
    /// `Modelo::encolar_piezas`).
    Partes { encolar: Vec<Envio>, cadena: u64, consultar: Vec<(u8, String)> },
    Nada,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Encolar,
    Consultar,
    Nada,
}

/// §7.4 paso 5: un mensaje que falló con `cambio` o `revirtio` (su tx está en un bloque y no cuenta) o
/// que no tiene tx (nunca se firmó) se manda de nuevo. Con tx y otro error, primero se pregunta.
fn decidir_reintento(estado: Estado, error: Option<&str>, con_tx: bool) -> Decision {
    if estado != Estado::Fallo {
        return Decision::Nada;
    }
    if !con_tx || matches!(error, Some(CAMBIO | REVIRTIO)) { Decision::Encolar } else { Decision::Consultar }
}

/// El resultado de pegar una invitación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Union {
    Nueva(u64),
    /// La sala ya estaba y avanzó al tramo de la invitación.
    Actualizada(u64),
    YaEstaba(u64),
}

/// Bajo qué estado se pidió una revisión. Si cambió al volver, el resultado se descarta entero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ficha {
    pub generacion: u64,
    pub en: usize,
}

/// Los argumentos de un `cadena::revisar` (de control o de contenido) y la ficha con que se pidió.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pedido {
    pub ficha: Ficha,
    pub cadena: u64,
    pub dir: [u8; 20],
    pub sin_dueno: bool,
    /// Lo firme de esa dirección (`cadena::Lectura::firme`).
    pub firme: u64,
    pub escaneado: u64,
    pub vista: Option<Huella>,
    pub hasta: u64,
    /// El tramo que se lee ya tiene fin: se va a dejar atrás, así que se lee en firme.
    pub en_firme: bool,
    /// El bloque anterior al primero del tramo.
    pub piso: u64,
}

impl Pedido {
    pub fn lectura(&self) -> Lectura {
        Lectura {
            dir: self.dir,
            sin_dueno: self.sin_dueno,
            firme: self.firme,
            escaneado: self.escaneado,
            vista: self.vista,
            hasta: self.hasta,
            en_firme: self.en_firme,
            piso: self.piso,
        }
    }
}

/// Qué deja pasar `cadena::revisar` en un pedido (`Modelo::filtro`), antes de mirar firmas.
pub enum Filtro {
    /// Los marcos de ese tramo (para el remitente que dice la fuente).
    Detector(Detector),
    /// Toda tx de esas dos wallets: una charla de a dos que espera el saludo y su respuesta.
    Par([[u8; 20]; 2]),
    /// Nada (la sala o el tramo ya no están).
    Nada,
}

impl Filtro {
    pub fn deja(&self, de: &[u8; 20], datos: &[u8]) -> bool {
        match self {
            Filtro::Detector(d) => d.detecta(de, datos),
            Filtro::Par(par) => par.contains(de),
            Filtro::Nada => false,
        }
    }
}

/// Lo firme (`cadena::Lectura::firme`) del control y del contenido del tramo que lee una sala, como
/// quedó en la última revisión de cada uno. No se guarda, y vale mientras la ficha sea la misma.
#[derive(Clone, Copy, Debug)]
pub struct Firmes {
    ficha: Ficha,
    control: Option<u64>,
    contenido: Option<u64>,
}

/// Un mensaje nuevo de otra persona, para avisar. `texto` solo en `Clase::Texto`; las otras clases
/// que avisan son `Audio` e `Imagen`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nuevo {
    /// La wallet que lo mandó (cómo se llama lo dice `Almacen::quien`).
    pub de: [u8; 20],
    pub clase: Clase,
    pub texto: Option<String>,
}

/// Un zumbido leído de la cadena. No es un mensaje: no queda en el historial ni cuenta como no leído.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zumbido {
    /// La wallet que lo mandó.
    pub de: [u8; 20],
    /// La hora de su bloque (0 = el nodo no la dio).
    pub hora: u64,
    pub bloque: u64,
    pub tx: String,
}

/// ¿Ese zumbido se hace notar (sacude la ventana, suena, avisa)? Solo si es de ahora: la hora de su
/// bloque se sabe y tiene a lo sumo `ZUMBIDO_SEGUNDOS` (sin hora: su bloque está a lo sumo a
/// `ZUMBIDO_BLOQUES` de la cabeza). Nunca uno propio (`mio`: lo mandó una wallet tuya), ni en una
/// sala que se está leyendo de nuevo después de restaurarla. Así leer de nuevo, restaurar o ponerse
/// al día después de horas no sacude nada.
pub fn zumbido_suena(hora: u64, bloque: u64, ahora: u64, cabeza: u64, mio: bool, restaurando: bool) -> bool {
    if mio || restaurando {
        return false;
    }
    match hora {
        0 => cabeza.saturating_sub(bloque) <= ZUMBIDO_BLOQUES,
        hora => ahora.saturating_sub(hora) <= ZUMBIDO_SEGUNDOS,
    }
}

/// Una nota de voz que pasó por la lectura, para la caché de audio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioLeido {
    pub tx: String,
    /// La marca del marco en que vino (hex): el hash lo dice el nodo, la marca sale de la clave del tramo.
    pub marca: String,
    pub codec: u8,
    pub bytes: Vec<u8>,
}

/// Una imagen que pasó por la lectura, para la caché de imágenes. `datos` va como viajó (comprimido).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagenLeida {
    pub tx: String,
    /// La marca del marco en que vino (hex).
    pub marca: String,
    pub formato: u8,
    pub ancho: u16,
    pub alto: u16,
    pub datos: Vec<u8>,
}

/// Lo que dejó aplicar una revisión.
#[derive(Default, Debug)]
pub struct Paso {
    /// El resultado era de otra generación u otro tramo: no se aplicó nada.
    pub vieja: bool,
    /// La revisión falló (el error quedó en `Modelo::error_de`).
    pub fallo: bool,
    /// Cambió algo que se ve (historial, tramos, error): hay que redibujar.
    pub visible: bool,
    pub nuevos: Vec<Nuevo>,
    pub audios: Vec<AudioLeido>,
    pub imagenes: Vec<ImagenLeida>,
    /// Los `local` de las entradas propias que se confirmaron (para soltar los bytes de su nota o de su imagen).
    pub confirmados: Vec<u64>,
    /// Los zumbidos de otros que hay que hacer notar (`zumbido_suena`), cada uno una sola vez.
    pub zumbidos: Vec<Zumbido>,
}

pub enum Red {
    Bloque(u64),
    Caida(String),
}

#[derive(Default)]
pub struct Modelo {
    pub almacen: Almacen,
    pub clave_local: Option<Zeroizing<[u8; 32]>>,
    pub sal: [u8; 16],
    /// Con qué parámetros salió `clave_local` (van en la cabecera de lo guardado).
    pub parametros: Parametros,
    pub sel: Option<u64>,
    pub redes: BTreeMap<u64, Red>,
    pub verificadas: HashSet<u64>,
    /// Sala → error de la última lectura de contenido.
    pub errores: HashMap<u64, String>,
    /// Sala → error de la última lectura de control.
    pub errores_control: HashMap<u64, String>,
    /// Sala → saldo de tu wallet en la cadena del tramo vivo.
    pub saldos: HashMap<u64, u128>,
    /// Sala → hora en que se pidió la cabeza hasta la que llegó su última revisión de control (S1).
    pub al_dia: HashMap<u64, u64>,
    /// Sala → contador que sube cada vez que se mueve `en` o se reinicia un cursor.
    pub generacion: HashMap<u64, u64>,
    /// Sala → lo firme de lo que se está leyendo (ver `Modelo::cursores`).
    pub firmes: HashMap<u64, Firmes>,
    /// Sala → (hora de la primera falla, pasadas fallidas seguidas) leyendo un tramo viejo.
    pub fallas: HashMap<u64, (u64, u32)>,
    /// Cadena → (cabeza, hora en que se pidió).
    pub cabezas: HashMap<u64, (u64, u64)>,
    /// Las tx de los zumbidos que ya se hicieron notar mientras la app está abierta.
    zumbidos_vistos: HashSet<String>,
    /// Sala → la referencia de tu acuse de lectura que está saliendo (en memoria: el que vale es el que
    /// se lee de la cadena, `SalaLocal::acuses`). Se suelta si no sale.
    acuses_saliendo: HashMap<u64, String>,
    /// Las charlas de a dos con un saludo tuyo puesto en cola que todavía no tiene tx (en memoria), y si
    /// lo que se selló es una respuesta al saludo de la otra wallet.
    saludos_saliendo: HashMap<u64, bool>,
    /// Sala → los trozos de los adjuntos en varias transacciones que se están juntando (en memoria;
    /// las partes que llegan antes que su índice esperan ahí, con lo que hay que anotar de ellas).
    juntadores: HashMap<u64, Juntador<Pieza>>,
    falla_guardado: Option<String>,
    guardado_mal: bool,
}

/// Segundos desde 1970.
pub fn ahora() -> u64 {
    (crate::red::ahora_ms() / 1000.0) as u64
}

pub fn validar_nombre(nombre: &str) -> R<()> {
    let n = nombre.trim();
    if n.is_empty() || n.chars().count() > 32 || n.chars().any(|c| c.is_control()) {
        return Err("room name: 1 to 32 characters".into());
    }
    Ok(())
}

/// Un nombre que ponés vos (a una wallet tuya, a un contacto): sin espacios a los lados, de 1 a 32
/// caracteres y sin caracteres de control. Vacío = `None` (sin nombre).
pub fn leer_nombre(nombre: &str) -> R<Option<String>> {
    let n = nombre.trim();
    if n.chars().count() > 32 || n.chars().any(|c| c.is_control()) {
        return Err("name: 1 to 32 characters".into());
    }
    Ok((!n.is_empty()).then(|| n.to_string()))
}

/// Tu wallet para una sala: nueva (de una frase semilla nueva), o una tuya pegando su frase o su
/// clave privada. Devuelve también la frase, si hay.
pub fn elegir_wallet(propia: &str) -> R<(Wallet, Option<Zeroizing<String>>)> {
    use phunes_nucleo::semilla;
    let t = propia.trim();
    if t.is_empty() {
        let frase = semilla::frase_nueva().map_err(|_| "no system randomness")?;
        let w = semilla::wallet_de_frase(&frase).map_err(|_| "could not make a wallet")?;
        return Ok((w, Some(frase)));
    }
    if t.split_whitespace().count() > 1 {
        let w = semilla::wallet_de_frase(t).map_err(|_| "invalid seed phrase")?;
        return Ok((w, Some(semilla::normalizar(t))));
    }
    let pegar = "paste a seed phrase or a private key (64 hex)";
    let b = Zeroizing::new(hex::decode(t.trim_start_matches("0x")).map_err(|_| pegar)?);
    let k: [u8; 32] = b.as_slice().try_into().map_err(|_| pegar)?;
    Ok((Wallet::desde_clave(&k).map_err(|_| "invalid private key")?, None))
}

/// Una invitación `PHUNES:`, ya verificada.
pub fn leer_invitacion(texto: &str) -> R<Recorrido> {
    Recorrido::de_invitacion(texto).map_err(|e| e.to_string())
}

pub(crate) fn marca_de(datos: &[u8]) -> String {
    hex::encode(datos.get(..8).unwrap_or(datos))
}

/// Una dirección en corto: "0x5a45…24d4".
pub fn corto(a: &[u8; 20]) -> String {
    let s = cadena::checksum(a);
    format!("{}…{}", &s[..6], &s[s.len() - 4..])
}

// ───────────── las reglas de lectura que no tocan la red (§7.3) ─────────────

/// Paso 3: la sala está al día si se está leyendo su tramo vivo y el control se revisó hasta la
/// cabeza. Nada del contenido ni del saldo propio entra acá.
fn al_dia(en_vivo: bool, control_hasta: u64, cabeza: u64) -> bool {
    en_vivo && control_hasta == cabeza
}

/// Paso 4: hasta qué bloque se puede leer contenido. `fin` = bloque del marco que cerró el tramo, si
/// se conoce.
fn tope(fin: Option<u64>, cabeza: u64, control_hasta: u64) -> u64 {
    cabeza.min(fin.unwrap_or(control_hasta))
}

/// Paso 8: ¿se terminó de leer el tramo? (a) cerrado y leído hasta el bloque de su fin; (b) fin
/// desconocido y control y contenido leídos hasta la cabeza (el marco que lo cerraba nunca salió).
/// "Hasta la cabeza" es al menos hasta ahí: `releer` puede dejar el contenido más adelante.
/// Un tramo terminado no se lee más, así que acá "leído" es lo firme (`cadena::Lectura::firme`), no lo
/// que una huella de la punta dio por revisado: `contenido` y `control` son esos dos cursores.
fn tramo_terminado(fin: Option<Fin>, contenido: u64, control: u64, cabeza: u64) -> bool {
    match fin {
        None => false,
        Some(f) if f == Fin::DESCONOCIDO => control >= cabeza && contenido >= cabeza,
        Some(f) => contenido >= f.bloque,
    }
}

/// El bloque anterior al primero del tramo que lee la sala: de ahí para abajo no se lee.
fn piso_de(s: &SalaLocal) -> u64 {
    s.tramo().map_or(0, |t| t.desde_bloque.saturating_sub(1))
}

/// Paso 9: un tramo viejo se da por muerto si falló al menos 10 minutos y 20 pasadas seguidas y,
/// mientras, la cadena del tramo vivo contestó hace menos de 20 s (hay conexión).
fn tramo_muerto((desde, pasadas): (u64, u32), ahora: u64, cabeza_viva: Option<u64>) -> bool {
    ahora.saturating_sub(desde) >= MUERTO_SEGUNDOS
        && pasadas >= MUERTO_PASADAS
        && cabeza_viva.is_some_and(|h| ahora.saturating_sub(h) < FRESCO)
}

/// Paso 6: un marco de control que se aplicó. Confirma la entrada propia pendiente (y la lleva al
/// final) o agrega una. Todo lo que dice la entrada sale de lo leído. Devuelve el `local` confirmado.
fn evento_control(s: &mut SalaLocal, carta: &Carta, n: u32, control: Control, ahora: u64) -> Option<u64> {
    let marca = marca_de(&carta.datos);
    // Estos cambios solo los firma quien creó la sala: en su dispositivo el cambio es propio, lo haya
    // mandado su wallet o la de otro (el cuerpo de una mudanza va firmado entero, así que cualquier
    // miembro que lo vea pendiente lo puede mandar antes; §3.2).
    let mio = s.recorrido.soy_admin();
    // La entrada propia pendiente: la que lleva esa marca, o la del `intento` de ese tramo (hay un
    // solo sucesor firmado por tramo, S8: lo que se aplicó es ese).
    let del_intento = s.intento.as_ref().is_some_and(|i| Some(i.n) == n.checked_add(1));
    let previa = match s.historial.iter().position(|e| mio && e.pendiente() && e.es_control() && e.marca.as_deref() == Some(&marca)) {
        None if mio && del_intento => s.entrada_de_intento(),
        previa => previa,
    };
    let mut e = match previa {
        Some(i) => s.historial.remove(i),
        None => {
            let mut e = Entrada::nueva(if mio { De::Yo } else { De::Otro }, Clase::Mudanza, Estado::Recibido);
            e.hora = if carta.hora > 0 { carta.hora } else { ahora };
            e
        }
    };
    let local = e.local.take();
    e.estado = if mio { Estado::Confirmado } else { Estado::Recibido };
    e.wallet = Some(carta.de);
    e.tx = Some(carta.tx.clone());
    e.bloque = Some(carta.bloque);
    e.tramo = n;
    e.marca = None;
    e.error = None;
    e.lugar = None;
    e.quienes.clear();
    match control {
        // El nombre que venga en el marco no se mira.
        Control::Mudanza { a, .. } => {
            e.clase = Clase::Mudanza;
            e.lugar = Some(a);
        }
        Control::Clave { quienes, .. } => {
            e.clase = Clase::Clave;
            e.quienes = quienes.iter().map(cadena::hex_dir).collect();
        }
        Control::Autores { autores, .. } => {
            e.clase = Clase::Autores;
            e.quienes = autores.iter().map(cadena::hex_dir).collect();
        }
        Control::Nada => {}
    }
    s.historial.push(e);
    s.intento = None;
    local
}

/// Paso 7: una carta que llegó a la dirección del tramo que se lee. Devuelve si cambió algo.
fn evento_contenido(
    s: &mut SalaLocal,
    carta: &Carta,
    ahora: u64,
    juntador: &mut Juntador<Pieza>,
    paso: &mut Paso,
) -> bool {
    let Some(n) = s.tramo().map(|t| t.n) else { return false };
    // El nombre que venga en el marco no se mira: no se guarda ni se muestra (a cada uno lo nombra quien lee).
    let Hecho::Mensaje { llave, cuerpo, responde, .. } = s.recorrido.leer(s.en, &carta.de, &carta.datos, (carta.bloque, carta.indice))
    else {
        return false;
    };
    let mio = carta.de == s.mi_wallet;
    let hora = if carta.hora > 0 { carta.hora } else { ahora };
    let marca = marca_de(&carta.datos);
    // S5: la llave de una wallet solo se aprende de sus propios marcos.
    let mut cambio = !mio && s.recorrido.soy_admin() && s.anotar_llave(carta.de, llave, hora);
    // S4: la cadena ya mostró mi llave en este tramo.
    if mio && llave.is_some() && s.anunciada != Some(n) {
        s.anunciada = Some(n);
        cambio = true;
    }
    // Un adjunto en varias transacciones: su índice o una de sus partes.
    if matches!(cuerpo, Cuerpo::Indice(_) | Cuerpo::Parte(_)) {
        return evento_partes(s, carta, n, cuerpo, responde, hora, juntador, paso) || cambio;
    }
    // En un canal no hay zumbidos ni acuses (ni de sus autores): no se miran. En una charla de a dos, sí.
    let canal = s.recorrido.tramos.get(s.en).is_some_and(|t| !t.autores.is_empty()) && !s.es_directo();
    if matches!(cuerpo, Cuerpo::Zumbido | Cuerpo::Acuse(_)) && canal {
        return cambio;
    }
    // Un zumbido no es un mensaje: no deja entrada, no cuenta como no leído ni se ve en la lista de salas.
    if cuerpo == Cuerpo::Zumbido {
        paso.zumbidos.push(Zumbido { de: carta.de, hora: carta.hora, bloque: carta.bloque, tx: carta.tx.clone() });
        return cambio;
    }
    // Un acuse de lectura tampoco: queda como el último de esa wallet, si va más adelante.
    if let Cuerpo::Acuse(referencia) = cuerpo {
        return s.anotar_acuse(carta.de, &hex::encode(referencia)) || cambio;
    }
    let pendiente = s.historial.iter_mut().rev().find(|e| {
        mio && e.pendiente() && !e.es_control() && (e.tx.as_deref() == Some(&carta.tx) || e.marca.as_deref() == Some(&marca))
    });
    if let Some(e) = pendiente {
        e.estado = Estado::Confirmado;
        e.bloque = Some(carta.bloque);
        e.tx = Some(carta.tx.clone());
        e.error = None;
        e.tramo = n;
        if !matches!(e.clase, Clase::Audio | Clase::Imagen) {
            e.marca = None;
        }
        paso.confirmados.extend(e.local.take());
        match cuerpo {
            Cuerpo::Audio { codec, bytes, .. } => paso.audios.push(AudioLeido { tx: carta.tx.clone(), marca, codec, bytes }),
            Cuerpo::Imagen { formato, ancho, alto, datos } => {
                paso.imagenes.push(ImagenLeida { tx: carta.tx.clone(), marca, formato, ancho, alto, datos })
            }
            _ => {}
        }
        return true;
    }
    // Lo que ya está no se repite.
    if s.historial.iter().any(|e| e.tx.as_deref() == Some(&carta.tx)) {
        return cambio;
    }
    let mut e = Entrada::nueva(if mio { De::Yo } else { De::Otro }, Clase::Texto, if mio { Estado::Confirmado } else { Estado::Recibido });
    e.wallet = Some(carta.de);
    e.hora = hora;
    e.bloque = Some(carta.bloque);
    e.tx = Some(carta.tx.clone());
    e.tramo = n;
    e.responde = responde.map(hex::encode);
    let avisa = llenar(&mut e, cuerpo, marca, &carta.tx, paso);
    // Una sala que se está leyendo de nuevo (vino de un respaldo) no avisa ni cuenta no leídos: eso ya pasó.
    if !mio && avisa && !s.restaurando {
        paso.nuevos.push(Nuevo { de: carta.de, clase: e.clase, texto: (e.clase == Clase::Texto).then(|| e.texto.clone()) });
    }
    s.empujar(e);
    true
}

/// El estado de una entrada propia en varias transacciones sale del de sus marcos: falló si falló
/// alguno (con su error), y si no, se está mandando, salió o está confirmada si lo está el que menos
/// avanzó. Su tx, su marca y su bloque son los del índice. En lo ajeno (sin estado en los marcos), solo eso.
fn resumir(e: &mut Entrada) {
    let Some(p) = &e.partes else { return };
    if let Some(indice) = p.piezas.first() {
        (e.tx, e.marca, e.bloque) = (indice.tx.clone(), indice.marca.clone(), indice.bloque);
    }
    let estados: Vec<Estado> = p.piezas.iter().filter_map(|x| x.estado).collect();
    if estados.is_empty() {
        return;
    }
    (e.estado, e.error) = match p.piezas.iter().find(|x| x.estado == Some(Estado::Fallo)) {
        Some(x) => (Estado::Fallo, x.error.clone()),
        None if estados.contains(&Estado::Enviando) => (Estado::Enviando, None),
        None if estados.contains(&Estado::Enviado) => (Estado::Enviado, None),
        None => (Estado::Confirmado, None),
    };
}

/// El adjunto entero de una entrada en varias transacciones, para quien lo guarda (bajo la tx y la
/// marca del índice, como un adjunto de un solo marco).
fn adjunto_leido(e: &Entrada, datos: Vec<u8>, paso: &mut Paso) {
    let (Some(tx), Some(marca)) = (e.tx.clone(), e.marca.clone()) else { return };
    match e.adjunto() {
        Some(Adjunto::Audio { codec, .. }) => paso.audios.push(AudioLeido { tx, marca, codec, bytes: datos }),
        Some(Adjunto::Imagen { formato, ancho, alto }) => paso.imagenes.push(ImagenLeida { tx, marca, formato, ancho, alto, datos }),
        None => {}
    }
}

/// ¿Ese índice es el de la entrada (lo mismo, aunque haya llegado en otra tx)?
pub(crate) fn mismo_indice(e: &Entrada, indice: &Indice) -> bool {
    let total = match (e.audio, e.imagen) {
        (Some(v), _) => v.bytes,
        (_, Some(f)) => f.bytes,
        _ => return false,
    };
    e.adjunto() == Some(indice.adjunto)
        && total == indice.total
        && e.partes.as_ref().is_some_and(|p| p.hash == hex::encode(indice.hash) && p.piezas.len() == usize::from(indice.marcos))
}

/// Lo que dijo el `juntador` de un marco que se sumó: anota las partes que esperaban, deja el adjunto
/// entero para quien lo guarda, o marca la entrada como rota.
fn tras_juntar(e: &mut Entrada, junta: Junta<Pieza>, paso: &mut Paso) {
    let (sueltas, datos, rota) = match junta {
        Junta::Va { sueltas, .. } => (sueltas, None, false),
        Junta::Listo { sueltas, datos } => (sueltas, Some(datos), false),
        Junta::Roto { sueltas } => (sueltas, None, true),
        Junta::Repetida | Junta::Suelta => return,
    };
    if let Some(p) = e.partes.as_mut() {
        for (k, pieza) in sueltas {
            if let Some(x) = p.piezas.get_mut(usize::from(k)).filter(|x| x.tx.is_none()) {
                *x = pieza;
            }
        }
        p.rota |= rota;
    }
    resumir(e);
    if let Some(datos) = datos {
        adjunto_leido(e, datos, paso);
    }
}

/// Paso 7 para un ÍNDICE o una PARTE de un adjunto en varias transacciones (`sala5`). La entrada
/// aparece con el índice (ahí se avisa) y muestra cuántos marcos llegaron; los trozos se juntan en
/// memoria (`juntador`) y, cuando están todos y dan su hash, el adjunto queda para ver o escuchar.
/// Una parte cuenta solo para el índice de la misma wallet, en el mismo tramo y con el mismo id. Lo
/// propio pendiente se confirma marco por marco: el mensaje está confirmado cuando lo están todos.
/// Devuelve si cambió algo.
#[allow(clippy::too_many_arguments)]
fn evento_partes(
    s: &mut SalaLocal,
    carta: &Carta,
    n: u32,
    cuerpo: Cuerpo,
    responde: Option<[u8; LARGO_RESPUESTA]>,
    hora: u64,
    juntador: &mut Juntador<Pieza>,
    paso: &mut Paso,
) -> bool {
    let (id, numero, trozo) = match &cuerpo {
        Cuerpo::Indice(i) => (i.id, 0u8, i.trozo.as_slice()),
        Cuerpo::Parte(p) => (p.id, p.numero, p.trozo.as_slice()),
        _ => return false,
    };
    let mio = carta.de == s.mi_wallet;
    let marca = marca_de(&carta.datos);
    let id_hex = hex::encode(id);
    let llave = Llave { n, de: carta.de, id };
    let pieza = Pieza {
        tx: Some(carta.tx.clone()),
        bloque: Some(carta.bloque),
        marca: Some(marca.clone()),
        huella: Some(huella_de(trozo)),
        estado: None,
        error: None,
    };
    let mut cambio = false;
    // 1. Lo propio que espera confirmación: ese marco de una entrada con este id, en su tramo. Un marco
    // auténtico de mi wallet con este id y este número es ese marco, haya salido en la tx que salga.
    if mio
        && let Some(e) = s.historial.iter_mut().rev().find(|e| e.pendiente() && e.tramo == n && e.partes.as_ref().is_some_and(|p| p.id == id_hex))
    {
        let Some(x) = e.partes.as_mut().and_then(|p| p.piezas.get_mut(usize::from(numero))) else { return cambio };
        if x.estado == Some(Estado::Confirmado) {
            return cambio;
        }
        *x = Pieza { estado: Some(Estado::Confirmado), ..pieza };
        e.tramo = n;
        resumir(e);
        if e.estado == Estado::Confirmado {
            paso.confirmados.extend(e.local.take());
        }
        return true;
    }
    // 2. Una entrada que ya tiene este adjunto: el marco que faltaba, o uno que ya estaba (igual, o
    // con otros bytes: ahí queda roto).
    let de_la_llave = |e: &Entrada| e.wallet == Some(carta.de) && e.tramo == n && e.partes.as_ref().is_some_and(|p| p.id == id_hex);
    if let Some(e) = s.historial.iter_mut().find(|e| de_la_llave(e)) {
        let total = e.audio.map(|v| v.bytes).or(e.imagen.map(|f| f.bytes)).unwrap_or(0) as usize;
        let mismo = match &cuerpo {
            Cuerpo::Indice(i) => mismo_indice(e, i),
            _ => trozo.len() == largo_de_trozo(total, usize::from(numero)),
        };
        let Some(p) = e.partes.as_mut() else { return cambio };
        let Some(x) = p.piezas.get_mut(usize::from(numero)).filter(|_| mismo) else {
            // Un número que este adjunto no tiene, de otro largo, u otro índice con el mismo id.
            cambio |= !p.rota;
            p.rota = true;
            return cambio;
        };
        match &x.huella {
            _ if x.tx.as_deref() == Some(&carta.tx) => return cambio,
            Some(h) if *h != huella_de(trozo) => {
                p.rota = true;
                juntador.olvidar(&llave);
                return true;
            }
            // Los mismos bytes en otra tx (se mandó de nuevo): queda el primero.
            Some(_) => return cambio,
            None => *x = pieza.clone(),
        }
        if juntador.armando(&llave) {
            let junta = match &cuerpo {
                Cuerpo::Parte(parte) => juntador.parte(llave, parte, pieza),
                _ => Junta::Repetida,
            };
            tras_juntar(e, junta, paso);
        }
        resumir(e);
        return true;
    }
    // 3. Una parte sin su índice: espera en memoria (con lo que hay que anotar de ella cuando llegue).
    let Cuerpo::Indice(indice) = cuerpo else {
        if let Cuerpo::Parte(parte) = &cuerpo {
            juntador.parte(llave, parte, pieza);
        }
        return cambio;
    };
    // 4. Un índice nuevo: la entrada, con las partes que ya habían llegado.
    let (clase, audio, imagen) = match indice.adjunto {
        Adjunto::Audio { codec, ds } => (Clase::Audio, Some(NotaVoz { codec, ds, bytes: indice.total }), None),
        Adjunto::Imagen { formato, ancho, alto } => (Clase::Imagen, None, Some(Foto { formato, ancho, alto, bytes: indice.total })),
    };
    let mut e = Entrada::nueva(if mio { De::Yo } else { De::Otro }, clase, if mio { Estado::Confirmado } else { Estado::Recibido });
    e.wallet = Some(carta.de);
    e.hora = hora;
    e.tramo = n;
    e.responde = responde.map(hex::encode);
    (e.audio, e.imagen) = (audio, imagen);
    let mut piezas = vec![Pieza::default(); usize::from(indice.marcos)];
    piezas[0] = pieza;
    e.partes = Some(Partes { id: id_hex, hash: hex::encode(indice.hash), piezas, rota: false });
    resumir(&mut e);
    let junta = juntador.indice(llave, &indice);
    tras_juntar(&mut e, junta, paso);
    // Una sala que se está leyendo de nuevo (vino de un respaldo) no avisa.
    if !mio && !s.restaurando {
        paso.nuevos.push(Nuevo { de: carta.de, clase, texto: None });
    }
    s.empujar(e);
    true
}

/// Pone en una entrada lo que trae el cuerpo de un marco leído, y deja su nota de voz o su imagen para
/// quien las guarda. Devuelve si es algo que se avisa: un texto, una nota de voz o una imagen (las
/// líneas de evento y lo que no se entiende, no).
fn llenar(e: &mut Entrada, cuerpo: Cuerpo, marca: String, tx: &str, paso: &mut Paso) -> bool {
    match cuerpo {
        Cuerpo::Texto(texto) => e.texto = texto,
        Cuerpo::Salida => {
            e.salida = true;
            return false;
        }
        Cuerpo::Audio { codec, ds, bytes } => {
            e.clase = Clase::Audio;
            e.audio = Some(NotaVoz { codec, ds, bytes: bytes.len() as u32 });
            e.marca = Some(marca.clone());
            paso.audios.push(AudioLeido { tx: tx.to_string(), marca, codec, bytes });
        }
        Cuerpo::Imagen { formato, ancho, alto, datos } => {
            e.clase = Clase::Imagen;
            e.imagen = Some(Foto { formato, ancho, alto, bytes: datos.len() as u32 });
            e.marca = Some(marca.clone());
            paso.imagenes.push(ImagenLeida { tx: tx.to_string(), marca, formato, ancho, alto, datos });
        }
        // Un zumbido o un acuse no llegan acá (`evento_contenido` los aparta antes); si llegaran, no se entienden.
        Cuerpo::Zumbido | Cuerpo::Acuse(_) | Cuerpo::Desconocido(_) | Cuerpo::Indice(_) | Cuerpo::Parte(_) => {
            e.clase = Clase::Otro;
            return false;
        }
    }
    true
}

// ───────────── guardado cifrado con contraseña ─────────────

const LLAVE: &str = "phunes:v5";
// Etiqueta interna: conserva el nombre viejo (hexchat, y "web") a propósito; cambiarla cambiaría el sobre.
const AAD: &[u8] = b"hexchat/web/v5";
const VERSION: u8 = 5;
/// versión || memoria (KiB, be32) || pasadas || hilos || sal.
const CABECERA: usize = 1 + 4 + 1 + 1 + 16;
const NONCE: usize = 24;
const TAG: usize = 16;

const DANADO: &str = "saved data is damaged";
pub(crate) const CONTRASENA: &str = "wrong password";

/// Parámetros de Argon2id. Van en la cabecera (autenticada) de lo guardado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Parametros {
    pub m_kib: u32,
    pub t: u8,
    pub p: u8,
}

/// Con los que se guarda: 64 MiB, 3 pasadas.
pub const PARAMETROS: Parametros = Parametros { m_kib: 65_536, t: 3, p: 1 };

impl Default for Parametros {
    fn default() -> Self {
        PARAMETROS
    }
}

impl Parametros {
    /// Lo que se acepta de una cabecera guardada (se revisa antes de derivar).
    fn aceptables(&self) -> bool {
        (19_456..=262_144).contains(&self.m_kib) && (2..=8).contains(&self.t) && self.p == 1
    }
}

/// Lo guardado, en la plataforma (un archivo en la app y en el MCP; en las pruebas,
/// el mapa en memoria del banco, con su tope).
pub(crate) mod deposito {
    use super::R;
    use crate::plataforma;

    pub fn leer(llave: &str) -> R<Option<String>> {
        plataforma::actual().leer(llave)
    }

    pub fn escribir(llave: &str, texto: &str) -> R<()> {
        plataforma::actual().escribir(llave, texto)
    }

    pub fn quitar(llave: &str) -> R<()> {
        plataforma::actual().quitar(llave)
    }

    #[cfg(test)]
    pub use crate::banco::deposito::{MEMORIA, TOPE, VEDADA};
}

/// ¿Hay algo guardado?
pub fn hay_guardado() -> bool {
    deposito::leer(LLAVE).ok().flatten().is_some()
}

/// "Empezar de cero": borra lo guardado.
pub fn borrar_guardado() -> R<()> {
    deposito::quitar(LLAVE)
}

fn derivar(contrasena: &str, sal: &[u8; 16], par: Parametros) -> R<Zeroizing<[u8; 32]>> {
    let params = Params::new(par.m_kib, par.t.into(), par.p.into(), Some(32)).map_err(|e| e.to_string())?;
    let mut k = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(contrasena.as_bytes(), sal, &mut k[..])
        .map_err(|e| e.to_string())?;
    Ok(k)
}

fn sal_nueva() -> R<[u8; 16]> {
    let mut sal = [0u8; 16];
    getrandom::getrandom(&mut sal).map_err(|_| "no system randomness")?;
    Ok(sal)
}

/// La cabecera de un sobre: su primer byte dice qué es (`VERSION` en lo guardado; el respaldo usa otro).
fn cabecera_de(formato: u8, par: Parametros, sal: &[u8; 16]) -> [u8; CABECERA] {
    let mut c = [0u8; CABECERA];
    c[0] = formato;
    c[1..5].copy_from_slice(&par.m_kib.to_be_bytes());
    c[5] = par.t;
    c[6] = par.p;
    c[7..].copy_from_slice(sal);
    c
}

fn cabecera(par: Parametros, sal: &[u8; 16]) -> [u8; CABECERA] {
    cabecera_de(VERSION, par, sal)
}

/// Parámetros (dentro de lo aceptable) y sal de un sobre que empieza con ese byte y tiene, por lo
/// menos, nonce y etiqueta. No deriva nada.
fn leer_cabecera_de(b: &[u8], formato: u8) -> Option<(Parametros, [u8; 16])> {
    let c: &[u8; CABECERA] = b.first_chunk()?;
    let par = Parametros { m_kib: u32::from_be_bytes([c[1], c[2], c[3], c[4]]), t: c[5], p: c[6] };
    if c[0] != formato || !par.aceptables() || b.len() < CABECERA + NONCE + TAG {
        return None;
    }
    let mut sal = [0u8; 16];
    sal.copy_from_slice(&c[7..]);
    Some((par, sal))
}

/// Versión, parámetros (dentro de lo aceptable) y sal de lo guardado. No deriva nada.
fn leer_cabecera(b: &[u8]) -> R<(Parametros, [u8; 16])> {
    leer_cabecera_de(b, VERSION).ok_or_else(|| DANADO.into())
}

/// Un sobre: cabecera || nonce (al azar) || XChaCha20-Poly1305(claro), con `dominio || cabecera` en los
/// datos asociados. El dominio dice para qué es: lo guardado y el respaldo no se abren uno por otro.
fn sellar_sobre(claro: &[u8], clave: &[u8; 32], cab: &[u8; CABECERA], dominio: &[u8]) -> R<Vec<u8>> {
    let mut nonce = [0u8; NONCE];
    getrandom::getrandom(&mut nonce).map_err(|_| "no system randomness")?;
    let cifrado = XChaCha20Poly1305::new(Key::from_slice(clave))
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: claro, aad: &[dominio, &cab[..]].concat() })
        .map_err(|_| "could not encrypt")?;
    Ok([&cab[..], &nonce[..], &cifrado].concat())
}

/// El claro de un sobre cuya cabecera ya se revisó. `None` si la clave no es la suya, si es de otro
/// dominio o si le cambiaron algo.
fn abrir_sobre(b: &[u8], clave: &[u8; 32], dominio: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let (cab, resto) = b.split_at_checked(CABECERA)?;
    let (nonce, cifrado) = resto.split_at_checked(NONCE)?;
    XChaCha20Poly1305::new(Key::from_slice(clave))
        .decrypt(XNonce::from_slice(nonce), Payload { msg: cifrado, aad: &[dominio, cab].concat() })
        .ok()
        .map(Zeroizing::new)
}

/// Base64 de cabecera || nonce || XChaCha20-Poly1305(JSON), con la cabecera en los datos asociados.
fn cifrar(almacen: &Almacen, clave: &[u8; 32], par: Parametros, sal: &[u8; 16]) -> R<String> {
    let claro = Zeroizing::new(serde_json::to_vec(almacen).map_err(|e| e.to_string())?);
    Ok(Base64::encode_string(&sellar_sobre(&claro, clave, &cabecera(par, sal), AAD)?))
}

fn descifrar(b: &[u8], clave: &[u8; 32]) -> R<Almacen> {
    leer_cabecera(b)?;
    let claro = abrir_sobre(b, clave, AAD).ok_or(CONTRASENA)?;
    let almacen: Almacen = serde_json::from_slice(&claro).map_err(|_| DANADO)?;
    if almacen.version > VERSION {
        return Err("saved by a newer version: update Phunes".into());
    }
    Ok(almacen)
}

/// Lo guardado, abierto: con esto arranca el `Modelo` (`Modelo::instalar`).
pub struct Abierto {
    pub almacen: Almacen,
    pub clave: Zeroizing<[u8; 32]>,
    pub sal: [u8; 16],
    pub parametros: Parametros,
}

impl Abierto {
    fn guardar(&self) -> R<()> {
        deposito::escribir(LLAVE, &cifrar(&self.almacen, &self.clave, self.parametros, &self.sal)?)
    }

    /// Lee lo recién guardado y lo descifra.
    fn verificar(&self) -> R<()> {
        let texto = deposito::leer(LLAVE)?.ok_or(DANADO)?;
        descifrar(&Base64::decode_vec(&texto).map_err(|_| DANADO)?, &self.clave).map(|_| ())
    }
}

/// La primera vez: almacén vacío con una clave nueva. No guarda (`Modelo::instalar` y `guardar`).
pub fn crear(contrasena: &str) -> R<Abierto> {
    crear_con(contrasena, PARAMETROS)
}

fn crear_con(contrasena: &str, parametros: Parametros) -> R<Abierto> {
    let sal = sal_nueva()?;
    Ok(Abierto {
        almacen: Almacen { version: VERSION, ..Default::default() },
        clave: derivar(contrasena, &sal, parametros)?,
        sal,
        parametros,
    })
}

/// Abre lo guardado con la contraseña.
pub fn abrir(contrasena: &str) -> R<Abierto> {
    abrir_con(contrasena, PARAMETROS)
}

fn abrir_con(contrasena: &str, actuales: Parametros) -> R<Abierto> {
    let texto = deposito::leer(LLAVE)?.ok_or("nothing saved")?;
    let b = Base64::decode_vec(texto.trim()).map_err(|_| DANADO)?;
    let (parametros, sal) = leer_cabecera(&b)?;
    let clave = derivar(contrasena, &sal, parametros)?;
    let mut a = Abierto { almacen: descifrar(&b, &clave)?, clave: clave.clone(), sal, parametros };
    // Guardado con parámetros más flojos que los de ahora: clave nueva con los de ahora.
    let mejores = Parametros { m_kib: parametros.m_kib.max(actuales.m_kib), t: parametros.t.max(actuales.t), p: 1 };
    if mejores != parametros {
        a.sal = sal_nueva()?;
        a.clave = derivar(contrasena, &a.sal, mejores)?;
        a.parametros = mejores;
        if a.guardar().and_then(|_| a.verificar()).is_err() {
            // No se pudo guardar: queda todo como estaba y se abre igual.
            if deposito::leer(LLAVE)?.as_deref() != Some(texto.as_str()) {
                deposito::escribir(LLAVE, &texto)?;
            }
            return Ok(Abierto { almacen: descifrar(&b, &clave)?, clave, sal, parametros });
        }
    }
    Ok(a)
}

impl Modelo {
    /// Arranca con lo que devolvió `abrir` o `crear`. Devuelve si al abrir cambió algo de lo
    /// guardado que hay que guardar (`al_abrir`).
    pub fn instalar(&mut self, a: Abierto) -> bool {
        self.almacen = a.almacen;
        // De lo que se abre solo se sabe lo guardado (`cursores`).
        self.firmes.clear();
        self.clave_local = Some(a.clave);
        self.sal = a.sal;
        self.parametros = a.parametros;
        self.al_abrir()
    }

    pub fn guardar(&self) -> R<()> {
        let Some(clave) = self.clave_local.as_ref() else { return Ok(()) };
        deposito::escribir(LLAVE, &cifrar(&self.almacen, clave, self.parametros, &self.sal)?)
    }

    /// Guarda; si falla, lo anota para que la pantalla lo avise una vez (`falla_de_guardado`).
    pub fn guardar_anotando(&mut self) -> bool {
        match self.guardar() {
            Ok(()) => self.guardado_mal = false,
            Err(e) => {
                if !self.guardado_mal {
                    self.falla_guardado = Some(e);
                }
                self.guardado_mal = true;
            }
        }
        !self.guardado_mal
    }

    /// El error de un guardado que falló por dentro (al aplicar una lectura o en el camino de envío).
    /// Se entrega una sola vez por racha de fallas.
    pub fn falla_de_guardado(&mut self) -> Option<String> {
        self.falla_guardado.take()
    }

    pub fn elegida(&self) -> Option<&SalaLocal> {
        self.sel.and_then(|id| self.ver(id))
    }

    pub fn ver(&self, id: u64) -> Option<&SalaLocal> {
        self.almacen.salas.iter().find(|c| c.id == id)
    }

    pub fn sala(&mut self, id: u64) -> Option<&mut SalaLocal> {
        self.almacen.salas.iter_mut().find(|c| c.id == id)
    }

    /// La sala con ese `id_sala`, si ya está (las salas son únicas por `id_sala`).
    pub fn sala_de(&self, id_sala: &[u8; 16]) -> Option<u64> {
        self.almacen.salas.iter().find(|s| s.recorrido.id_sala == *id_sala).map(|s| s.id)
    }

    pub fn ordenar(&mut self) {
        self.almacen.salas.sort_by_key(|c| std::cmp::Reverse(c.ultima_actividad()));
        if self.elegida().is_none() {
            self.sel = self.almacen.salas.first().map(|c| c.id);
        }
    }

    pub fn nombre_libre(&self, nombre: &str, salvo: Option<u64>) -> R<()> {
        validar_nombre(nombre)?;
        if self.almacen.salas.iter().any(|c| c.nombre == nombre.trim() && Some(c.id) != salvo) {
            return Err(format!("room name already used: {}", nombre.trim()));
        }
        Ok(())
    }

    /// Agrega una sala (creada o de una invitación) y la elige. Empieza a leer su primer tramo desde
    /// el bloque del certificado. Su wallet queda en la lista, si no estaba (sin nombre = "wallet N").
    /// Guarda; si no se puede guardar, no queda ni la sala ni la wallet nueva.
    pub fn agregar(&mut self, nombre: &str, recorrido: Recorrido, wallet: impl Into<WalletLocal>) -> R<u64> {
        self.agregar_de(nombre, recorrido, wallet.into(), None)
    }

    /// `agregar`, con lo de una charla de a dos (si es una): entra todo junto en el mismo guardado.
    fn agregar_de(&mut self, nombre: &str, recorrido: Recorrido, wallet: WalletLocal, directo: Option<Directo>) -> R<u64> {
        self.nombre_libre(nombre, None)?;
        if self.sala_de(&recorrido.id_sala).is_some() {
            return Err("already in this room".into());
        }
        let desde = recorrido.tramos.first().ok_or(ERROR_INVITACION)?.desde_bloque.saturating_sub(1);
        let id = self.almacen.proximo_id + 1;
        self.almacen.proximo_id = id;
        self.almacen.salas.push(SalaLocal {
            id,
            nombre: nombre.trim().to_string(),
            recorrido,
            en: 0,
            escaneado_hasta: desde,
            huella_vista: None,
            control_hasta: desde,
            control_visto: None,
            llaves: vec![],
            anunciada: None,
            intento: None,
            mi_wallet: wallet.direccion,
            mi_clave: wallet.clave.clone(),
            frase: wallet.frase.clone(),
            no_leidos: 0,
            historial: vec![],
            acuses: vec![],
            creada: ahora(),
            restaurando: false,
            directo,
        });
        let wallets_antes = self.almacen.wallets.len();
        self.almacen.anotar_wallet(wallet, ahora());
        if let Err(e) = self.guardar() {
            self.almacen.salas.retain(|s| s.id != id);
            self.almacen.wallets.truncate(wallets_antes);
            return Err(e);
        }
        self.sel = Some(id);
        self.ordenar();
        Ok(id)
    }

    /// Sala nueva (v5) en esa cadena; `cabeza` = su último bloque.
    pub fn crear_sala(&mut self, nombre: &str, chain_id: u64, cabeza: u64, wallet: impl Into<WalletLocal>) -> R<u64> {
        let recorrido = Recorrido::nueva(chain_id, cabeza).map_err(|e| e.to_string())?;
        self.agregar(nombre, recorrido, wallet)
    }

    /// Canal nuevo: como `crear_sala`, y solo la wallet con que se crea escribe (después se suman autores).
    pub fn crear_canal(&mut self, nombre: &str, chain_id: u64, cabeza: u64, wallet: impl Into<WalletLocal>) -> R<u64> {
        let wallet = wallet.into();
        let recorrido = Recorrido::nueva_canal(chain_id, cabeza, &[wallet.direccion]).map_err(|e| e.to_string())?;
        self.agregar(nombre, recorrido, wallet)
    }

    /// Charla de a dos nueva en esa cadena, entre la wallet elegida y `otro` (una dirección). Empieza
    /// esperando: lee su dirección desde el bloque 1 (si nunca le llegó nada, es una sola consulta)
    /// buscando el primer saludo y su respuesta, que pueden ser de antes (si `otro` saludó primero). No
    /// se puede con una wallet tuya, ni dos veces con el mismo par en la misma cadena. `nombre` vacío =
    /// como agendaste a `otro`, o su dirección corta ("… (2)" si ya hay una sala que se llama así).
    pub fn crear_directo(&mut self, nombre: &str, chain_id: u64, wallet: impl Into<WalletLocal>, otro: &[u8; 20]) -> R<u64> {
        let wallet: WalletLocal = wallet.into();
        if self.almacen.wallet(otro).is_some() || *otro == wallet.direccion {
            return Err("that is one of your wallets".into());
        }
        let yo = Wallet { clave: wallet.clave.clone(), direccion: wallet.direccion };
        let recorrido = Recorrido::directo(chain_id, 1, &yo, otro, None).map_err(|e| e.to_string())?;
        if let Some(ya) = self.ver_por_id_sala(&recorrido.id_sala) {
            return Err(format!("you already have a 1:1 chat with that address there: {}", ya.nombre));
        }
        let nombre = match nombre.trim() {
            "" => {
                let base = self.almacen.agendado(otro).map_or_else(|| corto(otro), str::to_string);
                self.almacen.nombre_de_sala_libre(&base)
            }
            n => n.to_string(),
        };
        self.agregar_de(&nombre, recorrido, wallet, Some(Directo::nueva(*otro)?))
    }

    fn ver_por_id_sala(&self, id_sala: &[u8; 16]) -> Option<&SalaLocal> {
        self.sala_de(id_sala).and_then(|id| self.ver(id))
    }

    /// La charla de a dos `id` ya tiene lo de su secreto: la clave pública de la otra wallet (`llave`, que
    /// tiene que ser suya) y, desde 6.3, el secreto de FrodoKEM (`de_frodo`; sin él, una de 6.2). Se arma
    /// con su secreto y se lee de nuevo desde `bloque` (el de la respuesta al saludo: nada cifrado para la
    /// charla puede ser de antes). Deja la línea `Clase::Directo`. No guarda. Devuelve si la instaló.
    fn instalar_llave(&mut self, id: u64, llave: &[u8; LARGO_LLAVE_PUBLICA], de_frodo: Option<&[u8; LARGO_SECRETO_PQ]>, bloque: u64, hora: u64) -> bool {
        let Some(s) = self.sala(id) else { return false };
        let Some(otro) = s.esperando() else { return false };
        let Some(chain_id) = s.tramo().map(|t| t.lugar.chain_id) else { return false };
        let recorrido = match de_frodo {
            Some(de_frodo) => Recorrido::directo(chain_id, bloque, &s.yo(), &otro, Some((llave, de_frodo))),
            None => Recorrido::directo_v1(chain_id, bloque, &s.yo(), &otro, llave),
        };
        let Ok(recorrido) = recorrido else { return false };
        if recorrido.id_sala != s.recorrido.id_sala {
            return false;
        }
        s.recorrido = recorrido;
        if let Some(d) = s.directo.as_mut() {
            d.llave = Some(llave.to_vec());
            d.pq = de_frodo.map(|f| f.to_vec());
            d.inicio = None;
            d.de_otro_dispositivo = false;
        }
        s.historial.retain(|e| e.clase != Clase::Directo);
        let mut e = Entrada::nueva(De::Otro, Clase::Directo, Estado::Recibido);
        e.wallet = Some(otro);
        e.hora = hora;
        // Sin tx: la de la respuesta no es un mensaje, y los mensajes entran aparte al leer de nuevo.
        e.bloque = Some(bloque);
        s.historial.push(e);
        s.pasar_a(0);
        self.subir_generacion(id);
        self.errores.remove(&id);
        true
    }

    /// Lo que una revisión trae del saludo de una charla de a dos que espera (desde 6.3): las tx de sus
    /// dos wallets a su dirección, en el orden de la cadena. De la firma de una de la otra wallet sale su
    /// clave pública. El primer saludo que quede en la cadena es el que vale (`Directo::inicio`), y la
    /// primera respuesta de la otra parte después de él arma el secreto de FrodoKEM: quien saludó lo abre
    /// con su semilla; quien respondió lo arma de nuevo con la suya (tiene que dar lo que está en la
    /// cadena). Si el saludo o la respuesta de tu wallet no son de la semilla de acá, la charla es de otro
    /// dispositivo. No guarda. Devuelve (si cambió algo, si la charla quedó armada).
    fn leer_saludos(&mut self, id: u64, cartas: &[Carta], ahora: u64) -> (bool, bool) {
        let Some(s) = self.sala(id) else { return (false, false) };
        let yo = s.mi_wallet;
        let Some(d) = s.directo.as_mut().filter(|d| !d.armada()) else { return (false, false) };
        let Some(semilla) = d.semilla.clone() else { return (false, false) };
        let otro = d.otro;
        let mut en_orden: Vec<&Carta> = cartas.iter().filter(|c| c.de == yo || c.de == otro).collect();
        en_orden.sort_by_key(|c| (c.bloque, c.indice));
        let mut cambio = false;
        for c in en_orden {
            let pos = (c.bloque, c.indice);
            if c.de == otro
                && d.llave().is_none()
                && let Some(llave) = c.prueba.llave().filter(|l| phunes_nucleo::sala5::direccion_de_llave(l) == Some(otro))
            {
                d.llave = Some(llave.to_vec());
                cambio = true;
            }
            match phunes_nucleo::sala5::leer_apreton(&c.datos) {
                Some(Apreton::Saludo(llave_pq)) if d.inicio.as_ref().is_none_or(|i| pos < (i.bloque, i.indice)) => {
                    // Un saludo de tu wallet que no es el de esta semilla: salió de otro dispositivo.
                    d.de_otro_dispositivo = c.de == yo && llave_pq != pq::llave_pq(&semilla);
                    d.inicio = Some(Inicio { de: c.de, llave_pq, bloque: c.bloque, indice: c.indice });
                    cambio = true;
                }
                Some(Apreton::Respuesta(sobre)) => {
                    let Some(i) = d.inicio.as_ref().filter(|i| c.de != i.de && pos > (i.bloque, i.indice)) else { continue };
                    let de_frodo = match i.de == yo {
                        true if d.de_otro_dispositivo => None,
                        true => pq::decapsular(&semilla, &sobre).ok(),
                        false => pq::encapsular(&semilla, &i.llave_pq).ok().filter(|(mio, _)| *mio == sobre).map(|(_, secreto)| secreto),
                    };
                    let (Some(de_frodo), Some(llave)) = (de_frodo, d.llave()) else {
                        // Hay respuesta y acá no se puede armar su secreto: es de otro dispositivo.
                        cambio |= !std::mem::replace(&mut d.de_otro_dispositivo, true);
                        continue;
                    };
                    let hora = if c.hora > 0 { c.hora } else { ahora };
                    return (true, self.instalar_llave(id, &llave, Some(&de_frodo), c.bloque, hora));
                }
                _ => {}
            }
        }
        (cambio, false)
    }

    /// En qué va el saludo de esa charla de a dos (`None` si no es una que espera).
    pub fn paso_de_saludo(&self, id: u64) -> Option<PasoSaludo> {
        let s = self.ver(id)?;
        let d = s.directo.as_ref().filter(|d| !d.armada())?;
        Some(match &d.inicio {
            _ if d.clasica() => PasoSaludo::Vieja,
            _ if d.de_otro_dispositivo => PasoSaludo::OtroDispositivo,
            _ if self.saludando(id) => PasoSaludo::Saliendo,
            Some(i) if i.de == d.otro && d.respuesta.is_some() => PasoSaludo::Respondiste,
            Some(i) if i.de == d.otro => PasoSaludo::Responder,
            Some(_) => PasoSaludo::Saludaste { en_cadena: true },
            None if d.saludo.is_some() => PasoSaludo::Saludaste { en_cadena: false },
            None => PasoSaludo::Saludar,
        })
    }

    /// Pegar una invitación. Si la sala ya está, se fusiona (regla 4.6) y el nombre y la wallet no se
    /// usan; si no, entra como sala nueva con la wallet elegida.
    pub fn unir(&mut self, invitacion: &str, nombre: &str, eleccion: &Eleccion) -> R<Union> {
        let otra = leer_invitacion(invitacion)?;
        if let Some(id) = self.sala_de(&otra.id_sala) {
            return self.fusionar(id, &otra);
        }
        let wallet = self.elegir(eleccion)?;
        self.agregar(nombre, otra, wallet).map(Union::Nueva)
    }

    // ───────────── tus wallets y tu agenda ─────────────

    /// ¿Esa elección sirve? La wallet está en la lista, o el nombre de la nueva se puede usar.
    pub fn revisar(&self, eleccion: &Eleccion) -> R<()> {
        match eleccion {
            Eleccion::Lista(direccion) => self.almacen.wallet(direccion).map(|_| ()).ok_or_else(|| SIN_WALLET.into()),
            Eleccion::Nueva(nombre) => leer_nombre(nombre).map(|_| ()),
        }
    }

    /// La wallet de una elección: la de la lista, o una nueva con su nombre (que todavía no queda en
    /// la lista: entra con la sala, en `agregar`).
    pub fn elegir(&self, eleccion: &Eleccion) -> R<WalletLocal> {
        match eleccion {
            Eleccion::Lista(direccion) => self.almacen.wallet(direccion).cloned().ok_or_else(|| SIN_WALLET.into()),
            Eleccion::Nueva(nombre) => {
                let nombre = leer_nombre(nombre)?.unwrap_or_default();
                Ok(WalletLocal { nombre, ..elegir_wallet("")?.into() })
            }
        }
    }

    /// Guarda un cambio de la lista de wallets o de la agenda; si no se puede, lo deshace.
    fn guardar_o_deshacer(&mut self, wallets: Vec<WalletLocal>, agenda: BTreeMap<String, String>) -> R<()> {
        self.guardar().inspect_err(|_| {
            self.almacen.wallets = wallets;
            self.almacen.agenda = agenda;
        })
    }

    /// Pone en la lista una wallet nueva (`texto` vacío) o una tuya (su frase semilla o su clave
    /// privada), con ese nombre (vacío = "wallet N"). Devuelve su dirección.
    pub fn sumar_wallet(&mut self, texto: &str, nombre: &str) -> R<[u8; 20]> {
        let nombre = leer_nombre(nombre)?.unwrap_or_default();
        let w = WalletLocal { nombre, ..elegir_wallet(texto)?.into() };
        let direccion = w.direccion;
        if self.almacen.wallet(&direccion).is_some() {
            return Err("wallet already in the list".into());
        }
        let (wallets, agenda) = (self.almacen.wallets.clone(), self.almacen.agenda.clone());
        self.almacen.anotar_wallet(w, ahora());
        self.guardar_o_deshacer(wallets, agenda)?;
        Ok(direccion)
    }

    /// Cambia el nombre de una wallet tuya.
    pub fn nombrar_wallet(&mut self, direccion: &[u8; 20], nombre: &str) -> R<()> {
        let nombre = leer_nombre(nombre)?.ok_or("name: 1 to 32 characters")?;
        let (wallets, agenda) = (self.almacen.wallets.clone(), self.almacen.agenda.clone());
        self.almacen.wallets.iter_mut().find(|w| w.direccion == *direccion).ok_or(SIN_WALLET)?.nombre = nombre;
        self.guardar_o_deshacer(wallets, agenda)
    }

    /// Saca una wallet de la lista (su clave y su frase se pierden). No si la usa alguna sala.
    pub fn quitar_wallet(&mut self, direccion: &[u8; 20]) -> R<()> {
        self.almacen.wallet(direccion).ok_or(SIN_WALLET)?;
        if self.almacen.salas_de(direccion) > 0 {
            return Err("a room uses this wallet".into());
        }
        let (wallets, agenda) = (self.almacen.wallets.clone(), self.almacen.agenda.clone());
        self.almacen.wallets.retain(|w| w.direccion != *direccion);
        self.guardar_o_deshacer(wallets, agenda)
    }

    /// Agenda a esa wallet con ese nombre (vale en todas las salas). Vacío = la saca de la agenda.
    pub fn agendar(&mut self, wallet: &[u8; 20], nombre: &str) -> R<()> {
        let nombre = leer_nombre(nombre)?;
        let (wallets, agenda) = (self.almacen.wallets.clone(), self.almacen.agenda.clone());
        match nombre {
            Some(nombre) => self.almacen.agenda.insert(cadena::hex_dir(wallet), nombre),
            None => self.almacen.agenda.remove(&cadena::hex_dir(wallet)),
        };
        self.guardar_o_deshacer(wallets, agenda)
    }

    /// La invitación (ya verificada) de una sala que está. Si trae un tramo más nuevo, la sala avanza.
    pub fn fusionar(&mut self, id: u64, otra: &Recorrido) -> R<Union> {
        let s = self.sala(id).ok_or(SIN_SALA)?;
        match s.recorrido.fusionar(otra) {
            Fusion::Igual | Fusion::Vieja => Ok(Union::YaEstaba(id)),
            Fusion::Rechazada => Err(ERROR_INVITACION.into()),
            Fusion::Avanza => {
                self.tras_avanzar(id);
                self.sel = Some(id);
                self.guardar()?;
                Ok(Union::Actualizada(id))
            }
        }
    }

    /// Después de `Fusion::Avanza` o de `adoptar`: a leer el tramo nuevo desde su inicio. Lo propio
    /// que seguía sin confirmar no entró.
    fn tras_avanzar(&mut self, id: u64) {
        self.soltar_lo_del_tramo(id);
        let Some(s) = self.sala(id) else { return };
        let ultimo = s.recorrido.tramos.len().saturating_sub(1);
        s.pasar_a(ultimo);
        let mut e = Entrada::nueva(De::Otro, Clase::Enlace, Estado::Recibido);
        e.tramo = s.recorrido.tramos.get(ultimo).map_or(0, |t| t.n);
        s.historial.push(e);
        self.subir_generacion(id);
    }

    /// Lo que deja de valer cuando la sala pasa a otro tramo sin haberlo leído de la cadena (una
    /// invitación pegada, "mudar igual", un respaldo): lo propio que seguía sin confirmar no entró, la
    /// llave hay que anunciarla de nuevo, el cambio pendiente ya no es, y el saldo que había era el de
    /// la wallet en la cadena del tramo anterior.
    fn soltar_lo_del_tramo(&mut self, id: u64) {
        let Some(s) = self.sala(id) else { return };
        s.caducar(None);
        s.anunciada = None;
        s.intento = None;
        self.saldos.remove(&id);
    }

    /// Toda acción que mueve `en` o reinicia un cursor: lo que se haya pedido antes ya no vale.
    fn subir_generacion(&mut self, id: u64) {
        *self.generacion.entry(id).or_insert(0) += 1;
        self.al_dia.remove(&id);
        self.fallas.remove(&id);
        self.firmes.remove(&id);
    }

    /// Borra la sala de este dispositivo.
    pub fn borrar(&mut self, id: u64) -> R<()> {
        self.almacen.salas.retain(|c| c.id != id);
        for mapa in [&mut self.errores, &mut self.errores_control] {
            mapa.remove(&id);
        }
        self.saldos.remove(&id);
        self.al_dia.remove(&id);
        self.generacion.remove(&id);
        self.firmes.remove(&id);
        self.fallas.remove(&id);
        self.juntadores.remove(&id);
        self.sel = None;
        self.ordenar();
        self.guardar()
    }

    /// Leer de nuevo. `Some(b)`: el contenido del tramo que se está leyendo, desde el bloque `b` (para
    /// adelante o para atrás; el control no se toca, así que no se puede saltear una mudanza ni un
    /// cambio de clave). Si con eso el tramo ya quedó leído hasta su fin, se pasa al siguiente.
    /// `None`: todo, desde el primer tramo (lo que ya está no se repite).
    pub fn releer(&mut self, id: u64, desde: Option<u64>) -> R<()> {
        let s = self.sala(id).ok_or(SIN_SALA)?;
        match desde {
            Some(b) => {
                let inicio = s.tramo().ok_or(SIN_SALA)?.desde_bloque;
                s.escaneado_hasta = b.max(inicio).saturating_sub(1);
                s.huella_vista = None;
            }
            None => {
                s.pasar_a(0);
                s.historial.retain(|e| e.clase != Clase::Hueco);
            }
        }
        self.subir_generacion(id);
        self.errores.remove(&id);
        self.errores_control.remove(&id);
        if desde.is_some() {
            // Se lee desde ese bloque, justo: ahí queda lo firme (si no, sería el de `firme_al_abrir`).
            if let (Some(ficha), Some(firme)) = (self.ficha(id), self.ver(id).map(|s| s.escaneado_hasta)) {
                self.anotar_firme(id, ficha, true, firme);
            }
            // Paso 8, acá mismo: ninguna revisión lo va a mirar si ya no queda nada que pedir. Sin una
            // cabeza de esta pasada solo vale para un tramo cerrado; el otro caso lo ve la pasada.
            self.avanzar(id, u64::MAX);
        }
        self.guardar()
    }

    /// Una sala a la que un respaldo le cambió algo (tramos que no tenía, o la clave de quien la creó):
    /// se lee todo de nuevo, como con `releer(id, None)` (lo que ya está no se repite). Así no se
    /// saltea lo que faltaba leer de los tramos de antes, y quien recibió la clave aprende la llave de
    /// cada persona (solo la anota quien tiene esa clave). Hasta que termine, `restaurando`. No guarda.
    fn releer_restaurando(&mut self, id: u64) {
        let Some(s) = self.sala(id) else { return };
        s.pasar_a(0);
        s.historial.retain(|e| e.clase != Clase::Hueco);
        s.restaurando = true;
        self.subir_generacion(id);
        self.errores.remove(&id);
        self.errores_control.remove(&id);
    }

    /// El nodo propio de una cadena que no tiene uno de fábrica: el que hace falta pasarle a quien se
    /// invite a una sala de esa cadena. El que reemplaza a uno de fábrica no se pasa (el otro ya tiene
    /// con qué leerla, y ese nodo puede ser privado).
    pub fn nodo_para_compartir(&self, cadena: u64) -> Option<&str> {
        if MEDIOS.iter().any(|m| m.1 == cadena) {
            return None;
        }
        self.almacen.nodos.get(&cadena).map(String::as_str)
    }

    /// El nodo de una cadena: el propio si hay, si no el de fábrica.
    pub fn lector(&self, cadena: u64) -> Option<Lector> {
        self.almacen
            .nodos
            .get(&cadena)
            .cloned()
            .or_else(|| MEDIOS.iter().find(|m| m.1 == cadena).map(|m| m.2.to_string()))
            .map(Lector)
    }

    pub fn indice(&self, cadena: u64) -> Option<String> {
        MEDIOS.iter().find(|m| m.1 == cadena).and_then(|m| m.3).map(str::to_string)
    }

    pub fn total_no_leidos(&self) -> u32 {
        self.almacen.salas.iter().map(|c| c.no_leidos).sum()
    }

    /// El error de la última pasada de esa sala (primero el de control).
    pub fn error_de(&self, id: u64) -> Option<&str> {
        self.errores_control.get(&id).or_else(|| self.errores.get(&id)).map(String::as_str)
    }

    /// Lo que quedó a medio mandar al cerrar la app, y lo guardado que no cierra (una sala sin tramos:
    /// devuelve si se fue alguna).
    pub fn al_abrir(&mut self) -> bool {
        let antes = self.almacen.salas.len();
        self.almacen.salas.retain(|s| !s.recorrido.tramos.is_empty());
        let cambio = self.almacen.salas.len() != antes;
        for c in &mut self.almacen.salas {
            c.en = c.en.min(c.recorrido.tramos.len() - 1);
            for e in c.historial.iter_mut().filter(|e| e.de == De::Yo && e.estado == Estado::Enviando) {
                // En varias transacciones, los marcos que no llegaron a salir.
                if let Some(p) = e.partes.as_mut() {
                    for x in p.piezas.iter_mut().filter(|x| x.estado == Some(Estado::Enviando)) {
                        x.estado = Some(Estado::Fallo);
                        x.error = Some(CERRADA.into());
                    }
                    resumir(e);
                    continue;
                }
                e.estado = Estado::Fallo;
                e.error = Some(CERRADA.into());
            }
        }
        self.ordenar();
        cambio
    }

    /// Los mensajes propios que salieron y no se confirmaron: (sala, local, cadena, tx). Al abrir, para
    /// volver a esperar su recibo.
    pub fn sin_recibo(&self) -> Vec<(u64, u64, u64, String)> {
        let mut v = vec![];
        for s in &self.almacen.salas {
            for e in s.historial.iter().filter(|e| e.de == De::Yo) {
                let cadena = s.recorrido.tramo_n(e.tramo).and_then(|t| s.recorrido.tramos.get(t)).map(|t| t.lugar.chain_id);
                let (Some(local), Some(cadena)) = (e.local, cadena) else { continue };
                match &e.partes {
                    // En varias transacciones, cada marco que salió.
                    Some(p) => {
                        for x in p.piezas.iter().filter(|x| x.estado == Some(Estado::Enviado)) {
                            v.extend(x.tx.clone().map(|tx| (s.id, local, cadena, tx)));
                        }
                    }
                    None if e.estado == Estado::Enviado => v.extend(e.tx.clone().map(|tx| (s.id, local, cadena, tx))),
                    None => {}
                }
            }
        }
        v
    }

    // ───────────── lectura (§7.3) ─────────────

    /// Las cadenas que hay que vigilar: la del tramo que lee cada sala y la de su tramo vivo.
    pub fn cadenas(&self) -> BTreeSet<u64> {
        let mut v = BTreeSet::new();
        for s in &self.almacen.salas {
            v.extend(s.tramo().map(|t| t.lugar.chain_id));
            v.extend(s.vivo().map(|t| t.lugar.chain_id));
        }
        v
    }

    /// Las salas que están leyendo un tramo de esa cadena; primero las que leen su tramo vivo.
    pub fn salas_en(&self, cadena: u64) -> Vec<u64> {
        let mut v: Vec<(bool, u64)> = self
            .almacen
            .salas
            .iter()
            .filter(|s| s.tramo().is_some_and(|t| t.lugar.chain_id == cadena))
            .map(|s| (s.recorrido.vivo() != Some(s.en), s.id))
            .collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }

    /// (sala, tu wallet) de las salas con el tramo vivo en esa cadena: ahí se pide tu saldo.
    pub fn wallets_en(&self, cadena: u64) -> Vec<(u64, [u8; 20])> {
        let vivas = self.almacen.salas.iter().filter(|s| s.vivo().is_some_and(|t| t.lugar.chain_id == cadena));
        vivas.map(|s| (s.id, s.mi_wallet)).collect()
    }

    /// Paso 1, salió bien: la cabeza de la cadena en esta pasada. Va antes de los aplicadores y de
    /// `marcar_al_dia`: "al día" (S1) cuenta desde esta hora.
    pub fn red_arriba(&mut self, cadena: u64, cabeza: u64, ahora: u64) {
        self.redes.insert(cadena, Red::Bloque(cabeza));
        self.cabezas.insert(cadena, (cabeza, ahora));
    }

    /// Paso 1, salió mal (sin nodo, nodo de otra cadena o sin cabeza): la pasada falló para todas las
    /// salas que leen esa cadena. Devuelve si alguna salteó un tramo viejo (paso 9).
    pub fn red_caida(&mut self, cadena: u64, error: String, ahora: u64) -> bool {
        self.redes.insert(cadena, Red::Caida(error));
        let mut salto = false;
        for id in self.salas_en(cadena) {
            salto |= self.pasada_fallida(id, ahora);
        }
        if salto {
            self.guardar_anotando();
        }
        salto
    }

    fn ficha(&self, id: u64) -> Option<Ficha> {
        Some(Ficha { generacion: self.generacion.get(&id).copied().unwrap_or(0), en: self.ver(id)?.en })
    }

    /// Dónde quedó la lectura del contenido (o del control) del tramo que lee la sala: (firme,
    /// revisado hasta, huella vista). Lo firme es el de la última revisión hecha en esta sesión sobre
    /// este tramo. Si no hubo ninguna (la app recién abre): el de `cadena::firme_al_abrir`, y sin
    /// huella vista (la guardada no sirve con ese firme).
    fn cursores(&self, s: &SalaLocal, contenido: bool) -> (u64, u64, Option<Huella>) {
        let (escaneado, vista) = match contenido {
            true => (s.escaneado_hasta, s.huella_vista),
            false => (s.control_hasta, s.control_visto.map(|saldo| Huella { saldo, nonce: 0 })),
        };
        let anotado = self.firmes.get(&s.id).filter(|f| Some(f.ficha) == self.ficha(s.id));
        match anotado.and_then(|f| if contenido { f.contenido } else { f.control }) {
            Some(firme) => (firme.min(escaneado), escaneado, vista),
            None => (cadena::firme_al_abrir(escaneado, piso_de(s)), escaneado, None),
        }
    }

    /// Anota lo firme que dejó una revisión pedida con esa ficha.
    fn anotar_firme(&mut self, id: u64, ficha: Ficha, contenido: bool, firme: u64) {
        let f = self.firmes.entry(id).or_insert(Firmes { ficha, control: None, contenido: None });
        if f.ficha != ficha {
            *f = Firmes { ficha, control: None, contenido: None };
        }
        *(if contenido { &mut f.contenido } else { &mut f.control }) = Some(firme);
    }

    /// ¿Se terminó de leer el tramo que lee la sala? (`tramo_terminado`, con lo firme)
    fn terminado(&self, id: u64, cabeza: u64) -> bool {
        let Some(s) = self.ver(id) else { return false };
        let Some(t) = s.tramo() else { return false };
        tramo_terminado(t.fin, self.cursores(s, true).0, self.cursores(s, false).0, cabeza)
    }

    /// El detector del tramo de un pedido (de control o de contenido): lo que `cadena::revisar` usa para
    /// tirar lo que no es de la sala antes de mirar firmas. `None` si la sala o el tramo ya no están.
    pub fn detector(&self, id: u64, pedido: &Pedido) -> Option<Detector> {
        self.ver(id)?.recorrido.detector(pedido.ficha.en)
    }

    /// Lo que `cadena::revisar` entrega de un pedido: lo que pasa el detector de su tramo, o, en el
    /// contenido de una charla de a dos que espera, toda tx de sus dos wallets (el saludo y su respuesta
    /// van a la vista, y de la firma de una tx de la otra wallet sale su clave).
    pub fn filtro(&self, id: u64, pedido: &Pedido) -> Filtro {
        let Some(s) = self.ver(id) else { return Filtro::Nada };
        // Una de 6.2 que quedó sin armar ya no espera nada.
        let espera = s.esperando().filter(|_| s.directo.as_ref().is_some_and(|d| !d.clasica()));
        match espera {
            Some(otro) if s.tramo().is_some_and(|t| t.lugar.direccion == pedido.dir) => Filtro::Par([s.mi_wallet, otro]),
            _ => self.detector(id, pedido).map_or(Filtro::Nada, Filtro::Detector),
        }
    }

    /// Paso 2: qué revisar en la dirección de control del tramo que se lee. `None` si no hay control
    /// que leer (tramo ya cerrado): ahí hay que llamar a `marcar_al_dia`, siempre.
    pub fn pedido_control(&self, id: u64, cabeza: u64) -> Option<Pedido> {
        let s = self.ver(id)?;
        let t = s.tramo()?;
        if t.cerrado() {
            return None;
        }
        let (firme, escaneado, vista) = self.cursores(s, false);
        Some(Pedido {
            ficha: self.ficha(id)?,
            cadena: t.lugar.chain_id,
            dir: s.recorrido.dir_control(s.en)?,
            sin_dueno: true,
            firme,
            escaneado,
            vista,
            hasta: cabeza,
            en_firme: t.fin.is_some(),
            piso: piso_de(s),
        })
    }

    /// Paso 2 (y 6): aplica la revisión de control que se pidió con `pedido`. Con un error, la sala no
    /// lee contenido en esta pasada (`Paso::fallo`). Al final hace los pasos 3 y 8 (como
    /// `marcar_al_dia`). Guarda si cambió algo.
    pub fn aplicar_control(&mut self, id: u64, pedido: &Pedido, r: R<Revision>, cabeza: u64, ahora: u64) -> Paso {
        let mut paso = Paso::default();
        if self.ficha(id) != Some(pedido.ficha) {
            paso.vieja = true;
            return paso;
        }
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                paso.fallo = true;
                paso.visible = self.errores_control.get(&id) != Some(&e);
                self.errores_control.insert(id, e);
                if self.pasada_fallida(id, ahora) {
                    paso.visible = true;
                    self.guardar_anotando();
                }
                return paso;
            }
        };
        paso.visible = self.errores_control.remove(&id).is_some();
        let Some(s) = self.sala(id) else { return paso };
        let (yo, en) = (s.yo(), s.en);
        let Some((n, fin_antes)) = s.tramo().map(|t| (t.n, t.fin)) else { return paso };
        let cadena_antes = s.lugar().map(|l| l.chain_id);
        let mut aplicado = false;
        // Una sala restaurada ya tiene sus tramos: el marco que cerró este solo anota su fin. Lo que
        // dice (a dónde se mudó, quiénes se quedaron) se mira aparte, para que quede su línea en el
        // historial (de ahí sale quién está en la sala).
        let rearmando = s.restaurando && fin_antes == Some(Fin::DESCONOCIDO);
        for carta in &r.cartas {
            let pos = (carta.bloque, carta.indice);
            let visto = if rearmando { s.recorrido.mirar_control(en, &carta.de, &carta.datos, pos) } else { Control::Nada };
            let control = s.recorrido.leer_control(en, &yo, &carta.de, &carta.datos, pos);
            if control != Control::Nada {
                paso.confirmados.extend(evento_control(s, carta, n, control, ahora));
                aplicado = true;
                break;
            }
            if visto != Control::Nada && s.tramo().is_some_and(|t| t.fin == Some(Fin { bloque: pos.0, indice: pos.1 })) {
                evento_control(s, carta, n, visto, ahora);
                // Su línea va donde termina ese tramo: antes de lo que ya haya de los que siguen.
                if let Some(e) = s.historial.pop() {
                    let lugar = s.historial.iter().position(|x| x.tramo > n).unwrap_or(s.historial.len());
                    s.historial.insert(lugar, e);
                }
                break;
            }
        }
        let mut cambio = aplicado || s.tramo().map(|t| t.fin) != Some(fin_antes);
        paso.visible |= cambio;
        if !aplicado {
            let visto = r.huella.map(|h| h.saldo);
            cambio |= (s.control_hasta, s.control_visto) != (r.hasta, visto);
            s.control_hasta = r.hasta;
            s.control_visto = visto;
        }
        // La sala se mudó de cadena: el saldo que había era el de la wallet en la anterior.
        if s.lugar().map(|l| l.chain_id) != cadena_antes {
            self.saldos.remove(&id);
        }
        if !aplicado {
            self.anotar_firme(id, pedido.ficha, false, r.firme);
        }
        if self.cerrar_control(id, cabeza, ahora) {
            (cambio, paso.visible) = (true, true);
        }
        if cambio {
            self.guardar_anotando();
        }
        paso
    }

    /// Pasos 3 y 8 cuando no hay control que leer (`pedido_control` dio `None`): si la sala está al
    /// día, anota la hora; y si el tramo ya está leído hasta su fin (un tramo cerrado al que `releer`
    /// le adelantó el contenido), pasa al siguiente. `cabeza`: la de la cadena del tramo que se lee.
    /// Devuelve si cambió algo que se ve (ahí la sala puede haber quedado en otra cadena, como después
    /// de un aplicador). Guarda si cambió algo.
    pub fn marcar_al_dia(&mut self, id: u64, cabeza: u64, ahora: u64) -> bool {
        let cambio = self.cerrar_control(id, cabeza, ahora);
        if cambio {
            self.guardar_anotando();
        }
        cambio
    }

    /// Lo que cierra el paso de control de una sala en una pasada, haya habido control que leer o no:
    /// el paso 3 y, si no queda contenido que pedir, el paso 8 (nadie más lo miraría: `avanzar` solo
    /// corre acá y al aplicar contenido). Devuelve si `avanzar` cambió algo. No guarda.
    ///
    /// S1 cuenta desde que se pidió la cabeza, no desde que se aplica la revisión: lo que tardó el
    /// control (el de esta sala y el de las anteriores en la pasada) ya corrió. Sin esa cabeza anotada
    /// por `red_arriba`, la sala no queda al día.
    fn cerrar_control(&mut self, id: u64, cabeza: u64, ahora: u64) -> bool {
        let Some(s) = self.ver(id) else { return false };
        let pedida = s.tramo().and_then(|t| self.cabezas.get(&t.lugar.chain_id)).filter(|c| c.0 == cabeza).map(|c| c.1);
        if let Some(pedida) = pedida
            && al_dia(s.recorrido.vivo() == Some(s.en), s.control_hasta, cabeza)
        {
            self.al_dia.insert(id, pedida.min(ahora));
        }
        if self.pedido_contenido(id, cabeza).is_some() {
            return false;
        }
        // No queda contenido que leer: la pasada salió bien para la sala.
        self.fallas.remove(&id);
        let restaurada = self.fin_de_restauracion(id, cabeza);
        self.avanzar(id, cabeza) || restaurada
    }

    /// Una sala restaurada terminó de leerse de nuevo: está en su último tramo y el contenido llegó a
    /// la cabeza (o al fin del tramo, si quedó cerrado: la clave cambió y no le llegó). `cabeza`: la de
    /// la cadena del tramo que se lee (por eso va antes de `avanzar`). Devuelve si se apagó
    /// `restaurando`. No guarda.
    fn fin_de_restauracion(&mut self, id: u64, cabeza: u64) -> bool {
        let Some(s) = self.ver(id).filter(|s| s.restaurando) else { return false };
        let ultimo = s.en + 1 == s.recorrido.tramos.len();
        let leida = match s.tramo().map(|t| t.fin) {
            Some(None) => s.escaneado_hasta >= cabeza,
            Some(_) => self.terminado(id, cabeza),
            None => false,
        };
        if !ultimo || !leida {
            return false;
        }
        let Some(s) = self.sala(id) else { return false };
        s.restaurando = false;
        self.ordenar();
        true
    }

    /// ¿La sala está al día ahora? (para el "syncing" del encabezado)
    pub fn esta_al_dia(&self, id: u64, ahora: u64) -> bool {
        self.ver(id).is_some_and(|s| s.recorrido.vivo() == Some(s.en))
            && self.al_dia.get(&id).is_some_and(|h| ahora.saturating_sub(*h) < FRESCO)
    }

    /// Pasos 4 y 5: qué revisar en la dirección del tramo que se lee. `None` si no hay nada que leer
    /// todavía (ya está en el tope).
    pub fn pedido_contenido(&self, id: u64, cabeza: u64) -> Option<Pedido> {
        let s = self.ver(id)?;
        let t = s.tramo()?;
        let fin = t.fin.filter(|_| t.cerrado()).map(|f| f.bloque);
        let hasta = tope(fin, cabeza, s.control_hasta);
        let (firme, escaneado, vista) = self.cursores(s, true);
        let p = Pedido {
            ficha: Ficha { generacion: self.generacion.get(&id).copied().unwrap_or(0), en: s.en },
            cadena: t.lugar.chain_id,
            dir: t.lugar.direccion,
            sin_dueno: s.recorrido.sin_dueno(s.en),
            firme,
            escaneado,
            vista,
            hasta,
            en_firme: t.fin.is_some(),
            piso: piso_de(s),
        };
        cadena::hay_que_revisar(&p.lectura(), cabeza).then_some(p)
    }

    /// Paso 5 (y 7, 8): aplica la revisión de contenido que se pidió con `pedido`. Un error vale solo
    /// para esta pasada y no toca "al día". Guarda si cambió algo.
    pub fn aplicar_contenido(&mut self, id: u64, pedido: &Pedido, r: R<Revision>, cabeza: u64, ahora: u64) -> Paso {
        let mut paso = Paso::default();
        if self.ficha(id) != Some(pedido.ficha) {
            paso.vieja = true;
            return paso;
        }
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                paso.fallo = true;
                paso.visible = self.errores.get(&id) != Some(&e);
                self.errores.insert(id, e);
                if self.pasada_fallida(id, ahora) {
                    paso.visible = true;
                    self.guardar_anotando();
                }
                return paso;
            }
        };
        paso.visible = self.errores.remove(&id).is_some();
        // Una charla de a dos que espera: el saludo y su respuesta (`revisar` ya comprobó las firmas).
        // Cuando queda armada, se lee de nuevo desde la respuesta.
        if self.ver(id).and_then(SalaLocal::esperando).is_some() {
            let (cambio, armada) = self.leer_saludos(id, &r.cartas, ahora);
            if armada {
                paso.visible = true;
                self.saludos_saliendo.remove(&id);
                self.guardar_anotando();
                self.ordenar();
                return paso;
            }
            if cambio {
                paso.visible = true;
                self.guardar_anotando();
            }
        }
        let propias: HashSet<[u8; 20]> = self.almacen.wallets.iter().map(|w| w.direccion).collect();
        let juntador = self.juntadores.entry(id).or_default();
        let Some(s) = self.almacen.salas.iter_mut().find(|s| s.id == id) else { return paso };
        let (restaurando, mi_wallet) = (s.restaurando, s.mi_wallet);
        let mut cambio = false;
        for carta in &r.cartas {
            cambio |= evento_contenido(s, carta, ahora, juntador, &mut paso);
        }
        paso.visible |= cambio;
        let con_entradas = cambio;
        cambio |= (s.escaneado_hasta, s.huella_vista) != (r.hasta, r.huella);
        s.escaneado_hasta = r.hasta;
        s.huella_vista = r.huella;
        self.anotar_firme(id, pedido.ficha, true, r.firme);
        self.fallas.remove(&id);
        // De los zumbidos leídos quedan los que hay que hacer notar: de otro, de ahora, y una sola vez
        // (leer de nuevo dentro de los dos minutos no lo repite).
        if !paso.zumbidos.is_empty() {
            if self.zumbidos_vistos.len() >= ZUMBIDOS_VISTOS {
                self.zumbidos_vistos.clear();
            }
            paso.zumbidos.retain(|z| {
                let mio = z.de == mi_wallet || propias.contains(&z.de);
                zumbido_suena(z.hora, z.bloque, ahora, cabeza, mio, restaurando) && self.zumbidos_vistos.insert(z.tx.clone())
            });
        }
        if self.fin_de_restauracion(id, cabeza) | self.avanzar(id, cabeza) {
            (cambio, paso.visible) = (true, true);
        }
        if cambio {
            self.guardar_anotando();
        }
        // Lo que vuelve a aparecer en una sala restaurada no avisa, pero la lista se ordena igual.
        if !paso.nuevos.is_empty() || (restaurando && con_entradas) {
            self.ordenar();
        }
        paso
    }

    /// Paso 8: si se terminó de leer el tramo, lo propio que seguía sin confirmar no entró, y si hay
    /// un tramo siguiente se pasa a leerlo. `cabeza`: la de la cadena del tramo que se lee. No guarda.
    /// Los aplicadores, `marcar_al_dia` y `releer` ya lo llaman.
    pub fn avanzar(&mut self, id: u64, cabeza: u64) -> bool {
        if !self.terminado(id, cabeza) {
            return false;
        }
        let Some(s) = self.sala(id) else { return false };
        let Some(n) = s.tramo().map(|t| t.n) else { return false };
        let mut cambio = s.caducar(Some(n));
        if s.en + 1 < s.recorrido.tramos.len() {
            s.pasar_a(s.en + 1);
            self.subir_generacion(id);
            cambio = true;
        }
        cambio
    }

    /// Paso 9: una pasada falló para la sala. Si está leyendo un tramo viejo que ya se da por muerto,
    /// lo saltea (deja una entrada `Hueco`). Devuelve si salteó. No guarda.
    fn pasada_fallida(&mut self, id: u64, ahora: u64) -> bool {
        let Some(s) = self.ver(id) else { return false };
        let ultimo = s.recorrido.tramos.len().saturating_sub(1);
        if s.en >= ultimo {
            self.fallas.remove(&id);
            return false;
        }
        let cadena_viva = s.recorrido.tramos.get(ultimo).map(|t| t.lugar.chain_id);
        let cabeza_viva = cadena_viva.and_then(|c| self.cabezas.get(&c)).map(|c| c.1);
        let falla = self.fallas.entry(id).or_insert((ahora, 0));
        falla.1 = falla.1.saturating_add(1);
        if !tramo_muerto(*falla, ahora, cabeza_viva) {
            return false;
        }
        let Some(s) = self.sala(id) else { return false };
        let n = s.tramo().map_or(0, |t| t.n);
        s.caducar(Some(n));
        let mut e = Entrada::nueva(De::Otro, Clase::Hueco, Estado::Recibido);
        e.tramo = n;
        s.historial.push(e);
        s.pasar_a(s.en + 1);
        self.subir_generacion(id);
        self.errores.remove(&id);
        self.errores_control.remove(&id);
        true
    }

    // ───────────── envío (§4.5, §7.4) ─────────────

    /// Los motivos por los que un envío no va a salir, se espere lo que se espere.
    fn rechazo(&self, id: u64) -> Option<String> {
        let Some(s) = self.ver(id) else { return Some(SIN_SALA.into()) };
        let Some(vivo) = s.vivo() else { return Some("key changed: ask for a new invite".into()) };
        if self.lector(vivo.lugar.chain_id).is_none() {
            return Some(format!("no node for chain {}", vivo.lugar.chain_id));
        }
        if self.saldos.get(&id) == Some(&0) {
            return Some("no gas in your wallet".into());
        }
        None
    }

    /// S1: ¿se puede sellar ya en esa sala? Solo cuenta el control (y que no haya un cambio de sala o
    /// de clave en vuelo); el contenido sin leer o un error de contenido o de saldo no frenan.
    pub fn lista_para_enviar(&self, id: u64, ahora: u64) -> Lista {
        if let Some(motivo) = self.rechazo(id) {
            return Lista::No(motivo);
        }
        let Some(s) = self.ver(id) else { return Lista::No(SIN_SALA.into()) };
        if s.intento.as_ref().is_some_and(|i| i.en_vuelo(ahora)) || !self.esta_al_dia(id, ahora) {
            return Lista::Espera;
        }
        Lista::Si
    }

    fn local_nuevo(&mut self) -> u64 {
        self.almacen.proximo_local += 1;
        self.almacen.proximo_local
    }

    /// Pone en cola un mensaje, una nota de voz o una imagen (`adjunto` = sus bytes; no se guardan acá)
    /// o el aviso de salida o un zumbido. Guarda el claro en el historial, no el marco: se sella al salir
    /// (S2). El aviso de salida y el zumbido no dejan entrada. Para mudanza y clave: `preparar_mudanza` y
    /// `preparar_clave`.
    pub fn preparar_envio(&mut self, id: u64, carga: Carga, adjunto: Option<&[u8]>) -> R<Envio> {
        self.preparar_respuesta(id, carga, adjunto, None)
    }

    /// `rechazo`, y en una charla de a dos que espera la clave de la otra wallet, eso: no se escribe.
    fn rechazo_al_escribir(&self, id: u64) -> Option<String> {
        self.rechazo(id).or_else(|| self.ver(id)?.esperando().map(|_| ESPERANDO_CLAVE.to_string()))
    }

    /// Pone en cola el paso que te toca del saludo de una charla de a dos que espera: una tx a su
    /// dirección con tu saludo (tu clave pública de FrodoKEM) o, si la otra wallet saludó primero, con tu
    /// respuesta a su saludo (qué va se decide al sellar, con lo que diga la cadena en ese momento).
    /// Mientras uno está saliendo, otro no.
    pub fn preparar_saludo(&mut self, id: u64) -> R<Envio> {
        if let Some(motivo) = self.rechazo(id) {
            return Err(motivo);
        }
        let s = self.ver(id).ok_or(SIN_SALA)?;
        let d = s.directo.as_ref().filter(|_| s.es_directo()).ok_or("not a 1:1 chat")?;
        if d.armada() {
            return Err("you can already write".into());
        }
        if d.clasica() {
            return Err(DIRECTO_VIEJO.into());
        }
        if d.de_otro_dispositivo {
            return Err("set up on another device: restore its backup".into());
        }
        // Uno que ya salió se puede repetir (si el anterior se perdió); uno que está saliendo, no.
        if self.saludos_saliendo.contains_key(&id) {
            return Err("already saying hi".into());
        }
        let local = self.local_nuevo();
        // Cuenta como saliendo desde ya (si no sale, se suelta).
        self.saludos_saliendo.insert(id, false);
        Ok(Envio { id, local, carga: Carga::Saludo })
    }

    /// ¿Tu saludo (o tu respuesta) en esa charla está saliendo? (puesto en cola y todavía sin tx)
    pub fn saludando(&self, id: u64) -> bool {
        self.saludos_saliendo.contains_key(&id)
    }

    /// El saludo o la respuesta de esa charla no salió (o revirtió, o no se confirmó): se puede de nuevo.
    /// `tx`: solo si el que está anotado es ese.
    pub fn soltar_saludo(&mut self, id: u64, tx: Option<&str>) {
        self.saludos_saliendo.remove(&id);
        let Some(d) = self.sala(id).and_then(|s| s.directo.as_mut()) else { return };
        let mut soltado = false;
        for anotada in [&mut d.saludo, &mut d.respuesta] {
            if tx.is_none_or(|tx| anotada.as_deref() == Some(tx)) {
                soltado |= anotada.take().is_some();
            }
        }
        if soltado {
            self.guardar_anotando();
        }
    }

    /// `sellar_envio` de un saludo: a la dirección de la charla, desde tu wallet, tu saludo o, si el
    /// primer saludo de la cadena es de la otra wallet, tu respuesta a él.
    fn sellar_saludo(&mut self, envio: &Envio) -> R<Despacho> {
        let s = self.ver(envio.id).ok_or(SIN_SALA)?;
        let d = s.directo.as_ref().filter(|d| !d.armada()).ok_or("you can already write")?;
        let semilla = d.semilla.as_ref().ok_or(DIRECTO_VIEJO)?;
        let lugar = s.tramo().ok_or(SIN_SALA)?.lugar;
        let (datos, es_respuesta) = match d.inicio.as_ref().filter(|i| i.de == d.otro) {
            Some(i) => (phunes_nucleo::sala5::respuesta_a_saludo(semilla, &i.llave_pq).map_err(|e| e.to_string())?, true),
            None => (phunes_nucleo::sala5::saludo(semilla), false),
        };
        let despacho = Despacho { chain_id: lugar.chain_id, para: lugar.direccion, datos, de: s.mi_wallet, clave: s.mi_clave.clone() };
        self.saludos_saliendo.insert(envio.id, es_respuesta);
        Ok(despacho)
    }

    /// Pone en cola un acuse de lectura hasta el mensaje de esa sala cuya tx es `tx`: uno de otra persona
    /// que ya está en la cadena (`Entrada::acusable`) y que va después del último que marcaste. No deja
    /// entrada; hasta que la lectura lo vea, cuenta como saliendo (`leido_hasta`).
    pub fn preparar_acuse(&mut self, id: u64, tx: &str) -> R<Envio> {
        if let Some(motivo) = self.rechazo_al_escribir(id) {
            return Err(motivo);
        }
        let s = self.ver(id).ok_or(SIN_SALA)?;
        if s.es_canal() {
            return Err(NO_EN_CANAL.into());
        }
        let referencia = referencia_de(tx).ok_or(NO_ACUSABLE)?;
        let i = s.posicion(referencia).filter(|i| s.historial[*i].acusable()).ok_or(NO_ACUSABLE)?;
        if self.leido_hasta(id).is_some_and(|hasta| hasta >= i) {
            return Err(YA_ACUSADO.into());
        }
        let referencia = referencia.to_string();
        let local = self.local_nuevo();
        self.acuses_saliendo.insert(id, referencia.clone());
        Ok(Envio { id, local, carga: Carga::Acuse(referencia) })
    }

    /// Hasta qué mensaje del historial (su posición) marcaste como leído: tu último acuse leído de la
    /// cadena, o el que está saliendo si va más adelante.
    pub fn leido_hasta(&self, id: u64) -> Option<usize> {
        let s = self.ver(id)?;
        let saliendo = self.acuses_saliendo.get(&id).and_then(|r| s.posicion(r));
        s.leido_hasta(&s.mi_wallet).max(saliendo)
    }

    /// El acuse que estaba saliendo con esa referencia no salió (si ya hay otro saliendo, ese sigue).
    pub fn soltar_acuse(&mut self, id: u64, referencia: &str) {
        if self.acuses_saliendo.get(&id).is_some_and(|r| r == referencia) {
            self.acuses_saliendo.remove(&id);
        }
    }

    /// Como `preparar_envio`, respondiendo al mensaje de esa sala cuya tx es `a` (`None` = a ninguno).
    /// Solo se responde con un texto, una nota de voz o una imagen, y a un mensaje que ya está en la
    /// cadena (`Entrada::respondible`). La referencia queda en la entrada: de ahí la toma el sellado, y
    /// así un reenvío la conserva.
    pub fn preparar_respuesta(&mut self, id: u64, carga: Carga, adjunto: Option<&[u8]>, a: Option<&str>) -> R<Envio> {
        if let Some(motivo) = self.rechazo_al_escribir(id) {
            return Err(motivo);
        }
        let canal = self.ver(id).ok_or(SIN_SALA)?;
        if canal.es_canal() {
            // En un canal escriben sus autores, sin zumbidos ni avisos de salida.
            if matches!(carga, Carga::Salida | Carga::Zumbido) {
                return Err(NO_EN_CANAL.into());
            }
            if !canal.puedo_escribir() {
                return Err(ERROR_SOLO_AUTORES.into());
            }
        }
        let responde = match a {
            Some(tx) => {
                let s = self.ver(id).ok_or(SIN_SALA)?;
                let admite = matches!(carga, Carga::Texto(_) | Carga::Audio { .. } | Carga::Imagen { .. });
                let esta = |r: &&str| s.respondido(r).is_some_and(Entrada::respondible);
                let referencia = referencia_de(tx).filter(|_| admite).filter(esta).ok_or(SIN_ORIGINAL)?;
                Some(referencia.to_string())
            }
            None => None,
        };
        let local = self.local_nuevo();
        let s = self.sala(id).ok_or(SIN_SALA)?;
        let mut e = Entrada::nueva(De::Yo, Clase::Texto, Estado::Enviando);
        e.responde = responde;
        match &carga {
            Carga::Texto(texto) => {
                if texto.is_empty() || texto.len() > MAX_TEXTO5 {
                    return Err(if texto.is_empty() { "empty message" } else { "message is too long" }.into());
                }
                e.texto = texto.clone();
            }
            Carga::Audio { codec, ds } => {
                let largo = adjunto.map_or(0, <[u8]>::len);
                if largo == 0 || largo > MAX_AUDIO {
                    return Err(if largo == 0 { "voice note is empty" } else { "voice note is too long" }.into());
                }
                e.clase = Clase::Audio;
                e.audio = Some(NotaVoz { codec: *codec, ds: *ds, bytes: largo as u32 });
            }
            Carga::Imagen { formato, ancho, alto } => {
                let largo = adjunto.map_or(0, <[u8]>::len);
                if largo == 0 || *ancho == 0 || *alto == 0 {
                    return Err("image is empty".into());
                }
                if largo > MAX_IMAGEN || *ancho > MAX_LADO || *alto > MAX_LADO {
                    return Err("image is too large".into());
                }
                e.clase = Clase::Imagen;
                e.imagen = Some(Foto { formato: *formato, ancho: *ancho, alto: *alto, bytes: largo as u32 });
            }
            Carga::Salida | Carga::Zumbido => return Ok(Envio { id, local, carga }),
            Carga::Mudanza | Carga::Clave | Carga::Autores | Carga::Trozo(_) | Carga::Acuse(_) | Carga::Saludo => {
                return Err("unsupported message".into());
            }
        }
        e.wallet = Some(s.mi_wallet);
        e.tramo = s.vivo().map_or(0, |t| t.n);
        e.local = Some(local);
        s.historial.push(e);
        self.ordenar();
        self.guardar_anotando();
        Ok(Envio { id, local, carga })
    }

    /// Pone en cola una nota de voz o una imagen en varias transacciones (`sala5`: ÍNDICE y PARTES): una
    /// entrada con un marco por trozo, y un envío por marco (salen seguidos por la cola de la wallet,
    /// sin esperar recibos). `datos` = el adjunto entero (no se guarda acá: el que llama lo deja en
    /// memoria). `a`: la tx del mensaje al que responde (va en el índice, como en `preparar_respuesta`).
    pub fn preparar_largo(&mut self, id: u64, adjunto: Adjunto, datos: &[u8], a: Option<&str>) -> R<Vec<Envio>> {
        if let Some(motivo) = self.rechazo_al_escribir(id) {
            return Err(motivo);
        }
        if !self.ver(id).ok_or(SIN_SALA)?.puedo_escribir() {
            return Err(ERROR_SOLO_AUTORES.into());
        }
        let responde = match a {
            Some(tx) => {
                let s = self.ver(id).ok_or(SIN_SALA)?;
                let esta = |r: &&str| s.respondido(r).is_some_and(Entrada::respondible);
                Some(referencia_de(tx).filter(esta).ok_or(SIN_ORIGINAL)?.to_string())
            }
            None => None,
        };
        let mut id_adjunto = [0u8; LARGO_ID];
        getrandom::getrandom(&mut id_adjunto).map_err(|_| "no system randomness")?;
        let indice = Indice::de(adjunto, datos, id_adjunto).map_err(|e| e.to_string())?;
        let marcos = usize::from(indice.marcos);
        let local = self.local_nuevo();
        let s = self.sala(id).ok_or(SIN_SALA)?;
        let mut e = Entrada::nueva(De::Yo, Clase::Texto, Estado::Enviando);
        match adjunto {
            Adjunto::Audio { codec, ds } => {
                e.clase = Clase::Audio;
                e.audio = Some(NotaVoz { codec, ds, bytes: indice.total });
            }
            Adjunto::Imagen { formato, ancho, alto } => {
                e.clase = Clase::Imagen;
                e.imagen = Some(Foto { formato, ancho, alto, bytes: indice.total });
            }
        }
        e.responde = responde;
        let pieza = Pieza { estado: Some(Estado::Enviando), ..Pieza::default() };
        e.partes = Some(Partes { id: hex::encode(id_adjunto), hash: hex::encode(indice.hash), piezas: vec![pieza; marcos], rota: false });
        e.wallet = Some(s.mi_wallet);
        e.tramo = s.vivo().map_or(0, |t| t.n);
        e.local = Some(local);
        s.historial.push(e);
        self.ordenar();
        self.guardar_anotando();
        Ok((0..marcos).map(|k| Envio { id, local, carga: Carga::Trozo(k as u8) }).collect())
    }

    /// Sella el envío para el tramo vivo, justo antes de `cadena::mandar` (S2), si la sala está lista
    /// (S1; si no, `Err("sin_sincronizar")` o el motivo). Anota marca y tramo en la entrada.
    /// Mudanza y clave salen del `intento`: la primera vez se sella y los bytes quedan en
    /// `intento.datos`, y eso tiene que quedar guardado (si no, error y no se manda nada); después
    /// devuelve siempre esos mismos bytes (S8). `adjunto`: los bytes de la nota (`Carga::Audio`) o de
    /// la imagen (`Carga::Imagen`).
    pub fn sellar_envio(&mut self, envio: &Envio, adjunto: Option<&[u8]>, ahora: u64) -> R<Despacho> {
        match self.lista_para_enviar(envio.id, ahora) {
            Lista::Si => {}
            Lista::Espera => return Err(SIN_SINCRONIZAR.into()),
            Lista::No(motivo) => return Err(motivo),
        }
        if envio.carga == Carga::Saludo {
            return self.sellar_saludo(envio);
        }
        // Una charla de a dos sin la clave de la otra wallet no sella nada más: su secreto es de mentira.
        if self.ver(envio.id).and_then(SalaLocal::esperando).is_some() {
            return Err(ESPERANDO_CLAVE.into());
        }
        if matches!(envio.carga, Carga::Mudanza | Carga::Clave | Carga::Autores) {
            return self.sellar_control(envio);
        }
        if let Carga::Trozo(k) = envio.carga {
            return self.sellar_trozo(envio, k, adjunto);
        }
        let s = self.sala(envio.id).ok_or(SIN_SALA)?;
        s.vivo().ok_or(SIN_SALA)?;
        // S4 (`SalaLocal::lleva_llave`).
        let con_llave = s.lleva_llave();
        let cuerpo = match &envio.carga {
            Carga::Texto(texto) => Cuerpo::Texto(texto.clone()),
            Carga::Audio { codec, ds } => {
                Cuerpo::Audio { codec: *codec, ds: *ds, bytes: adjunto.ok_or("voice note is gone: record again")?.to_vec() }
            }
            Carga::Imagen { formato, ancho, alto } => Cuerpo::Imagen {
                formato: *formato,
                ancho: *ancho,
                alto: *alto,
                datos: adjunto.ok_or("image is gone: pick it again")?.to_vec(),
            },
            Carga::Zumbido => Cuerpo::Zumbido,
            Carga::Acuse(referencia) => Cuerpo::Acuse(referencia_cruda(referencia).ok_or(NO_ACUSABLE)?),
            Carga::Salida | Carga::Mudanza | Carga::Clave | Carga::Autores | Carga::Trozo(_) | Carga::Saludo => Cuerpo::Salida,
        };
        // La respuesta va en la entrada (ahí la dejó `preparar_respuesta`). Una referencia guardada que
        // no se puede leer no sale como un mensaje suelto: el envío falla.
        let responde = match s.entrada_local(envio.local).and_then(|e| e.responde.clone()) {
            Some(referencia) => Some(referencia_cruda(&referencia).ok_or(SIN_ORIGINAL)?),
            None => None,
        };
        let sellado = s.recorrido.sellar(&s.yo(), SIN_NOMBRE, &cuerpo, con_llave, responde).map_err(|e| e.to_string())?;
        match s.entrada_local(envio.local) {
            Some(e) => {
                e.marca = Some(marca_de(&sellado.datos));
                e.tramo = sellado.n;
                e.estado = Estado::Enviando;
                e.error = None;
                e.tx = None;
                e.bloque = None;
            }
            None if matches!(envio.carga, Carga::Salida | Carga::Zumbido | Carga::Acuse(_)) => {}
            None => return Err("message is gone".into()),
        }
        let despacho =
            Despacho { chain_id: sellado.para.chain_id, para: sellado.para.direccion, datos: sellado.datos, de: s.mi_wallet, clave: s.mi_clave.clone() };
        self.guardar_anotando();
        Ok(despacho)
    }

    /// `sellar_envio` del marco `k` de un adjunto en varias transacciones. El índice lleva la llave (S4)
    /// y la respuesta; las partes, nada de eso. Todos los marcos van en el mismo tramo: si la sala
    /// cambió después de sellar alguno, este falla con `cambio` (reenviar manda todo de nuevo).
    fn sellar_trozo(&mut self, envio: &Envio, k: u8, adjunto: Option<&[u8]>) -> R<Despacho> {
        use phunes_nucleo::sala5::Parte;
        let s = self.sala(envio.id).ok_or(SIN_SALA)?;
        let n_vivo = s.vivo().ok_or(SIN_SALA)?.n;
        let con_llave = k == 0 && s.lleva_llave();
        let e = s.historial.iter().rev().find(|e| e.local == Some(envio.local)).ok_or("message is gone")?;
        let (Some(p), Some(que)) = (&e.partes, e.adjunto()) else { return Err("message is gone".into()) };
        let gone = if e.clase == Clase::Audio { "voice note is gone: record again" } else { "image is gone: pick it again" };
        let datos = adjunto.ok_or(gone)?;
        let mut id = [0u8; LARGO_ID];
        hex::decode_to_slice(&p.id, &mut id).map_err(|_| "message is gone")?;
        let cuerpo = if k == 0 { Cuerpo::Indice(Indice::de(que, datos, id).map_err(|e| e.to_string())?) } else { Cuerpo::Parte(Parte::de(datos, id, k).map_err(|e| e.to_string())?) };
        // Los bytes en memoria tienen que ser los de esta entrada.
        let hash_de_los_datos = match &cuerpo {
            Cuerpo::Indice(i) => hex::encode(i.hash),
            _ => hex::encode(<sha2::Sha256 as sha2::Digest>::digest(datos)),
        };
        if hash_de_los_datos != p.hash || usize::from(k) >= p.piezas.len() {
            return Err(gone.into());
        }
        let otro_sellado = p.piezas.iter().enumerate().any(|(i, x)| i != usize::from(k) && x.marca.is_some());
        if otro_sellado && e.tramo != n_vivo {
            return Err(CAMBIO.into());
        }
        let responde = match e.responde.as_deref().filter(|_| k == 0) {
            Some(referencia) => Some(referencia_cruda(referencia).ok_or(SIN_ORIGINAL)?),
            None => None,
        };
        let sellado = s.recorrido.sellar(&s.yo(), SIN_NOMBRE, &cuerpo, con_llave, responde).map_err(|e| e.to_string())?;
        let (mi_wallet, mi_clave) = (s.mi_wallet, s.mi_clave.clone());
        let e = s.entrada_local(envio.local).ok_or("message is gone")?;
        e.tramo = sellado.n;
        if let Some(x) = e.partes.as_mut().and_then(|p| p.piezas.get_mut(usize::from(k))) {
            *x = Pieza { marca: Some(marca_de(&sellado.datos)), estado: Some(Estado::Enviando), ..Pieza::default() };
        }
        resumir(e);
        let despacho = Despacho { chain_id: sellado.para.chain_id, para: sellado.para.direccion, datos: sellado.datos, de: mi_wallet, clave: mi_clave };
        self.guardar_anotando();
        Ok(despacho)
    }

    fn sellar_control(&mut self, envio: &Envio) -> R<Despacho> {
        let s = self.ver(envio.id).ok_or(SIN_SALA)?;
        let vivo = s.recorrido.vivo().ok_or(SIN_SALA)?;
        let tramo = s.recorrido.tramos.get(vivo).ok_or(SIN_SALA)?;
        let (n, chain_id) = (tramo.n, tramo.lugar.chain_id);
        let para = s.recorrido.dir_control(vivo).ok_or("only the room creator can do that")?;
        let intento = s.intento.as_ref().ok_or("cancelled")?;
        let clase = match envio.carga {
            Carga::Mudanza => 1,
            Carga::Autores => 3,
            _ => 2,
        };
        // El envío tiene que ser el de este intento: su entrada sigue ahí. Uno que quedó en cola de un
        // cambio cancelado o ya aplicado no sella el siguiente.
        let suyo = s.historial.iter().any(|e| e.local == Some(envio.local) && e.es_control());
        if intento.clase != clase || Some(intento.n) != n.checked_add(1) || !suyo {
            return Err("cancelled".into());
        }
        let datos = match &intento.datos {
            Some(datos) => datos.clone(),
            None => {
                let sellado = match (clase, &intento.sucesor) {
                    (1, Some(sucesor)) => s.recorrido.sellar_mudanza(&s.yo(), SIN_NOMBRE, sucesor),
                    (3, Some(sucesor)) => s.recorrido.sellar_autores(&s.yo(), SIN_NOMBRE, sucesor),
                    (1 | 3, None) => return Err("cancelled".into()),
                    _ => {
                        // S6: el tramo nuevo se lee desde la cabeza de la última pasada.
                        let cabeza = self.cabezas.get(&chain_id).map(|c| c.0).ok_or(SIN_SINCRONIZAR)?;
                        let quienes: Vec<([u8; 20], [u8; 32])> = intento.quienes.iter().map(|l| (l.wallet, l.llave)).collect();
                        s.recorrido.sellar_clave(&s.yo(), SIN_NOMBRE, cabeza, &quienes)
                    }
                }
                .map_err(|e| e.to_string())?;
                if (sellado.para.chain_id, sellado.para.direccion) != (chain_id, para) {
                    return Err("cancelled".into());
                }
                // S8: los bytes tienen que quedar guardados antes de que salga nada.
                if let Some(i) = self.sala(envio.id).and_then(|s| s.intento.as_mut()) {
                    i.datos = Some(sellado.datos.clone());
                }
                if let Err(e) = self.guardar() {
                    if let Some(i) = self.sala(envio.id).and_then(|s| s.intento.as_mut()) {
                        i.datos = None;
                    }
                    return Err(e);
                }
                sellado.datos
            }
        };
        let s = self.sala(envio.id).ok_or(SIN_SALA)?;
        if let Some(e) = s.entrada_local(envio.local) {
            e.marca = Some(marca_de(&datos));
            e.tramo = n;
            e.estado = Estado::Enviando;
            e.error = None;
        }
        let despacho = Despacho { chain_id, para, datos, de: s.mi_wallet, clave: s.mi_clave.clone() };
        self.guardar_anotando();
        Ok(despacho)
    }

    /// `cadena::mandar` devolvió el hash: la entrada queda `Enviado` (confirmar, solo la lectura).
    /// Si mientras `mandar` estaba en camino se terminó de leer el tramo en que se selló, la entrada
    /// ya es `Fallo("cambio")` y así queda (con el hash): esa tx no cuenta y hay que reenviar. Si la
    /// lectura ya la confirmó, o ya volvió a la cola, no se toca.
    pub fn enviado(&mut self, envio: &Envio, tx: &str, ahora: u64) {
        let Some(s) = self.sala(envio.id) else { return };
        // Un saludo queda en la charla (no tiene entrada).
        if envio.carga == Carga::Saludo {
            let es_respuesta = self.saludos_saliendo.remove(&envio.id).unwrap_or(false);
            if let Some(d) = self.sala(envio.id).and_then(|s| s.directo.as_mut()) {
                *(if es_respuesta { &mut d.respuesta } else { &mut d.saludo }) = Some(tx.to_string());
            }
            self.guardar_anotando();
            return;
        }
        // En varias transacciones: lo mismo, con el marco.
        if let Carga::Trozo(k) = envio.carga {
            let Some(e) = s.entrada_local(envio.local) else { return };
            let Some(x) = e.partes.as_mut().and_then(|p| p.piezas.get_mut(usize::from(k))) else { return };
            match x.estado {
                // Volvió a la cola y todavía no se selló de nuevo, o la lectura ya lo vio: no se toca.
                _ if x.marca.is_none() => return,
                Some(Estado::Confirmado) => return,
                Some(Estado::Fallo) if x.error.as_deref() == Some(CAMBIO) => x.tx = Some(tx.to_string()),
                _ => {
                    x.estado = Some(Estado::Enviado);
                    x.tx = Some(tx.to_string());
                    x.error = None;
                }
            }
            resumir(e);
            self.guardar_anotando();
            return;
        }
        let control = matches!(envio.carga, Carga::Mudanza | Carga::Clave);
        match s.entrada_local(envio.local) {
            // Volvió a la cola y todavía no se selló de nuevo: este hash es del sellado anterior.
            Some(e) if e.marca.is_none() => return,
            Some(e) if e.estado == Estado::Fallo && e.error.as_deref() == Some(CAMBIO) => e.tx = Some(tx.to_string()),
            Some(e) => {
                e.estado = Estado::Enviado;
                e.tx = Some(tx.to_string());
                e.error = None;
            }
            // El cambio de sala o de clave ya se aplicó: el `intento` que haya ahora es otro.
            None if control => return,
            None => {}
        }
        if control
            && let Some(i) = s.intento.as_mut()
        {
            i.tx = Some(tx.to_string());
            i.hora = ahora;
            i.error = None;
        }
        self.guardar_anotando();
    }

    /// `cadena::mandar` falló: la entrada queda `Fallo` con el texto del nodo y con el hash, si la tx
    /// llegó a firmarse. Un cambio de sala o de clave se queda con el error en su `intento` (S8).
    /// Como en `enviado`, la respuesta puede llegar tarde: un mensaje que ya volvió a la cola no se
    /// toca (este fallo es del sellado anterior), y uno que ya es `Fallo("cambio")` así queda (con el
    /// hash). Devuelve si el fallo quedó anotado como el error de la entrada.
    pub fn no_salio(&mut self, envio: &Envio, e: &NoSalio) -> bool {
        self.fallar_con(envio, &e.error, e.tx.as_deref(), true)
    }

    /// El envío no llegó a salir (`sin_sincronizar`, un rechazo de `lista_para_enviar`, un error al sellar).
    pub fn fallar(&mut self, envio: &Envio, error: &str) {
        self.fallar_con(envio, error, None, false);
    }

    /// `sellado`: el envío llegó a sellarse (el fallo es de `cadena::mandar`).
    fn fallar_con(&mut self, envio: &Envio, error: &str, tx: Option<&str>, sellado: bool) -> bool {
        // Un acuse no tiene entrada: deja de contar como saliendo.
        if let Carga::Acuse(referencia) = &envio.carga {
            self.soltar_acuse(envio.id, referencia);
            return true;
        }
        // Un saludo tampoco: se puede saludar de nuevo.
        if envio.carga == Carga::Saludo {
            self.soltar_saludo(envio.id, None);
            return true;
        }
        let Some(s) = self.sala(envio.id) else { return false };
        // En varias transacciones: lo mismo, con el marco.
        if let Carga::Trozo(k) = envio.carga {
            let Some(e) = s.entrada_local(envio.local) else { return false };
            let Some(x) = e.partes.as_mut().and_then(|p| p.piezas.get_mut(usize::from(k))) else { return false };
            let anotado = match x.estado {
                _ if sellado && x.marca.is_none() => return false,
                Some(Estado::Confirmado) => return false,
                Some(Estado::Fallo) if sellado && x.error.as_deref() == Some(CAMBIO) => false,
                _ => {
                    x.estado = Some(Estado::Fallo);
                    x.error = Some(error.to_string());
                    true
                }
            };
            if tx.is_some() {
                x.tx = tx.map(str::to_string);
            }
            resumir(e);
            self.guardar_anotando();
            return anotado;
        }
        let control = matches!(envio.carga, Carga::Mudanza | Carga::Clave);
        let mut anotado = true;
        match s.entrada_local(envio.local) {
            // Volvió a la cola y todavía no se selló de nuevo: lo que falló es el sellado anterior.
            Some(e) if sellado && !control && e.marca.is_none() => return false,
            // El tramo en que se selló ya se terminó de leer: esa tx no cuenta, haya salido o no.
            Some(e) if sellado && !control && e.estado == Estado::Fallo && e.error.as_deref() == Some(CAMBIO) => {
                if tx.is_some() {
                    e.tx = tx.map(str::to_string);
                }
                anotado = false;
            }
            Some(e) => {
                e.estado = Estado::Fallo;
                e.error = Some(error.to_string());
                if tx.is_some() {
                    e.tx = tx.map(str::to_string);
                }
            }
            // El cambio de sala o de clave ya se aplicó o se canceló: el `intento` que haya es otro.
            None if control => return false,
            None => {}
        }
        if control
            && let Some(i) = s.intento.as_mut()
        {
            i.error = Some(error.to_string());
            if tx.is_some() {
                i.tx = tx.map(str::to_string);
            }
        }
        self.guardar_anotando();
        anotado
    }

    /// S3: el recibo de la tx `tx` de esa entrada (`cadena::esperar_recibo`). Un recibo bueno solo
    /// anota el bloque; uno revertido es `Fallo("revirtio")`; sin recibo, `Fallo("sin_confirmar")`.
    /// Si la lectura ya la confirmó, o la entrada ya salió con otra tx, no hace nada.
    pub fn recibo(&mut self, id: u64, local: u64, tx: &str, r: Option<(Option<u64>, bool)>) {
        let Some(s) = self.sala(id) else { return };
        let Some(e) = s.entrada_local(local) else { return };
        // En varias transacciones: el marco que salió con esa tx.
        if let Some(p) = e.partes.as_mut() {
            let Some(x) = p.piezas.iter_mut().find(|x| x.estado == Some(Estado::Enviado) && x.tx.as_deref() == Some(tx)) else { return };
            match r {
                Some((bloque, bien)) => {
                    x.bloque = bloque.or(x.bloque);
                    if !bien {
                        (x.estado, x.error) = (Some(Estado::Fallo), Some(REVIRTIO.into()));
                    }
                }
                None => (x.estado, x.error) = (Some(Estado::Fallo), Some(SIN_CONFIRMAR.into())),
            }
            resumir(e);
            self.guardar_anotando();
            return;
        }
        if e.estado != Estado::Enviado || e.tx.as_deref() != Some(tx) {
            return;
        }
        let error = match r {
            Some((bloque, bien)) => {
                e.bloque = bloque.or(e.bloque);
                (!bien).then_some(REVIRTIO)
            }
            None => Some(SIN_CONFIRMAR),
        };
        if let Some(error) = error {
            e.estado = Estado::Fallo;
            e.error = Some(error.into());
            if e.es_control()
                && let Some(i) = s.intento.as_mut().filter(|i| i.tx.as_deref() == Some(tx))
            {
                i.error = Some(error.into());
            }
        }
        self.guardar_anotando();
    }

    /// El botón de reenviar de un mensaje propio que falló (§7.4 paso 5). Un cambio de sala o de clave
    /// no se reenvía así (`reintentar_intento`).
    pub fn reintentar(&mut self, id: u64, local: u64) -> Reintento {
        let Some(s) = self.sala(id) else { return Reintento::Nada };
        let Some(e) = s.entrada_local(local).filter(|e| !e.es_control()) else { return Reintento::Nada };
        if e.partes.is_some() {
            return self.reintentar_partes(id, local);
        }
        let (tx, tramo) = (e.tx.clone(), e.tramo);
        match decidir_reintento(e.estado, e.error.as_deref(), tx.is_some()) {
            Decision::Nada => Reintento::Nada,
            Decision::Encolar => self.encolar_de_nuevo(id, local).map_or(Reintento::Nada, Reintento::Encolar),
            Decision::Consultar => {
                let cadena = s.recorrido.tramo_n(tramo).and_then(|t| s.recorrido.tramos.get(t)).map(|t| t.lugar.chain_id);
                match (cadena, tx) {
                    (Some(cadena), Some(tx)) => Reintento::Consultar { cadena, tx },
                    // El tramo en que salió ya no está: no hay a quién preguntarle.
                    _ => self.encolar_de_nuevo(id, local).map_or(Reintento::Nada, Reintento::Encolar),
                }
            }
        }
    }

    /// Lo que contestó `cadena::conoce_tx` sobre la `tx` de un `Reintento::Consultar`. Si el nodo la
    /// conoce, sigue pendiente y no se manda nada (saldría dos veces); si no la conoce, a la cola de
    /// nuevo; si el nodo no contestó, nada. Tampoco si la entrada ya no tiene esa tx (mientras se
    /// preguntaba salió de nuevo): la respuesta es sobre otra.
    pub fn reintentar_consultado(&mut self, id: u64, local: u64, tx: &str, conoce: R<bool>) -> Option<Envio> {
        let e = self.sala(id)?.entrada_local(local)?;
        let no_la_conoce = conoce == Ok(false) && e.tx.as_deref() == Some(tx);
        if !no_la_conoce || decidir_reintento(e.estado, e.error.as_deref(), e.tx.is_some()) == Decision::Nada {
            return None;
        }
        self.encolar_de_nuevo(id, local)
    }

    /// `reintentar` en varias transacciones: va de nuevo lo que la cadena no tiene. Los marcos que
    /// fallaron sin tx (o con una que no cuenta) vuelven a la cola ya; los que fallaron con una tx que
    /// puede seguir pendiente, primero se pregunta (`Reintento::Partes`). Lo que salió y espera recibo,
    /// o ya se confirmó, no. Si la sala cambió de tramo, todo de nuevo (las partes cuentan solo en el
    /// tramo de su índice).
    fn reintentar_partes(&mut self, id: u64, local: u64) -> Reintento {
        let Some(s) = self.ver(id) else { return Reintento::Nada };
        let Some(e) = s.historial.iter().rev().find(|e| e.local == Some(local)) else { return Reintento::Nada };
        let (Some(p), Estado::Fallo) = (&e.partes, e.estado) else { return Reintento::Nada };
        let cadena = s.recorrido.tramo_n(e.tramo).and_then(|t| s.recorrido.tramos.get(t)).map(|t| t.lugar.chain_id);
        let (mut encolar, mut consultar) = (vec![], vec![]);
        match cadena {
            Some(cadena) if s.vivo().map(|t| t.n) == Some(e.tramo) => {
                for (k, x) in p.piezas.iter().enumerate() {
                    match decidir_reintento(x.estado.unwrap_or(Estado::Confirmado), x.error.as_deref(), x.tx.is_some()) {
                        Decision::Encolar => encolar.push(k as u8),
                        Decision::Consultar => consultar.extend(x.tx.clone().map(|tx| (k as u8, tx))),
                        Decision::Nada => {}
                    }
                }
                let encolar = self.encolar_piezas(id, local, &encolar);
                Reintento::Partes { encolar, cadena, consultar }
            }
            _ => {
                let todos: Vec<u8> = (0..p.piezas.len() as u8).collect();
                let encolar = self.encolar_piezas(id, local, &todos);
                if encolar.is_empty() { Reintento::Nada } else { Reintento::Partes { encolar, cadena: cadena.unwrap_or(0), consultar: vec![] } }
            }
        }
    }

    /// Esos marcos de un adjunto propio en varias transacciones vuelven a la cola, sin rastro del
    /// intento anterior. Si la sala cambió de tramo, todos (también los que ya estaban en la cadena:
    /// en el tramo nuevo, el índice y las partes van de nuevo). Si va el índice, la entrada pasa al
    /// final del historial. Devuelve los envíos.
    pub fn encolar_piezas(&mut self, id: u64, local: u64, numeros: &[u8]) -> Vec<Envio> {
        let Some(s) = self.sala(id) else { return vec![] };
        let vivo = s.vivo().map(|t| t.n);
        let Some(i) = s.historial.iter().rposition(|e| e.local == Some(local)) else { return vec![] };
        let e = &mut s.historial[i];
        let Some(p) = e.partes.as_mut() else { return vec![] };
        let todos = vivo.is_some_and(|n| n != e.tramo);
        let numeros: Vec<u8> = if todos { (0..p.piezas.len() as u8).collect() } else { numeros.iter().copied().filter(|k| usize::from(*k) < p.piezas.len()).collect() };
        for k in &numeros {
            p.piezas[usize::from(*k)] = Pieza { estado: Some(Estado::Enviando), ..Pieza::default() };
        }
        if let Some(n) = vivo.filter(|_| todos) {
            e.tramo = n;
        }
        resumir(e);
        if numeros.contains(&0) {
            let mut e = s.historial.remove(i);
            e.hora = ahora();
            s.historial.push(e);
        }
        self.guardar_anotando();
        numeros.into_iter().map(|k| Envio { id, local, carga: Carga::Trozo(k) }).collect()
    }

    /// La entrada vuelve a `Enviando`, al final del historial, sin rastro del intento anterior.
    fn encolar_de_nuevo(&mut self, id: u64, local: u64) -> Option<Envio> {
        let s = self.sala(id)?;
        let i = s.historial.iter().rposition(|e| e.local == Some(local))?;
        let e = &s.historial[i];
        let carga = match (e.clase, e.audio, e.imagen) {
            (Clase::Texto, ..) => Carga::Texto(e.texto.clone()),
            (Clase::Audio, Some(v), _) => Carga::Audio { codec: v.codec, ds: v.ds },
            (Clase::Imagen, _, Some(f)) => Carga::Imagen { formato: f.formato, ancho: f.ancho, alto: f.alto },
            _ => return None,
        };
        let mut e = s.historial.remove(i);
        e.estado = Estado::Enviando;
        e.error = None;
        e.tx = None;
        e.bloque = None;
        e.marca = None;
        e.hora = ahora();
        s.historial.push(e);
        self.guardar_anotando();
        Some(Envio { id, local, carga })
    }

    /// El admin puede empezar un cambio de sala o de clave: tiene la semilla, hay tramo vivo y no hay
    /// otro cambio en curso (S8).
    pub fn puede_cambiar(&self, id: u64) -> R<&SalaLocal> {
        let s = self.ver(id).ok_or(SIN_SALA)?;
        if !s.recorrido.soy_admin() {
            return Err("only the room creator can do that".into());
        }
        if s.intento.is_some() {
            return Err("a change is already pending".into());
        }
        if let Some(motivo) = self.rechazo(id) {
            return Err(motivo);
        }
        Ok(s)
    }

    /// Deja el `intento` y su entrada pendiente, y los guarda. Si no se puede guardar, no queda nada (S8).
    fn poner_intento(&mut self, id: u64, intento: Intento, mut e: Entrada) -> R<Envio> {
        let local = self.local_nuevo();
        let carga = carga_de_intento(intento.clase);
        let s = self.sala(id).ok_or(SIN_SALA)?;
        e.wallet = Some(s.mi_wallet);
        e.tramo = intento.n.saturating_sub(1);
        e.local = Some(local);
        s.intento = Some(intento);
        s.historial.push(e);
        if let Err(error) = self.guardar() {
            if let Some(s) = self.sala(id) {
                s.intento = None;
                s.historial.retain(|e| e.local != Some(local));
            }
            return Err(error);
        }
        Ok(Envio { id, local, carga })
    }

    /// S7: firma el tramo siguiente en `a` y lo deja como el `intento` de la sala. Las comprobaciones
    /// con red (nodo, código, envío de prueba, cabeza de la cadena destino = `desde_bloque`) van antes.
    pub fn preparar_mudanza(&mut self, id: u64, a: Lugar, desde_bloque: u64, ahora: u64) -> R<Envio> {
        let s = self.puede_cambiar(id)?;
        let sucesor = s.recorrido.preparar_mudanza(a, desde_bloque).map_err(|e| e.to_string())?;
        let intento = Intento { clase: 1, n: sucesor.n, sucesor: Some(sucesor), quienes: vec![], datos: None, tx: None, hora: ahora, error: None };
        let mut e = Entrada::nueva(De::Yo, Clase::Mudanza, Estado::Enviando);
        e.lugar = Some(a);
        self.poner_intento(id, intento, e)
    }

    /// S6: cambio de clave para los que se quedan (`SalaLocal::plantel(sin)`; `sin` = la wallet que se
    /// saca, si es un "remove"). Queda como el `intento` de la sala.
    pub fn preparar_clave(&mut self, id: u64, sin: Option<[u8; 20]>, ahora: u64) -> R<Envio> {
        let s = self.puede_cambiar(id)?;
        // Los lectores de un canal nunca mandaron su llave: a ellos no les llegaría.
        if s.es_canal() {
            return Err("a channel can't change its key: make a new channel".into());
        }
        // A quiénes les llega sale del historial: a medio leer, dejaría afuera a los que faltan.
        if s.restaurando {
            return Err(SINCRONIZANDO.into());
        }
        if sin == Some(s.mi_wallet) {
            return Err("you cannot remove yourself".into());
        }
        let n = s.vivo().and_then(|t| t.n.checked_add(1)).ok_or("room cannot change again")?;
        let quienes = s.plantel(sin);
        let mut e = Entrada::nueva(De::Yo, Clase::Clave, Estado::Enviando);
        e.quienes = std::iter::once(&s.mi_wallet).chain(quienes.iter().map(|l| &l.wallet)).map(cadena::hex_dir).collect();
        let intento = Intento { clase: 2, n, sucesor: None, quienes, datos: None, tx: None, hora: ahora, error: None };
        self.poner_intento(id, intento, e)
    }

    /// Canal: firma el tramo siguiente con estos autores (en el mismo lugar, leído desde la cabeza de la
    /// última pasada) y lo deja como el `intento` de la sala.
    pub fn preparar_autores(&mut self, id: u64, autores: &[[u8; 20]], ahora: u64) -> R<Envio> {
        let s = self.puede_cambiar(id)?;
        if !s.es_canal() {
            return Err("not a channel".into());
        }
        let chain_id = s.vivo().ok_or(SIN_SALA)?.lugar.chain_id;
        let cabeza = self.cabezas.get(&chain_id).map(|c| c.0).ok_or(SIN_SINCRONIZAR)?;
        let sucesor = s.recorrido.preparar_autores(autores, cabeza).map_err(|e| e.to_string())?;
        let mut e = Entrada::nueva(De::Yo, Clase::Autores, Estado::Enviando);
        e.quienes = sucesor.autores.iter().map(cadena::hex_dir).collect();
        let intento = Intento { clase: 3, n: sucesor.n, sucesor: Some(sucesor), quienes: vec![], datos: None, tx: None, hora: ahora, error: None };
        self.poner_intento(id, intento, e)
    }

    /// S8, "retry": manda de nuevo el cambio pendiente (los mismos bytes, si ya se selló). No mientras
    /// está en vuelo ni mientras su envío anterior sigue en cola o saliendo (`Enviando`): dos envíos
    /// del mismo cambio se pisarían el estado.
    pub fn reintentar_intento(&mut self, id: u64, ahora: u64) -> R<Envio> {
        let s = self.sala(id).ok_or(SIN_SALA)?;
        let indice = s.entrada_de_intento();
        let en_cola = indice.and_then(|i| s.historial.get(i)).is_some_and(|e| e.estado == Estado::Enviando && e.local.is_some());
        let intento = s.intento.as_mut().ok_or("nothing pending")?;
        if intento.en_vuelo(ahora) || en_cola {
            return Err("still pending".into());
        }
        intento.tx = None;
        intento.error = None;
        let (clase, carga) = (clase_de_intento(intento.clase), carga_de_intento(intento.clase));
        let n = intento.n.saturating_sub(1);
        let local = indice.and_then(|i| s.historial.get(i)).and_then(|e| e.local);
        let local = match local {
            Some(local) => local,
            // La entrada no está (lo guardado quedó a medias): se arma de nuevo.
            None => {
                if let Some(i) = indice {
                    s.historial.remove(i);
                }
                let local = self.local_nuevo();
                let s = self.sala(id).ok_or(SIN_SALA)?;
                let mut e = Entrada::nueva(De::Yo, clase, Estado::Enviando);
                (e.wallet, e.tramo, e.local) = (Some(s.mi_wallet), n, Some(local));
                s.historial.push(e);
                local
            }
        };
        if let Some(e) = self.sala(id).and_then(|s| s.entrada_local(local)) {
            e.estado = Estado::Enviando;
            e.error = None;
        }
        self.guardar_anotando();
        Ok(Envio { id, local, carga })
    }

    /// S8, "cancel": solo mientras el marco no se selló (no salió nada de este dispositivo).
    pub fn cancelar_intento(&mut self, id: u64) -> R<()> {
        let s = self.sala(id).ok_or(SIN_SALA)?;
        if s.intento.as_ref().ok_or("nothing pending")?.datos.is_some() {
            return Err("already sent: it cannot be cancelled".into());
        }
        if let Some(i) = s.entrada_de_intento() {
            s.historial.remove(i);
        }
        s.intento = None;
        self.guardar()
    }

    /// S9, "mudar igual": instala el tramo firmado de la mudanza pendiente sin esperarlo de la
    /// cadena. No mientras está en vuelo. Después hay que pasar la invitación nueva.
    pub fn mudar_igual(&mut self, id: u64, ahora: u64) -> R<()> {
        let s = self.sala(id).ok_or(SIN_SALA)?;
        let intento = s.intento.as_ref().filter(|i| i.clase == 1).ok_or("nothing pending")?;
        if intento.en_vuelo(ahora) {
            return Err("still pending".into());
        }
        let sucesor = intento.sucesor.clone().ok_or("nothing pending")?;
        let indice = s.entrada_de_intento();
        s.recorrido.adoptar(sucesor).map_err(|e| e.to_string())?;
        if let Some(i) = indice {
            s.historial.remove(i);
        }
        self.tras_avanzar(id);
        self.guardar()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::remitente::Prueba;

    pub(super) const BASE: u64 = 8453;
    pub(super) const T0: u64 = 1_700_000_000;

    pub(super) fn billetera(b: u8) -> (Wallet, Option<Zeroizing<String>>) {
        (Wallet::desde_clave(&[b; 32]).unwrap(), None)
    }

    pub(super) fn dir(b: u8) -> [u8; 20] {
        billetera(b).0.direccion
    }

    /// Entrar con una wallet nueva, sin nombre.
    const NUEVA: Eleccion = Eleccion::Nueva(String::new());

    /// Pone la wallet `b` en la lista (por su clave privada) y la deja elegida.
    fn con_wallet(m: &mut Modelo, b: u8) -> Eleccion {
        Eleccion::Lista(m.sumar_wallet(&hex::encode([b; 32]), "").unwrap())
    }

    /// El admin (wallet 7) con una sala nueva en Base desde el bloque 100.
    pub(super) fn admin() -> (Modelo, u64) {
        let mut m = Modelo::default();
        let id = m.crear_sala("sala", BASE, 100, billetera(7)).unwrap();
        (m, id)
    }

    /// Otro dispositivo que entra con la invitación actual de `de`.
    pub(super) fn invitado(de: &Modelo, id: u64, b: u8) -> (Modelo, u64) {
        let invitacion = de.ver(id).unwrap().recorrido.invitacion().unwrap();
        let mut m = Modelo::default();
        let nuevo = m.agregar("sala", leer_invitacion(&invitacion).unwrap(), billetera(b)).unwrap();
        (m, nuevo)
    }

    thread_local! {
        static CUENTA: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn carta(d: &Despacho, bloque: u64, indice: u64) -> Carta {
        let n = CUENTA.with(|c| c.replace(c.get() + 1));
        Carta { de: d.de, datos: d.datos.clone(), bloque, indice, tx: format!("0x{n:064x}"), hora: T0, prueba: Prueba::Falta }
    }

    pub(super) fn rev(hasta: u64, cartas: &[Carta]) -> R<Revision> {
        Ok(Revision { hasta, firme: hasta, huella: Some(Huella { saldo: cartas.len() as u128, nonce: 0 }), cartas: cartas.to_vec(), falsas: vec![] })
    }

    /// Una pasada entera sobre la cadena del tramo que lee la sala: control y después contenido.
    pub(super) fn pasada(m: &mut Modelo, id: u64, cabeza: u64, ahora: u64, control: &[Carta], contenido: &[Carta]) -> Paso {
        let cadena = m.ver(id).unwrap().tramo().unwrap().lugar.chain_id;
        m.red_arriba(cadena, cabeza, ahora);
        let mut total = Paso::default();
        match m.pedido_control(id, cabeza) {
            Some(p) => {
                let cartas: Vec<Carta> = control.iter().filter(|c| c.bloque > p.escaneado).cloned().collect();
                let paso = m.aplicar_control(id, &p, rev(cabeza, &cartas), cabeza, ahora);
                total.confirmados.extend(paso.confirmados);
            }
            None => {
                m.marcar_al_dia(id, cabeza, ahora);
            }
        }
        if let Some(p) = m.pedido_contenido(id, cabeza) {
            let cartas: Vec<Carta> = contenido.iter().filter(|c| c.bloque > p.escaneado && c.bloque <= p.hasta).cloned().collect();
            let paso = m.aplicar_contenido(id, &p, rev(p.hasta, &cartas), cabeza, ahora);
            total.nuevos.extend(paso.nuevos);
            total.audios.extend(paso.audios);
            total.imagenes.extend(paso.imagenes);
            total.confirmados.extend(paso.confirmados);
            total.zumbidos.extend(paso.zumbidos);
        }
        total
    }

    /// Pone en cola un texto y lo sella.
    pub(super) fn texto(m: &mut Modelo, id: u64, t: &str, ahora: u64) -> (Envio, Despacho) {
        let envio = m.preparar_envio(id, Carga::Texto(t.into()), None).unwrap();
        let despacho = m.sellar_envio(&envio, None, ahora).unwrap();
        (envio, despacho)
    }

    pub(super) fn resumen(s: &SalaLocal) -> Vec<(Clase, u32, String)> {
        s.historial.iter().map(|e| (e.clase, e.tramo, e.texto.clone())).collect()
    }

    /// Quién es quién en las pruebas, por el número de su wallet (`billetera(b)`, o la dirección
    /// `[b; 20]` de las entradas armadas a mano): una agenda, como la de quien mira.
    fn agenda_de_prueba() -> Almacen {
        let mut a = Almacen::default();
        for (b, nombre) in [(7, "ana"), (1, "bea"), (2, "caro"), (3, "dani"), (4, "eva"), (8, "zoe")] {
            a.agenda.insert(cadena::hex_dir(&dir(b)), nombre.into());
            a.agenda.insert(cadena::hex_dir(&[b; 20]), nombre.into());
        }
        a
    }

    /// Las personas de la sala, con los nombres de `agenda_de_prueba`.
    pub(super) fn nombres(s: &SalaLocal) -> Vec<String> {
        let agenda = agenda_de_prueba();
        s.personas().iter().map(|p| agenda.quien(&p.wallet)).collect()
    }

    #[test]
    fn entrada_nombres_cortos() {
        let mut e = Entrada::nueva(De::Otro, Clase::Texto, Estado::Recibido);
        e.hora = 5;
        // Lo mínimo: sin wallet, sin texto, sin nada opcional.
        assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"d":"Otro","h":5,"e":"Recibido","n":0,"c":"Texto"}"#);
        e.wallet = Some([0x11; 20]);
        e.texto = "hola".into();
        e.marca = Some("aabb".into());
        e.bloque = Some(9);
        e.tx = Some("0x01".into());
        e.error = Some(CAMBIO.into());
        e.salida = true;
        e.tramo = 3;
        e.clase = Clase::Audio;
        e.audio = Some(NotaVoz { codec: 1, ds: 42, bytes: 900 });
        e.quienes = vec!["0x22".into()];
        e.lugar = Some(Lugar { chain_id: 10, direccion: [0x33; 20] });
        e.local = Some(8);
        let json = serde_json::to_value(&e).unwrap();
        let llaves: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(llaves, ["b", "c", "d", "e", "h", "i", "l", "m", "n", "q", "r", "s", "t", "v", "w", "x"]);
        assert_eq!(json["w"], "0x1111111111111111111111111111111111111111");
        assert_eq!(json["v"], serde_json::json!({ "codec": 1, "ds": 42, "bytes": 900 }));
        let vuelta: Entrada = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&vuelta).unwrap(), json);
        // Una entrada sin tramo ni clase entra con los de fábrica.
        let vieja: Entrada = serde_json::from_str(r#"{"d":"Yo","h":1,"e":"Confirmado"}"#).unwrap();
        assert_eq!((vieja.tramo, vieja.clase, vieja.texto.as_str()), (0, Clase::Texto, ""));
        // Una entrada guardada cuando el nombre viajaba en cada mensaje (`a`): se lee, y el nombre no queda.
        let con_nombre: Entrada = serde_json::from_str(r#"{"d":"Otro","w":"0x1111111111111111111111111111111111111111","a":"bea","t":"hola","h":5,"e":"Recibido","n":0,"c":"Texto"}"#).unwrap();
        assert_eq!((con_nombre.wallet, con_nombre.texto.as_str()), (Some([0x11; 20]), "hola"));
        assert_eq!(
            serde_json::to_string(&con_nombre).unwrap(),
            r#"{"d":"Otro","w":"0x1111111111111111111111111111111111111111","t":"hola","h":5,"e":"Recibido","n":0,"c":"Texto"}"#
        );
        // Una respuesta: la referencia, bajo `p`. Lo guardado antes de que hubiera respuestas no la tiene.
        assert_eq!(vieja.responde, None);
        let mut respuesta = Entrada::nueva(De::Otro, Clase::Texto, Estado::Recibido);
        respuesta.hora = 5;
        respuesta.responde = Some("ab".repeat(16));
        let texto = serde_json::to_string(&respuesta).unwrap();
        assert_eq!(texto, format!(r#"{{"d":"Otro","h":5,"e":"Recibido","n":0,"c":"Texto","p":"{}"}}"#, "ab".repeat(16)));
        assert_eq!(serde_json::from_str::<Entrada>(&texto).unwrap().responde, respuesta.responde);
        // Una imagen: solo su ficha, bajo `f`. Lo guardado antes de que hubiera imágenes se lee igual.
        let mut foto = Entrada::nueva(De::Otro, Clase::Imagen, Estado::Recibido);
        foto.hora = 5;
        foto.imagen = Some(Foto { formato: 1, ancho: 512, alto: 384, bytes: 9000 });
        let texto = serde_json::to_string(&foto).unwrap();
        assert_eq!(texto, r#"{"d":"Otro","h":5,"e":"Recibido","n":0,"c":"Imagen","f":{"formato":1,"ancho":512,"alto":384,"bytes":9000}}"#);
        let vuelta: Entrada = serde_json::from_str(&texto).unwrap();
        assert_eq!((vuelta.clase, vuelta.imagen, vuelta.audio), (Clase::Imagen, foto.imagen, None));
        let de_antes: Entrada =
            serde_json::from_str(r#"{"d":"Otro","h":5,"e":"Recibido","n":0,"c":"Audio","v":{"codec":1,"ds":42,"bytes":900},"m":"aabb"}"#).unwrap();
        assert_eq!((de_antes.clase, de_antes.audio.map(|v| v.ds), de_antes.imagen), (Clase::Audio, Some(42), None));
        // Las clases se guardan por nombre: las de antes siguen siendo las mismas.
        let nombres = [Clase::Texto, Clase::Audio, Clase::Mudanza, Clase::Clave, Clase::Enlace, Clase::Hueco, Clase::Otro, Clase::Imagen];
        assert_eq!(serde_json::to_string(&nombres).unwrap(), r#"["Texto","Audio","Mudanza","Clave","Enlace","Hueco","Otro","Imagen"]"#);
    }

    #[test]
    fn sala_json_ida_y_vuelta() {
        let (mut m, id) = admin();
        pasada(&mut m, id, 200, T0, &[], &[]);
        m.preparar_mudanza(id, Lugar { chain_id: 10, direccion: [0x44; 20] }, 5000, T0).unwrap();
        let s = m.sala(id).unwrap();
        // Saldos que no entran en 64 bits (una dirección elegida a mano puede tener mucho).
        s.huella_vista = Some(Huella { saldo: u128::MAX, nonce: 7 });
        s.control_visto = Some(1u128 << 100);
        s.llaves.push(LlaveVista { wallet: [1; 20], llave: [2; 32], hora: 3 });
        let json = serde_json::to_string(&m.almacen).unwrap();
        let a: Almacen = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&a).unwrap(), json);
        let s = &a.salas[0];
        assert_eq!(s.huella_vista, Some(Huella { saldo: u128::MAX, nonce: 7 }));
        assert_eq!(s.control_visto, Some(1u128 << 100));
        assert_eq!(s.mi_clave[..], [7u8; 32]);
        assert!(s.recorrido.soy_admin() && s.intento.as_ref().is_some_and(|i| i.sucesor.is_some() && i.datos.is_none()));
    }

    // ───────────── guardado ─────────────

    /// Los parámetros más chicos que se aceptan, para que las pruebas no tarden.
    pub(super) const CHICOS: Parametros = Parametros { m_kib: 19_456, t: 2, p: 1 };

    pub(super) fn vaciar_deposito() {
        deposito::MEMORIA.with(|m| m.borrow_mut().clear());
        deposito::TOPE.set(usize::MAX);
        deposito::VEDADA.set(None);
    }

    #[test]
    fn sobre_v5_ida_y_vuelta() {
        vaciar_deposito();
        assert!(!hay_guardado());
        assert_eq!(abrir_con("contraseña", CHICOS).err().as_deref(), Some("nothing saved"));
        let mut m = Modelo::default();
        m.instalar(crear_con("contraseña", CHICOS).unwrap());
        assert_eq!(m.almacen.version, 5);
        m.crear_sala("sala", BASE, 100, billetera(7)).unwrap();
        assert!(hay_guardado());

        // Base64 estándar con relleno; la cabecera va en claro: versión, parámetros y sal.
        let texto = deposito::leer(LLAVE).unwrap().unwrap();
        let b = Base64::decode_vec(&texto).unwrap();
        assert_eq!(b[..7], [5, 0, 0, 0x4c, 0, 2, 1]);
        assert_eq!(b[7..23], m.sal);
        assert_eq!(leer_cabecera(&b).unwrap(), (CHICOS, m.sal));

        // Vuelve a abrir con la contraseña; con otra, no.
        let a = abrir_con("contraseña", CHICOS).unwrap();
        assert_eq!((a.almacen.salas.len(), a.sal, a.parametros), (1, m.sal, CHICOS));
        assert_eq!(a.clave[..], m.clave_local.as_ref().unwrap()[..]);
        assert_eq!(abrir_con("otra cosa", CHICOS).err().as_deref(), Some(CONTRASENA));

        // Tocar la cabecera (parámetros o sal) o el cifrado: no abre.
        let clave = a.clave.clone();
        for i in [3, 5, 10, 30, b.len() - 1] {
            let mut roto = b.clone();
            roto[i] ^= 1;
            assert!(descifrar(&roto, &clave).is_err(), "byte {i}");
        }
        // Mismos parámetros, misma clave, pero la cabecera dice otra memoria: los datos asociados no dan.
        let mut roto = b.clone();
        roto[1..5].copy_from_slice(&20_000u32.to_be_bytes());
        assert_eq!(descifrar(&roto, &clave).err().as_deref(), Some(CONTRASENA));

        // Parámetros fuera de rango: se rechazan antes de derivar (con 4 GiB la prueba no terminaría).
        for (m_kib, t, p) in [(u32::MAX, 3, 1), (19_455, 3, 1), (262_145, 3, 1), (65_536, 1, 1), (65_536, 9, 1), (65_536, 3, 2), (65_536, 3, 0)] {
            let mut raro = b.clone();
            raro[1..5].copy_from_slice(&m_kib.to_be_bytes());
            raro[5] = t;
            raro[6] = p;
            assert_eq!(leer_cabecera(&raro).err().as_deref(), Some(DANADO), "{m_kib} {t} {p}");
            deposito::escribir(LLAVE, &Base64::encode_string(&raro)).unwrap();
            assert_eq!(abrir_con("contraseña", CHICOS).err().as_deref(), Some(DANADO));
        }
        for (m_kib, t) in [(19_456, 2), (262_144, 8)] {
            assert!(Parametros { m_kib, t, p: 1 }.aceptables());
        }
        // Otra versión, cortado o que no es Base64.
        let mut otra = b.clone();
        otra[0] = 4;
        assert!(leer_cabecera(&otra).is_err() && leer_cabecera(&b[..40]).is_err());
        deposito::escribir(LLAVE, "esto no es base64").unwrap();
        assert_eq!(abrir_con("contraseña", CHICOS).err().as_deref(), Some(DANADO));

        // Guardado con parámetros más flojos que los de ahora: al abrir se sube, con sal nueva.
        deposito::escribir(LLAVE, &texto).unwrap();
        let mejores = Parametros { m_kib: 20_480, t: 3, p: 1 };
        let a = abrir_con("contraseña", mejores).unwrap();
        assert_eq!(a.parametros, mejores);
        assert_ne!(a.sal, m.sal);
        let b = Base64::decode_vec(&deposito::leer(LLAVE).unwrap().unwrap()).unwrap();
        assert_eq!(leer_cabecera(&b).unwrap(), (mejores, a.sal));
        // Y si lo guardado es más fuerte que lo de ahora, se queda como está.
        let b2 = abrir_con("contraseña", CHICOS).unwrap();
        assert_eq!((b2.parametros, b2.sal, b2.almacen.salas.len()), (mejores, a.sal, 1));
        // "Empezar de cero" borra todo.
        borrar_guardado().unwrap();
        assert!(!hay_guardado());
        vaciar_deposito();
    }

    /// Lo que guardó la 5.5 con una sala v4 (sin `control_pub` ni certificados) se abre igual: esa sala
    /// no entra; las demás, sí.
    #[test]
    fn una_sala_v4_guardada_no_entra() {
        vaciar_deposito();
        let mut m = Modelo::default();
        m.instalar(crear_con("contraseña", CHICOS).unwrap());
        let buena = m.crear_sala("buena", BASE, 100, billetera(7)).unwrap();
        m.crear_sala("vieja", BASE, 100, billetera(8)).unwrap();
        let mut json = serde_json::to_value(&m.almacen).unwrap();
        let vieja = json["salas"].as_array_mut().unwrap().iter_mut().find(|s| s["nombre"] == "vieja").unwrap();
        let recorrido = vieja["recorrido"].as_object_mut().unwrap();
        recorrido.remove("control_pub");
        recorrido.remove("semilla_control");
        recorrido["tramos"][0].as_object_mut().unwrap().remove("cert");
        let texto = json.to_string();
        let (clave, sal) = (m.clave_local.clone().unwrap(), m.sal);
        deposito::escribir(LLAVE, &Base64::encode_string(&sellar_sobre(texto.as_bytes(), &clave, &cabecera(CHICOS, &sal), AAD).unwrap())).unwrap();
        let a = abrir_con("contraseña", CHICOS).unwrap();
        assert_eq!(a.almacen.salas.iter().map(|s| (s.id, s.nombre.as_str())).collect::<Vec<_>>(), [(buena, "buena")]);
        assert_eq!(a.almacen.wallets.len(), 2, "lo demás queda como estaba");
        vaciar_deposito();
    }

    #[test]
    fn parametros_de_fabrica() {
        // Una vez con los de verdad: 64 MiB, 3 pasadas.
        assert_eq!(PARAMETROS, Parametros { m_kib: 65_536, t: 3, p: 1 });
        let a = crear("contraseña").unwrap();
        assert_eq!(a.parametros, PARAMETROS);
        assert_eq!(derivar("contraseña", &a.sal, PARAMETROS).unwrap()[..], a.clave[..]);
        assert_eq!(cabecera(PARAMETROS, &[9; 16])[..7], [5, 0, 1, 0, 0, 3, 1]);
    }

    // ───────────── personas ─────────────

    fn entrada(wallet: u8) -> Entrada {
        let mut e = Entrada::nueva(De::Otro, Clase::Texto, Estado::Recibido);
        e.wallet = Some([wallet; 20]);
        e
    }

    #[test]
    fn personas_tras_salida() {
        let (mut m, id) = admin();
        let s = m.sala(id).unwrap();
        assert_eq!(nombres(s), ["ana"]);
        s.historial.push(entrada(1));
        s.historial.push(entrada(2));
        s.historial.push(entrada(1));
        // Cada una una vez, en el orden en que aparecieron (no cambia con cada mensaje); yo primero,
        // aunque no haya escrito.
        assert_eq!(nombres(s), ["ana", "bea", "caro"]);
        assert_eq!(s.personas().iter().map(|p| p.wallet).collect::<Vec<_>>(), [dir(7), [1; 20], [2; 20]]);
        let mut salida = entrada(2);
        salida.salida = true;
        s.historial.push(salida);
        assert_eq!(nombres(s), ["ana", "bea"]);
        // Si vuelve a escribir, vuelve.
        s.historial.push(entrada(2));
        assert_eq!(nombres(s), ["ana", "bea", "caro"]);
        // Las líneas de evento sin wallet no suman a nadie.
        s.historial.push(Entrada::nueva(De::Otro, Clase::Enlace, Estado::Recibido));
        s.historial.push(Entrada::nueva(De::Otro, Clase::Hueco, Estado::Recibido));
        assert_eq!(s.personas().len(), 3);
    }

    #[test]
    fn personas_tras_clave() {
        let (mut m, id) = admin();
        let s = m.sala(id).unwrap();
        let yo = s.mi_wallet;
        s.historial.push(entrada(1));
        s.historial.push(entrada(2));
        s.historial.push(entrada(3));
        s.llaves.push(LlaveVista { wallet: [1; 20], llave: [9; 32], hora: 5 });
        s.llaves.push(LlaveVista { wallet: [3; 20], llave: [9; 32], hora: 7 });
        // El admin sabe quién anunció su llave; la propia siempre está.
        let gente = s.personas();
        assert_eq!(gente.iter().map(|p| (p.wallet, p.con_llave)).collect::<Vec<_>>(), [(yo, true), ([1; 20], true), ([2; 20], false), ([3; 20], true)]);
        // A quiénes les llega un cambio de clave: los que tienen llave, primero los más activos.
        assert_eq!(s.plantel(None).iter().map(|l| l.wallet[0]).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(s.plantel(Some([3; 20])).iter().map(|l| l.wallet[0]).collect::<Vec<_>>(), [1]);

        // Un cambio de clave aplicado deja solo a las wallets que se quedaron.
        let mut clave = entrada(7);
        clave.wallet = Some(yo);
        clave.de = De::Yo;
        clave.estado = Estado::Confirmado;
        clave.clase = Clase::Clave;
        clave.quienes = vec![cadena::hex_dir(&yo), cadena::hex_dir(&[1; 20])];
        s.historial.push(clave);
        assert_eq!(nombres(s), ["ana", "bea"]);
        // Lo que escriban después en el tramo nuevo cuenta.
        let mut nueva = entrada(4);
        nueva.tramo = 1;
        s.historial.push(nueva);
        assert_eq!(nombres(s), ["ana", "bea", "eva"]);
        // Quien no es admin no sabe de llaves.
        let (mut otro, id2) = invitado(&m, id, 8);
        otro.sala(id2).unwrap().historial.push(entrada(1));
        assert!(otro.ver(id2).unwrap().personas().iter().all(|p| !p.con_llave));
    }

    #[test]
    fn personas_quitado_no_vuelve() {
        // Ana (admin), Bea y Caro escriben en el tramo 0. Bea anuncia su llave; Caro también.
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        let (mut caro, c) = invitado(&ana, a, 2);
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 110, T0, &[], &[]);
        }
        let hola_bea = carta(&texto(&mut bea, b, "soy bea", T0).1, 111, 0);
        let hola_caro = carta(&texto(&mut caro, c, "soy caro", T0).1, 112, 0);
        pasada(&mut ana, a, 115, T0, &[], &[hola_bea.clone(), hola_caro.clone()]);
        assert_eq!(nombres(ana.ver(a).unwrap()), ["ana", "bea", "caro"]);
        assert!(ana.ver(a).unwrap().personas().iter().all(|p| p.con_llave));

        // Ana saca a Caro. Mientras el cambio está pendiente (o si falla), nadie se va.
        let envio = ana.preparar_clave(a, Some(dir(2)), T0).unwrap();
        assert_eq!(ana.ver(a).unwrap().historial.last().unwrap().quienes.len(), 2);
        assert_eq!(nombres(ana.ver(a).unwrap()), ["ana", "bea", "caro"]);
        let clave = ana.sellar_envio(&envio, None, T0).unwrap();
        ana.no_salio(&envio, &NoSalio { tx: None, error: "nonce too low".into() });
        assert_eq!(ana.ver(a).unwrap().historial.last().unwrap().estado, Estado::Fallo);
        assert_eq!(nombres(ana.ver(a).unwrap()).len(), 3);
        // La entrada pendiente dice otra cosa que la cadena: al confirmar, vale lo leído.
        ana.sala(a).unwrap().historial.last_mut().unwrap().quienes = vec!["0x00".into()];

        // Caro alcanza a escribir en el tramo 0, en el bloque del cambio pero antes (índice menor).
        let tarde = carta(&texto(&mut caro, c, "sigo acá", T0).1, 120, 0);
        let marco = carta(&clave, 120, 1);
        // El control se lee primero: el cambio de clave se aplica antes que el último mensaje del tramo.
        let p = ana.pedido_control(a, 125).unwrap();
        let paso = ana.aplicar_control(a, &p, rev(125, std::slice::from_ref(&marco)), 125, T0);
        assert_eq!(paso.confirmados, [envio.local]);
        let s = ana.ver(a).unwrap();
        let ultima = s.historial.last().unwrap();
        assert_eq!((ultima.clase, ultima.estado, ultima.tramo, ultima.de), (Clase::Clave, Estado::Confirmado, 0, De::Yo));
        assert_eq!(ultima.quienes, [cadena::hex_dir(&dir(1)), cadena::hex_dir(&dir(7))]);
        assert_eq!((ultima.marca.as_deref(), ultima.local, ultima.tx.as_deref()), (None, None, Some(marco.tx.as_str())));
        assert!(s.intento.is_none());
        assert_eq!(nombres(s), ["ana", "bea"]);
        // Ahora llega el mensaje de Caro del tramo 0: va antes del cambio de clave, y Caro sigue afuera.
        let p = ana.pedido_contenido(a, 125).unwrap();
        assert_eq!(p.hasta, 120);
        ana.aplicar_contenido(a, &p, rev(120, std::slice::from_ref(&tarde)), 125, T0);
        let s = ana.ver(a).unwrap();
        assert_eq!(resumen(s), [
            (Clase::Texto, 0, "soy bea".to_string()),
            (Clase::Texto, 0, "soy caro".to_string()),
            (Clase::Texto, 0, "sigo acá".to_string()),
            (Clase::Clave, 0, String::new()),
        ]);
        assert_eq!(nombres(s), ["ana", "bea"]);
        // Terminó de leer el tramo 0: pasa al 1.
        assert_eq!((s.en, s.recorrido.tramos.len(), s.escaneado_hasta, s.control_hasta), (1, 2, 114, 114));

        // Bea quedó adentro (abre el sobre), Caro en bloqueo; los dos ven a la misma gente.
        for (m, id) in [(&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 125, T0, std::slice::from_ref(&marco), &[hola_bea.clone(), hola_caro.clone(), tarde.clone()]);
        }
        assert_eq!((bea.ver(b).unwrap().en, bea.ver(b).unwrap().recorrido.bloqueo), (1, None));
        assert_eq!(nombres(bea.ver(b).unwrap()), ["bea", "ana"]);
        let s = caro.ver(c).unwrap();
        assert!(s.recorrido.bloqueo.is_some_and(|x| x.n == 1) && s.en == 0);
        assert_eq!(caro.lista_para_enviar(c, T0), Lista::No("key changed: ask for a new invite".into()));
        // El propio mensaje de Caro en el tramo 0 se confirmó (entró antes del cambio).
        assert!(s.historial.iter().filter(|e| e.de == De::Yo).all(|e| e.estado == Estado::Confirmado));
        assert_eq!(s.historial.last().unwrap().clase, Clase::Clave);
        // Los tramos nuevos de Ana y Bea son el mismo.
        let (ta, tb) = (&ana.ver(a).unwrap().recorrido.tramos[1], &bea.ver(b).unwrap().recorrido.tramos[1]);
        assert_eq!((ta.n, ta.secreto[..].to_vec(), ta.cert, ta.desde_bloque), (tb.n, tb.secreto[..].to_vec(), tb.cert, tb.desde_bloque));
        assert_eq!(ta.desde_bloque, 115, "la cabeza de la última pasada al sellar");
    }

    /// "Mudar igual" no deja un cambio en el tramo que cierra. Si después se saca a alguien y se relee
    /// todo, un mensaje viejo suyo de aquel tramo no la vuelve a poner entre las personas.
    #[test]
    fn quitado_no_vuelve_tras_mudar_igual_y_releer() {
        let destino = Lugar { chain_id: 10, direccion: [0x44; 20] };
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        let (mut caro, c) = invitado(&ana, a, 2);
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 110, T0, &[], &[]);
        }
        let hola_bea = carta(&texto(&mut bea, b, "soy bea", T0).1, 111, 0);
        let hola_caro = carta(&texto(&mut caro, c, "soy caro", T0).1, 112, 0);
        pasada(&mut ana, a, 115, T0, &[], &[hola_bea.clone(), hola_caro.clone()]);
        assert_eq!(nombres(ana.ver(a).unwrap()), ["ana", "bea", "caro"]);

        // La mudanza no sale y Ana muda igual.
        let envio = ana.preparar_mudanza(a, destino, 7000, T0).unwrap();
        ana.sellar_envio(&envio, None, T0).unwrap();
        ana.no_salio(&envio, &NoSalio { tx: None, error: "nonce too low".into() });
        ana.mudar_igual(a, T0).unwrap();
        assert_eq!(ana.ver(a).unwrap().en, 1);
        // Caro, que sigue en el tramo 0 (el marco nunca salió), escribe ahí. Ana ya no lee ese tramo.
        pasada(&mut caro, c, 118, T0, &[], &[]);
        let tarde = carta(&texto(&mut caro, c, "sigo en la vieja", T0).1, 119, 0);
        // Bea y Caro pegan la invitación nueva y escriben en el tramo 1.
        let inv = ana.ver(a).unwrap().recorrido.invitacion().unwrap();
        assert_eq!(bea.unir(&inv, "", &NUEVA).unwrap(), Union::Actualizada(b));
        assert_eq!(caro.unir(&inv, "", &NUEVA).unwrap(), Union::Actualizada(c));
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 7010, T0, &[], &[]);
        }
        let bea1 = carta(&texto(&mut bea, b, "bea en la nueva", T0).1, 7011, 0);
        let caro1 = carta(&texto(&mut caro, c, "caro en la nueva", T0).1, 7012, 0);
        pasada(&mut ana, a, 7015, T0, &[], &[bea1.clone(), caro1.clone()]);
        assert_eq!(nombres(ana.ver(a).unwrap()), ["ana", "bea", "caro"]);

        // Ana saca a Caro: cambio de clave sin su wallet, y la lectura lo aplica.
        let envio = ana.preparar_clave(a, Some(dir(2)), T0).unwrap();
        let clave = ana.sellar_envio(&envio, None, T0).unwrap();
        let marco = carta(&clave, 7020, 0);
        pasada(&mut ana, a, 7025, T0, std::slice::from_ref(&marco), &[bea1.clone(), caro1.clone()]);
        pasada(&mut ana, a, 7026, T0, &[], &[]);
        let s = ana.ver(a).unwrap();
        assert_eq!((s.en, s.recorrido.tramos.len()), (2, 3));
        assert_eq!(nombres(s), ["ana", "bea"]);
        assert!(s.plantel(None).iter().all(|l| l.wallet != dir(2)));

        // Ana relee todo: aparece el mensaje viejo de Caro del tramo 0.
        ana.releer(a, None).unwrap();
        for vuelta in 0..6 {
            if ana.ver(a).unwrap().tramo().unwrap().lugar.chain_id == BASE {
                pasada(&mut ana, a, 200, T0 + vuelta, &[], &[hola_bea.clone(), hola_caro.clone(), tarde.clone()]);
            } else {
                pasada(&mut ana, a, 7030, T0 + vuelta, std::slice::from_ref(&marco), &[bea1.clone(), caro1.clone()]);
            }
        }
        let s = ana.ver(a).unwrap();
        assert_eq!(s.en, 2, "terminó de releer");
        // El mensaje viejo quedó antes de la línea de la invitación (lo primero del tramo 1), no al final.
        assert_eq!(resumen(s), [
            (Clase::Texto, 0, "soy bea".to_string()),
            (Clase::Texto, 0, "soy caro".to_string()),
            (Clase::Texto, 0, "sigo en la vieja".to_string()),
            (Clase::Enlace, 1, String::new()),
            (Clase::Texto, 1, "bea en la nueva".to_string()),
            (Clase::Texto, 1, "caro en la nueva".to_string()),
            (Clase::Clave, 1, String::new()),
        ]);
        assert_eq!(nombres(s), ["ana", "bea"], "Caro, sacada, no vuelve");
        assert!(s.plantel(None).iter().all(|l| l.wallet != dir(2)));

        // Y aunque el historial tuviera lo viejo después del cambio de clave, lo de un tramo ya cerrado
        // por una clave no cambia quién está: ni pone ni saca.
        let s = ana.sala(a).unwrap();
        let mut vieja = entrada(0);
        vieja.wallet = Some(dir(2));
        s.historial.push(vieja);
        let mut salida = entrada(0);
        (salida.wallet, salida.salida, salida.tramo) = (Some(dir(1)), true, 1);
        s.historial.push(salida);
        assert_eq!(nombres(s), ["ana", "bea"]);
        // Lo del tramo nuevo sí cuenta.
        let mut nueva = entrada(0);
        (nueva.wallet, nueva.salida, nueva.tramo) = (Some(dir(1)), true, 2);
        s.historial.push(nueva);
        assert_eq!(nombres(s), ["ana"]);
    }

    /// El cuerpo de una mudanza va firmado entero: un miembro que la ve pendiente la puede mandar
    /// antes desde su wallet. Para quien creó la sala es su mudanza igual, y queda confirmada.
    #[test]
    fn mudanza_que_manda_otro() {
        let destino = Lugar { chain_id: 10, direccion: [0x44; 20] };
        let (mut ana, a) = admin();
        let (mut caro, c) = invitado(&ana, a, 2);
        for (m, id) in [(&mut ana, a), (&mut caro, c)] {
            pasada(m, id, 110, T0, &[], &[]);
        }
        let envio = ana.preparar_mudanza(a, destino, 7000, T0).unwrap();
        ana.sellar_envio(&envio, None, T0).unwrap();
        ana.enviado(&envio, "0xaaaa", T0);
        // El marco que se aplicó lo mandó la wallet de Bea (otra marca, otra tx).
        let de_bea = Carta { de: dir(1), datos: vec![0xbe; 176], bloque: 120, indice: 0, tx: "0xbea".into(), hora: T0, prueba: Prueba::Falta };
        let leido = || Control::Mudanza { apodo: "bea".into(), a: destino };
        let s = ana.sala(a).unwrap();
        assert_eq!(evento_control(s, &de_bea, 0, leido(), T0), Some(envio.local));
        assert!(s.intento.is_none());
        let mudanzas: Vec<&Entrada> = s.historial.iter().filter(|e| e.clase == Clase::Mudanza).collect();
        assert_eq!(mudanzas.len(), 1, "no queda una mudanza propia pendiente al lado de la aplicada");
        let e = mudanzas[0];
        assert_eq!((e.de, e.estado, e.error.as_deref(), e.local), (De::Yo, Estado::Confirmado, None, None));
        assert_eq!((e.tx.as_deref(), e.bloque, e.lugar, e.wallet), (Some("0xbea"), Some(120), Some(destino), Some(dir(1))));
        assert!(!s.caducar(None), "nada propio quedó para dar por fallido");
        // Para los demás no es propia, la haya mandado quien la haya mandado (tampoco para quien la mandó).
        let s = caro.sala(c).unwrap();
        let de_caro = Carta { de: dir(2), ..de_bea.clone() };
        assert_eq!(evento_control(s, &de_caro, 0, leido(), T0), None);
        let e = s.historial.last().unwrap();
        assert_eq!((e.de, e.estado, e.clase), (De::Otro, Estado::Recibido, Clase::Mudanza));
    }

    // ───────────── lectura ─────────────

    #[test]
    fn al_dia_solo_control() {
        // La regla, sola.
        assert!(al_dia(true, 500, 500));
        assert!(!al_dia(true, 499, 500), "control corto de la cabeza");
        assert!(!al_dia(false, 500, 500), "no lee el tramo vivo");
        assert_eq!(tope(None, 500, 480), 480);
        assert_eq!(tope(Some(300), 500, 480), 300);
        assert_eq!(tope(Some(700), 500, 480), 500);

        let (mut m, id) = admin();
        assert_eq!(m.lista_para_enviar(id, T0), Lista::Espera);
        assert!(m.sellar_envio(&Envio { id, local: 0, carga: Carga::Salida }, None, T0).is_err_and(|e| e == SIN_SINCRONIZAR));
        // Un control que no llega a la cabeza no alcanza.
        m.red_arriba(BASE, 500, T0);
        let p = m.pedido_control(id, 500).unwrap();
        assert_eq!((p.escaneado, p.hasta, p.vista, p.sin_dueno), (99, 500, None, true));
        assert_eq!(p.dir, m.ver(id).unwrap().recorrido.dir_control(0).unwrap());
        m.aplicar_control(id, &p, Ok(Revision { hasta: 300, firme: 300, huella: None, cartas: vec![], falsas: vec![] }), 500, T0);
        assert_eq!(m.lista_para_enviar(id, T0), Lista::Espera);
        assert!(!m.esta_al_dia(id, T0));
        assert_eq!((m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().control_visto), (300, None));
        // El contenido solo se lee hasta donde llegó el control.
        assert_eq!(m.pedido_contenido(id, 500).unwrap().hasta, 300);
        // Llega a la cabeza: al día.
        let p = m.pedido_control(id, 500).unwrap();
        assert_eq!(p.escaneado, 300);
        m.aplicar_control(id, &p, rev(500, &[]), 500, T0);
        assert_eq!(m.lista_para_enviar(id, T0), Lista::Si);
        assert_eq!(m.ver(id).unwrap().control_visto, Some(0));

        // Un error de contenido, un contenido a medio leer o no saber el saldo propio no cambian nada.
        let p = m.pedido_contenido(id, 500).unwrap();
        let paso = m.aplicar_contenido(id, &p, Err("timeout".into()), 500, T0);
        assert!(paso.fallo && paso.visible);
        assert_eq!(m.error_de(id), Some("timeout"));
        assert_eq!(m.lista_para_enviar(id, T0), Lista::Si);
        m.aplicar_contenido(id, &p, Ok(Revision { hasta: 120, firme: 120, huella: None, cartas: vec![], falsas: vec![] }), 500, T0);
        assert_eq!((m.ver(id).unwrap().escaneado_hasta, m.error_de(id)), (120, None));
        // Los cursores se asignan con lo que dice la revisión (nunca con el máximo).
        let p = m.pedido_contenido(id, 500).unwrap();
        m.aplicar_contenido(id, &p, Ok(Revision { hasta: 110, firme: 110, huella: Some(Huella { saldo: 2, nonce: 0 }), cartas: vec![], falsas: vec![] }), 500, T0);
        assert_eq!((m.ver(id).unwrap().escaneado_hasta, m.ver(id).unwrap().huella_vista), (110, Some(Huella { saldo: 2, nonce: 0 })));
        assert!(m.saldos.is_empty());
        assert_eq!(m.lista_para_enviar(id, T0 + 19), Lista::Si);
        assert!(m.esta_al_dia(id, T0 + 19));
        // A los 20 s sin revisar el control, deja de estarlo.
        assert_eq!(m.lista_para_enviar(id, T0 + 20), Lista::Espera);
        // Un error de control deja a la sala sin contenido en esa pasada y no la pone al día.
        let p = m.pedido_control(id, 510).unwrap();
        let paso = m.aplicar_control(id, &p, Err("no connection".into()), 510, T0 + 30);
        assert!(paso.fallo);
        assert_eq!(m.lista_para_enviar(id, T0 + 30), Lista::Espera);
        assert_eq!(m.error_de(id), Some("no connection"));

        // Lo que no va a salir por más que se espere.
        pasada(&mut m, id, 520, T0 + 40, &[], &[]);
        assert_eq!((m.lista_para_enviar(id, T0 + 40), m.error_de(id)), (Lista::Si, None));
        m.saldos.insert(id, 0);
        assert_eq!(m.lista_para_enviar(id, T0 + 40), Lista::No("no gas in your wallet".into()));
        assert!(m.preparar_envio(id, Carga::Texto("x".into()), None).is_err());
        m.saldos.insert(id, 5);
        assert_eq!(m.lista_para_enviar(99, T0), Lista::No(SIN_SALA.into()));

        // S1 cuenta desde que se pidió la cabeza: una revisión de control que se aplica 15 s después
        // (nodo lento, otras salas antes en la pasada) deja 5 s para sellar, no 20.
        let (mut m, id) = admin();
        m.red_arriba(BASE, 600, T0 + 100);
        let p = m.pedido_control(id, 600).unwrap();
        m.aplicar_control(id, &p, rev(600, &[]), 600, T0 + 115);
        assert_eq!(m.al_dia.get(&id), Some(&(T0 + 100)));
        assert_eq!((m.lista_para_enviar(id, T0 + 119), m.lista_para_enviar(id, T0 + 120)), (Lista::Si, Lista::Espera));
        // Aplicada cuando esa cabeza ya tiene 20 s, no alcanza para sellar.
        m.red_arriba(BASE, 601, T0 + 200);
        let p = m.pedido_control(id, 601).unwrap();
        m.aplicar_control(id, &p, rev(601, &[]), 601, T0 + 221);
        assert_eq!((m.ver(id).unwrap().control_hasta, m.lista_para_enviar(id, T0 + 221)), (601, Lista::Espera));
        // Una cabeza que no es la anotada para esa cadena (o ninguna anotada): no hay desde cuándo contar.
        m.al_dia.clear();
        let p = m.pedido_control(id, 650).unwrap();
        m.aplicar_control(id, &p, rev(650, &[]), 650, T0 + 222);
        assert_eq!((m.ver(id).unwrap().control_hasta, m.al_dia.get(&id)), (650, None));
        m.cabezas.clear();
        m.marcar_al_dia(id, 650, T0 + 222);
        assert_eq!(m.al_dia.get(&id), None);
        m.red_arriba(10, 650, T0 + 222);
        m.marcar_al_dia(id, 650, T0 + 222);
        assert_eq!(m.al_dia.get(&id), None, "la cabeza de otra cadena no cuenta");
        // Nunca queda al día "en el futuro" de quien llama.
        m.red_arriba(BASE, 650, T0 + 230);
        m.marcar_al_dia(id, 650, T0 + 225);
        assert_eq!(m.al_dia.get(&id), Some(&(T0 + 225)));
    }

    #[test]
    fn mensajes_de_punta_a_punta() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);

        // El envío guarda el claro; el marco se sella al salir, con marca y tramo.
        let envio = bea.preparar_envio(b, Carga::Texto("hola".into()), None).unwrap();
        let e = bea.ver(b).unwrap().historial.last().unwrap();
        assert_eq!((e.estado, e.marca.as_deref(), e.local, e.texto.as_str()), (Estado::Enviando, None, Some(envio.local), "hola"));
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        let s = bea.ver(b).unwrap();
        assert_eq!((d.chain_id, d.para, d.de), (BASE, s.lugar().unwrap().direccion, dir(1)));
        assert_eq!(d.clave[..], [1u8; 32]);
        assert_eq!(s.historial.last().unwrap().marca.as_deref(), Some(hex::encode(&d.datos[..8]).as_str()));
        // Quien no es admin anuncia su llave hasta que la cadena la muestra: marco de 176 bytes, no de 112.
        assert_eq!(d.datos.len(), 112, "texto <= 27 entra en 112 aun con la llave");
        bea.enviado(&envio, "0xabc", T0);
        let e = bea.ver(b).unwrap().historial.last().unwrap();
        assert_eq!((e.estado, e.tx.as_deref()), (Estado::Enviado, Some("0xabc")));
        // El recibo solo anota el bloque: confirmar, confirma la lectura.
        bea.recibo(b, envio.local, "0xabc", Some((Some(111), true)));
        let e = bea.ver(b).unwrap().historial.last().unwrap();
        assert_eq!((e.estado, e.bloque), (Estado::Enviado, Some(111)));
        assert_eq!(bea.sin_recibo(), [(b, envio.local, BASE, "0xabc".to_string())]);

        let c1 = carta(&d, 111, 0);
        let paso = pasada(&mut bea, b, 112, T0, &[], std::slice::from_ref(&c1));
        assert_eq!((paso.confirmados.as_slice(), paso.nuevos.len()), ([envio.local].as_slice(), 0));
        let s = bea.ver(b).unwrap();
        let e = s.historial.last().unwrap();
        assert_eq!((e.estado, e.marca.as_deref(), e.local, e.tx.as_deref(), e.bloque), (Estado::Confirmado, None, None, Some(c1.tx.as_str()), Some(111)));
        assert_eq!((s.historial.len(), s.anunciada), (1, Some(0)));
        // Un recibo que llega tarde no la toca.
        bea.recibo(b, envio.local, "0xabc", None);
        assert_eq!(bea.ver(b).unwrap().historial[0].estado, Estado::Confirmado);
        // El siguiente ya no lleva la llave.
        let (_, d2) = texto(&mut bea, b, "x".repeat(40).as_str(), T0);
        assert_eq!(d2.datos.len(), 112);

        // Ana lo recibe, aprende la llave de Bea y avisa.
        let paso = pasada(&mut ana, a, 112, T0, &[], std::slice::from_ref(&c1));
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some("hola".into()) }]);
        let s = ana.ver(a).unwrap();
        let e = &s.historial[0];
        assert_eq!((e.de, e.estado, e.wallet, e.marca.as_deref(), e.hora), (De::Otro, Estado::Recibido, Some(dir(1)), None, T0));
        assert_eq!(s.llaves.iter().map(|l| l.wallet).collect::<Vec<_>>(), [dir(1)]);
        // Leerlo de nuevo no lo repite.
        ana.releer(a, None).unwrap();
        pasada(&mut ana, a, 112, T0, &[], std::slice::from_ref(&c1));
        assert_eq!(ana.ver(a).unwrap().historial.len(), 1);
        // El admin no anuncia llave.
        let (_, da) = texto(&mut ana, a, "buenas", T0);
        let s = ana.ver(a).unwrap();
        assert!(matches!(s.recorrido.leer(0, &da.de, &da.datos, (113, 0)), Hecho::Mensaje { llave: None, .. }));

        // Nota de voz: queda la ficha (no los bytes), la marca se conserva y avisa como "nota de voz".
        let nota = vec![0xabu8; 900];
        let envio = bea.preparar_envio(b, Carga::Audio { codec: 1, ds: 42 }, Some(&nota)).unwrap();
        assert!(bea.sellar_envio(&envio, None, T0).is_err(), "sin los bytes no se sella");
        let d = bea.sellar_envio(&envio, Some(&nota), T0).unwrap();
        let c2 = carta(&d, 114, 0);
        let paso = pasada(&mut ana, a, 115, T0, &[], std::slice::from_ref(&c2));
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Audio, texto: None }]);
        assert_eq!(paso.audios, [AudioLeido { tx: c2.tx.clone(), marca: hex::encode(&c2.datos[..8]), codec: 1, bytes: nota.clone() }]);
        let e = ana.ver(a).unwrap().historial.last().unwrap();
        assert_eq!((e.clase, e.audio, e.texto.as_str()), (Clase::Audio, Some(NotaVoz { codec: 1, ds: 42, bytes: 900 }), ""));
        assert_eq!(e.marca.as_deref(), Some(hex::encode(&c2.datos[..8]).as_str()));
        let paso = pasada(&mut bea, b, 115, T0, &[], std::slice::from_ref(&c2));
        assert_eq!((paso.confirmados, paso.audios.len()), (vec![envio.local], 1));
        let e = bea.ver(b).unwrap().historial.last().unwrap();
        assert!(e.estado == Estado::Confirmado && e.marca.is_some() && e.audio.is_some_and(|v| v.bytes == 900));
        assert!(bea.preparar_envio(b, Carga::Audio { codec: 1, ds: 1 }, None).is_err());
        assert!(bea.preparar_envio(b, Carga::Audio { codec: 1, ds: 1 }, Some(&vec![0; MAX_AUDIO + 1])).is_err());

        // Imagen: lo mismo. Queda la ficha (no los datos), la marca se conserva y avisa como imagen.
        let datos = vec![0xcdu8; 700];
        let carga = Carga::Imagen { formato: 1, ancho: 512, alto: 384 };
        let ficha = Foto { formato: 1, ancho: 512, alto: 384, bytes: 700 };
        let envio = bea.preparar_envio(b, carga.clone(), Some(&datos)).unwrap();
        assert_eq!(bea.sellar_envio(&envio, None, T0).err().as_deref(), Some("image is gone: pick it again"));
        let d = bea.sellar_envio(&envio, Some(&datos), T0).unwrap();
        let c3 = carta(&d, 116, 0);
        let marca = hex::encode(&c3.datos[..8]);
        let paso = pasada(&mut ana, a, 117, T0, &[], std::slice::from_ref(&c3));
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Imagen, texto: None }]);
        let leida = ImagenLeida { tx: c3.tx.clone(), marca: marca.clone(), formato: 1, ancho: 512, alto: 384, datos: datos.clone() };
        assert_eq!((paso.imagenes, paso.audios.len()), (vec![leida.clone()], 0));
        let e = ana.ver(a).unwrap().historial.last().unwrap();
        assert_eq!((e.clase, e.imagen, e.audio, e.texto.as_str(), e.marca.as_deref()), (Clase::Imagen, Some(ficha), None, "", Some(marca.as_str())));
        // Los datos no quedan en lo guardado.
        let guardado = serde_json::to_string(&ana.almacen).unwrap();
        assert!(guardado.contains(r#""f":{"formato":1,"ancho":512,"alto":384,"bytes":700}"#) && !guardado.contains(&"cd".repeat(20)));
        let paso = pasada(&mut bea, b, 117, T0, &[], std::slice::from_ref(&c3));
        assert_eq!((paso.confirmados, paso.imagenes), (vec![envio.local], vec![leida]));
        let e = bea.ver(b).unwrap().historial.last().unwrap();
        assert!(e.estado == Estado::Confirmado && e.marca.as_deref() == Some(marca.as_str()) && e.imagen == Some(ficha));
        // Lo que no entra: vacía, de más de MAX_IMAGEN, o con un lado en 0 o de más de MAX_LADO.
        let rechazo = |m: &mut Modelo, ancho: u16, alto: u16, datos: Option<&[u8]>| m.preparar_envio(b, Carga::Imagen { formato: 1, ancho, alto }, datos).err();
        assert_eq!(rechazo(&mut bea, 8, 8, None).as_deref(), Some("image is empty"));
        assert_eq!(rechazo(&mut bea, 8, 8, Some(&[])).as_deref(), Some("image is empty"));
        assert_eq!(rechazo(&mut bea, 0, 8, Some(&[1])).as_deref(), Some("image is empty"));
        assert_eq!(rechazo(&mut bea, 8, 0, Some(&[1])).as_deref(), Some("image is empty"));
        assert_eq!(rechazo(&mut bea, 8, 8, Some(&vec![0; MAX_IMAGEN + 1])).as_deref(), Some("image is too large"));
        assert_eq!(rechazo(&mut bea, MAX_LADO + 1, 8, Some(&[1])).as_deref(), Some("image is too large"));
        assert_eq!(rechazo(&mut bea, 8, MAX_LADO + 1, Some(&[1])).as_deref(), Some("image is too large"));
        assert_eq!(rechazo(&mut bea, MAX_LADO, MAX_LADO, Some(&vec![0; MAX_IMAGEN])), None);
        bea.sala(b).unwrap().historial.pop();
        assert!(bea.preparar_envio(b, Carga::Texto("x".repeat(MAX_TEXTO5 + 1)), None).is_err());

        // El aviso de salida no deja entrada propia, y a los demás no les avisa: es una línea de evento.
        let envio = bea.preparar_envio(b, Carga::Salida, None).unwrap();
        let largo = bea.ver(b).unwrap().historial.len();
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        assert_eq!(bea.ver(b).unwrap().historial.len(), largo);
        let paso = pasada(&mut ana, a, 120, T0, &[], &[carta(&d, 118, 0)]);
        assert!(paso.nuevos.is_empty());
        assert!(ana.ver(a).unwrap().historial.last().unwrap().salida);
        assert_eq!(nombres(ana.ver(a).unwrap()), ["ana"]);

        // Basura en la dirección de la sala no deja nada ni cambia nada más que el cursor.
        let antes = ana.ver(a).unwrap().historial.len();
        let basura = Carta { de: [9; 20], datos: vec![7; 150], bloque: 121, indice: 0, tx: "0xff".into(), hora: 0, prueba: Prueba::Falta };
        pasada(&mut ana, a, 122, T0, std::slice::from_ref(&basura), std::slice::from_ref(&basura));
        assert_eq!((ana.ver(a).unwrap().historial.len(), ana.ver(a).unwrap().escaneado_hasta), (antes, 122));
    }

    /// La carta de un marco con un hash de verdad: 32 bytes `x` (los de `carta` empiezan todos igual).
    fn carta_tx(d: &Despacho, bloque: u64, x: u8) -> Carta {
        Carta { tx: format!("0x{}", hex::encode([x; 32])), ..carta(d, bloque, 0) }
    }

    #[test]
    fn responder_de_punta_a_punta() {
        // La referencia: los primeros 16 bytes del hash, en hex. Solo de un hash entero y en minúscula.
        let hash = |x: &str| format!("0x{}", x.repeat(32));
        assert_eq!(referencia_de(&hash("ab")), Some("ab".repeat(16).as_str()));
        assert_eq!(referencia_de(&format!("0x{}{}", "01".repeat(16), "ff".repeat(16))), Some("01".repeat(16).as_str()));
        for mala in [String::new(), "0x".into(), "0xabc".into(), "ab".repeat(32), hash("AB"), hash("zz"), format!("0x{}", "ab".repeat(33)), format!("0x{}", "ñ".repeat(32))] {
            assert_eq!(referencia_de(&mala), None, "{mala}");
        }
        assert_eq!(referencia_cruda(&"ab".repeat(16)), Some([0xab; 16]));
        assert!(["", "ab", &"ab".repeat(15), &"ab".repeat(17), &"zz".repeat(16)].iter().all(|r| referencia_cruda(r).is_none()));

        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        let lee = |m: &Modelo, id: u64, d: &Despacho| match m.ver(id).unwrap().recorrido.leer(0, &d.de, &d.datos, (150, 0)) {
            Hecho::Mensaje { responde, .. } => responde,
            Hecho::Nada => panic!("no se lee"),
        };
        let ultima = |m: &Modelo, id: u64| m.ver(id).unwrap().historial.last().unwrap().clone();

        // Ana pregunta; a un mensaje que todavía no está en la cadena no se le responde.
        let (envio, d1) = texto(&mut ana, a, "vamos?", T0);
        let (c1, r1) = (carta_tx(&d1, 111, 0x11), "11".repeat(16));
        ana.enviado(&envio, &c1.tx, T0);
        assert!(!ultima(&ana, a).respondible());
        assert_eq!(ana.preparar_respuesta(a, Carga::Texto("yo misma".into()), None, Some(&c1.tx)).err().as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(ana.ver(a).unwrap().historial.len(), 1, "lo rechazado no deja entrada");
        pasada(&mut ana, a, 112, T0, &[], std::slice::from_ref(&c1));
        pasada(&mut bea, b, 112, T0, &[], std::slice::from_ref(&c1));
        assert!(ultima(&ana, a).respondible() && ultima(&bea, b).respondible());
        assert_eq!(ultima(&bea, b).referencia(), Some(r1.as_str()));

        // Bea le responde: la referencia queda en su entrada y va en el marco. El envío es el de siempre.
        let envio = bea.preparar_respuesta(b, Carga::Texto("dale".into()), None, Some(&c1.tx)).unwrap();
        assert_eq!(envio.carga, Carga::Texto("dale".into()));
        let e = ultima(&bea, b);
        assert_eq!((e.texto.as_str(), e.responde.as_deref(), e.estado), ("dale", Some(r1.as_str()), Estado::Enviando));
        let d2 = bea.sellar_envio(&envio, None, T0).unwrap();
        assert_eq!(lee(&ana, a, &d2), Some([0x11; 16]));
        // Lleva la llave (bea todavía no la anunció) y la respuesta: un texto de hasta 11 bytes entra en
        // 112 (el nombre ya no viaja: no ocupa más que su byte de largo); con más, 176.
        assert_eq!(d2.datos.len(), 112);
        let justa = bea.preparar_respuesta(b, Carga::Texto("dale, voy!!".into()), None, Some(&c1.tx)).unwrap();
        assert_eq!(bea.sellar_envio(&justa, None, T0).unwrap().datos.len(), 112);
        bea.sala(b).unwrap().historial.pop();
        let larga = bea.preparar_respuesta(b, Carga::Texto("dale, voy ya".into()), None, Some(&c1.tx)).unwrap();
        assert_eq!(bea.sellar_envio(&larga, None, T0).unwrap().datos.len(), 176);
        bea.sala(b).unwrap().historial.pop();
        let (c2, r2) = (carta_tx(&d2, 113, 0x22), "22".repeat(16));
        // Ana la recibe con su referencia, y la referencia encuentra el original en su historial.
        let paso = pasada(&mut ana, a, 114, T0, &[], std::slice::from_ref(&c2));
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some("dale".into()) }]);
        let s = ana.ver(a).unwrap();
        let e = s.historial.last().unwrap();
        assert_eq!((e.texto.as_str(), e.responde.as_deref(), e.estado), ("dale", Some(r1.as_str()), Estado::Recibido));
        assert_eq!(s.respondido(&r1).map(|o| (o.texto.as_str(), o.de)), Some(("vamos?", De::Yo)));
        assert_eq!(s.respondido(&r2).map(|o| o.texto.as_str()), Some("dale"));
        assert!(s.respondido(&"33".repeat(16)).is_none() && s.respondido("").is_none());
        let todos = s.respondidos();
        assert_eq!((todos.len(), todos.get(r1.as_str()).map(|o| o.texto.as_str())), (1, Some("vamos?")));
        // Bea la confirma: la referencia sigue ahí. Y queda guardada, bajo `p`.
        let paso = pasada(&mut bea, b, 114, T0, &[], std::slice::from_ref(&c2));
        assert_eq!(paso.confirmados, [envio.local]);
        let e = ultima(&bea, b);
        assert_eq!((e.estado, e.responde.as_deref(), e.tx.as_deref()), (Estado::Confirmado, Some(r1.as_str()), Some(c2.tx.as_str())));
        let guardado = serde_json::to_string(&bea.almacen).unwrap();
        assert_eq!(guardado.matches(&format!(r#""p":"{r1}""#)).count(), 1);
        let vuelta: Almacen = serde_json::from_str(&guardado).unwrap();
        assert_eq!(vuelta.salas[0].historial.last().unwrap().responde.as_deref(), Some(r1.as_str()));
        assert_eq!(vuelta.salas[0].respondido(&r1).map(|o| o.texto.as_str()), Some("vamos?"));
        // La siguiente ya no lleva la llave: un texto de hasta 43 bytes entra en 112.
        let envio = bea.preparar_respuesta(b, Carga::Texto("x".repeat(40)), None, Some(&c1.tx)).unwrap();
        assert_eq!(bea.sellar_envio(&envio, None, T0).unwrap().datos.len(), 112);
        bea.sala(b).unwrap().historial.pop();

        // Con una nota de voz (ana, a la respuesta de bea) y con una imagen (bea, a la nota).
        let nota = vec![0xabu8; 900];
        let envio = ana.preparar_respuesta(a, Carga::Audio { codec: 1, ds: 42 }, Some(&nota), Some(&c2.tx)).unwrap();
        let d3 = ana.sellar_envio(&envio, Some(&nota), T0).unwrap();
        assert_eq!(lee(&bea, b, &d3), Some([0x22; 16]));
        let (c3, r3) = (carta_tx(&d3, 115, 0x33), "33".repeat(16));
        let paso = pasada(&mut bea, b, 116, T0, &[], std::slice::from_ref(&c3));
        assert_eq!((paso.nuevos.len(), paso.audios.len()), (1, 1));
        let e = ultima(&bea, b);
        assert_eq!((e.clase, e.responde.as_deref(), e.audio.map(|v| v.ds)), (Clase::Audio, Some(r2.as_str()), Some(42)));
        pasada(&mut ana, a, 116, T0, &[], std::slice::from_ref(&c3));
        assert_eq!(ultima(&ana, a).responde.as_deref(), Some(r2.as_str()));
        let datos = vec![0xcdu8; 700];
        let envio = bea.preparar_respuesta(b, Carga::Imagen { formato: 1, ancho: 512, alto: 384 }, Some(&datos), Some(&c3.tx)).unwrap();
        let d4 = bea.sellar_envio(&envio, Some(&datos), T0).unwrap();
        assert_eq!(lee(&ana, a, &d4), Some([0x33; 16]));
        let c4 = carta_tx(&d4, 117, 0x44);
        let paso = pasada(&mut ana, a, 118, T0, &[], std::slice::from_ref(&c4));
        assert_eq!((paso.nuevos.len(), paso.imagenes.len()), (1, 1));
        let s = ana.ver(a).unwrap();
        let e = s.historial.last().unwrap();
        assert_eq!((e.clase, e.responde.as_deref()), (Clase::Imagen, Some(r3.as_str())));
        assert_eq!(s.respondido(&r3).map(|o| o.clase), Some(Clase::Audio));
        assert_eq!(s.respondidos().len(), 3);
        pasada(&mut bea, b, 118, T0, &[], std::slice::from_ref(&c4));

        // A lo que no está, a lo que no es un mensaje y con lo que no es un mensaje, no se responde.
        let largo = bea.ver(b).unwrap().historial.len();
        let no = |m: &mut Modelo, id: u64, carga: Carga, tx: &str| m.preparar_respuesta(id, carga, None, Some(tx)).err();
        assert_eq!(no(&mut bea, b, Carga::Texto("x".into()), &hash("99")).as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(no(&mut bea, b, Carga::Texto("x".into()), "0xabc").as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(no(&mut bea, b, Carga::Texto("x".into()), "").as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(no(&mut bea, b, Carga::Salida, &c1.tx).as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(no(&mut bea, 99, Carga::Texto("x".into()), &c1.tx).as_deref(), Some(SIN_SALA));
        // Los límites de siempre valen igual.
        assert_eq!(no(&mut bea, b, Carga::Texto(String::new()), &c1.tx).as_deref(), Some("empty message"));
        assert_eq!(bea.ver(b).unwrap().historial.len(), largo);
        // Un aviso de salida (una línea de evento) no se responde, aunque tenga su tx.
        let salida = ana.preparar_envio(a, Carga::Salida, None).unwrap();
        let c5 = carta_tx(&ana.sellar_envio(&salida, None, T0).unwrap(), 119, 0x55);
        pasada(&mut bea, b, 120, T0, &[], std::slice::from_ref(&c5));
        assert!(ultima(&bea, b).salida && !ultima(&bea, b).respondible());
        assert_eq!(no(&mut bea, b, Carga::Texto("x".into()), &c5.tx).as_deref(), Some(SIN_ORIGINAL));
        assert!(bea.ver(b).unwrap().respondido(&"55".repeat(16)).is_none());

        // Reenviar una respuesta que falló conserva la referencia: antes de sellarse y después de salir.
        let envio = bea.preparar_respuesta(b, Carga::Texto("otra vez".into()), None, Some(&c1.tx)).unwrap();
        bea.fallar(&envio, SIN_SINCRONIZAR);
        let Reintento::Encolar(de_nuevo) = bea.reintentar(b, envio.local) else { panic!() };
        assert_eq!(de_nuevo, envio);
        assert_eq!(ultima(&bea, b).responde.as_deref(), Some(r1.as_str()));
        let d = bea.sellar_envio(&de_nuevo, None, T0).unwrap();
        assert_eq!(lee(&ana, a, &d), Some([0x11; 16]));
        bea.enviado(&de_nuevo, &hash("66"), T0);
        bea.recibo(b, envio.local, &hash("66"), Some((Some(121), false)));
        assert_eq!(ultima(&bea, b).error.as_deref(), Some(REVIRTIO));
        let Reintento::Encolar(otra) = bea.reintentar(b, envio.local) else { panic!() };
        let d6 = bea.sellar_envio(&otra, None, T0).unwrap();
        assert_eq!(lee(&ana, a, &d6), Some([0x11; 16]));
        // Una referencia guardada que no se puede leer no sale como un mensaje suelto.
        bea.sala(b).unwrap().historial.last_mut().unwrap().responde = Some("no es hex".into());
        assert_eq!(bea.sellar_envio(&otra, None, T0).err().as_deref(), Some(SIN_ORIGINAL));
        bea.sala(b).unwrap().historial.last_mut().unwrap().responde = Some(r1.clone());

        // Quien no tiene el original (entró después, o no leyó esa parte) recibe la respuesta igual:
        // guarda la referencia y no encuentra a qué apunta.
        let (mut cata, c) = invitado(&ana, a, 2);
        pasada(&mut cata, c, 110, T0, &[], &[]);
        pasada(&mut cata, c, 125, T0, &[], &[c2.clone(), c3.clone()]);
        let s = cata.ver(c).unwrap();
        assert_eq!(s.historial.iter().map(|e| e.responde.as_deref()).collect::<Vec<_>>(), [Some(r1.as_str()), Some(r2.as_str())]);
        assert!(s.respondido(&r1).is_none());
        assert_eq!(s.respondido(&r2).map(|o| o.texto.as_str()), Some("dale"));
        assert_eq!(s.respondidos().keys().copied().collect::<Vec<_>>(), [r2.as_str()]);
        // Cuando lo lee (releyendo todo), aparece.
        cata.releer(c, None).unwrap();
        pasada(&mut cata, c, 126, T0, &[], &[c1.clone(), c2.clone(), c3.clone()]);
        let s = cata.ver(c).unwrap();
        assert_eq!(s.respondido(&r1).map(|o| (o.texto.as_str(), o.de)), Some(("vamos?", De::Otro)));
        assert_eq!(s.respondidos().len(), 2);

        // Sin ninguna respuesta en el historial, no hay nada que buscar.
        let (mut sola, id) = admin();
        pasada(&mut sola, id, 150, T0, &[], &[]);
        let (_, d) = texto(&mut sola, id, "hola", T0);
        pasada(&mut sola, id, 152, T0, &[], &[carta_tx(&d, 151, 0x77)]);
        assert!(sola.ver(id).unwrap().respondidos().is_empty());
        assert_eq!(lee(&sola, id, &d), None);
    }

    /// Un texto largo y con renglones: una transacción, y llega entero.
    #[test]
    fn texto_largo_y_con_renglones() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        // 12 000 bytes en renglones, con marcas: se guarda y se sella tal cual.
        let largo: String = (0..400).map(|i| format!("renglón {i:03} con **marcas** y _más_\n")).collect::<String>();
        let largo = format!("{}fin", &largo[..12_000 - 3]);
        assert_eq!((largo.len(), largo.matches('\n').count()), (12_000, 324));
        let envio = bea.preparar_envio(b, Carga::Texto(largo.clone()), None).unwrap();
        assert_eq!(bea.ver(b).unwrap().historial.last().unwrap().texto, largo);
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        // Un marco solo (con la llave: bea todavía no la anunció), comprimido: menos de la mitad de lo que
        // mediría tal cual, y lo que dice `largo_de_texto`.
        assert!(d.datos.len() * 2 < 48 + phunes_nucleo::sala5::largo_relleno(1 + 32 + 1 + 3 + 12_000), "{}", d.datos.len());
        assert_eq!(d.datos.len(), phunes_nucleo::sala5::largo_de_texto(&largo, true, false));
        let paso = pasada(&mut ana, a, 120, T0, &[], &[carta(&d, 111, 0)]);
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some(largo.clone()) }]);
        let e = ana.ver(a).unwrap().historial.last().unwrap().clone();
        assert_eq!((e.clase, e.estado, e.texto.as_str()), (Clase::Texto, Estado::Recibido, largo.as_str()));
        assert!(e.respondible());
        // Guardado y vuelto a abrir, sigue entero.
        let vuelta: Entrada = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(vuelta.texto, largo);

        // El tope: 16 000 bytes justos entran; uno más, no (y no deja nada en el historial).
        let justo = "ñ".repeat(MAX_TEXTO5 / 2);
        let envio = bea.preparar_envio(b, Carga::Texto(justo.clone()), None).unwrap();
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        pasada(&mut ana, a, 130, T0, &[], &[carta(&d, 121, 0)]);
        assert_eq!(ana.ver(a).unwrap().historial.last().unwrap().texto, justo);
        let antes = bea.ver(b).unwrap().historial.len();
        assert_eq!(bea.preparar_envio(b, Carga::Texto(format!("{justo}x")), None).err().as_deref(), Some("message is too long"));
        assert_eq!(bea.preparar_envio(b, Carga::Texto(String::new()), None).err().as_deref(), Some("empty message"));
        assert_eq!(bea.ver(b).unwrap().historial.len(), antes);
        // Con respuesta, lo mismo.
        let tx = ana.ver(a).unwrap().historial.last().unwrap().tx.clone().unwrap();
        assert_eq!(ana.preparar_respuesta(a, Carga::Texto(format!("{justo}x")), None, Some(&tx)).err().as_deref(), Some("message is too long"));
        let envio = ana.preparar_respuesta(a, Carga::Texto(justo.clone()), None, Some(&tx)).unwrap();
        let d = ana.sellar_envio(&envio, None, T0).unwrap();
        assert!(d.datos.len() <= phunes_nucleo::sala5::MAX_DATOS);
    }

    #[test]
    fn cuando_suena_un_zumbido() {
        let suena = |hora, bloque, ahora, cabeza| zumbido_suena(hora, bloque, ahora, cabeza, false, false);
        // Con la hora del bloque: hasta 120 s después. A cuántos bloques está de la cabeza no importa.
        assert!(suena(T0, 5, T0, 5) && suena(T0, 5, T0 + 1, 9_000) && suena(T0, 5, T0 + ZUMBIDO_SEGUNDOS, 5));
        assert!(!suena(T0, 5, T0 + ZUMBIDO_SEGUNDOS + 1, 5) && !suena(T0, 5, T0 + 3_600, 5) && !suena(1, 5, T0, 5));
        // El reloj de acá un poco atrasado respecto del de la cadena: es de ahora.
        assert!(suena(T0 + 30, 5, T0, 5));
        // Sin la hora: solo si su bloque está a lo sumo a 20 de la cabeza (el reloj no dice nada).
        assert!(suena(0, 100, T0, 100) && suena(0, 100, T0, 100 + ZUMBIDO_BLOQUES) && suena(0, 100, 0, 110));
        assert!(!suena(0, 100, T0, 101 + ZUMBIDO_BLOQUES) && !suena(0, 100, T0, 9_000) && !suena(0, 0, T0, u64::MAX));
        // (Una cabeza que quedó atrás del bloque: está en la punta.)
        assert!(suena(0, 100, T0, 90));
        // Nunca uno propio, ni en una sala que se está leyendo de nuevo después de restaurarla.
        for (hora, bloque) in [(T0, 5), (0, 5)] {
            assert!(zumbido_suena(hora, bloque, T0, 5, false, false));
            assert!(!zumbido_suena(hora, bloque, T0, 5, true, false));
            assert!(!zumbido_suena(hora, bloque, T0, 5, false, true));
            assert!(!zumbido_suena(hora, bloque, T0, 5, true, true));
        }
    }

    #[test]
    fn acuse_de_punta_a_punta() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        let (mut caro, c) = invitado(&ana, a, 2);
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 110, T0, &[], &[]);
        }
        // Ana manda dos mensajes; todos los leen.
        let c1 = carta_tx(&texto(&mut ana, a, "hola", T0).1, 111, 0x11);
        let c2 = carta_tx(&texto(&mut ana, a, "venís?", T0).1, 112, 0x12);
        let (r1, r2) = ("11".repeat(16), "12".repeat(16));
        let todas = vec![c1.clone(), c2.clone()];
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 112, T0, &[], &todas);
        }
        bea.sala(b).unwrap().no_leidos = 0;
        let antes = |m: &Modelo, id: u64| (resumen(m.ver(id).unwrap()), m.ver(id).unwrap().no_leidos, m.ver(id).unwrap().ultima_actividad());
        let (de_ana, de_bea) = (antes(&ana, a), antes(&bea, b));
        let s = bea.ver(b).unwrap();
        assert!(s.historial.iter().all(Entrada::acusable));
        assert_eq!((bea.leido_hasta(b), s.posicion(&r2)), (None, Some(1)));
        // Lo que no está en el historial, o no es un hash, no se marca.
        assert_eq!(bea.preparar_acuse(b, &format!("0x{}", "99".repeat(32))).err().as_deref(), Some(NO_ACUSABLE));
        assert_eq!(bea.preparar_acuse(b, "0xabc").err().as_deref(), Some(NO_ACUSABLE));

        // Bea marca el primero: no deja entrada y cuenta como saliendo. El mismo, otra vez, ya está.
        let envio = bea.preparar_acuse(b, &c1.tx).unwrap();
        assert_eq!(envio.carga, Carga::Acuse(r1.clone()));
        assert_eq!((antes(&bea, b), bea.leido_hasta(b)), (de_bea.clone(), Some(0)));
        assert_eq!(bea.preparar_acuse(b, &c1.tx).err().as_deref(), Some(YA_ACUSADO));
        // Si no sale, deja de contar y se puede marcar de nuevo.
        bea.fallar(&envio, "node says no");
        assert_eq!((antes(&bea, b), bea.leido_hasta(b)), (de_bea.clone(), None));
        bea.preparar_acuse(b, &c1.tx).unwrap();
        // Marcar uno posterior reemplaza al que estaba saliendo; que falle el viejo no lo suelta.
        let envio = bea.preparar_acuse(b, &c2.tx).unwrap();
        assert_eq!(bea.leido_hasta(b), Some(1));
        bea.fallar(&Envio { carga: Carga::Acuse(r1.clone()), ..envio.clone() }, "node says no");
        assert_eq!(bea.leido_hasta(b), Some(1));
        // Sellado: el marco más chico, a la sala, con la llave (Bea todavía no la anunció) y sin respuesta.
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        let s = bea.ver(b).unwrap();
        assert_eq!((d.chain_id, d.para, d.de, d.datos.len()), (BASE, s.lugar().unwrap().direccion, dir(1), 112));
        assert!(matches!(
            s.recorrido.leer(0, &d.de, &d.datos, (113, 0)),
            Hecho::Mensaje { cuerpo: Cuerpo::Acuse(r), llave: Some(_), responde: None, .. } if r == [0x12; 16]
        ));
        bea.enviado(&envio, "0xabc", T0);
        bea.recibo(b, envio.local, "0xabc", Some((Some(113), true)));
        assert!(bea.sin_recibo().is_empty());
        assert_eq!(antes(&bea, b), de_bea);

        // Ana lo lee: Bea leyó sus dos mensajes. No es un mensaje: ni entrada, ni no leídos, ni aviso, ni
        // cambia la lista de salas. La llave de Bea sí se aprende.
        let k2 = carta_tx(&d, 113, 0x21);
        let paso = pasada(&mut ana, a, 113, T0 + 5, &[], std::slice::from_ref(&k2));
        assert!(paso.nuevos.is_empty() && paso.zumbidos.is_empty() && paso.confirmados.is_empty());
        assert_eq!(antes(&ana, a), de_ana);
        let s = ana.ver(a).unwrap();
        assert_eq!(s.acuses, [Acuse { wallet: dir(1), referencia: r2.clone() }]);
        assert_eq!(s.leida_por(), [vec![dir(1)], vec![dir(1)]]);
        assert_eq!(s.llaves.iter().map(|l| l.wallet).collect::<Vec<_>>(), [dir(1)]);
        // A Bea le queda como suyo: ya no está saliendo, está leído de la cadena (y la cadena mostró su llave).
        pasada(&mut bea, b, 113, T0 + 5, &[], std::slice::from_ref(&k2));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.leido_hasta(&dir(1)), bea.leido_hasta(b), s.anunciada), (Some(1), Some(1), Some(0)));
        assert!(s.leida_por().iter().all(Vec::is_empty), "lo ajeno no muestra quién lo leyó");
        assert_eq!(antes(&bea, b), de_bea);

        // Bea contesta; a lo propio no se lo marca, y lo de Bea no figura como leído por nadie.
        let c3 = carta_tx(&texto(&mut bea, b, "voy", T0).1, 114, 0x13);
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 114, T0, &[], std::slice::from_ref(&c3));
        }
        assert_eq!(bea.preparar_acuse(b, &c3.tx).err().as_deref(), Some(NO_ACUSABLE));
        assert_eq!(ana.ver(a).unwrap().leida_por(), [vec![dir(1)], vec![dir(1)], vec![]]);

        // Caro marca solo el primero de Ana: en grupo, cada mensaje dice quiénes lo leyeron.
        let envio = caro.preparar_acuse(c, &c1.tx).unwrap();
        let k3 = carta_tx(&caro.sellar_envio(&envio, None, T0).unwrap(), 115, 0x22);
        pasada(&mut ana, a, 115, T0, &[], std::slice::from_ref(&k3));
        assert_eq!(ana.ver(a).unwrap().leida_por(), [vec![dir(1), dir(2)], vec![dir(1)], vec![]]);
        // Uno anterior al último de esa wallet no desmarca nada; uno de un mensaje que no está, tampoco.
        let viejo = |m: &Modelo, id: u64, r: [u8; 16]| {
            let s = m.ver(id).unwrap();
            let yo = Wallet { clave: s.mi_clave.clone(), direccion: s.mi_wallet };
            Carta { de: s.mi_wallet, datos: s.recorrido.sellar(&yo, "", &Cuerpo::Acuse(r), false, None).unwrap().datos, ..carta_tx(&d, 116, 0x23) }
        };
        let (k4, k5) = (viejo(&bea, b, [0x11; 16]), Carta { bloque: 117, tx: format!("0x{}", "24".repeat(32)), ..viejo(&bea, b, [0x99; 16]) });
        let antes_ana = ana.ver(a).unwrap().acuses.clone();
        pasada(&mut ana, a, 117, T0, &[], &[k4.clone(), k5.clone()]);
        assert_eq!(ana.ver(a).unwrap().acuses, antes_ana);
        assert_eq!(ana.ver(a).unwrap().leida_por(), [vec![dir(1), dir(2)], vec![dir(1)], vec![]]);

        // Leer todo de nuevo deja lo mismo, y queda guardado (una sala sin acuses no lleva el campo).
        ana.releer(a, None).unwrap();
        pasada(&mut ana, a, 117, T0, &[], &[c1.clone(), c2.clone(), k2, c3, k3, k4, k5]);
        let s = ana.ver(a).unwrap();
        assert_eq!(s.acuses, antes_ana);
        let guardada: SalaLocal = serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap();
        assert_eq!(guardada.acuses, antes_ana);
        let (otra, o) = admin();
        assert!(!serde_json::to_string(otra.ver(o).unwrap()).unwrap().contains("acuses"));

        // Los mismos rechazos que cualquier envío.
        bea.saldos.insert(b, 0);
        assert_eq!(bea.preparar_acuse(b, &c2.tx).err().as_deref(), Some("no gas in your wallet"));
    }

    #[test]
    fn zumbido_de_punta_a_punta() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        let hola = carta(&texto(&mut ana, a, "hola", T0).1, 111, 0);
        pasada(&mut ana, a, 111, T0, &[], std::slice::from_ref(&hola));
        pasada(&mut bea, b, 111, T0, &[], std::slice::from_ref(&hola));
        bea.sala(b).unwrap().no_leidos = 0;
        let antes = |m: &Modelo, id: u64| (resumen(m.ver(id).unwrap()), m.ver(id).unwrap().no_leidos, m.ver(id).unwrap().ultima_actividad());
        let (de_ana, de_bea) = (antes(&ana, a), antes(&bea, b));

        // Mandarlo no deja entrada: ni al ponerlo en cola, ni al sellarlo, ni al salir, ni si falla.
        let envio = bea.preparar_envio(b, Carga::Zumbido, None).unwrap();
        assert_eq!(antes(&bea, b), de_bea);
        let d = bea.sellar_envio(&envio, None, T0).unwrap();
        let s = bea.ver(b).unwrap();
        assert_eq!((d.chain_id, d.para, d.de, d.datos.len()), (BASE, s.lugar().unwrap().direccion, dir(1), 112));
        // Es un marco de zumbido, sin respuesta; como Bea todavía no anunció su llave, la lleva.
        assert!(matches!(
            s.recorrido.leer(0, &d.de, &d.datos, (112, 0)),
            Hecho::Mensaje { cuerpo: Cuerpo::Zumbido, llave: Some(_), responde: None, .. }
        ));
        bea.enviado(&envio, "0xabc", T0);
        bea.recibo(b, envio.local, "0xabc", Some((Some(112), true)));
        bea.fallar(&envio, "node says no");
        assert!(!bea.no_salio(&envio, &NoSalio { error: "node says no".into(), tx: None }) || antes(&bea, b) == de_bea);
        assert_eq!(antes(&bea, b), de_bea);
        assert!(bea.sin_recibo().is_empty());
        assert_eq!(bea.reintentar(b, envio.local), Reintento::Nada);
        // No responde a nada, aunque se le pase a qué.
        assert_eq!(bea.preparar_respuesta(b, Carga::Zumbido, None, Some(&hola.tx)).err().as_deref(), Some(SIN_ORIGINAL));
        // Los mismos rechazos que cualquier envío.
        bea.saldos.insert(b, 0);
        assert_eq!(bea.preparar_envio(b, Carga::Zumbido, None).err().as_deref(), Some("no gas in your wallet"));
        bea.saldos.remove(&b);

        // Ana lo lee enseguida: hay que hacerlo notar. No es un mensaje: ni entrada, ni no leídos, ni aviso
        // de mensaje nuevo, ni cambia lo que muestra la lista de salas. La llave de Bea sí se aprende.
        let z = carta(&d, 112, 0);
        let paso = pasada(&mut ana, a, 113, T0 + 5, &[], std::slice::from_ref(&z));
        assert_eq!(paso.zumbidos, [Zumbido { de: dir(1), hora: T0, bloque: 112, tx: z.tx.clone() }]);
        assert!(paso.nuevos.is_empty() && paso.confirmados.is_empty() && paso.audios.is_empty() && paso.imagenes.is_empty());
        assert_eq!(antes(&ana, a), de_ana);
        assert_eq!(ana.ver(a).unwrap().llaves.iter().map(|l| l.wallet).collect::<Vec<_>>(), [dir(1)]);
        // A Bea no le suena el suyo; la cadena ya mostró su llave.
        let paso = pasada(&mut bea, b, 113, T0 + 5, &[], std::slice::from_ref(&z));
        assert!(paso.zumbidos.is_empty() && paso.confirmados.is_empty() && paso.nuevos.is_empty());
        assert_eq!((antes(&bea, b), bea.ver(b).unwrap().anunciada), (de_bea.clone(), Some(0)));
        // El siguiente ya no lleva la llave.
        let envio = bea.preparar_envio(b, Carga::Zumbido, None).unwrap();
        let d2 = bea.sellar_envio(&envio, None, T0).unwrap();
        assert!(matches!(bea.ver(b).unwrap().recorrido.leer(0, &d2.de, &d2.datos, (114, 0)), Hecho::Mensaje { cuerpo: Cuerpo::Zumbido, llave: None, .. }));

        // Leer de nuevo enseguida no lo repite, ni desde un bloque ni entero.
        ana.releer(a, Some(100)).unwrap();
        assert!(pasada(&mut ana, a, 113, T0 + 6, &[], &[hola.clone(), z.clone()]).zumbidos.is_empty());
        ana.releer(a, None).unwrap();
        assert!(pasada(&mut ana, a, 113, T0 + 7, &[], &[hola.clone(), z.clone()]).zumbidos.is_empty());
        assert_eq!(antes(&ana, a), de_ana);

        // Quien lo lee tarde (se puso al día después, o entró después): a los 120 s todavía, a los 121 ya no.
        let lee = |b: u8, ahora: u64, cartas: &[Carta], cabeza: u64| {
            let (mut m, id) = invitado(&ana, a, b);
            let paso = pasada(&mut m, id, cabeza, ahora, &[], cartas);
            assert!(paso.nuevos.iter().all(|n| n.texto.as_deref() == Some("hola")));
            assert_eq!((m.ver(id).unwrap().historial.iter().filter(|e| e.texto != "hola").count(), m.ver(id).unwrap().no_leidos), (0, 0));
            paso.zumbidos.len()
        };
        let cartas = [hola.clone(), z.clone()];
        assert_eq!((lee(2, T0 + 120, &cartas, 113), lee(3, T0 + 121, &cartas, 113), lee(4, T0 + 86_400, &cartas, 50_000)), (1, 0, 0));
        // Sin la hora del bloque: solo cerca de la cabeza.
        let sin_hora = [Carta { hora: 0, ..z.clone() }];
        assert_eq!((lee(2, T0 + 86_400, &sin_hora, 113), lee(3, T0, &sin_hora, 132), lee(4, T0, &sin_hora, 133)), (1, 1, 0));
        // Varios en una pasada: cada uno una vez (dos marcos, dos tx); el mismo dos veces, una.
        let z2 = carta(&d2, 113, 0);
        assert_eq!(lee(2, T0 + 9, &[z.clone(), z2.clone(), z2.clone()], 113), 2);

        // Una sala que se está leyendo de nuevo después de restaurarla: nada, por nuevo que sea.
        let (mut cata, c) = invitado(&ana, a, 2);
        cata.sala(c).unwrap().restaurando = true;
        let paso = pasada(&mut cata, c, 113, T0 + 5, &[], &cartas);
        assert!(paso.zumbidos.is_empty() && paso.nuevos.is_empty());
        assert!(!cata.ver(c).unwrap().restaurando, "ya llegó a la cabeza");
        // …y lo que llega después de terminar, sí.
        assert_eq!(pasada(&mut cata, c, 114, T0 + 9, &[], std::slice::from_ref(&Carta { bloque: 114, ..z2.clone() })).zumbidos.len(), 1);

        // De otra wallet mía (la tengo en la lista, aunque en esta sala uso otra): no suena.
        let (mut dani, d_) = invitado(&ana, a, 3);
        con_wallet(&mut dani, 1);
        assert!(pasada(&mut dani, d_, 113, T0 + 5, &[], &cartas).zumbidos.is_empty());
    }

    #[test]
    fn mudanza_de_punta_a_punta() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        // Solo quien creó la sala puede.
        let destino = Lugar { chain_id: 10, direccion: ana.ver(a).unwrap().recorrido.dir_siguiente(10).unwrap() };
        assert_eq!(bea.preparar_mudanza(b, destino, 5000, T0).err().as_deref(), Some("only the room creator can do that"));
        assert_eq!(bea.preparar_clave(b, None, T0).err().as_deref(), Some("only the room creator can do that"));
        // El formulario: la de fábrica pasa; una wallet de la sala, la cero, una chica o el lugar actual, no.
        let s = ana.ver(a).unwrap();
        assert_eq!(s.destino(10, &cadena::checksum(&destino.direccion)), Ok((destino, true)));
        assert_eq!(s.destino(10, "0x4444444444444444444444444444444444444444"), Ok((Lugar { chain_id: 10, direccion: [0x44; 20] }, false)));
        assert!(s.destino(10, &cadena::hex_dir(&dir(7))).is_err());
        assert!(s.destino(10, "0x0000000000000000000000000000000000000000").is_err());
        assert!(s.destino(10, "0x000000000000000000000000000000000000dEaD").is_err());
        assert!(s.destino(10, "0x000000000000000000000000000000000000ffff").is_err());
        assert!(s.destino(BASE, &cadena::hex_dir(&s.lugar().unwrap().direccion)).is_err());
        assert!(s.destino(0, "0x4444444444444444444444444444444444444444").is_err());
        assert!(s.destino(10, "no").is_err());

        // Bea manda un mensaje que entra antes de la mudanza y otro que queda después.
        let (_, antes) = texto(&mut bea, b, "antes", T0);
        let (tarde_envio, tarde) = texto(&mut bea, b, "tarde", T0);
        bea.enviado(&tarde_envio, "0x7a", T0);
        let envio = ana.preparar_mudanza(a, destino, 5000, T0).unwrap();
        let d = ana.sellar_envio(&envio, None, T0).unwrap();
        assert_eq!((d.chain_id, d.para, d.datos.len()), (BASE, ana.ver(a).unwrap().recorrido.dir_control(0).unwrap(), 176));
        ana.enviado(&envio, "0x01", T0);
        // Con el cambio en vuelo no sale nada más en la sala.
        assert_eq!(ana.lista_para_enviar(a, T0 + 10), Lista::Espera);
        let (c_antes, marco, c_tarde) = (carta(&antes, 120, 0), carta(&d, 120, 1), carta(&tarde, 120, 2));

        for (m, id) in [(&mut ana, a), (&mut bea, b)] {
            let paso = pasada(m, id, 130, T0 + 10, std::slice::from_ref(&marco), &[c_antes.clone(), c_tarde.clone()]);
            let s = m.ver(id).unwrap();
            // El tramo 0 cerró en (120, 1) y ya se lee el 1, en Optimism, desde el bloque del certificado.
            assert_eq!(s.recorrido.tramos[0].fin, Some(Fin { bloque: 120, indice: 1 }));
            assert_eq!((s.en, s.lugar(), s.escaneado_hasta, s.control_hasta), (1, Some(destino), 4999, 4999));
            assert_eq!((s.huella_vista, s.control_visto), (None, None));
            assert!(s.intento.is_none());
            assert_eq!(m.generacion.get(&id), Some(&1));
            // El mensaje anterior va antes de la línea de mudanza; el posterior no cuenta para nadie.
            assert_eq!(resumen(s).iter().filter(|x| x.0 != Clase::Texto || x.2 != "tarde").cloned().collect::<Vec<_>>(), [
                (Clase::Texto, 0, "antes".to_string()),
                (Clase::Mudanza, 0, String::new()),
            ]);
            let linea = s.historial.iter().find(|e| e.clase == Clase::Mudanza).unwrap();
            assert_eq!((linea.lugar, linea.wallet), (Some(destino), Some(dir(7))));
            assert_eq!(paso.nuevos.len(), usize::from(id == a && m.ver(id).unwrap().mi_wallet == dir(7)));
            // Al cambiar de tramo ya no está al día: hay que leer el control del nuevo, en la otra cadena.
            assert_eq!(m.lista_para_enviar(id, T0 + 10), Lista::Espera);
            assert_eq!(m.cadenas().into_iter().collect::<Vec<_>>(), [10]);
            assert_eq!((m.salas_en(10), m.salas_en(BASE)), (vec![id], vec![]));
        }
        // El de Bea que quedó después de la mudanza: `cambio`, y se puede reenviar.
        let s = bea.ver(b).unwrap();
        let fallida = s.historial.iter().find(|e| e.texto == "tarde").unwrap();
        assert_eq!((fallida.estado, fallida.error.as_deref()), (Estado::Fallo, Some(CAMBIO)));
        assert_eq!(s.cadenas(), [10, BASE]);
        assert_eq!(bea.wallets_en(10), [(b, dir(1))]);

        // En el tramo nuevo se leen los dos, y Bea vuelve a anunciar su llave.
        pasada(&mut bea, b, 5010, T0 + 20, &[], &[]);
        let Reintento::Encolar(otra_vez) = bea.reintentar(b, tarde_envio.local) else { panic!() };
        let d = bea.sellar_envio(&otra_vez, None, T0 + 20).unwrap();
        assert_eq!((d.chain_id, d.para), (10, destino.direccion));
        let c = carta(&d, 5011, 0);
        pasada(&mut bea, b, 5012, T0 + 20, &[], std::slice::from_ref(&c));
        pasada(&mut ana, a, 5012, T0 + 20, &[], std::slice::from_ref(&c));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.historial.last().unwrap().estado, s.historial.last().unwrap().tramo, s.anunciada), (Estado::Confirmado, 1, Some(1)));
        assert_eq!(ana.ver(a).unwrap().historial.last().unwrap().texto, "tarde");
        // La invitación nueva es del tramo 1.
        let invitacion = ana.ver(a).unwrap().recorrido.invitacion().unwrap();
        assert_eq!(leer_invitacion(&invitacion).unwrap().tramos[0].n, 1);
    }

    #[test]
    fn unir_y_fusionar() {
        let (mut ana, a) = admin();
        let invitacion0 = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        let mut bea = Modelo::default();
        // Entra con la invitación y una wallet propia. Un link con la invitación ya no sirve.
        let propia = con_wallet(&mut bea, 1);
        assert_eq!(bea.unir(&format!("https://example.org/#{invitacion0}"), "sala", &propia).err().as_deref(), Some("not a Phunes invite"));
        let Union::Nueva(b) = bea.unir(&invitacion0, "sala", &propia).unwrap() else { panic!() };
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta, s.mi_wallet), (0, 99, 99, dir(1)));
        assert!(s.historial.is_empty() && !s.recorrido.soy_admin() && s.frase.is_none());
        // La misma invitación otra vez: ya estaba, sin tocar nada (ni pedir nombre, ni hacer una wallet).
        assert_eq!(bea.unir(&invitacion0, "", &NUEVA).unwrap(), Union::YaEstaba(b));
        assert_eq!(bea.almacen.wallets.len(), 1);
        assert_eq!(bea.agregar("otra", leer_invitacion(&invitacion0).unwrap(), billetera(2)).err().as_deref(), Some("already in this room"));
        assert_eq!(bea.almacen.salas.len(), 1);
        // Texto que no es una invitación, o una rota.
        assert_eq!(bea.unir("hola", "x", &NUEVA).err().as_deref(), Some("not a Phunes invite"));
        assert_eq!(bea.unir(&invitacion0[..300], "x", &NUEVA).err().as_deref(), Some(ERROR_INVITACION));
        // Una invitación de las salas v4 (de antes de la 5.6) no es una invitación.
        assert_eq!(bea.unir(&format!("PHUNES4:04{}", "00".repeat(52)), "x", &NUEVA).err().as_deref(), Some("not a Phunes invite"));
        // El nombre de la sala no se repite; la wallet tiene que estar en la lista, o su nombre servir.
        let otra = Recorrido::nueva(BASE, 5).unwrap().invitacion().unwrap();
        assert!(bea.unir(&otra, "sala", &NUEVA).is_err_and(|e| e.contains("room name already used")));
        assert_eq!(bea.unir(&otra, "otra", &Eleccion::Nueva("ñ".repeat(33))).err().as_deref(), Some("name: 1 to 32 characters"));
        assert_eq!(bea.unir(&otra, "otra", &Eleccion::Lista(dir(9))).err().as_deref(), Some(SIN_WALLET));
        assert_eq!((bea.almacen.salas.len(), bea.almacen.wallets.len()), (1, 1), "nada de eso dejó una sala ni una wallet");
        // Con una wallet nueva (su frase y su nombre), que queda en la lista.
        let Union::Nueva(v) = bea.unir(&otra, "otra", &Eleccion::Nueva(" Bea ".into())).unwrap() else { panic!() };
        let s = bea.ver(v).unwrap();
        assert!(!s.recorrido.soy_admin() && s.frase.as_ref().is_some_and(|f| f.split(' ').count() == 12));
        assert_eq!((s.escaneado_hasta, s.recorrido.invitacion().unwrap().as_str()), (4, otra.as_str()));
        let w = &bea.almacen.wallets;
        assert_eq!(w.iter().map(|w| (w.nombre.as_str(), w.direccion)).collect::<Vec<_>>(), [("wallet 1", dir(1)), ("Bea", s.mi_wallet)]);
        assert_eq!((w[1].frase.as_deref(), &w[1].clave[..]), (s.frase.as_deref(), &s.mi_clave[..]));
        assert_eq!(bea.unir(&otra, "", &NUEVA).unwrap(), Union::YaEstaba(v));

        // Ana cambia la clave sin Bea (que nunca escribió: no anunció llave).
        for (m, id) in [(&mut ana, a), (&mut bea, b)] {
            pasada(m, id, 110, T0, &[], &[]);
        }
        let (pendiente, _) = texto(&mut bea, b, "me quedo afuera", T0);
        bea.enviado(&pendiente, "0x99", T0);
        let en_cola = bea.preparar_envio(b, Carga::Texto("todavía en cola".into()), None).unwrap();
        // Una copia del dispositivo de Ana, para firmar (mal) otro sucesor del mismo tramo.
        let mut ana_doble = Modelo { almacen: serde_json::from_str(&serde_json::to_string(&ana.almacen).unwrap()).unwrap(), ..Default::default() };
        pasada(&mut ana_doble, a, 110, T0, &[], &[]);
        let envio = ana.preparar_clave(a, None, T0).unwrap();
        let marco = carta(&ana.sellar_envio(&envio, None, T0).unwrap(), 120, 0);
        pasada(&mut ana, a, 125, T0, std::slice::from_ref(&marco), &[]);
        pasada(&mut bea, b, 125, T0, std::slice::from_ref(&marco), &[]);
        let s = bea.ver(b).unwrap();
        assert!(s.recorrido.bloqueo.is_some() && s.recorrido.invitacion().is_none());
        assert_eq!((s.en, s.historial.last().unwrap().clase), (0, Clase::Clave));
        // El cursor de control queda donde estaba: el marco que cerró el tramo no lo mueve.
        assert_eq!((s.control_hasta, s.escaneado_hasta), (110, 120));
        // Lo que Bea tenía saliendo en el tramo que cerró no entró; lo que no se selló sigue en cola.
        assert_eq!((s.historial[0].estado, s.historial[0].error.as_deref()), (Estado::Fallo, Some(CAMBIO)));
        assert_eq!((s.historial[1].estado, s.historial[1].marca.as_deref()), (Estado::Enviando, None));
        // La invitación vieja no la saca del bloqueo.
        assert_eq!(bea.unir(&invitacion0, "", &NUEVA).unwrap(), Union::YaEstaba(b));
        assert!(bea.ver(b).unwrap().recorrido.bloqueo.is_some());
        // Tampoco una del mismo tramo con otra clave, aunque la firme el admin: la cadena ya mostró cuál es.
        let envio_doble = ana_doble.preparar_clave(a, None, T0).unwrap();
        let marco_doble = carta(&ana_doble.sellar_envio(&envio_doble, None, T0).unwrap(), 120, 0);
        pasada(&mut ana_doble, a, 125, T0, std::slice::from_ref(&marco_doble), &[]);
        let falsa = ana_doble.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        assert_eq!(leer_invitacion(&falsa).unwrap().tramos[0].n, 1);
        assert_eq!(bea.unir(&falsa, "", &NUEVA).err().as_deref(), Some(ERROR_INVITACION));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.recorrido.bloqueo.map(|x| x.n), s.recorrido.tramos.len(), s.en, bea.generacion.get(&b)), (Some(1), 1, 0, None));

        // Con la invitación nueva la sala avanza en su lugar: mismo id, mismo historial, una línea de enlace.
        let invitacion1 = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        let pedido_viejo = bea.pedido_contenido(b, 125);
        assert_eq!(bea.unir(&invitacion1, "", &NUEVA).unwrap(), Union::Actualizada(b));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.recorrido.bloqueo, s.recorrido.tramos.len(), s.en), (None, 2, 1));
        assert_eq!((s.escaneado_hasta, s.control_hasta, s.huella_vista, s.control_visto, s.anunciada), (109, 109, None, None, None));
        let ultima = s.historial.last().unwrap();
        assert_eq!((ultima.clase, ultima.tramo, ultima.wallet), (Clase::Enlace, 1, None));
        assert_eq!((s.historial.len(), bea.sel, bea.generacion.get(&b)), (4, Some(b), Some(&1)));
        assert!(pedido_viejo.is_none());
        // Y ya puede escribir en el tramo nuevo: lo que estaba en cola se sella ahí.
        assert_eq!(bea.sellar_envio(&en_cola, None, T0).err().as_deref(), Some(SIN_SINCRONIZAR));
        pasada(&mut bea, b, 130, T0, &[], &[]);
        let d = bea.sellar_envio(&en_cola, None, T0).unwrap();
        let e = bea.ver(b).unwrap().historial.iter().find(|e| e.local == Some(en_cola.local)).unwrap();
        assert_eq!((e.tramo, e.estado, e.marca.is_some()), (1, Estado::Enviando, true));
        let paso = pasada(&mut ana, a, 131, T0, &[], &[carta(&d, 131, 0)]);
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some("todavía en cola".into()) }]);
        // Una invitación de otra sala que dice ser esta (otro admin) es otra sala, no una fusión.
        let (otra, o) = admin();
        let ajena = otra.ver(o).unwrap().recorrido.invitacion().unwrap().to_string();
        assert!(matches!(bea.unir(&ajena, "tercera", &NUEVA).unwrap(), Union::Nueva(_)));
        assert_eq!(bea.almacen.salas.len(), 3);
        // Borrar la sala.
        bea.borrar(b).unwrap();
        assert!(bea.ver(b).is_none() && !bea.generacion.contains_key(&b));
    }

    #[test]
    fn pasada_vieja_no_pisa() {
        // Una revisión pedida antes de que la sala cambie de tramo o de cursor se descarta entera.
        let vieja = |m: &mut Modelo, id: u64, control: &Option<Pedido>, contenido: &Option<Pedido>| {
            let antes = {
                let s = m.ver(id).unwrap();
                (s.en, s.escaneado_hasta, s.control_hasta, s.huella_vista, s.control_visto, s.historial.len())
            };
            let c = Carta { de: [9; 20], datos: vec![1; 120], bloque: 101, indice: 0, tx: "0xee".into(), hora: 0, prueba: Prueba::Falta };
            for p in control.iter() {
                let paso = m.aplicar_control(id, p, rev(900, std::slice::from_ref(&c)), 900, T0);
                assert!(paso.vieja && !paso.visible && !paso.fallo);
                assert!(m.aplicar_control(id, p, Err("x".into()), 900, T0).vieja);
            }
            for p in contenido.iter() {
                assert!(m.aplicar_contenido(id, p, rev(900, std::slice::from_ref(&c)), 900, T0).vieja);
                assert!(m.aplicar_contenido(id, p, Err("x".into()), 900, T0).vieja);
            }
            let s = m.ver(id).unwrap();
            assert_eq!(antes, (s.en, s.escaneado_hasta, s.control_hasta, s.huella_vista, s.control_visto, s.historial.len()));
            assert_eq!(m.error_de(id), None);
        };
        // Deja el control más adelante que el contenido, para que haya algo de cada uno por pedir.
        let pedidos = |m: &mut Modelo, id: u64, cabeza: u64| {
            if let Some(p) = m.pedido_control(id, cabeza) {
                m.aplicar_control(id, &p, rev(cabeza, &[]), cabeza, T0);
            }
            let (control, contenido) = (m.pedido_control(id, cabeza + 50), m.pedido_contenido(id, cabeza + 50));
            assert!(contenido.is_some());
            (control, contenido)
        };

        // `releer(Some)`: solo el cursor de contenido; el control queda.
        let (mut m, id) = admin();
        pasada(&mut m, id, 150, T0, &[], &[]);
        m.sala(id).unwrap().huella_vista = Some(Huella { saldo: 3, nonce: 0 });
        let (pc, pd) = pedidos(&mut m, id, 200);
        assert!(pc.is_some());
        m.releer(id, Some(500)).unwrap();
        let s = m.ver(id).unwrap();
        assert_eq!((s.escaneado_hasta, s.huella_vista, s.control_hasta, s.control_visto), (499, None, 200, Some(0)));
        vieja(&mut m, id, &pc, &pd);
        // Para atrás, nunca antes del inicio del tramo.
        m.releer(id, Some(3)).unwrap();
        assert_eq!(m.ver(id).unwrap().escaneado_hasta, 99);
        // Saltear para adelante no saltea el control: el contenido sigue topado por él.
        m.releer(id, Some(10_000)).unwrap();
        assert_eq!(m.ver(id).unwrap().escaneado_hasta, 9_999);
        assert_eq!(m.pedido_contenido(id, 200), None);
        assert!(m.pedido_control(id, 260).is_some_and(|p| (p.escaneado, p.hasta) == (200, 260)));

        // `releer(None)` en una sala de un tramo: los dos cursores al inicio y las dos huellas afuera.
        m.releer(id, Some(120)).unwrap();
        let (pc, pd) = pedidos(&mut m, id, 300);
        m.sala(id).unwrap().huella_vista = Some(Huella { saldo: 3, nonce: 0 });
        assert_eq!(m.ver(id).unwrap().control_visto, Some(0));
        m.releer(id, None).unwrap();
        let s = m.ver(id).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta, s.huella_vista, s.control_visto), (0, 99, 99, None, None));
        assert_eq!(m.generacion.get(&id), Some(&5));
        vieja(&mut m, id, &pc, &pd);
        assert_eq!(m.lista_para_enviar(id, T0), Lista::Espera, "después de releer hay que volver a ponerse al día");

        // "Mudar igual" (adoptar).
        pasada(&mut m, id, 150, T0, &[], &[]);
        let destino = Lugar { chain_id: 10, direccion: [0x44; 20] };
        m.preparar_mudanza(id, destino, 7000, T0).unwrap();
        let (pc, pd) = pedidos(&mut m, id, 200);
        assert!(pc.is_some());
        m.mudar_igual(id, T0).unwrap();
        let s = m.ver(id).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta, s.huella_vista, s.control_visto), (1, 6999, 6999, None, None));
        assert_eq!(s.recorrido.tramos[0].fin, Some(Fin::DESCONOCIDO));
        vieja(&mut m, id, &pc, &pd);

        // Avanzar al terminar un tramo (paso 8) y `Fusion::Avanza`.
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 150, T0, &[], &[]);
        pasada(&mut bea, b, 150, T0, &[], &[]);
        let envio = ana.preparar_clave(a, None, T0).unwrap();
        let marco = carta(&ana.sellar_envio(&envio, None, T0).unwrap(), 160, 0);
        let (pc, pd) = pedidos(&mut ana, a, 155);
        pasada(&mut ana, a, 200, T0, std::slice::from_ref(&marco), &[]);
        assert_eq!(ana.ver(a).unwrap().en, 1);
        vieja(&mut ana, a, &pc, &pd);
        // Bea queda en bloqueo leyendo el tramo 0; pega la invitación nueva mientras hay una revisión en curso.
        let (pc, pd) = pedidos(&mut bea, b, 155);
        pasada(&mut bea, b, 200, T0, std::slice::from_ref(&marco), &[]);
        let nueva = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        assert_eq!(bea.unir(&nueva, "", &NUEVA).unwrap(), Union::Actualizada(b));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta), (1, 149, 149));
        vieja(&mut bea, b, &pc, &pd);
        // Un pedido hecho después sí se aplica.
        let p = bea.pedido_control(b, 200).unwrap();
        assert!(!bea.aplicar_control(b, &p, rev(200, &[]), 200, T0).vieja);
        assert_eq!(bea.ver(b).unwrap().control_hasta, 200);
    }

    /// §7.3 paso 8: "leer desde" un bloque que pasa el fin de un tramo viejo no deja la sala clavada en él.
    #[test]
    fn releer_no_traba_la_sala() {
        let (mut ana, a) = admin();
        let genesis = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        pasada(&mut ana, a, 110, T0, &[], &[]);
        let destino = Lugar { chain_id: BASE, direccion: [0x44; 20] };
        let em = ana.preparar_mudanza(a, destino, 5000, T0).unwrap();
        let marco = carta(&ana.sellar_envio(&em, None, T0).unwrap(), 4000, 0);
        // Bea entra tarde con la invitación del tramo 0: el control ya muestra la mudanza (bloque 4000)
        // y el contenido del tramo 0 viene lento (un barrido de a 20 bloques).
        let entrar = || {
            let mut bea = Modelo::default();
            let propia = con_wallet(&mut bea, 1);
            let Union::Nueva(b) = bea.unir(&genesis, "sala", &propia).unwrap() else { panic!() };
            bea.red_arriba(BASE, 9000, T0);
            let p = bea.pedido_control(b, 9000).unwrap();
            bea.aplicar_control(b, &p, rev(9000, std::slice::from_ref(&marco)), 9000, T0);
            let p = bea.pedido_contenido(b, 9000).unwrap();
            bea.aplicar_contenido(b, &p, Ok(Revision { hasta: 119, firme: 119, huella: None, cartas: vec![], falsas: vec![] }), 9000, T0);
            let s = bea.ver(b).unwrap();
            assert_eq!((s.en, s.escaneado_hasta, s.recorrido.tramos[0].fin), (0, 119, Some(Fin { bloque: 4000, indice: 0 })));
            (bea, b)
        };
        let donde = |m: &Modelo, id: u64| {
            let s = m.ver(id).unwrap();
            (s.en, s.escaneado_hasta, s.control_hasta)
        };

        // "Read from block 8990": en el tramo 0 ya no queda nada que pedir, así que pasa al 1 ahí mismo.
        let (mut bea, b) = entrar();
        let pedido = bea.pedido_contenido(b, 9000).unwrap();
        bea.releer(b, Some(8990)).unwrap();
        assert_eq!(donde(&bea, b), (1, 4999, 4999));
        assert!(bea.aplicar_contenido(b, &pedido, rev(4000, &[]), 9000, T0).vieja);
        pasada(&mut bea, b, 9001, T0 + 3, &[], &[]);
        assert_eq!((donde(&bea, b), bea.lista_para_enviar(b, T0 + 3)), ((1, 9001, 9001), Lista::Si));

        // Justo hasta el bloque del fin, o antes, el tramo viejo se sigue leyendo.
        let (mut bea, b) = entrar();
        bea.releer(b, Some(4000)).unwrap();
        assert_eq!(donde(&bea, b), (0, 3999, 99));
        assert!(bea.pedido_contenido(b, 9000).is_some_and(|p| (p.escaneado, p.hasta) == (3999, 4000)));
        bea.releer(b, Some(4001)).unwrap();
        assert_eq!(donde(&bea, b), (1, 4999, 4999));

        // Un cursor que ya está más allá del fin sin haber avanzado (no hay control ni contenido que
        // pedir, así que ningún aplicador corre): lo destraba `marcar_al_dia` en la pasada.
        // (Así lo encuentra la app al abrir: de lo firme no hay nada anotado.)
        let (mut bea, b) = entrar();
        bea.sala(b).unwrap().escaneado_hasta = 8989;
        bea.firmes.clear();
        assert!(bea.pedido_control(b, 9000).is_none() && bea.pedido_contenido(b, 9000).is_none());
        assert!(bea.marcar_al_dia(b, 9000, T0));
        assert_eq!((donde(&bea, b), bea.generacion.get(&b)), ((1, 4999, 4999), Some(&1)));
        assert!(!bea.marcar_al_dia(b, 9000, T0), "ya avanzó");
        // Lo mismo, de punta a punta, con la pasada entera.
        let (mut bea, b) = entrar();
        bea.sala(b).unwrap().escaneado_hasta = 8989;
        bea.firmes.clear();
        pasada(&mut bea, b, 9001, T0 + 3, std::slice::from_ref(&marco), &[]);
        pasada(&mut bea, b, 9002, T0 + 6, &[], &[]);
        assert_eq!((donde(&bea, b), bea.lista_para_enviar(b, T0 + 6)), ((1, 9002, 9002), Lista::Si));

        // Un tramo de fin desconocido ("mudar igual") que se está releyendo, con el contenido adelantado
        // más allá de la cabeza: termina cuando el control llega a la cabeza, no cuando la cadena llegue
        // a ese bloque.
        let (mut m, id) = admin();
        pasada(&mut m, id, 150, T0, &[], &[]);
        m.preparar_mudanza(id, Lugar { chain_id: 10, direccion: [0x44; 20] }, 7000, T0).unwrap();
        m.mudar_igual(id, T0).unwrap();
        m.releer(id, None).unwrap();
        m.releer(id, Some(10_000)).unwrap();
        assert_eq!(donde(&m, id), (0, 9_999, 99));
        pasada(&mut m, id, 200, T0 + 3, &[], &[]);
        assert_eq!(donde(&m, id), (1, 6999, 6999));
    }

    /// §7.3, la punta: un tramo que se deja atrás se termina de leer en firme, no cuando una huella de
    /// la punta dice que no hay nada; y lo firme de cada dirección va de una revisión a la otra.
    #[test]
    fn lo_firme_decide_cuando_se_deja_un_tramo() {
        let (mut ana, a) = admin();
        let genesis = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        pasada(&mut ana, a, 110, T0, &[], &[]);
        let destino = Lugar { chain_id: BASE, direccion: [0x44; 20] };
        let em = ana.preparar_mudanza(a, destino, 5000, T0).unwrap();
        // La mudanza sale en el bloque 4000, que es la cabeza: el tramo 0 se cierra en la punta.
        let marco = carta(&ana.sellar_envio(&em, None, T0).unwrap(), 4000, 0);
        let mut bea = Modelo::default();
        let propia = con_wallet(&mut bea, 1);
        let Union::Nueva(b) = bea.unir(&genesis, "sala", &propia).unwrap() else { panic!() };
        bea.red_arriba(BASE, 4000, T0);
        // Sala nueva: todo lo revisado (nada) está firme, sin huella, y el piso es el bloque anterior al primero.
        let p = bea.pedido_control(b, 4000).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista, p.hasta, p.en_firme, p.piso), (99, 99, None, 4000, false, 99));
        bea.aplicar_control(b, &p, rev(4000, std::slice::from_ref(&marco)), 4000, T0);
        assert_eq!(bea.ver(b).unwrap().recorrido.tramos[0].fin, Some(Fin { bloque: 4000, indice: 0 }));
        // El contenido del tramo cerrado se pide en firme, hasta el bloque de su fin.
        let p = bea.pedido_contenido(b, 4000).unwrap();
        assert_eq!((p.firme, p.escaneado, p.hasta, p.en_firme), (99, 99, 4000, true));
        // Una revisión que lo dio por revisado hasta el fin, pero firme solo hasta dos bloques antes (una
        // huella de la punta): el tramo no se deja, y se sigue pidiendo aunque la cabeza no se mueva.
        let de_punta = Revision { hasta: 4000, firme: 3998, huella: Some(Huella { saldo: 7, nonce: 0 }), cartas: vec![], falsas: vec![] };
        bea.aplicar_contenido(b, &p, Ok(de_punta), 4000, T0);
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.huella_vista), (0, 4000, Some(Huella { saldo: 7, nonce: 0 })));
        let p = bea.pedido_contenido(b, 4000).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista, p.hasta, p.en_firme), (3998, 4000, Some(Huella { saldo: 7, nonce: 0 }), 4000, true));
        assert!(!bea.marcar_al_dia(b, 4000, T0), "el tramo no se deja con la punta sin leer en firme");
        // Con todo firme hasta el fin, pasa al tramo siguiente (y lo firme de antes ya no vale).
        bea.aplicar_contenido(b, &p, Ok(Revision { hasta: 4000, firme: 4000, huella: None, cartas: vec![], falsas: vec![] }), 4000, T0);
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta), (1, 4999, 4999));
        assert!(bea.firmes.is_empty());

        // En el tramo vivo: lo firme que deja cada revisión es el de la siguiente, con la huella guardada.
        let (mut m, id) = admin();
        m.red_arriba(BASE, 500, T0);
        assert_eq!(m.pedido_contenido(id, 500), None, "el contenido no pasa del control");
        let p = m.pedido_control(id, 500).unwrap();
        m.aplicar_control(id, &p, Ok(Revision { hasta: 500, firme: 498, huella: Some(Huella::default()), cartas: vec![], falsas: vec![] }), 500, T0);
        let p = m.pedido_control(id, 501).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista, p.en_firme), (498, 500, Some(Huella::default()), false));
        let p = m.pedido_contenido(id, 500).unwrap();
        m.aplicar_contenido(id, &p, Ok(Revision { hasta: 500, firme: 498, huella: Some(Huella { saldo: 3, nonce: 0 }), cartas: vec![], falsas: vec![] }), 500, T0);
        // Con la cabeza quieta no hay nada que pedir; si se mueve, sí, desde lo firme (como en la pasada:
        // primero el control hasta la cabeza nueva, después el contenido).
        assert_eq!(m.pedido_contenido(id, 500), None);
        m.red_arriba(BASE, 501, T0);
        let control = m.pedido_control(id, 501).unwrap();
        m.aplicar_control(id, &control, Ok(Revision { hasta: 501, firme: 499, huella: Some(Huella::default()), cartas: vec![], falsas: vec![] }), 501, T0);
        let p = m.pedido_contenido(id, 500 + 1).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista), (498, 500, Some(Huella { saldo: 3, nonce: 0 })));
        // Una revisión puede dejar lo firme más abajo que lo revisado (lo bajado no explicó la huella).
        m.aplicar_contenido(id, &p, Ok(Revision { hasta: 501, firme: 499, huella: Some(Huella { saldo: 3, nonce: 0 }), cartas: vec![], falsas: vec![] }), 501, T0);
        m.red_arriba(BASE, 502, T0);
        let control = m.pedido_control(id, 502).unwrap();
        m.aplicar_control(id, &control, Ok(Revision { hasta: 502, firme: 500, huella: Some(Huella::default()), cartas: vec![], falsas: vec![] }), 502, T0);
        assert_eq!(m.pedido_contenido(id, 502).map(|p| (p.firme, p.escaneado)), Some((499, 501)));
        // Un pedido de antes de un "leer de nuevo" no anota nada: lo firme es el de después.
        let viejo = m.pedido_contenido(id, 502).unwrap();
        m.releer(id, Some(300)).unwrap();
        assert!(m.aplicar_contenido(id, &viejo, Ok(Revision { hasta: 502, firme: 502, huella: None, cartas: vec![], falsas: vec![] }), 502, T0).vieja);
        // "Leer desde el bloque 300": justo desde ahí, no desde dos bloques antes.
        let p = m.pedido_contenido(id, 502).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista, p.hasta), (299, 299, None, 502));
        // Al abrir la app (lo mismo guardado, en otro `Modelo`): de lo firme no hay nada anotado. Se parte
        // del margen para atrás de lo revisado, sin bajar del piso, y sin la huella guardada.
        m.aplicar_contenido(id, &p, Ok(Revision { hasta: 501, firme: 501, huella: Some(Huella { saldo: 3, nonce: 0 }), cartas: vec![], falsas: vec![] }), 502, T0);
        let abrir = |m: &Modelo| Modelo { almacen: serde_json::from_str(&serde_json::to_string(&m.almacen).unwrap()).unwrap(), ..Default::default() };
        let abierto = abrir(&m);
        assert_eq!(abierto.ver(id).unwrap().huella_vista, Some(Huella { saldo: 3, nonce: 0 }));
        let p = abierto.pedido_contenido(id, 502).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista, p.piso), (499, 501, None, 99));
        let p = abierto.pedido_control(id, 502).unwrap();
        assert_eq!((p.firme, p.escaneado, p.vista), (500, 502, None));
        // Con la misma cabeza que al cerrar no hay nada que pedir del contenido.
        assert_eq!(abierto.pedido_contenido(id, 501), None);
        // Una sala recién creada, abierta de nuevo: el piso manda.
        let (nueva, id) = admin();
        let mut abierta = abrir(&nueva);
        abierta.sala(id).unwrap().huella_vista = Some(Huella::default());
        abierta.sala(id).unwrap().escaneado_hasta = 100;
        abierta.sala(id).unwrap().control_hasta = 101;
        assert_eq!(abierta.pedido_contenido(id, 101).map(|p| (p.firme, p.escaneado, p.piso)), Some((99, 100, 99)));
    }

    /// §4.7: un mensaje propio sellado en un tramo que se terminó de leer sin él no cuenta, haya quedado
    /// como haya quedado, y se reenvía de un toque.
    #[test]
    fn envio_que_cruza_un_cambio() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        let estado = |m: &Modelo, t: &str| {
            let e = m.ver(b).unwrap().historial.iter().find(|e| e.texto == t).unwrap();
            (e.estado, e.error.clone(), e.tx.clone())
        };
        let cambio = |tx: Option<&str>| (Estado::Fallo, Some(CAMBIO.to_string()), tx.map(str::to_string));
        // De Bea, en el tramo 0: dos con `mandar` todavía en camino, uno sin recibo a los 3 minutos, uno
        // que el nodo rechazó después de firmado y uno que no llegó a firmarse.
        let (vuelo, _) = texto(&mut bea, b, "en vuelo", T0);
        let (otro_vuelo, _) = texto(&mut bea, b, "otro en vuelo", T0);
        let (tercero, _) = texto(&mut bea, b, "tercero en vuelo", T0);
        let (lento, _) = texto(&mut bea, b, "lento", T0);
        bea.enviado(&lento, "0x51", T0);
        bea.recibo(b, lento.local, "0x51", None);
        let (dudoso, _) = texto(&mut bea, b, "dudoso", T0);
        bea.no_salio(&dudoso, &NoSalio { tx: Some("0x52".into()), error: "timeout".into() });
        let (sin_firma, _) = texto(&mut bea, b, "sin firma", T0);
        bea.fallar(&sin_firma, "nonce too low");
        // Mientras el tramo se sigue leyendo, por los que tienen tx se le pregunta al nodo.
        for envio in [&lento, &dudoso] {
            let Reintento::Consultar { cadena: BASE, tx } = bea.reintentar(b, envio.local) else { panic!() };
            assert_eq!(bea.reintentar_consultado(b, envio.local, &tx, Ok(true)), None);
        }

        // Ana muda la sala y la pasada de Bea termina de leer el tramo 0.
        let destino = Lugar { chain_id: 10, direccion: ana.ver(a).unwrap().recorrido.dir_siguiente(10).unwrap() };
        let em = ana.preparar_mudanza(a, destino, 5000, T0).unwrap();
        let marco = carta(&ana.sellar_envio(&em, None, T0).unwrap(), 120, 0);
        pasada(&mut bea, b, 125, T0 + 3, std::slice::from_ref(&marco), &[]);
        assert_eq!(bea.ver(b).unwrap().en, 1);
        assert_eq!(estado(&bea, "en vuelo"), cambio(None));
        // Los que podían seguir pendientes ya no los va a confirmar nadie: `cambio` también.
        assert_eq!((estado(&bea, "lento"), estado(&bea, "dudoso")), (cambio(Some("0x51")), cambio(Some("0x52"))));
        assert_eq!(estado(&bea, "sin firma"), (Estado::Fallo, Some("nonce too low".to_string()), None));

        // Vuelve `mandar` con el hash del que estaba en camino: la tx existe, pero no cuenta.
        bea.enviado(&vuelo, "0x53", T0 + 4);
        assert_eq!(estado(&bea, "en vuelo"), cambio(Some("0x53")));
        // Su recibo no lo cambia, y al abrir no se espera ningún recibo suyo.
        bea.recibo(b, vuelo.local, "0x53", Some((Some(121), true)));
        bea.recibo(b, vuelo.local, "0x53", None);
        assert_eq!(estado(&bea, "en vuelo"), cambio(Some("0x53")));
        assert!(bea.sin_recibo().is_empty());
        // El otro ya volvió a la cola (un toque) cuando llega el hash de su sellado anterior: no lo toca.
        let Reintento::Encolar(otro_de_nuevo) = bea.reintentar(b, otro_vuelo.local) else { panic!() };
        bea.enviado(&otro_vuelo, "0x54", T0 + 4);
        assert_eq!(estado(&bea, "otro en vuelo"), (Estado::Enviando, None, None));
        // Tampoco lo toca un fallo tardío de ese `mandar`: sigue en la cola, y otro toque no lo duplica.
        assert!(!bea.no_salio(&otro_vuelo, &NoSalio { tx: Some("0x54".into()), error: "rate limited".into() }));
        assert_eq!(estado(&bea, "otro en vuelo"), (Estado::Enviando, None, None));
        assert_eq!(bea.reintentar(b, otro_vuelo.local), Reintento::Nada);
        // Un `mandar` que falla tarde, con el tramo ya terminado: sigue siendo `cambio` (se reenvía sin
        // preguntar por una tx que nadie va a confirmar) y se queda con el hash, si lo hubo.
        assert!(!bea.no_salio(&tercero, &NoSalio { tx: None, error: "rate limited".into() }));
        assert_eq!(estado(&bea, "tercero en vuelo"), cambio(None));
        assert!(!bea.no_salio(&tercero, &NoSalio { tx: Some("0x55".into()), error: "rate limited".into() }));
        assert_eq!(estado(&bea, "tercero en vuelo"), cambio(Some("0x55")));
        assert!(!bea.no_salio(&tercero, &NoSalio { tx: None, error: "rate limited".into() }));
        assert_eq!(estado(&bea, "tercero en vuelo"), cambio(Some("0x55")), "el hash que ya tenía no se pierde");

        // Todos se reenvían de un toque, sin preguntarle a nadie, y salen en el tramo nuevo.
        pasada(&mut bea, b, 5010, T0 + 20, &[], &[]);
        let mut de_nuevo = vec![otro_de_nuevo];
        for envio in [&vuelo, &tercero, &lento, &dudoso, &sin_firma] {
            let Reintento::Encolar(e) = bea.reintentar(b, envio.local) else { panic!("{:?}", envio.carga) };
            de_nuevo.push(e);
        }
        let mut cartas = vec![];
        for (i, envio) in de_nuevo.iter().enumerate() {
            let d = bea.sellar_envio(envio, None, T0 + 20).unwrap();
            assert_eq!((d.chain_id, d.para), (10, destino.direccion));
            bea.enviado(envio, &format!("0x6{i}"), T0 + 20);
            cartas.push(carta(&d, 5011, i as u64));
        }
        let paso = pasada(&mut bea, b, 5012, T0 + 23, &[], &cartas);
        assert_eq!(paso.confirmados.len(), 6);
        let s = bea.ver(b).unwrap();
        assert!(s.historial.iter().filter(|e| e.clase == Clase::Texto).all(|e| e.estado == Estado::Confirmado && e.tramo == 1));

        // Lo mismo cuando el tramo se deja por una invitación pegada (`Fusion::Avanza`).
        let (mut cora, c) = invitado(&ana, a, 2);
        pasada(&mut cora, c, 110, T0, &[], &[]);
        let (lento, _) = texto(&mut cora, c, "lento", T0);
        cora.enviado(&lento, "0x71", T0);
        cora.recibo(c, lento.local, "0x71", None);
        let (vuelo, _) = texto(&mut cora, c, "en vuelo", T0);
        pasada(&mut ana, a, 125, T0 + 3, std::slice::from_ref(&marco), &[]);
        let nueva = ana.ver(a).unwrap().recorrido.invitacion().unwrap().to_string();
        assert_eq!(cora.unir(&nueva, "", &NUEVA).unwrap(), Union::Actualizada(c));
        cora.enviado(&vuelo, "0x72", T0 + 4);
        let de = |t: &str| {
            let e = cora.ver(c).unwrap().historial.iter().find(|e| e.texto == t).unwrap();
            (e.estado, e.error.clone(), e.tx.clone())
        };
        assert_eq!((de("lento"), de("en vuelo")), (cambio(Some("0x71")), cambio(Some("0x72"))));
    }

    #[test]
    fn tramo_viejo_muerto() {
        // La regla, sola.
        assert!(!tramo_muerto((T0, 3), T0 + 9, Some(T0 + 9)), "3 pasadas");
        assert!(!tramo_muerto((T0, 20), T0 + 599, Some(T0 + 599)), "menos de 10 minutos");
        assert!(!tramo_muerto((T0, 19), T0 + 600, Some(T0 + 600)), "menos de 20 pasadas");
        assert!(tramo_muerto((T0, 20), T0 + 600, Some(T0 + 590)));
        assert!(!tramo_muerto((T0, 500), T0 + 6000, None), "la cadena viva nunca contestó");
        assert!(!tramo_muerto((T0, 500), T0 + 6000, Some(T0 + 5980)), "la cadena viva calló hace 20 s");
        assert!(tramo_terminado(Some(Fin { bloque: 120, indice: 3 }), 120, 0, 500));
        assert!(!tramo_terminado(Some(Fin { bloque: 120, indice: 3 }), 119, 500, 500));
        assert!(tramo_terminado(Some(Fin::DESCONOCIDO), 500, 500, 500));
        assert!(!tramo_terminado(Some(Fin::DESCONOCIDO), 499, 500, 500) && !tramo_terminado(Some(Fin::DESCONOCIDO), 500, 499, 500));
        // El contenido adelantado por `releer` más allá de la cabeza también es "hasta la cabeza".
        assert!(tramo_terminado(Some(Fin::DESCONOCIDO), 9_999, 500, 500) && !tramo_terminado(Some(Fin::DESCONOCIDO), 9_999, 499, 500));
        assert!(!tramo_terminado(None, 500, 500, 500));

        // Bea entra con la invitación del tramo 0 (Base) después de que la sala se mudó a Optimism, y
        // después pega la del tramo 2: le queda el tramo 0 a medio leer... no: avanza directo al 2.
        // Para tener un tramo viejo por leer hace falta que lo siga en banda: lee la mudanza y el nodo
        // de Base se cae antes de terminar el contenido del tramo 0.
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        let destino = Lugar { chain_id: 10, direccion: ana.ver(a).unwrap().recorrido.dir_siguiente(10).unwrap() };
        let envio = ana.preparar_mudanza(a, destino, 5000, T0).unwrap();
        let marco = carta(&ana.sellar_envio(&envio, None, T0).unwrap(), 120, 0);
        bea.red_arriba(BASE, 130, T0);
        let p = bea.pedido_control(b, 130).unwrap();
        bea.aplicar_control(b, &p, rev(130, std::slice::from_ref(&marco)), 130, T0);
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.recorrido.tramos.len(), s.escaneado_hasta), (0, 2, 99));
        // Lee el tramo viejo en Base y tiene el vivo en Optimism.
        assert_eq!(bea.cadenas().into_iter().collect::<Vec<_>>(), [10, BASE]);
        assert_eq!((bea.salas_en(BASE), bea.salas_en(10), bea.wallets_en(10)), (vec![b], vec![], vec![(b, dir(1))]));
        assert_eq!(bea.pedido_control(b, 130), None, "el tramo ya cerró: no hay más control que leer");

        // Tres pasadas fallidas no saltean nada.
        let mut t = T0;
        for _ in 0..3 {
            t += 3;
            bea.red_arriba(10, 9000, t);
            assert!(!bea.red_caida(BASE, "timeout".into(), t));
        }
        assert_eq!((bea.ver(b).unwrap().en, bea.fallas.get(&b)), (0, Some(&(T0 + 3, 3))));
        // Una pasada buena corta la racha.
        let p = bea.pedido_contenido(b, 131).unwrap();
        assert_eq!(p.hasta, 120);
        bea.aplicar_contenido(b, &p, Ok(Revision { hasta: 105, firme: 105, huella: None, cartas: vec![], falsas: vec![] }), 131, t);
        assert_eq!(bea.fallas.get(&b), None);

        // Con la cadena viva callada no se saltea nunca: puede ser que no haya conexión.
        let inicio = t + 3;
        for i in 0..400u64 {
            t = inicio + i * 3;
            let p = bea.pedido_contenido(b, 131).unwrap();
            let paso = bea.aplicar_contenido(b, &p, Err("timeout".into()), 131, t);
            assert!(paso.fallo && bea.ver(b).unwrap().en == 0);
        }
        assert_eq!(bea.fallas.get(&b), Some(&(inicio, 400)));
        assert!(t - inicio > 600);
        // Vuelve la cadena viva: a la pasada fallida siguiente (ya van más de 20 y más de 10 minutos), saltea.
        bea.red_arriba(10, 9100, t + 3);
        let antes = bea.ver(b).unwrap().historial.len();
        assert!(bea.red_caida(BASE, "timeout".into(), t + 3));
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta, s.control_hasta), (1, 4999, 4999));
        assert_eq!(s.historial.len(), antes + 1);
        let hueco = s.historial.last().unwrap();
        assert_eq!((hueco.clase, hueco.tramo, hueco.wallet), (Clase::Hueco, 0, None));
        assert_eq!((bea.fallas.get(&b), bea.generacion.get(&b)), (None, Some(&1)));
        // Ya en el tramo vivo, las fallas no cuentan para saltear nada.
        for _ in 0..30 {
            assert!(!bea.red_caida(10, "timeout".into(), t + 5000));
        }
        assert_eq!((bea.ver(b).unwrap().en, bea.fallas.get(&b)), (1, None));
        assert_eq!(bea.ver(b).unwrap().historial.iter().filter(|e| e.clase == Clase::Hueco).count(), 1);
        // Releer todo vuelve a intentar el tramo salteado y saca la línea.
        bea.releer(b, None).unwrap();
        let s = bea.ver(b).unwrap();
        assert_eq!((s.en, s.escaneado_hasta), (0, 99));
        assert!(s.historial.iter().all(|e| e.clase != Clase::Hueco));

        // Veinte pasadas fallidas en diez minutos, con la cadena viva contestando: saltea en la pasada 20
        // que cae después del minuto 10, ni antes.
        let (mut cora, c) = invitado(&ana, a, 2);
        cora.red_arriba(BASE, 130, T0);
        let p = cora.pedido_control(c, 130).unwrap();
        cora.aplicar_control(c, &p, rev(130, std::slice::from_ref(&marco)), 130, T0);
        let mut saltos = vec![];
        for i in 0..25u64 {
            let t = T0 + i * 30;
            cora.red_arriba(10, 9000 + i, t);
            if cora.red_caida(BASE, "no connection".into(), t) {
                saltos.push(i);
            }
        }
        assert_eq!(saltos, [20], "a los 600 s van 21 pasadas");
        assert_eq!(cora.ver(c).unwrap().historial.iter().filter(|e| e.clase == Clase::Hueco).count(), 1);
    }

    // ───────────── envío ─────────────

    #[test]
    fn intento_una_sola_vez() {
        let destino = Lugar { chain_id: 10, direccion: [0x44; 20] };
        for mudanza in [true, false] {
            let (mut m, id) = admin();
            pasada(&mut m, id, 150, T0, &[], &[]);
            let preparar = |m: &mut Modelo| if mudanza { m.preparar_mudanza(id, destino, 7000, T0) } else { m.preparar_clave(id, None, T0) };
            let envio = preparar(&mut m).unwrap();
            assert_eq!(envio.carga, if mudanza { Carga::Mudanza } else { Carga::Clave });
            let s = m.ver(id).unwrap();
            let i = s.intento.as_ref().unwrap();
            assert_eq!((i.clase, i.n, i.datos.as_ref(), i.sucesor.is_some()), (if mudanza { 1 } else { 2 }, 1, None, mudanza));
            let e = s.historial.last().unwrap();
            assert_eq!((e.estado, e.local, e.tramo, e.clase), (Estado::Enviando, Some(envio.local), 0, if mudanza { Clase::Mudanza } else { Clase::Clave }));
            // Mientras hay uno, no empieza otro cambio de sala ni de clave.
            for otro in [m.preparar_mudanza(id, destino, 7000, T0), m.preparar_clave(id, None, T0), m.preparar_clave(id, Some([1; 20]), T0)] {
                assert_eq!(otro.err().as_deref(), Some("a change is already pending"));
            }
            assert_eq!(m.ver(id).unwrap().historial.len(), 1);
            // Ni un "retry" mientras su envío sigue en cola (esperando que la sala esté al día).
            assert_eq!(m.reintentar_intento(id, T0).err().as_deref(), Some("still pending"));

            // Antes de sellar se puede cancelar: no queda nada.
            m.cancelar_intento(id).unwrap();
            let s = m.ver(id).unwrap();
            assert!(s.intento.is_none() && s.historial.is_empty());
            assert_eq!(m.sellar_envio(&envio, None, T0).err().as_deref(), Some("cancelled"));
            assert!(m.cancelar_intento(id).is_err() && m.reintentar_intento(id, T0).is_err() && m.mudar_igual(id, T0).is_err());

            // Si no se puede guardar, el cambio no empieza.
            vaciar_deposito();
            m.clave_local = Some(Zeroizing::new([1; 32]));
            deposito::TOPE.set(10);
            assert!(preparar(&mut m).is_err());
            let s = m.ver(id).unwrap();
            assert!(s.intento.is_none() && s.historial.is_empty());
            deposito::TOPE.set(usize::MAX);
            let cancelado = envio;
            let envio = preparar(&mut m).unwrap();
            // El envío del cambio cancelado, si seguía en cola, no sella ni toca el cambio nuevo.
            assert_eq!(m.sellar_envio(&cancelado, None, T0).err().as_deref(), Some("cancelled"));
            m.fallar(&cancelado, "cancelled");
            m.enviado(&cancelado, "0x0f", T0);
            let i = m.ver(id).unwrap().intento.as_ref().unwrap();
            assert!(i.datos.is_none() && i.tx.is_none() && i.error.is_none());
            // Y si no se puede guardar el marco sellado, no sale nada y se puede seguir cancelando.
            deposito::TOPE.set(10);
            assert!(m.sellar_envio(&envio, None, T0).is_err());
            assert!(m.ver(id).unwrap().intento.as_ref().unwrap().datos.is_none());
            deposito::TOPE.set(usize::MAX);

            // Sellar dos veces da los mismos bytes: un solo sucesor firmado por tramo.
            let d1 = m.sellar_envio(&envio, None, T0).unwrap();
            let d2 = m.sellar_envio(&envio, None, T0).unwrap();
            assert_eq!(d1.datos, d2.datos);
            assert_eq!((d1.chain_id, d1.para), (BASE, m.ver(id).unwrap().recorrido.dir_control(0).unwrap()));
            let s = m.ver(id).unwrap();
            assert_eq!(s.intento.as_ref().unwrap().datos.as_ref(), Some(&d1.datos));
            assert_eq!(s.historial.last().unwrap().marca.as_deref(), Some(hex::encode(&d1.datos[..8]).as_str()));
            // Lo guardado ya tiene los bytes.
            let guardado = descifrar(&Base64::decode_vec(&deposito::leer(LLAVE).unwrap().unwrap()).unwrap(), &[1; 32]).unwrap();
            assert_eq!(guardado.salas[0].intento.as_ref().unwrap().datos.as_ref(), Some(&d1.datos));
            // Una vez sellado cuenta como público: ya no se cancela.
            assert_eq!(m.cancelar_intento(id).err().as_deref(), Some("already sent: it cannot be cancelled"));

            // Un `mandar` que falla deja el intento, con el error (y el hash, si se firmó).
            m.no_salio(&envio, &NoSalio { tx: Some("0x0a".into()), error: "timeout".into() });
            let s = m.ver(id).unwrap();
            let i = s.intento.as_ref().unwrap();
            assert_eq!((i.error.as_deref(), i.tx.as_deref(), i.datos.as_ref()), (Some("timeout"), Some("0x0a"), Some(&d1.datos)));
            let e = s.historial.last().unwrap();
            assert_eq!((e.estado, e.error.as_deref(), e.tx.as_deref()), (Estado::Fallo, Some("timeout"), Some("0x0a")));
            assert!(!i.en_vuelo(T0));
            assert!(preparar(&mut m).is_err());
            // El botón de reenviar de los mensajes no sirve para esto.
            assert_eq!(m.reintentar(id, envio.local), Reintento::Nada);
            assert_eq!(m.reintentar_consultado(id, envio.local, "0x0a", Ok(false)), None);

            // "Retry" manda los mismos bytes. Si la entrada no está, se arma de nuevo.
            let s = m.sala(id).unwrap();
            let guardada = s.historial.pop().unwrap();
            let rearmada = m.reintentar_intento(id, T0).unwrap();
            assert!(rearmada.local != envio.local && rearmada.carga == envio.carga);
            assert_eq!(m.sellar_envio(&rearmada, None, T0).unwrap().datos, d1.datos);
            let s = m.sala(id).unwrap();
            assert_eq!((s.historial.len(), s.historial[0].marca.as_deref(), s.historial[0].tramo), (1, guardada.marca.as_deref(), 0));
            s.historial[0] = guardada;
            let otra_vez = m.reintentar_intento(id, T0).unwrap();
            assert_eq!(otra_vez, envio);
            assert_eq!(m.ver(id).unwrap().historial.last().unwrap().estado, Estado::Enviando);
            // Dos toques seguidos: un solo envío. Con dos, el segundo se quedaría sin poder sellar y su
            // `sin_sincronizar` marcaría como fallido el cambio que está en vuelo.
            assert_eq!(m.reintentar_intento(id, T0).err().as_deref(), Some("still pending"));
            assert_eq!(m.sellar_envio(&otra_vez, None, T0).unwrap().datos, d1.datos);
            m.enviado(&otra_vez, "0x0b", T0 + 5);
            let i = m.ver(id).unwrap().intento.as_ref().unwrap().clone();
            assert_eq!((i.tx.as_deref(), i.hora, i.error.as_deref()), (Some("0x0b"), T0 + 5, None));
            // En vuelo (3 minutos): ni retry, ni "mudar igual", ni ningún otro envío en la sala.
            assert!(i.en_vuelo(T0 + 184) && !i.en_vuelo(T0 + 185));
            assert!(m.reintentar_intento(id, T0 + 60).is_err() && m.mudar_igual(id, T0 + 60).is_err());
            pasada(&mut m, id, 151, T0 + 60, &[], &[]);
            assert_eq!(m.lista_para_enviar(id, T0 + 60), Lista::Espera);
            let mensaje = m.preparar_envio(id, Carga::Texto("hola".into()), None).unwrap();
            assert_eq!(m.sellar_envio(&mensaje, None, T0 + 60).err().as_deref(), Some(SIN_SINCRONIZAR));
            // Sin recibo a los 3 minutos: falla, y el intento sigue ahí.
            m.recibo(id, envio.local, "0x0a", None);
            assert!(m.ver(id).unwrap().intento.as_ref().unwrap().error.is_none(), "el recibo de la tx vieja no cuenta");
            m.recibo(id, envio.local, "0x0b", None);
            let s = m.ver(id).unwrap();
            assert_eq!(s.intento.as_ref().unwrap().error.as_deref(), Some(SIN_CONFIRMAR));
            assert_eq!(s.historial.iter().find(|e| e.es_control()).unwrap().error.as_deref(), Some(SIN_CONFIRMAR));
            pasada(&mut m, id, 152, T0 + 200, &[], &[]);
            assert_eq!(m.lista_para_enviar(id, T0 + 200), Lista::Si);

            if mudanza {
                // "Mudar igual": el tramo firmado es el mismo que lleva el marco, por si llega después.
                let firmado = m.ver(id).unwrap().intento.as_ref().unwrap().sucesor.clone().unwrap();
                m.mudar_igual(id, T0 + 200).unwrap();
                let s = m.ver(id).unwrap();
                assert!(s.intento.is_none() && s.recorrido.soy_admin());
                let vivo = s.vivo().unwrap();
                assert_eq!((vivo.n, vivo.lugar, vivo.desde_bloque, vivo.cert, vivo.secreto[..].to_vec()), (1, destino, 7000, firmado.cert, firmado.secreto[..].to_vec()));
                // La entrada de la mudanza que no salió se va; queda la línea de enlace y el mensaje, que no entró.
                assert_eq!(resumen(s), [(Clase::Texto, 0, "hola".to_string()), (Clase::Enlace, 1, String::new())]);
                assert_eq!(s.cadenas(), [10, BASE]);
                // Un miembro que sí ve el marco en la cadena llega al mismo tramo.
                let (mut bea, b) = (Modelo::default(), 1);
                let mut r = s.recorrido.clone();
                r.semilla_control = None;
                r.tramos.truncate(1);
                r.tramos[0].fin = None;
                bea.agregar("sala", r, billetera(1)).unwrap();
                pasada(&mut bea, b, 300, T0, &[carta(&d1, 250, 0)], &[]);
                let t = &bea.ver(b).unwrap().recorrido.tramos[1];
                assert_eq!((t.n, t.lugar, t.desde_bloque, t.cert, t.secreto[..].to_vec()), (1, destino, 7000, firmado.cert, firmado.secreto[..].to_vec()));
                // Y el admin, al releer el tramo viejo, encuentra su fin real sin cambiar de estado.
                m.releer(id, None).unwrap();
                pasada(&mut m, id, 300, T0 + 300, &[carta(&d1, 250, 0)], &[]);
                let s = m.ver(id).unwrap();
                assert_eq!((s.recorrido.tramos[0].fin, s.recorrido.tramos.len(), s.en), (Some(Fin { bloque: 250, indice: 0 }), 2, 1));
                assert!(s.historial.iter().all(|e| e.clase != Clase::Mudanza), "el marco tardío no deja línea");
            } else {
                // Un cambio de clave no tiene "mudar igual": solo retry.
                assert_eq!(m.mudar_igual(id, T0 + 200).err().as_deref(), Some("nothing pending"));
                assert!(m.ver(id).unwrap().intento.is_some());
                // Cuando la lectura lo aplica, el intento termina.
                let marco = carta(&d1, 160, 0);
                let paso = pasada(&mut m, id, 170, T0 + 200, std::slice::from_ref(&marco), &[]);
                assert_eq!(paso.confirmados, [envio.local]);
                let s = m.ver(id).unwrap();
                assert!(s.intento.is_none());
                assert_eq!((s.en, s.recorrido.tramos.len(), s.recorrido.bloqueo), (1, 2, None));
                assert_eq!(s.recorrido.tramos[1].desde_bloque, 150);
                let e = s.historial.last().unwrap();
                assert_eq!((e.clase, e.estado, e.error.as_deref(), e.quienes.len()), (Clase::Clave, Estado::Confirmado, None, 1));
                // El mismo marco minado dos veces (un retry): el segundo no cambia nada.
                let (largo, tramos) = (s.historial.len(), s.recorrido.tramos.len());
                m.releer(id, None).unwrap();
                pasada(&mut m, id, 170, T0 + 200, &[marco, carta(&d1, 165, 0)], &[]);
                let s = m.ver(id).unwrap();
                assert_eq!((s.historial.len(), s.recorrido.tramos.len()), (largo, tramos));
                // Un `enviado` o un fallo que llega tarde, de aquel cambio ya aplicado, no toca el siguiente.
                m.preparar_clave(id, None, T0 + 300).unwrap();
                m.enviado(&envio, "0x0c", T0 + 300);
                m.no_salio(&envio, &NoSalio { tx: Some("0x0c".into()), error: "timeout".into() });
                let i = m.ver(id).unwrap().intento.as_ref().unwrap();
                assert!(i.tx.is_none() && i.error.is_none() && !i.en_vuelo(T0 + 300));
            }
            vaciar_deposito();
        }
    }

    #[test]
    fn reintentar_sin_duplicar() {
        use Decision::*;
        // La decisión, sola.
        assert_eq!(decidir_reintento(Estado::Fallo, Some(CAMBIO), true), Encolar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some(REVIRTIO), true), Encolar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some(SIN_SINCRONIZAR), false), Encolar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some(CERRADA), false), Encolar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some("insufficient funds"), false), Encolar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some(SIN_CONFIRMAR), true), Consultar);
        assert_eq!(decidir_reintento(Estado::Fallo, Some("timeout"), true), Consultar);
        assert_eq!(decidir_reintento(Estado::Fallo, None, true), Consultar);
        for estado in [Estado::Enviando, Estado::Enviado, Estado::Confirmado, Estado::Recibido] {
            assert_eq!(decidir_reintento(estado, Some(CAMBIO), false), Nada);
        }

        let (mut m, id) = admin();
        pasada(&mut m, id, 150, T0, &[], &[]);
        let enviar = |m: &mut Modelo, t: &str| {
            let (envio, d) = texto(m, id, t, T0);
            m.enviado(&envio, &format!("0x{t}"), T0);
            (envio, d)
        };
        let (a, _) = enviar(&mut m, "a1");
        let (b, _) = enviar(&mut m, "b2");
        let (c, _) = enviar(&mut m, "c3");
        let (d, dd) = enviar(&mut m, "d4");
        // Mientras está saliendo, el botón no hace nada.
        assert_eq!(m.reintentar(id, a.local), Reintento::Nada);
        // Revirtió: su tx está en un bloque y no cuenta. Se manda de nuevo, sellado de nuevo.
        m.recibo(id, a.local, "0xa1", Some((Some(151), false)));
        let marca_vieja = m.ver(id).unwrap().historial[0].marca.clone();
        assert_eq!(m.ver(id).unwrap().historial[0].error.as_deref(), Some(REVIRTIO));
        let Reintento::Encolar(a2) = m.reintentar(id, a.local) else { panic!() };
        assert_eq!(a2, a);
        let e = m.ver(id).unwrap().historial.last().unwrap();
        assert_eq!((e.texto.as_str(), e.estado, e.tx.as_deref(), e.marca.as_deref(), e.error.as_deref(), e.bloque), ("a1", Estado::Enviando, None, None, None, None));
        m.sellar_envio(&a2, None, T0).unwrap();
        assert_ne!(m.ver(id).unwrap().historial.last().unwrap().marca, marca_vieja);
        assert_eq!(m.ver(id).unwrap().historial.len(), 4);

        // Sin confirmar: primero se le pregunta al nodo de la cadena en que salió.
        m.recibo(id, b.local, "0xb2", None);
        assert_eq!(m.reintentar(id, b.local), Reintento::Consultar { cadena: BASE, tx: "0xb2".into() });
        // El nodo la conoce: sigue pendiente, no se manda nada. Si no contesta, tampoco.
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2", Ok(true)), None);
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2", Err("timeout".into())), None);
        let e = m.ver(id).unwrap().historial.iter().find(|e| e.local == Some(b.local)).unwrap();
        assert_eq!((e.estado, e.tx.as_deref()), (Estado::Fallo, Some("0xb2")));
        // No la conoce: a la cola de nuevo.
        // Una respuesta sobre otra tx que la que tiene la entrada no dice nada de ella.
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb1", Ok(false)), None);
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2", Ok(false)), Some(b.clone()));
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2", Ok(false)), None, "ya está saliendo");
        // Dos toques: los dos preguntaron por la misma tx. El primero la reenvió y el nodo la rechazó
        // ya firmada (otra tx, que puede seguir pendiente); la respuesta del segundo, sobre la tx
        // vieja, no la manda otra vez sin preguntar por la nueva.
        m.sellar_envio(&b, None, T0).unwrap();
        assert!(m.no_salio(&b, &NoSalio { tx: Some("0xb2bis".into()), error: "rate limited".into() }));
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2", Ok(false)), None);
        assert_eq!(m.reintentar(id, b.local), Reintento::Consultar { cadena: BASE, tx: "0xb2bis".into() });
        assert_eq!(m.reintentar_consultado(id, b.local, "0xb2bis", Ok(false)), Some(b.clone()));

        // Un error del nodo después de firmar (queda el hash): también se pregunta.
        m.no_salio(&c, &NoSalio { tx: Some("0xc3bis".into()), error: "already known".into() });
        assert_eq!(m.reintentar(id, c.local), Reintento::Consultar { cadena: BASE, tx: "0xc3bis".into() });
        // Nunca se firmó (no hay hash): directo a la cola.
        let (e5, _) = texto(&mut m, id, "e5", T0);
        m.no_salio(&e5, &NoSalio { tx: None, error: "insufficient funds".into() });
        assert!(m.ver(id).unwrap().historial.iter().any(|e| e.local == Some(e5.local) && e.tx.is_none() && e.estado == Estado::Fallo));
        assert_eq!(m.reintentar(id, e5.local), Reintento::Encolar(e5.clone()));
        // No llegó a estar al día.
        let f6 = m.preparar_envio(id, Carga::Texto("f6".into()), None).unwrap();
        m.fallar(&f6, SIN_SINCRONIZAR);
        assert_eq!(m.reintentar(id, f6.local), Reintento::Encolar(f6.clone()));

        // Si la lectura la confirma mientras tanto, ya no hay nada que reenviar.
        m.recibo(id, d.local, "0xd4", None);
        pasada(&mut m, id, 160, T0, &[], &[carta(&dd, 155, 0)]);
        let e = m.ver(id).unwrap().historial.iter().find(|e| e.texto == "d4").unwrap();
        assert_eq!((e.estado, e.error.as_deref(), e.local), (Estado::Confirmado, None, None));
        assert_eq!(m.reintentar(id, d.local), Reintento::Nada);
        assert_eq!(m.reintentar_consultado(id, d.local, "0xd4", Ok(false)), None);

        // Una nota de voz se reenvía con su ficha (los bytes los tiene quien grabó).
        let nota = [1u8; 50];
        let v = m.preparar_envio(id, Carga::Audio { codec: 2, ds: 30 }, Some(&nota)).unwrap();
        m.fallar(&v, SIN_SINCRONIZAR);
        assert_eq!(m.reintentar(id, v.local), Reintento::Encolar(Envio { id, local: v.local, carga: Carga::Audio { codec: 2, ds: 30 } }));
        // Una imagen, igual (los datos los tiene quien la eligió).
        let carga = Carga::Imagen { formato: 1, ancho: 40, alto: 30 };
        let f = m.preparar_envio(id, carga.clone(), Some(&nota)).unwrap();
        m.fallar(&f, SIN_SINCRONIZAR);
        assert_eq!(m.reintentar(id, f.local), Reintento::Encolar(Envio { id, local: f.local, carga }));

        // Al abrir de nuevo, lo que quedó saliendo sin tx falló por cierre; lo que tiene tx sigue esperando.
        m.al_abrir();
        let s = m.ver(id).unwrap();
        let cerradas = s.historial.iter().filter(|e| e.error.as_deref() == Some(CERRADA)).count();
        assert!(cerradas >= 3 && s.historial.iter().all(|e| e.estado != Estado::Enviando));
        assert_eq!(m.reintentar(id, a.local), Reintento::Encolar(a));
        assert!(m.sin_recibo().is_empty());
    }

    #[test]
    fn guardado_que_falla_se_avisa_una_vez() {
        vaciar_deposito();
        let (mut m, id) = admin();
        m.clave_local = Some(Zeroizing::new([1; 32]));
        pasada(&mut m, id, 150, T0, &[], &[]);
        assert_eq!(m.falla_de_guardado(), None);
        deposito::TOPE.set(10);
        pasada(&mut m, id, 151, T0, &[], &[]);
        pasada(&mut m, id, 152, T0, &[], &[]);
        assert!(m.falla_de_guardado().is_some_and(|e| e.contains("storage full")));
        pasada(&mut m, id, 153, T0, &[], &[]);
        assert_eq!(m.falla_de_guardado(), None, "una vez por racha");
        // Un mensaje sale igual aunque no se pueda guardar.
        assert!(m.preparar_envio(id, Carga::Texto("hola".into()), None).is_ok());
        // Una sala nueva, no: si no queda guardada, no queda.
        assert!(m.crear_sala("otra", BASE, 100, billetera(8)).is_err());
        assert_eq!(m.almacen.salas.len(), 1);
        deposito::TOPE.set(usize::MAX);
        pasada(&mut m, id, 154, T0, &[], &[]);
        deposito::TOPE.set(10);
        pasada(&mut m, id, 155, T0, &[], &[]);
        assert!(m.falla_de_guardado().is_some(), "otra racha, otro aviso");
        vaciar_deposito();
    }

    // ───────────── identidad: los nombres no viajan, la agenda, las wallets ─────────────

    /// Todo lo que se sella lleva el nombre vacío (texto, nota de voz, imagen, aviso de salida, mudanza y
    /// cambio de clave), y el nombre que venga en un marco (de quien todavía lo manda) no se guarda ni se usa.
    #[test]
    fn los_nombres_no_viajan() {
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        // Lo que dice un marco, leído por otro dispositivo de la sala: el nombre y la clase del cuerpo.
        let leido = |m: &Modelo, id: u64, d: &Despacho, pos: (u64, u64)| match m.ver(id).unwrap().recorrido.leer(0, &d.de, &d.datos, pos) {
            Hecho::Mensaje { apodo, cuerpo, .. } => Some((apodo, std::mem::discriminant(&cuerpo))),
            _ => None,
        };
        let clase = |c: &Cuerpo| std::mem::discriminant(c);
        let (nota, foto) = (vec![0x5a; 300], vec![7u8; 200]);
        let envios = [
            (Carga::Texto("hola".into()), None, Cuerpo::Texto(String::new())),
            (Carga::Audio { codec: 1, ds: 42 }, Some(&nota), Cuerpo::Audio { codec: 1, ds: 42, bytes: vec![] }),
            (Carga::Imagen { formato: 1, ancho: 40, alto: 30 }, Some(&foto), Cuerpo::Imagen { formato: 1, ancho: 40, alto: 30, datos: vec![] }),
            (Carga::Salida, None, Cuerpo::Salida),
        ];
        for (i, (carga, adjunto, cuerpo)) in envios.into_iter().enumerate() {
            let adjunto = adjunto.map(Vec::as_slice);
            let envio = bea.preparar_envio(b, carga, adjunto).unwrap();
            let d = bea.sellar_envio(&envio, adjunto, T0).unwrap();
            assert_eq!(leido(&ana, a, &d, (111, i as u64)), Some((String::new(), clase(&cuerpo))), "envío {i}");
        }
        // Una mudanza y un cambio de clave: los lee bea (a quien la clave nueva no le llega: nunca anunció su llave acá).
        let yo_bea = bea.ver(b).unwrap().yo();
        let destino = Lugar { chain_id: 10, direccion: [0x44; 20] };
        let envio = ana.preparar_clave(a, None, T0).unwrap();
        let d = ana.sellar_envio(&envio, None, T0).unwrap();
        let mut de_bea = bea.ver(b).unwrap().recorrido.clone();
        assert!(matches!(de_bea.leer_control(0, &yo_bea, &d.de, &d.datos, (120, 0)), Control::Clave { apodo, .. } if apodo.is_empty()));
        let (mut ana2, a2) = admin();
        let (bea2, b2) = invitado(&ana2, a2, 1);
        pasada(&mut ana2, a2, 110, T0, &[], &[]);
        let envio = ana2.preparar_mudanza(a2, destino, 7000, T0).unwrap();
        let d = ana2.sellar_envio(&envio, None, T0).unwrap();
        let mut de_bea2 = bea2.ver(b2).unwrap().recorrido.clone();
        assert!(matches!(de_bea2.leer_control(0, &yo_bea, &d.de, &d.datos, (120, 0)), Control::Mudanza { apodo, a } if apodo.is_empty() && a == destino));

        // Al revés: un marco que trae un nombre (lo manda una versión anterior). No queda en ningún lado.
        let (mut ana, a) = admin();
        let (bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        let s = bea.ver(b).unwrap();
        let con_nombre = s.recorrido.sellar(&s.yo(), "bea la de antes", &Cuerpo::Texto("hola".into()), true, None).unwrap();
        let se_va = s.recorrido.sellar(&s.yo(), "bea la de antes", &Cuerpo::Salida, false, None).unwrap();
        let cartas: Vec<Carta> = [con_nombre, se_va]
            .iter()
            .enumerate()
            .map(|(i, x)| Carta { de: dir(1), datos: x.datos.clone(), bloque: 111, indice: i as u64, tx: format!("0x{:064x}", 0xbea0 + i), hora: T0, prueba: Prueba::Falta })
            .collect();
        let paso = pasada(&mut ana, a, 112, T0, &[], &cartas);
        assert_eq!(paso.nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some("hola".into()) }]);
        let s = ana.ver(a).unwrap();
        assert_eq!(s.historial.iter().map(|e| (e.wallet, e.salida, e.texto.as_str())).collect::<Vec<_>>(), [(Some(dir(1)), false, "hola"), (Some(dir(1)), true, "")]);
        assert!(!serde_json::to_string(&ana.almacen).unwrap().contains("bea la de antes"));
        // Se la ve por su dirección; con otro nombre, si quien lee la agendó así.
        assert_eq!(ana.almacen.quien_de(&s.historial[0]), corto(&dir(1)));
        ana.agendar(&dir(1), "Beatriz").unwrap();
        assert_eq!(ana.almacen.quien_de(&ana.ver(a).unwrap().historial[0]), "Beatriz");
        // Una mudanza con nombre: tampoco.
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        pasada(&mut ana, a, 110, T0, &[], &[]);
        pasada(&mut bea, b, 110, T0, &[], &[]);
        let s = ana.ver(a).unwrap();
        let sucesor = s.recorrido.preparar_mudanza(destino, 7000).unwrap();
        let marco = s.recorrido.sellar_mudanza(&s.yo(), "ana la admin", &sucesor).unwrap();
        let carta = Carta { de: dir(7), datos: marco.datos, bloque: 120, indice: 0, tx: format!("0x{:064x}", 0xa7a), hora: T0, prueba: Prueba::Falta };
        pasada(&mut bea, b, 125, T0, std::slice::from_ref(&carta), &[]);
        let s = bea.ver(b).unwrap();
        assert_eq!(s.historial.iter().map(|e| (e.clase, e.lugar, e.wallet)).collect::<Vec<_>>(), [(Clase::Mudanza, Some(destino), Some(dir(7)))]);
        assert!(!serde_json::to_string(&bea.almacen).unwrap().contains("ana la admin"));
    }

    #[test]
    fn nombres_que_pone_quien_lee() {
        // Un nombre: sin espacios a los lados, de 1 a 32 caracteres, sin caracteres de control. Vacío = ninguno.
        assert_eq!(leer_nombre("  Bea  "), Ok(Some("Bea".into())));
        assert_eq!(leer_nombre("   "), Ok(None));
        assert_eq!(leer_nombre(""), Ok(None));
        assert_eq!(leer_nombre(&"ñ".repeat(32)), Ok(Some("ñ".repeat(32))));
        assert_eq!(leer_nombre(&"ñ".repeat(33)).err().as_deref(), Some("name: 1 to 32 characters"));
        assert!(leer_nombre("be\na").is_err() && leer_nombre("be\u{7}a").is_err());
        assert_eq!(corto(&[0x11; 20]), "0x1111…1111");
        assert_eq!(corto(&dir(7)), format!("{}…{}", &cadena::checksum(&dir(7))[..6], &cadena::checksum(&dir(7))[38..]));

        vaciar_deposito();
        let mut m = Modelo::default();
        m.instalar(crear_con("contraseña", CHICOS).unwrap());
        let a = m.crear_sala("sala", BASE, 100, billetera(7)).unwrap();
        let b = m.crear_sala("otra", BASE, 100, billetera(8)).unwrap();
        // Las wallets propias (la de cualquier sala), "you"; las demás, su dirección corta.
        assert_eq!((m.almacen.quien(&dir(7)), m.almacen.quien(&dir(8))), (VOS.to_string(), VOS.to_string()));
        assert_eq!(m.almacen.quien(&dir(1)), corto(&dir(1)));
        assert_eq!(m.almacen.agendado(&dir(1)), None);
        // Agendada: ese nombre, en todas las salas (la agenda es una sola).
        m.agendar(&dir(1), "  Bea ").unwrap();
        assert_eq!((m.almacen.quien(&dir(1)), m.almacen.agendado(&dir(1))), ("Bea".to_string(), Some("Bea")));
        assert_eq!(m.almacen.agenda.keys().collect::<Vec<_>>(), [&cadena::hex_dir(&dir(1))]);
        for id in [a, b] {
            let mut e = entrada(0);
            e.wallet = Some(dir(1));
            m.sala(id).unwrap().historial.push(e);
            assert_eq!(m.almacen.quien_de(m.ver(id).unwrap().historial.last().unwrap()), "Bea");
        }
        // Lo propio es "you" aunque la entrada no diga de qué wallet; sin wallet, no se sabe.
        let mia = Entrada::nueva(De::Yo, Clase::Texto, Estado::Enviando);
        assert_eq!(m.almacen.quien_de(&mia), "you");
        assert_eq!(m.almacen.quien_de(&Entrada::nueva(De::Otro, Clase::Enlace, Estado::Recibido)), "?");
        // Un nombre que no sirve no cambia nada. Otro nombre lo reemplaza.
        assert!(m.agendar(&dir(1), &"x".repeat(33)).is_err());
        assert_eq!(m.almacen.quien(&dir(1)), "Bea");
        m.agendar(&dir(1), "Beatriz").unwrap();
        m.agendar(&dir(2), "Caro").unwrap();
        // Queda guardada (y no en las salas: ninguna entrada lleva nombre).
        let abierto = abrir_con("contraseña", CHICOS).unwrap();
        assert_eq!(abierto.almacen.agenda.values().collect::<Vec<_>>(), ["Beatriz", "Caro"]);
        assert!(!serde_json::to_string(&abierto.almacen.salas).unwrap().contains("Beatriz"));
        // Si no se puede guardar, no queda.
        deposito::TOPE.set(10);
        assert!(m.agendar(&dir(3), "Dani").is_err_and(|e| e.contains("storage full")));
        assert!(m.agendar(&dir(1), "").is_err());
        assert_eq!((m.almacen.agenda.len(), m.almacen.quien(&dir(1)), m.almacen.quien(&dir(3))), (2, "Beatriz".to_string(), corto(&dir(3))));
        deposito::TOPE.set(usize::MAX);
        // Vacío la saca de la agenda: vuelve a verse su dirección.
        m.agendar(&dir(1), "  ").unwrap();
        assert_eq!((m.almacen.quien(&dir(1)), m.almacen.agenda.len()), (corto(&dir(1)), 1));
        m.agendar(&dir(1), "").unwrap();
        assert_eq!(abrir_con("contraseña", CHICOS).unwrap().almacen.agenda.len(), 1);
        vaciar_deposito();
    }

    #[test]
    fn wallets_de_la_lista() {
        vaciar_deposito();
        let mut m = Modelo::default();
        m.instalar(crear_con("contraseña", CHICOS).unwrap());
        assert_eq!(m.almacen.wallet_reciente(), None);
        // Una nueva (con su frase) y una importada por su clave (sin frase). Sin nombre: "wallet N".
        let hex = m.sumar_wallet("", " Hex ").unwrap();
        let sin_nombre = m.sumar_wallet("", "").unwrap();
        let erik = m.sumar_wallet(&format!("0x{}", hex::encode([3u8; 32])), "Erik").unwrap();
        assert_eq!(erik, dir(3));
        let w = &m.almacen.wallets;
        assert_eq!(w.iter().map(|w| (w.nombre.as_str(), w.direccion)).collect::<Vec<_>>(), [("Hex", hex), ("wallet 1", sin_nombre), ("Erik", erik)]);
        assert_eq!(w.iter().map(|w| w.frase.as_ref().map(|f| f.split(' ').count())).collect::<Vec<_>>(), [Some(12), Some(12), None]);
        assert!(w.iter().all(|w| w.creada > 0) && w[2].clave[..] == [3u8; 32]);
        // La frase de una es la de esa wallet: importarla de nuevo da la misma dirección, que ya está.
        let frase = w[0].frase.as_ref().unwrap().to_string();
        assert_eq!(m.sumar_wallet(&frase, "otra vez").err().as_deref(), Some("wallet already in the list"));
        assert_eq!(m.sumar_wallet(&hex::encode([3u8; 32]), "").err().as_deref(), Some("wallet already in the list"));
        assert_eq!(m.sumar_wallet("noesunaclave", "").err().as_deref(), Some("paste a seed phrase or a private key (64 hex)"));
        assert_eq!(m.sumar_wallet("uno dos tres", "").err().as_deref(), Some("invalid seed phrase"));
        assert_eq!(m.sumar_wallet("", &"x".repeat(33)).err().as_deref(), Some("name: 1 to 32 characters"));
        assert_eq!(m.almacen.wallets.len(), 3);
        // Otra sin nombre toma el primer "wallet N" libre.
        m.nombrar_wallet(&sin_nombre, "wallet 2").unwrap();
        let otra = m.sumar_wallet("", "").unwrap();
        assert_eq!(m.almacen.wallet(&otra).unwrap().nombre, "wallet 1");
        // Cambiarle el nombre: solo acá. Vacío no vale; una que no está, tampoco.
        m.nombrar_wallet(&erik, "  Erik el rojo ").unwrap();
        assert_eq!(m.almacen.wallet(&erik).unwrap().nombre, "Erik el rojo");
        assert_eq!(m.nombrar_wallet(&erik, "  ").err().as_deref(), Some("name: 1 to 32 characters"));
        assert_eq!(m.nombrar_wallet(&dir(9), "x").err().as_deref(), Some(SIN_WALLET));
        // Las propias se ven como "you" aunque no estén en ninguna sala.
        assert_eq!(m.almacen.quien(&erik), "you");

        // Elegir: una de la lista (la misma clave) o una nueva, que no queda en la lista hasta que entra con una sala.
        assert!(m.revisar(&Eleccion::Lista(erik)).is_ok() && m.revisar(&Eleccion::Nueva("Sol".into())).is_ok());
        assert_eq!(m.revisar(&Eleccion::Lista(dir(9))).err().as_deref(), Some(SIN_WALLET));
        assert!(m.revisar(&Eleccion::Nueva("x".repeat(33))).is_err());
        let elegida = m.elegir(&Eleccion::Lista(erik)).unwrap();
        assert_eq!((elegida.direccion, &elegida.clave[..], elegida.nombre.as_str()), (erik, &[3u8; 32][..], "Erik el rojo"));
        let nueva = m.elegir(&Eleccion::Nueva(" Sol ".into())).unwrap();
        assert_eq!((nueva.nombre.as_str(), nueva.frase.is_some(), m.almacen.wallets.len()), ("Sol", true, 4));
        // Dos salas con la misma wallet, y una con una nueva: la lista suma solo la nueva.
        let a = m.crear_sala("a", BASE, 100, elegida.clone()).unwrap();
        let b = m.crear_sala("b", BASE, 100, m.elegir(&Eleccion::Lista(erik)).unwrap()).unwrap();
        assert_eq!((m.ver(a).unwrap().mi_wallet, m.ver(b).unwrap().mi_wallet, m.almacen.wallets.len(), m.almacen.salas_de(&erik)), (erik, erik, 4, 2));
        let c = m.crear_sala("c", BASE, 100, nueva.clone()).unwrap();
        let s = m.ver(c).unwrap();
        assert_eq!((s.mi_wallet, s.frase.as_deref(), &s.mi_clave[..]), (nueva.direccion, nueva.frase.as_deref(), &nueva.clave[..]));
        assert_eq!(m.almacen.wallets.iter().map(|w| w.nombre.as_str()).collect::<Vec<_>>(), ["Hex", "wallet 2", "Erik el rojo", "wallet 1", "Sol"]);
        assert_eq!((m.almacen.salas_de(&nueva.direccion), m.almacen.salas_de(&hex)), (1, 0));
        // Una wallet suelta (sin nombre) que entra con una sala queda como "wallet N".
        let d = m.crear_sala("d", BASE, 100, billetera(5)).unwrap();
        assert_eq!(m.almacen.wallet(&dir(5)).map(|w| w.nombre.as_str()), Some("wallet 3"));

        // La que viene elegida es la que se usó último: la de la sala más nueva…
        for (i, w) in m.almacen.wallets.iter_mut().enumerate() {
            w.creada = 10 + i as u64;
        }
        for (i, id) in [a, b, c, d].into_iter().enumerate() {
            m.sala(id).unwrap().creada = 100 + i as u64;
        }
        assert_eq!(m.almacen.wallet_reciente(), Some(dir(5)));
        // …o la del último envío propio (lo que mandan los demás no cuenta)…
        let mut propio = Entrada::nueva(De::Yo, Clase::Texto, Estado::Confirmado);
        propio.hora = 500;
        m.sala(a).unwrap().historial.push(propio);
        let mut ajeno = entrada(1);
        ajeno.hora = 900;
        m.sala(c).unwrap().historial.push(ajeno);
        assert_eq!((m.ver(a).unwrap().ultimo_uso(), m.ver(c).unwrap().ultimo_uso()), (500, 102));
        assert_eq!(m.almacen.wallet_reciente(), Some(erik));
        // …o una que se acaba de agregar…
        m.almacen.wallets[0].creada = 600;
        assert_eq!(m.almacen.wallet_reciente(), Some(hex));
        // …pero en el mismo segundo, un envío gana a una wallet recién agregada (antes ganaba la más nueva).
        m.almacen.wallets[0].creada = 500;
        assert_eq!(m.almacen.wallet_reciente(), Some(erik));
        m.almacen.wallets[0].creada = 600;

        // Borrar: no si la usa una sala. Borrar la sala no se lleva la wallet.
        assert_eq!(m.quitar_wallet(&erik).err().as_deref(), Some("a room uses this wallet"));
        m.borrar(a).unwrap();
        assert_eq!(m.quitar_wallet(&erik).err().as_deref(), Some("a room uses this wallet"));
        m.borrar(b).unwrap();
        assert_eq!((m.almacen.salas_de(&erik), m.almacen.wallet(&erik).is_some()), (0, true));
        assert_eq!(m.quitar_wallet(&dir(9)).err().as_deref(), Some(SIN_WALLET));
        // Si no se puede guardar, nada cambia: ni se va, ni entra otra, ni cambia de nombre.
        deposito::TOPE.set(10);
        assert!(m.quitar_wallet(&erik).is_err_and(|e| e.contains("storage full")));
        assert!(m.sumar_wallet("", "no entra").is_err() && m.nombrar_wallet(&erik, "no").is_err());
        assert!(m.crear_sala("e", BASE, 100, billetera(6)).is_err());
        assert_eq!((m.almacen.wallets.len(), m.almacen.wallet(&erik).unwrap().nombre.as_str(), m.almacen.wallet(&dir(6)).is_none()), (6, "Erik el rojo", true));
        deposito::TOPE.set(usize::MAX);
        m.quitar_wallet(&erik).unwrap();
        assert!(m.almacen.wallet(&erik).is_none() && m.elegir(&Eleccion::Lista(erik)).is_err());
        // Todo eso quedó guardado.
        let abierto = abrir_con("contraseña", CHICOS).unwrap();
        assert_eq!(abierto.almacen.wallets.iter().map(|w| w.nombre.as_str()).collect::<Vec<_>>(), ["Hex", "wallet 2", "wallet 1", "Sol", "wallet 3"]);
        assert_eq!(abierto.almacen.salas.len(), 2);
        vaciar_deposito();
    }

    // ───────────── canales (desde 6.1) ─────────────

    /// Un canal de Ana (wallet 7) en Base desde el bloque 100, con Bea (1) y Caro (2) leyendo.
    fn canal_con_lectores() -> ((Modelo, u64), (Modelo, u64), (Modelo, u64)) {
        let mut ana = Modelo::default();
        let a = ana.crear_canal("canal", BASE, 100, billetera(7)).unwrap();
        let (bea, caro) = (invitado(&ana, a, 1), invitado(&ana, a, 2));
        ((ana, a), bea, caro)
    }

    /// Un marco de contenido de esa wallet con el secreto verdadero del canal, armado por fuera (como
    /// lo haría cualquiera que tiene la invitación): la app no deja.
    fn marco_ajeno(m: &Modelo, id: u64, b: u8, cuerpo: Cuerpo) -> Despacho {
        let s = m.ver(id).unwrap();
        let mut r = s.recorrido.clone();
        for t in &mut r.tramos {
            t.autores.clear();
        }
        let sellado = r.sellar(&billetera(b).0, SIN_NOMBRE, &cuerpo, false, None).unwrap();
        Despacho { chain_id: sellado.para.chain_id, para: sellado.para.direccion, datos: sellado.datos, de: dir(b), clave: Zeroizing::new([b; 32]) }
    }

    #[test]
    fn canal_de_punta_a_punta() {
        let ((mut ana, a), (mut bea, b), (mut caro, c)) = canal_con_lectores();
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 110, T0, &[], &[]);
            assert!(m.ver(id).unwrap().es_canal());
        }
        assert!(ana.ver(a).unwrap().puedo_escribir() && !bea.ver(b).unwrap().puedo_escribir());
        assert!(!ana.ver(a).unwrap().recorrido.autores().is_empty() && !admin().0.ver(admin().1).unwrap().es_canal());
        // Los lectores no escriben, ni zumban, ni marcan leído; nadie avisa que se va.
        assert_eq!(bea.preparar_envio(b, Carga::Texto("hola".into()), None).err().as_deref(), Some(ERROR_SOLO_AUTORES));
        assert_eq!(bea.preparar_largo(b, Adjunto::Audio { codec: 1, ds: 10 }, &[1; 70_000], None).err().as_deref(), Some(ERROR_SOLO_AUTORES));
        for m in [(&mut bea, b), (&mut ana, a)] {
            assert_eq!(m.0.preparar_envio(m.1, Carga::Zumbido, None).err().as_deref(), Some(NO_EN_CANAL));
            assert_eq!(m.0.preparar_envio(m.1, Carga::Salida, None).err().as_deref(), Some(NO_EN_CANAL));
        }
        // Un canal no cambia la clave: ni "new key" ni "remove".
        assert!(ana.preparar_clave(a, None, T0).unwrap_err().starts_with("a channel can't change its key"));
        assert!(ana.preparar_clave(a, Some(dir(1)), T0).is_err());
        assert_eq!(bea.preparar_autores(b, &[dir(1)], T0).err().as_deref(), Some("only the room creator can do that"));

        // Ana publica; Bea y Caro leen (y les cuenta como no leído).
        let (_, d) = texto(&mut ana, a, "primera", T0);
        assert!(!d.datos.is_empty());
        let mut contenido = vec![carta(&d, 111, 0)];
        // Bea arma por fuera un texto con el secreto verdadero, y Ana un zumbido: no los ve nadie.
        contenido.push(carta(&marco_ajeno(&bea, b, 1, Cuerpo::Texto("falso".into())), 112, 0));
        contenido.push(carta(&marco_ajeno(&ana, a, 7, Cuerpo::Zumbido), 112, 1));
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            let paso = pasada(m, id, 115, T0, &[], &contenido);
            let s = m.ver(id).unwrap();
            assert_eq!(resumen(s), [(Clase::Texto, 0, "primera".to_string())]);
            assert!(paso.zumbidos.is_empty());
            assert_eq!(paso.nuevos.len(), usize::from(id != a || s.mi_wallet != dir(7)));
            assert_eq!(s.personas().iter().map(|p| p.wallet).collect::<Vec<_>>().contains(&dir(1)), s.mi_wallet == dir(1));
        }
        assert_eq!(bea.ver(b).unwrap().no_leidos, caro.ver(c).unwrap().no_leidos);
        let tx = bea.ver(b).unwrap().historial[0].tx.clone().unwrap();
        assert_eq!(bea.preparar_acuse(b, &tx).err().as_deref(), Some(NO_EN_CANAL));

        // Ana suma a Bea como autora: un tramo nuevo, en el mismo lugar, que todos siguen.
        assert_eq!(ana.preparar_autores(a, &[dir(7)], T0).err().as_deref(), Some("nothing changed"));
        let envio = ana.preparar_autores(a, &[dir(1), dir(7)], T0).unwrap();
        assert_eq!(envio.carga, Carga::Autores);
        assert_eq!(ana.puede_cambiar(a).err().as_deref(), Some("a change is already pending"));
        let d = ana.sellar_envio(&envio, None, T0).unwrap();
        assert_eq!((d.chain_id, d.para), (BASE, ana.ver(a).unwrap().recorrido.dir_control(0).unwrap()));
        ana.enviado(&envio, "0x02", T0);
        let control = [carta(&d, 120, 0)];
        let mut autores = [dir(1), dir(7)];
        autores.sort();
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            pasada(m, id, 130, T0 + 10, &control, &contenido);
            let s = m.ver(id).unwrap();
            assert_eq!((s.en, s.lugar(), s.recorrido.autores()), (1, Some(s.recorrido.tramos[0].lugar), &autores[..]));
            assert!(s.intento.is_none());
            let linea = s.historial.iter().find(|e| e.clase == Clase::Autores).unwrap();
            assert_eq!(linea.quienes, autores.iter().map(cadena::hex_dir).collect::<Vec<_>>());
            assert_eq!((linea.estado, linea.wallet), (if id == a && s.mi_wallet == dir(7) { Estado::Confirmado } else { Estado::Recibido }, Some(dir(7))));
        }
        // Ahora Bea escribe y Caro lo ve; Caro sigue sin poder.
        pasada(&mut bea, b, 131, T0 + 20, &control, &contenido);
        assert!(bea.ver(b).unwrap().puedo_escribir() && !caro.ver(c).unwrap().puedo_escribir());
        let (_, d) = texto(&mut bea, b, "de bea", T0 + 20);
        contenido.push(carta(&d, 132, 0));
        pasada(&mut caro, c, 133, T0 + 20, &control, &contenido);
        assert_eq!(caro.ver(c).unwrap().historial.last().unwrap().texto, "de bea");
        assert_eq!(caro.preparar_envio(c, Carga::Texto("yo".into()), None).err().as_deref(), Some(ERROR_SOLO_AUTORES));
        // La invitación nueva lleva a los dos autores.
        let inv = ana.ver(a).unwrap().recorrido.invitacion().unwrap();
        assert_eq!(leer_invitacion(&inv).unwrap().autores(), &autores[..]);
        assert_eq!(inv.len(), 355 + 2 + 40 * 2);
    }
}
