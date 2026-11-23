//! Leer y mandar por JSON-RPC, sin contrato y sin wallet externa.
//!
//! Cada marco le deja 1 wei a la dirección a la que va (la de la sala o la de control). La huella de
//! una dirección es (saldo, nonce): si no cambió, no llegó nada (una consulta). Si cambió, se buscan
//! las transacciones que llegaron:
//! 1. pocos bloques: se bajan directo;
//! 2. bisección de la huella por bloque (necesita que el nodo guarde el estado de esos bloques);
//! 3. Otterscan (`ots_searchTransactionsAfter`: anvil, Erigon, Reth);
//! 4. el índice público de la cadena (Blockscout), si hay;
//! 5. barrido de a 20 bloques (anda en cualquier nodo).
//!
//! Una revisión puede cubrir menos de lo pedido (tope de tiempo, de páginas o de vueltas): devuelve
//! hasta dónde llegó y la próxima pasada sigue desde ahí. Si empezó antes del tope, algo cubre siempre
//! que el nodo conteste: la bisección llega a bajar sus primeros bloques y el barrido, al menos uno.
//!
//! El nodo no es exacto al instante (§7.3, "la punta"). Lo que contesta sobre los últimos bloques
//! puede ser de un bloque vecino: anvil da "el saldo en N" con el estado de N+1 si el pedido le llega
//! mientras mina, y detrás de una URL pública hay nodos a distinta altura. Sobre un bloque que ya quedó
//! `MARGEN` bloques atrás de la cabeza, contesta lo que es. Por eso de cada dirección se llevan dos
//! cursores y una huella, y vale siempre esto:
//! - todo lo que llegó en los bloques hasta `firme` ya se entregó (se bajaron, o lo probó una huella
//!   que ya no dependía de la punta);
//! - la huella vista nunca sabe de más: es la de verdad de algún bloque que no pasa de `firme` (o, con
//!   el mismo nonce, un saldo que no llega al de `firme`);
//! - `escaneado` (≥ `firme`) es hasta dónde el nodo dijo que no había nada; de lo que pasa de `firme`,
//!   a lo sumo los últimos `MARGEN` bloques quedaron sin bajar (`firme_al_abrir`).
//!
//! De ahí las tres reglas (`revisar`):
//! 1. huella en la cabeza igual a la vista → no llegó nada entre el bloque de una y el de la otra. Como
//!    la de la cabeza puede ser de hasta `MARGEN` bloques antes, lo firme llega a cabeza − `MARGEN` (y a
//!    lo pedido − `MARGEN` si lo pedido está en la punta pero detrás de la cabeza: `probado`);
//! 2. huella distinta → se bajan los bloques desde `firme` (cerca de la punta nunca se decide por una
//!    huella). La huella nueva queda como vista solo si lo bajado la explica wei por wei (`explica`):
//!    ahí es la de un bloque que no pasa de lo bajado, y todo queda firme hasta la cabeza;
//! 3. si no la explica (el nodo contestó con otro bloque, la cadena se reorganizó, o llegó saldo que no
//!    es de una transacción) no se le cree: lo firme vuelve a cabeza − `MARGEN`, la vista pasa a ser la
//!    huella de ESE bloque, ya asentado (un pedido más), y la pasada siguiente baja la punta de nuevo.
//!
//! Repetir no cuesta (las cartas se reconocen por su tx). Una sala quieta sigue costando una consulta
//! por dirección cada vez que se mueve la cabeza, y ninguna si no se movió.
//!
//! Del nodo no se cree quién mandó cada tx: lo que entrega `revisar` pasó el detector del tramo y su
//! remitente sale de la firma de la tx (`autenticar`, `remitente`). Es un filtro sobre las cartas: no
//! toca las reglas de arriba.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha3::{Digest, Keccak256};

use crate::red::{self, Lector};
use crate::remitente::{self, Prueba};
use crate::tx::Tx;

/// Con rangos de hasta estos bloques (más los de la punta, `MARGEN`), se bajan directo.
const DIRECTO: u64 = 3;
/// Los últimos bloques de la cadena, que no se dan por asentados: lo que el nodo contesta sobre ellos
/// puede ser de hasta este número de bloques antes (después, de los que sea: ver `explica`).
pub const MARGEN: u64 = 2;
/// Los bloques de estado que guarda cualquier nodo completo.
const VIEJO: u64 = 128;
/// Bloques por pasada cuando no queda otra que barrer.
const BARRIDO: u64 = 20;
const VUELTAS_OTS: usize = 200;
const PAGINA_INDICE: usize = 50;
const PAGINAS_INDICE: u64 = 40;
/// El índice se consulta hasta su cabeza menos esto.
const ATRASO_INDICE: u64 = 8;
/// Largo del marco de prueba antes de una mudanza (el de un marco MUDANZA).
const LARGO_PRUEBA: usize = 176;
/// Lo que se espera el recibo de una tx (ms).
const ESPERA_RECIBO: f64 = 180_000.0;
/// Lo que le deja cada marco a su dirección (la señal de "hay algo nuevo").
pub const SENIAL: u128 = 1;

pub type R<T> = Result<T, String>;

pub fn q(n: u64) -> String {
    format!("0x{n:x}")
}

pub fn numero(v: &Value) -> R<u64> {
    let s = v.as_str().ok_or_else(|| format!("expected a number, got {v}"))?;
    u64::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| format!("odd number: {s}"))
}

pub fn numero128(v: &Value) -> R<u128> {
    let s = v.as_str().ok_or_else(|| format!("expected a number, got {v}"))?;
    u128::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| format!("odd number: {s}"))
}

/// Número que puede venir en hex ("0x1f"), en decimal ("31") o como número de JSON, como en los índices.
fn numero_flexible(v: &Value) -> Option<u64> {
    let Some(s) = v.as_str() else { return v.as_u64() };
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

pub fn hex_dir(a: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(a))
}

/// Dirección con mayúsculas de control (EIP-55).
pub use phunes_nucleo::checksum;

/// Acepta minúsculas o EIP-55; si tiene mayúsculas y el control no da, es un error de tipeo.
pub fn parsear_dir(texto: &str) -> R<[u8; 20]> {
    let t = texto.trim();
    let cuerpo = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    let a: [u8; 20] =
        hex::decode(cuerpo).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| "not an address (0x and 40 hex)".to_string())?;
    let mezclada = cuerpo.chars().any(|c| c.is_ascii_uppercase()) && cuerpo.chars().any(|c| c.is_ascii_lowercase());
    if mezclada && checksum(&a)[2..] != *cuerpo {
        return Err("address has a typo (checksum)".into());
    }
    Ok(a)
}

fn dir_de(v: &Value) -> Option<[u8; 20]> {
    parsear_dir(v.as_str()?).ok()
}

/// (saldo, nonce) de una dirección. Si no cambió, no le llegó nada: con el mismo nonce no salió nada,
/// así que el saldo no pudo bajar, y con el mismo saldo no entró nada.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub struct Huella {
    pub saldo: u128,
    pub nonce: u64,
}

pub async fn chain_id(l: &Lector) -> R<u64> {
    numero(&l.pedir("eth_chainId", json!([])).await?)
}

/// El último bloque del nodo.
pub async fn cabeza(l: &Lector) -> R<u64> {
    numero(&l.pedir("eth_blockNumber", json!([])).await?)
}

pub async fn saldo(l: &Lector, wallet: &[u8; 20]) -> R<u128> {
    numero128(&l.pedir("eth_getBalance", json!([hex_dir(wallet), "latest"])).await?)
}

/// La huella en ese bloque (`None` = "latest"). Las direcciones sin clave no tienen nonce: no se pide.
/// Primero el saldo y después el nonce: si entre los dos pasa un bloque, la igualdad sigue valiendo.
pub async fn huella_en(l: &Lector, dir: &[u8; 20], bloque: Option<u64>, con_nonce: bool) -> R<Huella> {
    let donde = bloque.map_or_else(|| "latest".to_string(), q);
    let saldo = numero128(&l.pedir("eth_getBalance", json!([hex_dir(dir), donde])).await?)?;
    let nonce = match con_nonce {
        true => numero(&l.pedir("eth_getTransactionCount", json!([hex_dir(dir), donde])).await?)?,
        false => 0,
    };
    Ok(Huella { saldo, nonce })
}

/// ¿La dirección tiene código? (`eth_getCode` distinto de "0x").
pub async fn codigo(l: &Lector, dir: &[u8; 20]) -> R<bool> {
    let v = l.pedir("eth_getCode", json!([hex_dir(dir), "latest"])).await?;
    let s = v.as_str().ok_or("odd answer to eth_getCode")?;
    Ok(!s.trim_start_matches("0x").is_empty())
}

/// Una transacción que llegó a la dirección, con valor. Lo que sale de `revisar` ya tiene `de`
/// comprobado con la firma de la tx (`remitente`); lo de adentro, todavía no.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carta {
    pub de: [u8; 20],
    pub datos: Vec<u8>,
    pub bloque: u64,
    pub indice: u64,
    pub tx: String,
    pub hora: u64,
    /// Lo que dice la firma de la tx (el hash ya comparado; falta recuperar quién firmó).
    pub prueba: Prueba,
}

/// ¿El valor de la tx es cero? Es cero si, sacado el `0x`, no tiene ningún dígito distinto de 0. No se
/// convierte a un entero de ancho fijo: cualquier otro texto, del largo que sea, cuenta como no cero.
fn valor_cero(tx: &Value) -> R<bool> {
    let texto = match tx.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err("transaction without value".into()),
    };
    let t = texto.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    Ok(!t.chars().any(|c| c.is_ascii_hexdigit() && c != '0'))
}

/// El valor de la tx en wei (hex, o decimal como en los índices). `None` si no se entiende o no entra.
fn valor_de(tx: &Value) -> Option<u128> {
    match tx.get("value")? {
        Value::String(s) => {
            let t = s.trim();
            match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some("") => Some(0),
                Some(h) => u128::from_str_radix(h, 16).ok(),
                None => t.parse().ok(),
            }
        }
        Value::Number(n) => n.as_u64().map(u128::from),
        _ => None,
    }
}

/// La carta de una tx, si va a `dir` con al menos 1 wei. Las demás no se miran; a una que va a `dir`
/// no le puede faltar nada (si le falta, la fuente está mal y es un error).
fn carta(tx: &Value, dir: &[u8; 20], bloque: u64, hora: u64) -> R<Option<Carta>> {
    if tx.get("to").and_then(dir_de).as_ref() != Some(dir) {
        return Ok(None);
    }
    if valor_cero(tx)? {
        return Ok(None);
    }
    let indice = tx.get("transactionIndex").and_then(numero_flexible).ok_or("transaction without index")?;
    let incompleta = || "incomplete transaction".to_string();
    let datos = tx.get("input").or_else(|| tx.get("data")).and_then(|d| d.as_str()).ok_or_else(incompleta)?;
    Ok(Some(Carta {
        de: tx.get("from").and_then(dir_de).ok_or_else(incompleta)?,
        datos: hex::decode(datos.trim_start_matches("0x")).map_err(|_| incompleta())?,
        bloque,
        indice,
        tx: tx.get("hash").and_then(|h| h.as_str()).ok_or_else(incompleta)?.to_lowercase(),
        hora,
        prueba: remitente::prueba_de(tx),
    }))
}

/// Las cartas de un bloque ya bajado. Un `null`, un bloque sin lista de transacciones (o con los hashes
/// en vez de las transacciones) o con otro número es una fuente que falla: error, nunca un bloque vacío.
fn cartas_de_bloque(b: &Value, dir: &[u8; 20], n: u64) -> R<Vec<Carta>> {
    let atrasado = || format!("node does not have block {n}");
    if b.get("number").and_then(numero_flexible) != Some(n) {
        return Err(atrasado());
    }
    let txs = b.get("transactions").and_then(|t| t.as_array()).ok_or_else(atrasado)?;
    // Solo los hashes (el nodo no hizo caso al `true`): el bloque no se leyó.
    if txs.iter().any(|tx| !tx.is_object()) {
        return Err(format!("node did not give the transactions of block {n}"));
    }
    let hora = b.get("timestamp").and_then(numero_flexible).unwrap_or(0);
    txs.iter().filter_map(|tx| carta(tx, dir, n, hora).transpose()).collect()
}

/// Lo que las transacciones de un bloque ya bajado le mandan a `dir`, en wei: la suma de los valores de
/// las mismas tx que dan una carta. `None` si algún valor no se entiende (ahí no hay cuenta que valga).
fn suma_de_bloque(b: &Value, dir: &[u8; 20]) -> Option<u128> {
    let txs = b.get("transactions")?.as_array()?;
    let mut suma = 0u128;
    for tx in txs.iter().filter(|tx| tx.get("to").and_then(dir_de).as_ref() == Some(dir)) {
        suma = suma.checked_add(valor_de(tx)?)?;
    }
    Some(suma)
}

/// Las cartas del bloque `n` y lo que suman (`suma_de_bloque`).
async fn cartas_del_bloque(l: &Lector, dir: &[u8; 20], n: u64) -> R<(Vec<Carta>, Option<u128>)> {
    let b = l.pedir("eth_getBlockByNumber", json!([q(n), true])).await?;
    Ok((cartas_de_bloque(&b, dir, n)?, suma_de_bloque(&b, dir)))
}

fn vencido(limite: f64) -> bool {
    red::ahora_ms() >= limite
}

/// Lo que cubrió una fuente: hasta qué bloque (entero) y qué encontró.
type Tanda = (u64, Vec<Carta>);

/// Lo que dejó bajar bloques de a uno.
struct Barrido {
    /// Último bloque bajado (el de partida, si no se bajó ninguno).
    cubierto: u64,
    cartas: Vec<Carta>,
    /// Lo que esos bloques le mandaron a la dirección, en wei, si se pudo sumar.
    suma: Option<u128>,
}

/// Baja los bloques `(desde, hasta]` de a uno, hasta que venza el tope. Con `al_menos_uno`, el primero
/// se baja aunque el tope ya haya vencido. Un error con algo ya cubierto corta ahí; sin nada cubierto,
/// es el error de la revisión.
async fn barrer(l: &Lector, dir: &[u8; 20], desde: u64, hasta: u64, limite: f64, al_menos_uno: bool) -> R<Barrido> {
    let mut b = Barrido { cubierto: desde, cartas: vec![], suma: Some(0) };
    for n in desde.saturating_add(1)..=hasta {
        if (b.cubierto > desde || !al_menos_uno) && vencido(limite) {
            break;
        }
        match cartas_del_bloque(l, dir, n).await {
            Ok((cartas, suma)) => {
                b.cartas.extend(cartas);
                b.suma = b.suma.zip(suma).and_then(|(a, x)| a.checked_add(x));
            }
            Err(e) if b.cubierto == desde => return Err(e),
            Err(_) => break,
        }
        b.cubierto = n;
    }
    Ok(b)
}

/// Qué le falta a la bisección para seguir.
#[derive(Debug, PartialEq, Eq)]
enum Paso {
    /// La huella de este bloque (la mitad del primer intervalo sin terminar).
    Mitad(u64),
    /// Bajar estos bloques (los dos extremos incluidos).
    Bloques(u64, u64),
    Listo,
}

/// Bisección de la huella: solo se entra a un intervalo si sus extremos difieren. Los intervalos se
/// recorren del bloque más bajo al más alto, así lo cubierto es siempre un prefijo.
struct Biseccion {
    /// (a, huella en a, b, huella en b); el de arriba es el de bloques más bajos.
    pila: Vec<(u64, Huella, u64, Huella)>,
    hasta: u64,
}

impl Biseccion {
    fn nueva((a, ha): (u64, Huella), (b, hb): (u64, Huella)) -> Self {
        Biseccion { pila: vec![(a, ha, b, hb)], hasta: b }
    }

    fn paso(&mut self) -> Paso {
        while let Some(&(a, ha, b, hb)) = self.pila.last() {
            if ha == hb || b <= a {
                self.pila.pop();
            } else if b - a <= DIRECTO {
                return Paso::Bloques(a + 1, b);
            } else {
                return Paso::Mitad(a + (b - a) / 2);
            }
        }
        Paso::Listo
    }

    /// La huella de la mitad que pidió `paso`: parte el intervalo en dos.
    fn partir(&mut self, hm: Huella) {
        if let Some((a, ha, b, hb)) = self.pila.pop() {
            let m = a + (b - a) / 2;
            self.pila.push((m, hm, b, hb));
            self.pila.push((a, ha, m, hm));
        }
    }

    /// Los bloques que pidió `paso` ya se bajaron.
    fn bajado(&mut self) {
        self.pila.pop();
    }

    /// Cubierto hasta el inicio del primer intervalo sin terminar.
    fn cubierto(&self) -> u64 {
        self.pila.last().map_or(self.hasta, |i| i.0)
    }
}

/// `None` = la fuente no sirve (falló una consulta histórica o un bloque): se prueba la siguiente.
/// El tope de tiempo corta recién después de bajar los primeros bloques (salvo que la revisión haya
/// empezado vencida, `!a_tiempo`): lo que se averigua bajando no se guarda de una pasada a otra, así
/// que una primera bajada cortada por la mitad se repetiría igual en cada pasada, sin avanzar nunca.
/// Son a lo sumo log2(rango) + 3 pedidos.
async fn por_biseccion(
    l: &Lector,
    dir: &[u8; 20],
    con_nonce: bool,
    desde: (u64, Huella),
    hasta: (u64, Huella),
    limite: f64,
    a_tiempo: bool,
) -> Option<Tanda> {
    let mut bis = Biseccion::nueva(desde, hasta);
    let mut cartas = vec![];
    // ¿Ya se bajó el primer grupo de bloques? Desde ahí vale el tope.
    let mut bajo = false;
    'afuera: loop {
        match bis.paso() {
            Paso::Listo => break,
            Paso::Mitad(m) => {
                if (bajo || !a_tiempo) && vencido(limite) {
                    break;
                }
                bis.partir(huella_en(l, dir, Some(m), con_nonce).await.ok()?);
            }
            Paso::Bloques(a, b) => {
                for n in a..=b {
                    if (bajo || !a_tiempo) && vencido(limite) {
                        break 'afuera;
                    }
                    cartas.extend(cartas_del_bloque(l, dir, n).await.ok()?.0);
                }
                bis.bajado();
                bajo = true;
            }
        }
    }
    Some((bis.cubierto(), cartas))
}

/// Otterscan: si cortó antes de terminar (tope de vueltas o de tiempo), cubre hasta el bloque más alto
/// que vio, menos uno.
fn cubierto_ots(hasta: u64, mayor: u64, termino: bool) -> u64 {
    if termino { hasta } else { mayor.saturating_sub(1).min(hasta) }
}

/// Otterscan: las transacciones de la dirección después de `desde`. `None` si el nodo no lo tiene o
/// contesta algo raro.
async fn por_ots(l: &Lector, dir: &[u8; 20], desde: u64, hasta: u64, limite: f64) -> Option<Tanda> {
    let mut cartas: Vec<Carta> = vec![];
    let mut horas: HashMap<u64, u64> = HashMap::new();
    let (mut cursor, mut mayor, mut termino) = (desde, desde, false);
    for _ in 0..VUELTAS_OTS {
        if vencido(limite) {
            break;
        }
        let r = l.pedir("ots_searchTransactionsAfter", json!([hex_dir(dir), cursor, 25])).await.ok()?;
        let txs = r.get("txs")?.as_array()?;
        for rec in r.get("receipts").and_then(|t| t.as_array()).into_iter().flatten() {
            if let (Some(b), Some(t)) =
                (rec.get("blockNumber").and_then(numero_flexible), rec.get("timestamp").and_then(numero_flexible))
            {
                horas.insert(b, t);
            }
        }
        for tx in txs {
            let b = tx.get("blockNumber").and_then(numero_flexible)?;
            mayor = mayor.max(b);
            if b > desde && b <= hasta {
                cartas.extend(carta(tx, dir, b, horas.get(&b).copied().unwrap_or(0)).ok()?);
            }
        }
        // `lastPage` solo vale lejos del bloque 0 (Erigon lo pone en `true` siempre que se pide desde 0).
        let ultima = r.get("lastPage").and_then(|v| v.as_bool()).unwrap_or(false);
        if txs.is_empty() || mayor >= hasta || (ultima && cursor > 0) {
            termino = true;
            break;
        }
        if mayor == cursor {
            break;
        }
        cursor = mayor;
    }
    Some((cubierto_ots(hasta, mayor, termino), cartas))
}

/// Hasta qué bloque se le pregunta al índice: nunca más allá de su cabeza menos `ATRASO_INDICE`.
/// `None` si eso no pasa de lo ya escaneado.
fn tope_indice(escaneado: u64, hasta: u64, cabeza_indice: u64) -> Option<u64> {
    let c = hasta.min(cabeza_indice.saturating_sub(ATRASO_INDICE));
    (c > escaneado).then_some(c)
}

/// El índice: si cortó antes de terminar (tope de páginas o de tiempo), cubre hasta el bloque de la
/// última tx que dio, menos uno.
fn cubierto_indice(c: u64, ultimo: Option<u64>, termino: bool) -> u64 {
    if termino { c } else { ultimo.map_or(0, |b| b.saturating_sub(1)).min(c) }
}

/// El índice público de la cadena (API de Blockscout, estilo Etherscan). `None` si no sirve.
async fn por_indice(base: &str, dir: &[u8; 20], escaneado: u64, hasta: u64, limite: f64) -> Option<Tanda> {
    if vencido(limite) {
        return None;
    }
    let v = red::get_json(&format!("{base}/api?module=block&action=eth_block_number")).await.ok()?;
    let c = tope_indice(escaneado, hasta, v.get("result").and_then(numero_flexible)?)?;
    let mut cartas = vec![];
    let (mut ultimo, mut termino) = (None, false);
    for pagina in 1..=PAGINAS_INDICE {
        if vencido(limite) {
            break;
        }
        let url = format!(
            "{base}/api?module=account&action=txlist&address={}&startblock={}&endblock={c}&page={pagina}&offset={PAGINA_INDICE}&sort=asc",
            hex_dir(dir),
            escaneado.saturating_add(1)
        );
        // Una página que falla corta ahí: vale lo de las anteriores.
        let Ok(v) = red::get_json(&url).await else { break };
        let Some(lista) = v.get("result").and_then(|r| r.as_array()) else {
            if v.get("message").and_then(|m| m.as_str()) == Some("No transactions found") {
                termino = true;
                break;
            }
            return None;
        };
        for tx in lista {
            let b = tx.get("blockNumber").and_then(numero_flexible)?;
            ultimo = Some(b);
            cartas.extend(carta(tx, dir, b, tx.get("timeStamp").and_then(numero_flexible).unwrap_or(0)).ok()?);
        }
        if lista.len() < PAGINA_INDICE {
            termino = true;
            break;
        }
    }
    Some((cubierto_indice(c, ultimo, termino), cartas))
}

/// Qué revisar de una dirección: dónde quedó la lectura y hasta dónde se pide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lectura {
    pub dir: [u8; 20],
    /// La dirección es un hash sin clave: no se pide el nonce.
    pub sin_dueno: bool,
    /// Todo lo que llegó en los bloques hasta este ya se entregó, sin depender de la punta.
    pub firme: u64,
    /// Revisado hasta este bloque (≥ `firme`): de `firme` para arriba, porque lo dijo una huella.
    pub escaneado: u64,
    /// La huella vista: no sabe de nada que haya llegado después de `firme`.
    pub vista: Option<Huella>,
    pub hasta: u64,
    /// Lo que se lee se deja atrás para siempre (un tramo que ya tiene fin): ahí no alcanza con que la
    /// huella de la punta diga que no hay nada, y los bloques que no están asentados se bajan igual.
    pub en_firme: bool,
    /// De este bloque para abajo no se lee (el tramo empieza en el siguiente).
    pub piso: u64,
}

/// Lo que encontró una revisión.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Revision {
    /// Revisado hasta este bloque (puede ser menos que lo pedido).
    pub hasta: u64,
    /// Lo firme después de esta revisión (`Lectura::firme`). Puede ser menos que antes: cuando lo
    /// bajado no explica la huella, la punta se lee de nuevo.
    pub firme: u64,
    /// La huella vista después de esta revisión, si hay una en la que confiar.
    pub huella: Option<Huella>,
    pub cartas: Vec<Carta>,
    /// Las tx de marcos que el nodo dio con otro remitente que el de su firma (o que no daban su
    /// hash): no se entregan.
    pub falsas: Vec<String>,
}

/// Los cursores y la huella con que queda una dirección.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Marca {
    hasta: u64,
    firme: u64,
    huella: Option<Huella>,
}

/// Falló la huella en `hasta`. Si el bloque es reciente el nodo tiene su estado: es un nodo atrasado o
/// caído y se reintenta. Si es viejo (nodo podado), sirve la de "latest", que es *tardía*.
fn admite_tardia(hasta: u64, cabeza: u64) -> bool {
    hasta.saturating_add(VIEJO) <= cabeza
}

/// ¿La huella dice que no llegó nada desde la última vista? Vale también para una huella tardía. Sin
/// huella vista se compara con la de una dirección a la que nunca le llegó nada.
fn nada_llego(vista: Option<Huella>, h: Huella) -> bool {
    vista.map_or(h == Huella::default(), |v| v == h)
}

/// El último bloque de lo pedido que ya quedó `MARGEN` bloques atrás de la cabeza: sobre ese, y sobre
/// los anteriores, el nodo contesta lo que es.
pub fn asentado(hasta: u64, cabeza: u64) -> u64 {
    hasta.min(cabeza.saturating_sub(MARGEN))
}

/// Hasta dónde prueba la huella pedida en `hasta`, si es igual a la vista (regla 1): si `hasta` ya está
/// asentado, hasta ahí; si no, puede ser la de hasta `MARGEN` bloques antes que él. Con `hasta` en la
/// cabeza es lo asentado; detrás de la cabeza pero en la punta (el contenido va hasta donde se revisó el
/// control, o el tramo termina ahí), es menos.
fn probado(hasta: u64, cabeza: u64) -> u64 {
    if hasta.saturating_add(MARGEN) <= cabeza { hasta } else { hasta.saturating_sub(MARGEN) }
}

/// ¿Hay algo que pedirle al nodo? Sí si hay bloques sin revisar, o si lo firme puede avanzar: porque
/// la cabeza dejó atrás bloques que solo estaban revisados por una huella de la punta o, `en_firme`,
/// porque todavía no llega a lo pedido. Con la cabeza quieta y todo revisado, no se pide nada.
pub fn hay_que_revisar(q: &Lectura, cabeza: u64) -> bool {
    let firme = q.firme.min(q.escaneado);
    q.hasta > firme && (q.en_firme || q.hasta > q.escaneado || probado(q.hasta, cabeza) > firme)
}

/// Lo firme de una dirección de la que solo se sabe lo guardado, que es `escaneado` (lo firme vive en
/// memoria: al abrir la app se parte de acá). Los últimos `MARGEN` bloques revisados pudo haberlos
/// dado por buenos una huella de la punta: se leen de nuevo, sin bajar del piso. Y la huella guardada
/// no se usa: puede saber de bloques que quedan por encima de este firme, y la cuenta de `explica`
/// los contaría dos veces. Lo firme de verdad nunca es menos que esto: cada revisión deja lo revisado
/// a lo sumo `MARGEN` bloques por encima de lo que se bajó o se probó.
pub fn firme_al_abrir(escaneado: u64, piso: u64) -> u64 {
    escaneado.saturating_sub(MARGEN).max(piso).min(escaneado)
}

/// ¿Lo que se bajó explica la huella? `base`: la huella vista (la de un bloque que no pasa del inicio
/// de lo bajado; sin ninguna, la de una dirección vacía); `suma`: lo que las transacciones de TODOS los
/// bloques bajados le mandaron a la dirección; `h`: lo que el nodo dio como huella del último.
///
/// Si da justo (mismo nonce, saldo = base + suma), `h` no sabe de nada que no se haya bajado. Con el
/// mismo nonce no salió nada, así que el saldo de verdad al final de lo bajado es al menos base + suma.
/// Si `h` fuera de un bloque posterior con algo más, sería mayor; si es de uno anterior, es la huella
/// de un bloque que no pasa de lo bajado. En los dos casos sirve como huella vista de ahí en más. Lo
/// que no da justo (el nodo contestó con otro bloque, una reorganización, saldo que no vino de una
/// transacción a la dirección, una tx que revirtió) no se cree.
fn explica(base: Option<Huella>, suma: Option<u128>, h: Huella) -> bool {
    sumada(base.unwrap_or_default(), suma) == Some(h)
}

/// La huella vista más lo que se bajó desde su firme: tampoco sabe de más (con ese nonce, el saldo de
/// verdad al final de lo bajado es al menos ese), así que sirve de vista con lo bajado como firme.
fn sumada(vista: Huella, suma: Option<u128>) -> Option<Huella> {
    Some(Huella { saldo: vista.saldo.checked_add(suma?)?, nonce: vista.nonce })
}

/// Cómo queda la parte asentada de una revisión larga, `(firme, asentado]`, que una fuente cubrió hasta
/// `cubierto`. `None`: quedó cubierta entera y falta la punta. `h` es la huella en `asentado`.
fn cerrar_asentada(q: &Lectura, asentado: u64, (h, tardia): (Huella, bool), cubierto: u64) -> Option<Marca> {
    let cubierto = cubierto.min(asentado);
    if cubierto <= q.firme {
        return Some(Marca { hasta: q.escaneado, firme: q.firme, huella: q.vista });
    }
    if cubierto < asentado {
        // Parcial: la huella en `cubierto` no se conoce (la próxima pasada la pide). Si quedó más
        // abajo de lo ya revisado, sigue valiendo la vista, que es de más abajo todavía.
        let huella = if cubierto >= q.escaneado { None } else { q.vista };
        return Some(Marca { hasta: q.escaneado.max(cubierto), firme: cubierto, huella });
    }
    // Todo lo pedido estaba asentado: la huella es la de ese bloque (salvo la tardía).
    (asentado == q.hasta).then(|| Marca { hasta: q.hasta.max(q.escaneado), firme: q.hasta, huella: (!tardia).then_some(h) })
}

/// Qué hacer después de bajar la punta.
#[derive(Debug, PartialEq, Eq)]
enum Cierre {
    Queda(Marca),
    /// Lo bajado no explica la huella: pedir la del bloque `en` (ya asentado) y dejarla como vista,
    /// con lo firme ahí. Si el nodo no la da, queda `si_falla`.
    Anclar { en: u64, hasta: u64, si_falla: Marca },
}

/// Cómo queda la dirección después de bajar los bloques `(base, cubierto]` de la punta. `base` y su
/// huella: lo firme y la vista de `q`, o `asentado` y su huella si antes se cubrió la parte asentada.
/// `h`: la huella en `q.hasta`. `suma`: lo que sumaron los bloques bajados.
fn cerrar_punta(
    q: &Lectura,
    asentado: u64,
    (base, vista_base): (u64, Option<Huella>),
    (h, tardia): (Huella, bool),
    (cubierto, suma): (u64, Option<u128>),
) -> Cierre {
    let cubierto = cubierto.min(q.hasta);
    if cubierto < q.hasta {
        if cubierto <= q.firme {
            return Cierre::Queda(Marca { hasta: q.escaneado, firme: q.firme, huella: q.vista });
        }
        // Parcial: lo bajado queda firme, y la vista pasa a ser la de la base más lo bajado (`sumada`).
        let huella = vista_base.map(|v| sumada(v, suma).unwrap_or(v));
        return Cierre::Queda(Marca { hasta: q.escaneado.max(cubierto), firme: cubierto, huella });
    }
    let hasta = q.hasta.max(q.escaneado);
    // Regla 2: lo bajado explica la huella.
    if !tardia && explica(vista_base, suma, h) {
        return Cierre::Queda(Marca { hasta, firme: q.hasta, huella: Some(h) });
    }
    // Todo lo pedido estaba asentado: la huella es la de ese bloque (salvo la tardía).
    if asentado == q.hasta {
        return Cierre::Queda(Marca { hasta, firme: q.hasta, huella: (!tardia).then_some(h) });
    }
    // Lo que se deja atrás: bajado entero queda firme, pero sin una huella en la que confiar.
    if q.en_firme {
        return Cierre::Queda(Marca { hasta, firme: q.hasta, huella: None });
    }
    // Regla 3. Con la parte asentada recién cubierta, su huella ya es el ancla.
    if base > q.firme {
        return Cierre::Queda(Marca { hasta, firme: base, huella: vista_base });
    }
    // Si había una huella vista, hay algo que no cierra: la punta se lee de nuevo (sin bajar del piso).
    // Si no había, no hay de qué dudar: lo firme no retrocede.
    let en = if q.vista.is_some() { asentado.max(q.piso) } else { asentado.max(q.firme) };
    if en > asentado {
        // Todavía no hay un bloque asentado donde anclar: queda como estaba (lo firme no avanza hasta
        // tener ancla; si avanzara con cada cabeza, nunca habría uno).
        return Cierre::Queda(Marca { hasta, firme: q.firme, huella: q.vista });
    }
    // Si el nodo no da el ancla: lo bajado queda firme, con la vista de antes más lo bajado.
    let si_falla = match sumada(q.vista.unwrap_or_default(), suma) {
        Some(huella) => Marca { hasta, firme: q.hasta, huella: Some(huella) },
        None => Marca { hasta, firme: q.firme, huella: q.vista },
    };
    Cierre::Anclar { en, hasta, si_falla }
}

/// Arma la revisión: ordena las cartas y saca lo que quedó fuera de lo cubierto y lo repetido.
fn armar_revision(q: &Lectura, marca: Marca, cubierto: u64, mut cartas: Vec<Carta>) -> Revision {
    cartas.retain(|c| c.bloque > q.firme && c.bloque <= cubierto.min(q.hasta));
    cartas.sort_by(|a, b| (a.bloque, a.indice, &a.tx).cmp(&(b.bloque, b.indice, &b.tx)));
    cartas.dedup_by(|a, b| a.tx == b.tx);
    Revision { hasta: marca.hasta, firme: marca.firme, huella: marca.huella, cartas, falsas: vec![] }
}

/// ¿Llegó algo a la dirección de `q` en `(q.firme, q.hasta]`? Si su huella no cambió, es una sola
/// consulta. Las reglas están en la cabecera del módulo. `cabeza`: la del nodo en esta pasada.
/// `limite`: `Date.now()` (ms) a partir del cual se corta y se devuelve lo cubierto; una revisión que
/// empieza antes cubre al menos un bloque (si hay algo nuevo y el nodo contesta), y una que empieza
/// después solo pide la huella.
///
/// De lo que llegó se entrega solo lo que pasa `detecta` (el detector del tramo, con el remitente que
/// dijo la fuente: barato) y después la firma (`autenticar`): `de` es siempre quien firmó la tx.
pub async fn revisar(
    l: &Lector,
    indice: Option<&str>,
    q: &Lectura,
    cabeza: u64,
    limite: f64,
    detecta: &dyn Fn(&[u8; 20], &[u8]) -> bool,
) -> R<Revision> {
    let r = revisar_sin_firmas(l, indice, q, cabeza, limite).await?;
    autenticar(l, r, &q.dir, detecta).await
}

/// `revisar` sin mirar firmas ni detector: las reglas de lo firme, con el `from` que dice la fuente.
async fn revisar_sin_firmas(l: &Lector, indice: Option<&str>, q: &Lectura, cabeza: u64, limite: f64) -> R<Revision> {
    let q = &Lectura { firme: q.firme.min(q.escaneado), ..*q };
    if !hay_que_revisar(q, cabeza) {
        return Ok(armar_revision(q, Marca { hasta: q.escaneado, firme: q.firme, huella: q.vista }, q.firme, vec![]));
    }
    let con_nonce = !q.sin_dueno;
    let a_tiempo = !vencido(limite);
    let (h, tardia) = match huella_en(l, &q.dir, Some(q.hasta), con_nonce).await {
        Ok(h) => (h, false),
        Err(e) if !admite_tardia(q.hasta, cabeza) => return Err(e),
        Err(_) => (huella_en(l, &q.dir, None, con_nonce).await?, true),
    };
    let asentado = asentado(q.hasta, cabeza);
    let hasta = q.hasta.max(q.escaneado);
    let mut cartas = vec![];
    // Lo firme y su huella antes de mirar la punta.
    let igual = nada_llego(q.vista, h);
    if !igual && !a_tiempo {
        // Empezó vencida: no se baja nada.
        return Ok(armar_revision(q, Marca { hasta: q.escaneado, firme: q.firme, huella: q.vista }, q.firme, vec![]));
    }
    let larga = !igual && q.hasta - q.firme > DIRECTO + MARGEN;
    let (base, vista_base) = if igual {
        // Regla 1: nada desde el bloque de la vista hasta el de `h`, que como poco es `probado`.
        (q.firme.max(probado(q.hasta, cabeza)), Some(h))
    } else if larga {
        // La parte asentada, con la fuente que sirva; sus huellas son de bloques asentados.
        let (h_as, tardia_as) = if asentado == q.hasta { (h, tardia) } else { (huella_en(l, &q.dir, Some(asentado), con_nonce).await?, false) };
        let (cubierto, encontradas) = if nada_llego(q.vista, h_as) {
            (asentado, vec![])
        } else {
            buscar(l, indice, &q.dir, con_nonce, q.firme, q.vista, (asentado, h_as, tardia_as), (limite, a_tiempo)).await?
        };
        if let Some(marca) = cerrar_asentada(q, asentado, (h_as, tardia_as), cubierto) {
            return Ok(armar_revision(q, marca, if marca.firme > q.firme { cubierto.min(asentado) } else { q.firme }, encontradas));
        }
        cartas = encontradas;
        (asentado, Some(h_as))
    } else {
        (q.firme, q.vista)
    };
    // La punta. Si su huella es la de la base no llegó nada, salvo que haya que leerla en firme.
    if nada_llego(vista_base, h) && (!q.en_firme || base >= q.hasta) {
        return Ok(armar_revision(q, Marca { hasta, firme: base, huella: Some(h) }, base, cartas));
    }
    let barrido = match barrer(l, &q.dir, base, q.hasta, limite, a_tiempo && !larga).await {
        Ok(b) => b,
        // Con la parte asentada ya cubierta, un bloque de la punta que falla no la tira.
        Err(_) if larga => Barrido { cubierto: base, cartas: vec![], suma: None },
        Err(e) => return Err(e),
    };
    cartas.extend(barrido.cartas);
    let marca = match cerrar_punta(q, asentado, (base, vista_base), (h, tardia), (barrido.cubierto, barrido.suma)) {
        Cierre::Queda(marca) => marca,
        Cierre::Anclar { en, hasta, si_falla } => match huella_en(l, &q.dir, Some(en), con_nonce).await {
            Ok(ancla) => Marca { hasta, firme: en, huella: Some(ancla) },
            Err(_) => si_falla,
        },
    };
    Ok(armar_revision(q, marca, barrido.cubierto, cartas))
}

/// La primera fuente que cubre algo de `(escaneado, hasta]`. La última (el barrido) anda en cualquier
/// nodo. `a_tiempo`: la revisión empezó antes del tope.
#[allow(clippy::too_many_arguments)]
async fn buscar(
    l: &Lector,
    indice: Option<&str>,
    dir: &[u8; 20],
    con_nonce: bool,
    escaneado: u64,
    vista: Option<Huella>,
    (hasta, h, tardia): (u64, Huella, bool),
    (limite, a_tiempo): (f64, bool),
) -> R<Tanda> {
    if !tardia {
        let desde = match vista {
            Some(v) => Some(v),
            None if !a_tiempo => None,
            None => huella_en(l, dir, Some(escaneado), con_nonce).await.ok(),
        };
        if let Some(hd) = desde
            && let Some(t) = por_biseccion(l, dir, con_nonce, (escaneado, hd), (hasta, h), limite, a_tiempo).await
            && t.0 > escaneado
        {
            return Ok(t);
        }
    }
    if let Some(t) = por_ots(l, dir, escaneado, hasta, limite).await
        && t.0 > escaneado
    {
        return Ok(t);
    }
    if let Some(base) = indice
        && let Some(t) = por_indice(base, dir, escaneado, hasta, limite).await
        && t.0 > escaneado
    {
        return Ok(t);
    }
    // Ninguna fuente cubrió nada (quizá se comieron el tiempo): al menos un bloque, para no trabarse.
    let b = barrer(l, dir, escaneado, hasta.min(escaneado.saturating_add(BARRIDO)), limite, a_tiempo).await?;
    Ok((b.cubierto, b.cartas))
}

/// Lo que se dice cuando el nodo da una tx con otro remitente que el de su firma.
pub const FALSA: &str = "node sent a forged transaction";

/// El remitente de cada carta, de la firma de su tx; lo que no cierra no se entrega. Primero lo barato:
/// las cartas ya van a la dirección con valor, y se tiran las que no pasan `detecta` con el remitente
/// que dijo la fuente (no son marcos de este tramo para esa wallet, o el nodo cambió el `from` y ni
/// así lo serían). Solo con las que quedan se recupera la clave de la firma, y tiene que dar ese mismo
/// remitente; si no, el nodo mintió: la carta no se entrega y su tx queda en `falsas`. Si la fuente no
/// trajo la firma (el índice), la tx se le pide al nodo por su hash; si no la da, la revisión falla
/// (la pasada siguiente lo intenta de nuevo; lo cubierto no avanza sin ella). No toca los cursores.
async fn autenticar(l: &Lector, mut r: Revision, dir: &[u8; 20], detecta: &dyn Fn(&[u8; 20], &[u8]) -> bool) -> R<Revision> {
    let mut buenas = Vec::with_capacity(r.cartas.len());
    for mut c in std::mem::take(&mut r.cartas) {
        if !detecta(&c.de, &c.datos) {
            continue;
        }
        if c.prueba == Prueba::Falta {
            let tx = tx_por_hash(l, &c.tx, Some(c.bloque)).await?;
            match carta(&tx, dir, c.bloque, c.hora) {
                // Los datos, los de la tx que da el nodo: son los que ata su hash.
                Ok(Some(x)) if x.tx == c.tx && x.de == c.de => (c.datos, c.prueba) = (x.datos, x.prueba),
                _ => c.prueba = Prueba::Falsa,
            }
        }
        match c.prueba.firmante() {
            Some(f) if f == c.de => buenas.push(c),
            // Otro tipo de tx: no es un marco, y no es una mentira.
            _ if c.prueba == Prueba::Ajena => {}
            _ => r.falsas.push(c.tx),
        }
    }
    r.cartas = buenas;
    Ok(r)
}

/// (propina, tope por gas) para EIP-1559: tope = 2 × base + propina.
async fn comisiones(l: &Lector) -> R<(u128, u128)> {
    let b = l.pedir("eth_getBlockByNumber", json!(["latest", false])).await?;
    let base = b.get("baseFeePerGas").map(numero128).transpose()?.ok_or("this chain has no EIP-1559")?;
    let propina = match l.pedir("eth_maxPriorityFeePerGas", json!([])).await {
        Ok(v) => numero128(&v)?,
        Err(_) => 1_000_000,
    };
    Ok((propina, base.saturating_mul(2).saturating_add(propina)))
}

/// Gas de una tx con `largo` bytes de datos, con margen: (21 000 + 40 × largo) × 6/5.
fn gas_estimado(largo: usize) -> u128 {
    (21_000 + 40 * largo as u128) * 6 / 5
}

/// Lo que costaría, como mucho, mandar un marco de `largo` bytes (sin la comisión de L1 de las OP).
pub async fn costo_estimado(l: &Lector, largo: usize) -> R<u128> {
    costo_de_marcos(l, &[largo]).await
}

/// Lo que costaría, como mucho, mandar un marco por cada largo de `largos` (una transacción cada uno),
/// todos con el tope de comisión de ahora (se le pide al nodo una sola vez).
pub async fn costo_de_marcos(l: &Lector, largos: &[usize]) -> R<u128> {
    let tope = comisiones(l).await?.1;
    Ok(largos.iter().fold(0u128, |suma, largo| suma.saturating_add(gas_estimado(*largo).saturating_mul(tope))))
}

async fn armar(l: &Lector, de: &[u8; 20], chain_id: u64, to: [u8; 20], valor: u128, datos: Vec<u8>) -> R<Tx> {
    let nonce = numero(&l.pedir("eth_getTransactionCount", json!([hex_dir(de), "pending"])).await?)?;
    let (prioridad, max_fee) = comisiones(l).await?;
    let estimado = numero(
        &l.pedir(
            "eth_estimateGas",
            json!([{ "from": hex_dir(de), "to": hex_dir(&to), "data": format!("0x{}", hex::encode(&datos)), "value": format!("0x{valor:x}") }]),
        )
        .await?,
    )?;
    Ok(Tx { chain_id, nonce, prioridad, max_fee, gas: estimado.saturating_add(estimado / 5), to, valor, datos })
}

/// El error de `probar_envio` cuando la wallet no tiene con qué pagar en esa cadena.
pub const SIN_GAS: &str = "no gas on that chain";

/// ¿El nodo rechazó estimar porque a la wallet no le alcanza? (cada cliente lo dice a su manera)
fn es_falta_de_saldo(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("insufficient funds") || e.contains("insufficient balance") || e.contains("outoffunds") || e.contains("out of funds")
}

/// Antes de una mudanza: arma (sin mandar) un marco de 176 bytes de `de` a `para`. Prueba que la
/// cadena tiene EIP-1559, que la dirección acepta datos y que la wallet tiene gas ahí. Sin saldo se
/// dice antes de estimar (un nodo no estima para una wallet vacía, y lo dice con sus palabras); con
/// saldo, el nodo estima sin mirar si alcanza para la comisión, así que eso se compara acá
/// (gas × tope + señal). Si no alcanza, el error es `SIN_GAS`.
pub async fn probar_envio(l: &Lector, de: &[u8; 20], chain_id: u64, para: &[u8; 20]) -> R<()> {
    let hay = saldo(l, de).await?;
    if hay == 0 {
        return Err(SIN_GAS.into());
    }
    let tx = armar(l, de, chain_id, *para, SENIAL, vec![0x55; LARGO_PRUEBA]).await.map_err(|e| if es_falta_de_saldo(&e) { SIN_GAS.to_string() } else { e })?;
    let hace_falta = u128::from(tx.gas).saturating_mul(tx.max_fee).saturating_add(SENIAL);
    if hay < hace_falta {
        return Err(SIN_GAS.into());
    }
    Ok(())
}

/// Un envío que no salió. Lleva el hash (Keccak-256 de la tx firmada, calculado acá) si la tx llegó a
/// firmarse y a pasarse al nodo: puede haber quedado pendiente.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoSalio {
    pub tx: Option<String>,
    pub error: String,
}

impl From<String> for NoSalio {
    fn from(error: String) -> Self {
        NoSalio { tx: None, error }
    }
}

fn hash_de(crudo: &[u8]) -> String {
    format!("0x{}", hex::encode(Keccak256::digest(crudo)))
}

async fn firmar_y_mandar(l: &Lector, clave: &[u8; 32], tx: Tx) -> Result<String, NoSalio> {
    let crudo = tx.firmar(clave).map_err(|_| "could not sign".to_string())?;
    let hash = hash_de(&crudo);
    match l.pedir("eth_sendRawTransaction", json!([format!("0x{}", hex::encode(&crudo))])).await {
        Ok(_) => Ok(hash),
        Err(error) => Err(NoSalio { tx: Some(hash), error }),
    }
}

/// Manda un marco a `para` desde tu wallet (firmado acá, con 1 wei de señal) y devuelve el hash.
pub async fn mandar(l: &Lector, clave: &[u8; 32], de: &[u8; 20], chain_id: u64, para: &[u8; 20], datos: Vec<u8>) -> Result<String, NoSalio> {
    let tx = armar(l, de, chain_id, *para, SENIAL, datos).await?;
    firmar_y_mandar(l, clave, tx).await
}

/// Vacía tu wallet en esa cadena hacia `destino` (deja un 1 % para comisiones extra de algunas L2).
pub async fn retirar(l: &Lector, clave: &[u8; 32], de: &[u8; 20], chain_id: u64, destino: [u8; 20]) -> R<(String, u128)> {
    let total = saldo(l, de).await?;
    let mut tx = armar(l, de, chain_id, destino, 0, vec![]).await?;
    let costo = (tx.gas as u128).saturating_mul(tx.max_fee);
    let valor = total.checked_sub(costo.saturating_add(total / 100)).filter(|v| *v > 0).ok_or("not enough to pay the fee")?;
    tx.valor = valor;
    Ok((firmar_y_mandar(l, clave, tx).await.map_err(|e| e.error)?, valor))
}

/// ¿El nodo conoce esa tx (minada o pendiente)?
pub async fn conoce_tx(l: &Lector, hash: &str) -> R<bool> {
    Ok(!l.pedir("eth_getTransactionByHash", json!([hash])).await?.is_null())
}

/// (to, from, input) de una tx; `from` es quien la firmó.
pub type EntradaTx = (Option<[u8; 20]>, [u8; 20], Vec<u8>);

/// (to, from, input) de la tx `hash`, con el remitente comprobado con su firma (`remitente`).
fn entrada_de(tx: &Value, hash: &str) -> R<EntradaTx> {
    let incompleta = || "incomplete transaction".to_string();
    let datos = tx.get("input").or_else(|| tx.get("data")).and_then(|d| d.as_str()).ok_or_else(incompleta)?;
    let de = tx.get("from").and_then(dir_de).ok_or_else(incompleta)?;
    let suya = tx.get("hash").and_then(|h| h.as_str()).is_some_and(|h| h.eq_ignore_ascii_case(hash));
    if !suya || remitente::prueba_de(tx).firmante() != Some(de) {
        return Err(FALSA.into());
    }
    Ok((tx.get("to").and_then(dir_de), de, hex::decode(datos.trim_start_matches("0x")).map_err(|_| incompleta())?))
}

/// La tx `hash` como la da el nodo; si no la da por su hash (un nodo que no guarda el índice de las
/// tx viejas), se busca en su bloque.
async fn tx_por_hash(l: &Lector, hash: &str, bloque: Option<u64>) -> R<Value> {
    if let Ok(tx) = l.pedir("eth_getTransactionByHash", json!([hash])).await
        && !tx.is_null()
    {
        return Ok(tx);
    }
    let perdida = || "transaction not found".to_string();
    let b = l.pedir("eth_getBlockByNumber", json!([q(bloque.ok_or_else(perdida)?), true])).await?;
    let txs = b.get("transactions").and_then(|t| t.as_array()).ok_or_else(perdida)?;
    txs.iter()
        .find(|tx| tx.get("hash").and_then(|h| h.as_str()).is_some_and(|h| h.eq_ignore_ascii_case(hash)))
        .cloned()
        .ok_or_else(perdida)
}

/// (to, from, input) de una tx por su hash, con `from` comprobado con la firma.
pub async fn entrada_de_tx(l: &Lector, hash: &str, bloque: Option<u64>) -> R<EntradaTx> {
    entrada_de(&tx_por_hash(l, hash, bloque).await?, hash)
}

/// Espera el recibo, 3 minutos de reloj (más, a lo sumo, el pedido que esté en curso): (bloque, salió
/// bien). `None` si no apareció. Un error del nodo no corta la espera.
pub async fn esperar_recibo(l: &Lector, hash: &str) -> Option<(Option<u64>, bool)> {
    let limite = red::ahora_ms() + ESPERA_RECIBO;
    loop {
        if let Ok(r) = l.pedir("eth_getTransactionReceipt", json!([hash])).await
            && !r.is_null()
        {
            let bloque = r.get("blockNumber").and_then(numero_flexible);
            let ok = r.get("status").and_then(|s| s.as_str()) == Some("0x1");
            return Some((bloque, ok));
        }
        if vencido(limite) {
            return None;
        }
        red::dormir(2000).await;
    }
}

/// "0.0123 ETH" (hasta 6 decimales).
pub fn eth(wei: u128) -> String {
    let entero = wei / 1_000_000_000_000_000_000;
    let resto = wei % 1_000_000_000_000_000_000;
    let dec = format!("{resto:018}");
    let dec = dec[..6].trim_end_matches('0');
    if dec.is_empty() { format!("{entero} ETH") } else { format!("{entero}.{dec} ETH") }
}

#[cfg(test)]
mod pruebas {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::banco::simulacro::{self, esperar};

    const SALA: [u8; 20] = [0xaa; 20];
    const OTRA: [u8; 20] = [0xbb; 20];
    const LEJOS: f64 = f64::MAX;

    fn tx(a: &[u8; 20], valor: Option<&str>, indice: Option<&str>) -> Value {
        let mut v = json!({ "to": hex_dir(a), "from": hex_dir(&[0x11; 20]), "input": "0x0102", "hash": "0xABCD" });
        if let Some(x) = valor {
            v["value"] = json!(x);
        }
        if let Some(i) = indice {
            v["transactionIndex"] = json!(i);
        }
        v
    }

    #[test]
    fn carta_exige_valor_e_indice() {
        // Falta el valor o el índice: error de la fuente.
        assert!(carta(&tx(&SALA, None, Some("0x1")), &SALA, 5, 0).is_err());
        assert!(carta(&tx(&SALA, Some("0x1"), None), &SALA, 5, 0).is_err());
        // Valor cero: no cuenta, y no es un error.
        for cero in ["0x0", "0x", "0", "000"] {
            assert_eq!(carta(&tx(&SALA, Some(cero), Some("0x1")), &SALA, 5, 0), Ok(None), "{cero}");
        }
        // Valores que no entran en 64 bits: cuentan.
        let grande = format!("0x1{}", "0".repeat(79));
        for valor in ["0x1", "1", "0x10000000000000000", "18446744073709551616", grande.as_str()] {
            let c = carta(&tx(&SALA, Some(valor), Some("0x2")), &SALA, 5, 9).unwrap().expect(valor);
            assert_eq!((c.bloque, c.indice, c.hora, c.tx.as_str()), (5, 2, 9, "0xabcd"));
            assert_eq!((c.de, c.datos), ([0x11; 20], vec![1, 2]));
        }
        // Índice decimal, como en los índices.
        assert_eq!(carta(&tx(&SALA, Some("1"), Some("31")), &SALA, 5, 0).unwrap().unwrap().indice, 31);
        // A otra dirección (o creando un contrato) no se mira nada: ni valor hace falta.
        assert_eq!(carta(&tx(&OTRA, None, None), &SALA, 5, 0), Ok(None));
        assert_eq!(carta(&json!({ "to": null }), &SALA, 5, 0), Ok(None));
        // A la sala y sin datos o sin remitente: la fuente está mal.
        let mut rota = tx(&SALA, Some("0x1"), Some("0x0"));
        rota.as_object_mut().unwrap().remove("from");
        assert!(carta(&rota, &SALA, 5, 0).is_err());

        // Bloques: `null`, sin transacciones o con otro número es un error, no un bloque vacío.
        assert!(cartas_de_bloque(&Value::Null, &SALA, 7).is_err());
        assert!(cartas_de_bloque(&json!({ "number": "0x7" }), &SALA, 7).is_err());
        assert!(cartas_de_bloque(&json!({ "number": "0x6", "transactions": [] }), &SALA, 7).is_err());
        assert!(cartas_de_bloque(&json!({ "transactions": [] }), &SALA, 7).is_err());
        assert_eq!(cartas_de_bloque(&json!({ "number": "0x7", "transactions": [] }), &SALA, 7), Ok(vec![]));
        let bloque = json!({ "number": "0x7", "timestamp": "0x64", "transactions": [
            tx(&OTRA, None, None), tx(&SALA, Some("0x0"), Some("0x1")), tx(&SALA, Some("0x1"), Some("0x2")),
        ] });
        let cartas = cartas_de_bloque(&bloque, &SALA, 7).unwrap();
        assert_eq!(cartas.len(), 1);
        assert_eq!((cartas[0].bloque, cartas[0].indice, cartas[0].hora), (7, 2, 100));
        // Una tx a la sala sin índice rompe el bloque entero.
        let malo = json!({ "number": "0x7", "transactions": [tx(&SALA, Some("0x1"), None)] });
        assert!(cartas_de_bloque(&malo, &SALA, 7).is_err());
        // Hashes en vez de transacciones (el nodo no hizo caso al `true`): el bloque no se leyó.
        let hashes = json!({ "number": "0x7", "transactions": ["0xabcd", tx(&SALA, Some("0x1"), Some("0x2"))] });
        assert!(cartas_de_bloque(&hashes, &SALA, 7).is_err());
        assert!(cartas_de_bloque(&json!({ "number": "0x7", "transactions": [null] }), &SALA, 7).is_err());
    }

    fn h(saldo: u128) -> Huella {
        Huella { saldo, nonce: 0 }
    }

    fn c(bloque: u64, indice: u64) -> Carta {
        Carta { de: [1; 20], datos: vec![], bloque, indice, tx: format!("0x{bloque:x}{indice:x}"), hora: 0, prueba: Prueba::Falta }
    }

    #[test]
    fn cobertura_parcial() {
        // Otterscan: terminó → todo; cortó (vueltas o tiempo) → el bloque más alto visto, menos uno.
        assert_eq!(cubierto_ots(1000, 400, true), 1000);
        assert_eq!(cubierto_ots(1000, 400, false), 399);
        assert_eq!(cubierto_ots(1000, 1500, false), 1000);
        assert_eq!(cubierto_ots(1000, 0, false), 0);

        // Índice: nunca más allá de su cabeza − 8, ni de lo pedido.
        assert_eq!(tope_indice(100, 1000, 2000), Some(1000));
        assert_eq!(tope_indice(100, 1000, 1005), Some(997));
        assert_eq!(tope_indice(100, 1000, 108), None);
        assert_eq!(tope_indice(100, 1000, 109), Some(101));
        assert_eq!(tope_indice(100, 1000, 3), None);
        // Tope de páginas con la última llena: el bloque de la última tx, menos uno.
        assert_eq!(cubierto_indice(997, Some(500), false), 499);
        assert_eq!(cubierto_indice(997, Some(500), true), 997);
        assert_eq!(cubierto_indice(997, None, false), 0);
        assert_eq!(cubierto_indice(997, None, true), 997);

        // Cierre de la parte asentada (acá es todo lo pedido: hasta el 200, con la cabeza lejos). Lo
        // cubierto parcial no da huella y descarta las cartas de más arriba.
        let q = lectura(100, 100, Some(h(5)), 200);
        let cierre = |cubierto: u64, tardia: bool| cerrar_asentada(&q, 200, (h(9), tardia), cubierto);
        let cartas = vec![c(130, 0), c(120, 3), c(120, 1), c(101, 0), c(100, 0)];
        let parcial = cierre(125, false).unwrap();
        assert_eq!(parcial, Marca { hasta: 125, firme: 125, huella: None });
        let r = armar_revision(&q, parcial, 125, cartas.clone());
        assert_eq!((r.hasta, r.firme, r.huella), (125, 125, None));
        assert_eq!(r.cartas.iter().map(|x| (x.bloque, x.indice)).collect::<Vec<_>>(), [(101, 0), (120, 1), (120, 3)]);
        // Cubierto entero: la huella en `hasta`. Repetidas, una sola vez.
        let entero = cierre(200, false).unwrap();
        assert_eq!(entero, Marca { hasta: 200, firme: 200, huella: Some(h(9)) });
        assert_eq!(armar_revision(&q, entero, 200, vec![c(150, 2), c(150, 2)]).cartas.len(), 1);
        // Con huella tardía, nunca.
        assert_eq!(cierre(200, true), Some(Marca { hasta: 200, firme: 200, huella: None }));
        // Nada cubierto: como estaba.
        assert_eq!(cierre(100, false), Some(Marca { hasta: 100, firme: 100, huella: Some(h(5)) }));
        assert!(armar_revision(&q, cierre(100, false).unwrap(), 100, cartas).cartas.is_empty());
        // Una fuente no puede decir que cubrió más de lo pedido.
        assert_eq!(cerrar_asentada(&lectura(100, 100, None, 200), 200, (h(9), false), 999).map(|m| m.hasta), Some(200));
        // Si lo pedido llega a la punta (asentado: 198), cubrir lo asentado no cierra nada: falta la punta.
        assert_eq!(cerrar_asentada(&q, 198, (h(9), false), 198), None);
        assert_eq!(cerrar_asentada(&q, 198, (h(9), false), 150), Some(Marca { hasta: 150, firme: 150, huella: None }));
        // Parcial por debajo de lo ya revisado: lo revisado no retrocede y sigue valiendo la vista.
        let q = lectura(100, 102, Some(h(5)), 200);
        assert_eq!(cerrar_asentada(&q, 198, (h(9), false), 101), Some(Marca { hasta: 102, firme: 101, huella: Some(h(5)) }));

        // Bisección: lo cubierto es el inicio del primer intervalo sin terminar.
        let saldo_en = |b: u64| h(u128::from(b >= 150) + u128::from(b >= 700));
        let mut bis = Biseccion::nueva((100, saldo_en(100)), (1000, saldo_en(1000)));
        let mut bajados = vec![];
        let mut cubiertos = vec![bis.cubierto()];
        loop {
            match bis.paso() {
                Paso::Listo => break,
                Paso::Mitad(m) => bis.partir(saldo_en(m)),
                Paso::Bloques(a, b) => {
                    bajados.push((a, b));
                    bis.bajado();
                }
            }
            cubiertos.push(bis.cubierto());
        }
        cubiertos.push(bis.cubierto());
        // Encuentra los dos bloques, el más bajo primero, y no baja nada más.
        assert_eq!(bajados.len(), 2);
        assert!(bajados[0].0 <= 150 && 150 <= bajados[0].1 && bajados[0].1 - bajados[0].0 < DIRECTO);
        assert!(bajados[1].0 <= 700 && 700 <= bajados[1].1);
        // Lo cubierto nunca retrocede, empieza en lo escaneado y termina en lo pedido.
        assert!(cubiertos.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!((cubiertos[0], *cubiertos.last().unwrap()), (100, 1000));
        // Cortada antes de bajar el primer intervalo, cubre hasta su inicio (y no pasa del bloque 150).
        let mut bis = Biseccion::nueva((100, saldo_en(100)), (1000, saldo_en(1000)));
        while let Paso::Mitad(m) = bis.paso() {
            bis.partir(saldo_en(m));
        }
        assert_eq!(bis.cubierto() + 1, bajados[0].0);
        // Sin cambios no hay nada que hacer.
        let mut bis = Biseccion::nueva((100, h(3)), (1000, h(3)));
        assert_eq!((bis.paso(), bis.cubierto()), (Paso::Listo, 1000));
    }

    /// Un nodo de mentira: cadena con transacciones a `SALA`, y qué sabe contestar.
    #[derive(Default)]
    struct Nodo {
        cabeza: u64,
        /// Bloques con una tx de 1 wei a la sala.
        llegadas: Vec<u64>,
        /// El nodo guarda el estado de los últimos tantos bloques (`None` = de todos).
        estado: Option<u64>,
        /// Falla toda consulta de estado por bloque (nodo atrasado).
        sin_historia: bool,
        ots: bool,
        /// Cabeza del índice, si hay.
        indice: Option<u64>,
        /// Lo que tarda cada pedido, en ms del reloj de mentira.
        demora: f64,
        /// Una consulta de estado que el nodo no tiene no falla en el acto: vence (8 s).
        cuelga: bool,
        /// Las tx son de verdad, firmadas por la wallet de `FIRMA` (las otras no tienen firma).
        firmar: bool,
        /// Lo que el nodo cambia de la tx de cada bloque, en todas las fuentes.
        mentira: Option<fn(u64, &mut Value)>,
        /// No contesta `eth_getTransactionByHash`.
        sin_por_hash: bool,
        /// El índice da también una tx en este bloque que el nodo no tiene.
        fantasma: Option<u64>,
        pedidos: Vec<String>,
    }

    impl Nodo {
        fn saldo(&self, bloque: u64) -> u128 {
            self.llegadas.iter().filter(|b| **b <= bloque).count() as u128
        }

        fn tx(&self, b: u64) -> Value {
            if !self.firmar {
                return json!({ "to": hex_dir(&SALA), "from": hex_dir(&[0x11; 20]), "input": "0x00", "value": "0x1",
                    "transactionIndex": "0x0", "hash": format!("0x{b:064x}"), "blockNumber": q(b) });
            }
            let tx = Tx { chain_id: 1, nonce: b, prioridad: 1, max_fee: 2, gas: 30_000, to: SALA, valor: 1, datos: vec![0xee, b as u8] };
            let mut v = crate::banco::json_1559(&tx.firmar(&FIRMA).unwrap());
            v["from"] = json!(hex_dir(&firmante()));
            v["transactionIndex"] = json!("0x0");
            v["blockNumber"] = json!(q(b));
            if let Some(m) = self.mentira {
                m(b, &mut v);
            }
            v
        }

        fn contestar(&mut self, url: &str, metodo: &str, p: &Value) -> R<Value> {
            self.pedidos.push(metodo.to_string());
            simulacro::adelantar(self.demora);
            match metodo {
                "eth_getBalance" => match p[1].as_str() {
                    Some("latest") => Ok(json!(format!("0x{:x}", self.saldo(self.cabeza)))),
                    Some(b) => {
                        let b = u64::from_str_radix(b.trim_start_matches("0x"), 16).unwrap();
                        if self.sin_historia || self.estado.is_some_and(|e| b + e <= self.cabeza) {
                            if self.cuelga {
                                simulacro::adelantar(8_000.0);
                                return Err(red::VENCIDO.into());
                            }
                            return Err("missing trie node".into());
                        }
                        Ok(json!(format!("0x{:x}", self.saldo(b))))
                    }
                    None => Err("?".into()),
                },
                "eth_getBlockByNumber" => {
                    let b = numero(&p[0]).unwrap();
                    if b > self.cabeza {
                        return Ok(Value::Null);
                    }
                    let txs: Vec<Value> = self.llegadas.iter().filter(|x| **x == b).map(|x| self.tx(*x)).collect();
                    Ok(json!({ "number": q(b), "timestamp": q(b * 2), "transactions": txs }))
                }
                "ots_searchTransactionsAfter" if self.ots => {
                    let desde = p[1].as_u64().unwrap();
                    let txs: Vec<Value> = self.llegadas.iter().filter(|b| **b > desde).take(25).map(|b| self.tx(*b)).collect();
                    Ok(json!({ "txs": txs, "receipts": [], "firstPage": false, "lastPage": false }))
                }
                "GET" if url.contains("eth_block_number") => self.indice.map(|i| json!({ "result": q(i) })).ok_or("404".into()),
                "eth_getTransactionByHash" if !self.sin_por_hash => {
                    Ok(self.llegadas.iter().map(|b| self.tx(*b)).find(|t| t["hash"] == p[0]).unwrap_or(Value::Null))
                }
                "GET" => {
                    let campo = |c: &str| -> u64 { url.split(&format!("{c}=")).nth(1).unwrap().split('&').next().unwrap().parse().unwrap() };
                    let (a, b, pagina, porcion) = (campo("startblock"), campo("endblock"), campo("page"), campo("offset"));
                    let mut llegadas = self.llegadas.clone();
                    llegadas.extend(self.fantasma);
                    llegadas.sort_unstable();
                    // Como Blockscout: sin firma, el valor en decimal.
                    let como_indice = |x: u64| {
                        let mut t = if Some(x) == self.fantasma { Nodo { fantasma: None, ..Default::default() }.tx(x) } else { self.tx(x) };
                        for k in ["r", "s", "v", "yParity", "accessList", "chainId", "maxFeePerGas", "maxPriorityFeePerGas"] {
                            t.as_object_mut().unwrap().remove(k);
                        }
                        t["value"] = json!("1");
                        t
                    };
                    let todas: Vec<Value> = llegadas.iter().filter(|x| **x >= a && **x <= b).map(|x| como_indice(*x)).collect();
                    let lista: Vec<Value> = todas.chunks(porcion as usize).nth(pagina as usize - 1).unwrap_or(&[]).to_vec();
                    Ok(json!({ "result": lista }))
                }
                _ => Err("method not found".into()),
            }
        }
    }

    const FIRMA: [u8; 32] = [0x33; 32];
    const AUTOR: [u8; 20] = [0xa0; 20];

    fn firmante() -> [u8; 20] {
        phunes_nucleo::Wallet::desde_clave(&FIRMA).unwrap().direccion
    }

    fn con_nodo(nodo: Nodo) -> Rc<RefCell<Nodo>> {
        let nodo = Rc::new(RefCell::new(nodo));
        let n = nodo.clone();
        simulacro::poner(move |url, metodo, p| n.borrow_mut().contestar(url, metodo, p));
        nodo
    }

    /// Una lectura de `SALA` (sin dueño), fuera de un tramo con fin.
    fn lectura(firme: u64, escaneado: u64, vista: Option<Huella>, hasta: u64) -> Lectura {
        Lectura { dir: SALA, sin_dueno: true, firme, escaneado, vista, hasta, en_firme: false, piso: 0 }
    }

    /// Una revisión con todo lo revisado ya firme.
    fn rev(indice: Option<&str>, escaneado: u64, vista: Option<Huella>, hasta: u64, cabeza: u64, limite: f64) -> R<Revision> {
        esperar(revisar_sin_firmas(&Lector("nodo".into()), indice, &lectura(escaneado, escaneado, vista, hasta), cabeza, limite))
    }

    #[test]
    fn huella_tardia() {
        // El nodo falla la huella de un bloque reciente: error, nada cubierto.
        con_nodo(Nodo { cabeza: 1000, llegadas: vec![950], sin_historia: true, ..Default::default() });
        assert!(rev(None, 900, Some(h(0)), 1000, 1000, LEJOS).is_err());
        assert!(rev(None, 900, Some(h(0)), 873, 1000, LEJOS).is_ok_and(|r| r.hasta == 900), "hasta <= escaneado");
        assert!(admite_tardia(872, 1000) && !admite_tardia(873, 1000));

        // Bloque viejo en un nodo podado: vale la de "latest". Igual a la vista = no llegó nada.
        let nodo = con_nodo(Nodo { cabeza: 1000, llegadas: vec![50], estado: Some(128), ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 500, 1000, LEJOS).unwrap();
        assert_eq!(r, Revision { hasta: 500, firme: 500, huella: Some(h(1)), cartas: vec![], falsas: vec![] });
        assert_eq!(nodo.borrow().pedidos, ["eth_getBalance", "eth_getBalance"]);

        // Distinta: llegó algo, quizá después de `hasta`. Se barre, y la huella no se conoce.
        let nodo = con_nodo(Nodo { cabeza: 1000, llegadas: vec![50, 110, 800], estado: Some(128), ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 500, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella), (120, 120, None));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [110]);
        assert_eq!(r.cartas[0].hora, 220);
        // No intentó la bisección (la huella en `hasta` no es la de ese bloque).
        assert_eq!(nodo.borrow().pedidos.iter().filter(|m| *m == "eth_getBalance").count(), 2);

        // Rango de hasta 3 bloques con huella tardía: se bajan, cobertura entera pero sin huella.
        con_nodo(Nodo { cabeza: 1000, llegadas: vec![50, 800], estado: Some(128), ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 103, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella, r.cartas.len()), (103, 103, None, 0));
    }

    #[test]
    fn fuentes_de_revisar() {
        // Nada nuevo: una consulta. Revisado hasta la cabeza; firme, hasta lo asentado.
        let nodo = con_nodo(Nodo { cabeza: 1000, llegadas: vec![50], ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 1000, 1000, LEJOS).unwrap();
        assert_eq!(r, Revision { hasta: 1000, firme: 998, huella: Some(h(1)), cartas: vec![], falsas: vec![] });
        assert_eq!(nodo.borrow().pedidos.len(), 1);
        // Primera vez, dirección sin nada: tampoco hace falta nada más.
        con_nodo(Nodo { cabeza: 1000, ..Default::default() });
        assert_eq!(rev(None, 100, None, 1000, 1000, LEJOS).unwrap().huella, Some(h(0)));

        // Pocos bloques: directo. Lo bajado explica la huella: firme hasta la cabeza, sin más pedidos.
        let nodo = con_nodo(Nodo { cabeza: 1000, llegadas: vec![999], ..Default::default() });
        let r = rev(None, 997, Some(h(0)), 1000, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella, r.cartas.len()), (1000, 1000, Some(h(1)), 1));
        assert_eq!(nodo.borrow().pedidos, ["eth_getBalance", "eth_getBlockByNumber", "eth_getBlockByNumber", "eth_getBlockByNumber"]);

        // Bisección con nodo de archivo: encuentra todo, en orden, sin bajar la cadena entera. La
        // bisección va hasta lo asentado (con su huella: un pedido más); la punta no trae nada.
        let nodo = con_nodo(Nodo { cabeza: 100_000, llegadas: vec![50, 5_000, 5_001, 77_777], ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 100_000, 100_000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella), (100_000, 99_998, Some(h(4))));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [5_000, 5_001, 77_777]);
        assert!(nodo.borrow().pedidos.len() < 80, "{}", nodo.borrow().pedidos.len());
        // Sin huella vista, la pide en `escaneado`.
        let r = rev(None, 100, None, 100_000, 100_000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.cartas.len()), (100_000, 3));
        // Lo mismo con algo en la punta: después de la bisección se bajan sus bloques, y como explican
        // la huella queda todo firme.
        let nodo = con_nodo(Nodo { cabeza: 100_000, llegadas: vec![50, 5_000, 99_999], ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 100_000, 100_000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella), (100_000, 100_000, Some(h(3))));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [5_000, 99_999]);
        assert_eq!(nodo.borrow().pedidos.iter().rev().take(2).collect::<Vec<_>>(), ["eth_getBlockByNumber", "eth_getBlockByNumber"]);
        // Tope de tiempo ya vencido: la huella sí se pide, pero no se cubre nada.
        let antes = nodo.borrow().pedidos.len();
        let r = rev(None, 100, Some(h(1)), 100_000, 100_000, 0.0).unwrap();
        assert_eq!(r, Revision { hasta: 100, firme: 100, huella: Some(h(1)), cartas: vec![], falsas: vec![] });
        assert_eq!(nodo.borrow().pedidos.len() - antes, 1);

        // Sin historia (cabeza reciente falla → error; acá el estado de `hasta` sí está): Otterscan.
        let nodo = con_nodo(Nodo { cabeza: 1000, llegadas: vec![50, 300, 600], estado: Some(128), ots: true, ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 1000, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella), (1000, 998, Some(h(3))));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [300, 600]);
        assert!(nodo.borrow().pedidos.iter().any(|m| m == "ots_searchTransactionsAfter"));

        // Ni historia ni Otterscan: el índice, que solo cubre hasta su cabeza − 8.
        con_nodo(Nodo { cabeza: 1000, llegadas: vec![50, 300, 600, 996], estado: Some(128), indice: Some(1000), ..Default::default() });
        let r = rev(Some("https://indice"), 100, Some(h(1)), 1000, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella), (992, 992, None));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [300, 600]);
        // Índice con más de 40 páginas de 50: parcial, hasta el bloque de la última tx menos uno.
        let muchas: Vec<u64> = (200..2300).collect();
        con_nodo(Nodo { cabeza: 5000, llegadas: muchas, estado: Some(128), indice: Some(5000), ..Default::default() });
        let r = rev(Some("https://indice"), 100, Some(h(0)), 5000, 5000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.huella, r.cartas.len()), (2198, None, 1999));
        // Índice atrasado (su cabeza no pasa de lo escaneado): no se usa.
        con_nodo(Nodo { cabeza: 1000, llegadas: vec![110], estado: Some(128), indice: Some(105), ..Default::default() });
        assert_eq!(rev(Some("https://indice"), 100, Some(h(0)), 1000, 1000, LEJOS).unwrap().hasta, 120);

        // Nada de nada: barrido de 20 bloques por pasada, siempre parcial.
        con_nodo(Nodo { cabeza: 1000, llegadas: vec![50, 115, 300], estado: Some(128), ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 1000, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.huella, r.cartas.len()), (120, None, 1));
        // Con el tope vencido, ni eso.
        assert_eq!(rev(None, 100, Some(h(1)), 1000, 1000, 0.0).unwrap().hasta, 100);
        // El nodo todavía no tiene el bloque pedido: error, no un bloque vacío. Lo que sí se bajó queda
        // firme, con la vista de antes más lo bajado.
        con_nodo(Nodo { cabeza: 999, llegadas: vec![999], ..Default::default() });
        let r = rev(None, 998, Some(h(0)), 1000, 1000, LEJOS).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella, r.cartas.len()), (999, 999, Some(h(1)), 1));
        con_nodo(Nodo { cabeza: 998, llegadas: vec![998], ..Default::default() });
        assert!(rev(None, 998, Some(h(0)), 1000, 1000, LEJOS).is_err());
    }

    /// `revisar` con el detector `detecta`, todo lo revisado ya firme.
    fn firmadas(indice: Option<&str>, escaneado: u64, hasta: u64, cabeza: u64, detecta: &dyn Fn(&[u8; 20], &[u8]) -> bool) -> R<Revision> {
        esperar(revisar(&Lector("nodo".into()), indice, &lectura(escaneado, escaneado, Some(h(0)), hasta), cabeza, LEJOS, detecta))
    }

    fn bloques(r: &Revision) -> Vec<u64> {
        r.cartas.iter().map(|c| c.bloque).collect()
    }

    fn hash_en(b: u64) -> String {
        Nodo { firmar: true, ..Default::default() }.tx(b)["hash"].as_str().unwrap().to_string()
    }

    /// El remitente de lo que entrega `revisar` sale de la firma de la tx, venga de donde venga; lo que
    /// el nodo falsifica no se entrega, y lo firme queda igual.
    #[test]
    fn el_remitente_sale_de_la_firma() {
        let todo = |_: &[u8; 20], _: &[u8]| true;
        let nodo = |mentira: Option<fn(u64, &mut Value)>| Nodo { cabeza: 1000, llegadas: vec![998, 999], firmar: true, mentira, ..Default::default() };
        // De los bloques: las de verdad, con quien las firmó y sus datos.
        con_nodo(nodo(None));
        let r = firmadas(None, 997, 1000, 1000, &todo).unwrap();
        assert_eq!((bloques(&r), r.falsas.len()), (vec![998, 999], 0));
        assert!(r.cartas.iter().all(|c| c.de == firmante() && c.datos == [0xee, c.bloque as u8]));
        let cursores = (r.hasta, r.firme, r.huella);
        // Un nodo que cambia el `from`, los datos (con la firma de los de verdad) o el hash de la de 999.
        let mentiras: [fn(u64, &mut Value); 3] = [
            |b, v| if b == 999 { v["from"] = json!(hex_dir(&AUTOR)) },
            |b, v| if b == 999 { v["input"] = json!("0xeeff") },
            |b, v| if b == 999 { v["hash"] = json!(format!("0x{}", "11".repeat(32))) },
        ];
        for (i, m) in mentiras.into_iter().enumerate() {
            con_nodo(nodo(Some(m)));
            let r = firmadas(None, 997, 1000, 1000, &todo).unwrap();
            assert_eq!(bloques(&r), [998], "mentira {i}");
            assert_eq!(r.falsas.len(), 1, "mentira {i}");
            assert_eq!((r.hasta, r.firme, r.huella), cursores, "mentira {i}: lo firme no cambia");
        }
        // Primero el detector, con el remitente que dice el nodo: lo que no es de la sala ni se mira (no
        // es una mentira); lo que dice venir del autor y lo firmó otro, sí.
        con_nodo(nodo(Some(mentiras[0])));
        let del_autor = |de: &[u8; 20], _: &[u8]| *de == AUTOR;
        let r = firmadas(None, 997, 1000, 1000, &del_autor).unwrap();
        assert_eq!((bloques(&r), r.falsas.clone()), (vec![], vec![hash_en(999)]));
        con_nodo(nodo(None));
        assert_eq!(firmadas(None, 997, 1000, 1000, &del_autor).unwrap(), Revision { cartas: vec![], ..r_sin_cartas(cursores) });

        // Otterscan: trae la firma.
        let ots = |mentira| Nodo { cabeza: 1000, llegadas: vec![50, 300, 600], estado: Some(128), ots: true, firmar: true, mentira, ..Default::default() };
        let n = con_nodo(ots(None));
        assert_eq!(bloques(&firmadas(None, 100, 1000, 1000, &todo).unwrap()), [300, 600]);
        assert!(n.borrow().pedidos.iter().any(|m| m == "ots_searchTransactionsAfter"));
        assert!(!n.borrow().pedidos.iter().any(|m| m == "eth_getTransactionByHash"));
        con_nodo(ots(Some(|b, v| if b == 300 { v["from"] = json!(hex_dir(&AUTOR)) })));
        let r = firmadas(None, 100, 1000, 1000, &todo).unwrap();
        assert_eq!((bloques(&r), r.falsas.clone()), (vec![600], vec![hash_en(300)]));

        // El índice (Blockscout) no trae la firma: cada tx que pasa el detector se le pide al nodo.
        let indice = |mentira| Nodo { cabeza: 1000, llegadas: vec![50, 300, 600, 996], estado: Some(128), indice: Some(1000), firmar: true, mentira, ..Default::default() };
        let n = con_nodo(indice(None));
        let r = firmadas(Some("https://indice"), 100, 1000, 1000, &todo).unwrap();
        assert_eq!((bloques(&r), r.hasta), (vec![300, 600], 992));
        assert!(r.cartas.iter().all(|c| c.de == firmante() && matches!(c.prueba, Prueba::Firmada { .. })));
        assert_eq!(n.borrow().pedidos.iter().filter(|m| *m == "eth_getTransactionByHash").count(), 2);
        // Lo que no pasa el detector no se pide.
        let n = con_nodo(indice(None));
        assert_eq!(bloques(&firmadas(Some("https://indice"), 100, 1000, 1000, &|_, _| false).unwrap()), [0u64; 0]);
        assert!(!n.borrow().pedidos.iter().any(|m| m == "eth_getTransactionByHash"));
        // Un nodo sin `eth_getTransactionByHash`: de su bloque.
        let n = con_nodo(Nodo { sin_por_hash: true, ..indice(None) });
        assert_eq!(bloques(&firmadas(Some("https://indice"), 100, 1000, 1000, &todo).unwrap()), [300, 600]);
        assert!(n.borrow().pedidos.iter().filter(|m| *m == "eth_getBlockByNumber").count() >= 2);
        // El índice y el nodo dicen otro remitente: no pasa.
        con_nodo(indice(Some(|b, v| if b == 600 { v["from"] = json!(hex_dir(&AUTOR)) })));
        let r = firmadas(Some("https://indice"), 100, 1000, 1000, &todo).unwrap();
        assert_eq!((bloques(&r), r.falsas.clone()), (vec![300], vec![hash_en(600)]));
        // Otros datos que los firmados: tampoco.
        con_nodo(indice(Some(|b, v| if b == 300 { v["input"] = json!("0xee00") })));
        assert_eq!(bloques(&firmadas(Some("https://indice"), 100, 1000, 1000, &todo).unwrap()), [600]);
        // Una tx que el nodo no tiene: nunca se le cree al índice; la revisión falla y se repite.
        con_nodo(Nodo { fantasma: Some(400), ..indice(None) });
        assert_eq!(firmadas(Some("https://indice"), 100, 1000, 1000, &todo), Err("transaction not found".into()));
        // Sin firma en un bloque (o un nodo que la saca): se pide por su hash, y sin firma ahí tampoco
        // se entrega.
        let n = con_nodo(Nodo { firmar: false, cabeza: 1000, llegadas: vec![999], ..Default::default() });
        let r = firmadas(None, 997, 1000, 1000, &todo).unwrap();
        assert_eq!((bloques(&r), r.falsas.clone()), (vec![], vec![format!("0x{:064x}", 999)]));
        assert!(n.borrow().pedidos.iter().any(|m| m == "eth_getTransactionByHash"));
    }

    fn r_sin_cartas((hasta, firme, huella): (u64, u64, Option<Huella>)) -> Revision {
        Revision { hasta, firme, huella, ..Default::default() }
    }

    /// §7.2, tope de tiempo: una revisión que empieza a tiempo siempre cubre algo. Con un nodo lento la
    /// primera bajada de la bisección no entra en los 8 s; si se cortara ahí, cada pasada repetiría lo
    /// mismo y la sala no avanzaría nunca.
    #[test]
    fn biseccion_lenta_no_se_traba() {
        const CABEZA: u64 = 303_400;
        simulacro::poner_reloj(Some(1_000_000.0));
        // Una semana de Base sin leer, 500 ms por pedido, nodo de archivo: hasta los primeros bloques hay
        // 17 huellas, más de 8 s.
        let nodo = con_nodo(Nodo { cabeza: CABEZA, llegadas: vec![1_200, 150_000, 300_000], demora: 500.0, ..Default::default() });
        let (mut firme, mut escaneado, mut vista, mut bloques, mut pasadas) = (1_000, 1_000, Some(h(0)), vec![], 0);
        while escaneado < CABEZA {
            pasadas += 1;
            assert!(pasadas <= 4, "no termina: va por {escaneado}");
            let antes = nodo.borrow().pedidos.len();
            let empezo = simulacro::reloj().unwrap();
            let r = esperar(revisar_sin_firmas(&Lector("nodo".into()), None, &lectura(firme, escaneado, vista, CABEZA), CABEZA, empezo + 8_000.0)).unwrap();
            assert!(r.hasta > escaneado && r.firme > firme, "la pasada {pasadas} no cubrió nada");
            // La bajada que pasa del tope es una sola: log2(rango) + 3 pedidos, más las tres huellas
            // (la de la cabeza, la de lo asentado y la del punto de partida).
            assert!(nodo.borrow().pedidos.len() - antes <= 26, "pasada {pasadas}: {}", nodo.borrow().pedidos.len() - antes);
            assert!(simulacro::reloj().unwrap() - empezo <= 13_000.0, "pasada {pasadas}");
            // Cada pasada llega al menos hasta la primera llegada que le faltaba.
            assert!(!r.cartas.is_empty() || r.hasta == CABEZA, "pasada {pasadas}");
            assert_eq!(r.huella.is_some(), r.hasta == CABEZA);
            bloques.extend(r.cartas.iter().map(|x| x.bloque));
            (firme, escaneado, vista) = (r.firme, r.hasta, r.huella);
            simulacro::adelantar(3_000.0);
        }
        // Terminó: revisado hasta la cabeza y firme hasta lo asentado.
        assert_eq!((firme, escaneado), (CABEZA - MARGEN, CABEZA));
        assert_eq!(bloques, [1_200, 150_000, 300_000]);
        assert!(pasadas > 1, "con este nodo no entra en una pasada");
        println!("biseccion lenta: {pasadas} pasadas, {} pedidos", nodo.borrow().pedidos.len());

        // Una revisión que empieza con el tope ya vencido (la sala a la que no le tocó turno) no baja
        // nada: pide la huella y nada más.
        let antes = nodo.borrow().pedidos.len();
        let r = rev(None, 1_000, Some(h(0)), CABEZA, CABEZA, simulacro::reloj().unwrap()).unwrap();
        assert_eq!(r, Revision { hasta: 1_000, firme: 1_000, huella: Some(h(0)), cartas: vec![], falsas: vec![] });
        assert_eq!(nodo.borrow().pedidos.len() - antes, 1);
        // Sin huella vista tampoco pide la de `escaneado`.
        let r = rev(None, 1_000, None, CABEZA, CABEZA, simulacro::reloj().unwrap()).unwrap();
        assert_eq!((r.hasta, r.huella, nodo.borrow().pedidos.len() - antes), (1_000, None, 2));

        // El tope vale desde que se bajan los primeros bloques: con uno corto, la pasada trae la
        // primera llegada y nada más.
        let nodo = con_nodo(Nodo { cabeza: CABEZA, llegadas: vec![1_200, 150_000], demora: 400.0, ..Default::default() });
        let empezo = simulacro::reloj().unwrap();
        let r = rev(None, 1_000, Some(h(0)), CABEZA, CABEZA, empezo + 2_000.0).unwrap();
        assert!(r.hasta >= 1_200 && r.hasta < 150_000 && r.huella.is_none(), "{}", r.hasta);
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [1_200]);
        let primera = nodo.borrow().pedidos.len();
        assert!(primera <= 22, "{primera}");

        // Nodo podado que no falla en el acto sino que vence: la consulta histórica se come el tiempo y
        // las fuentes que siguen no arrancan. El barrido baja igual un bloque.
        con_nodo(Nodo { cabeza: 1_000, llegadas: vec![50, 101, 300], estado: Some(128), cuelga: true, ..Default::default() });
        let r = rev(None, 100, Some(h(1)), 1_000, 1_000, simulacro::reloj().unwrap() + 8_000.0).unwrap();
        assert_eq!((r.hasta, r.huella), (101, None));
        assert_eq!(r.cartas.iter().map(|x| x.bloque).collect::<Vec<_>>(), [101]);
        // Pocos bloques (directo) con una huella que tardó: también baja al menos uno, que queda firme
        // (con la vista de antes: en ese bloque no había nada).
        con_nodo(Nodo { cabeza: 1_000, llegadas: vec![999], demora: 5_000.0, ..Default::default() });
        let r = rev(None, 997, Some(h(0)), 1_000, 1_000, simulacro::reloj().unwrap() + 4_000.0).unwrap();
        assert_eq!((r.hasta, r.firme, r.huella, r.cartas.len()), (998, 998, Some(h(0)), 0));
        simulacro::poner_reloj(None);
    }

    /// Las reglas de la punta, sin red.
    #[test]
    fn reglas_de_la_punta() {
        let hn = |saldo: u128, nonce: u64| Huella { saldo, nonce };
        // Lo asentado: lo pedido, sin pasar de la cabeza menos el margen.
        assert_eq!((asentado(1000, 1000), asentado(1000, 1001), asentado(1000, 1002), asentado(1000, 5000)), (998, 999, 1000, 1000));
        assert_eq!((asentado(5, 1), asentado(0, 0)), (0, 0));
        // Lo que prueba una huella igual a la vista: lo pedido si está asentado; si no, `MARGEN` antes.
        assert_eq!((probado(1000, 1000), probado(999, 1000), probado(998, 1000), probado(900, 1000), probado(1, 1)), (998, 997, 998, 900, 0));

        // ¿Hay algo que pedir? Bloques sin revisar: sí.
        assert!(hay_que_revisar(&lectura(98, 100, Some(h(1)), 101), 101));
        // Todo revisado y la cabeza quieta: no (lo firme ya está en lo asentado, o más arriba).
        assert!(!hay_que_revisar(&lectura(98, 100, Some(h(1)), 100), 100));
        assert!(!hay_que_revisar(&lectura(100, 100, Some(h(1)), 100), 100));
        // La cabeza retrocedió: tampoco.
        assert!(!hay_que_revisar(&lectura(98, 100, Some(h(1)), 99), 99) && !hay_que_revisar(&lectura(100, 100, None, 98), 98));
        // Todo revisado, pero lo firme quedó más abajo de lo que ya está asentado (una revisión parcial).
        assert!(hay_que_revisar(&lectura(95, 100, Some(h(1)), 100), 100));
        // Lo pedido, uno detrás de la cabeza: con lo firme en lo que prueba su huella, nada; más abajo, sí.
        assert!(!hay_que_revisar(&lectura(97, 99, Some(h(1)), 99), 100) && hay_que_revisar(&lectura(96, 99, Some(h(1)), 99), 100));
        // En firme: mientras lo firme no llegue a lo pedido, aunque esté todo revisado y la cabeza quieta.
        let en_firme = |firme: u64, hasta: u64| Lectura { en_firme: true, ..lectura(firme, 100, Some(h(1)), hasta) };
        assert!(hay_que_revisar(&en_firme(98, 100), 100) && hay_que_revisar(&en_firme(99, 100), 5000));
        assert!(!hay_que_revisar(&en_firme(100, 100), 100) && !hay_que_revisar(&en_firme(100, 90), 5000));
        // Un firme mayor que lo revisado no se le cree.
        assert!(hay_que_revisar(&lectura(500, 100, None, 101), 101));

        // Al abrir: el margen para atrás, sin bajar del piso ni pasar de lo revisado.
        assert_eq!((firme_al_abrir(100, 0), firme_al_abrir(100, 99), firme_al_abrir(100, 300), firme_al_abrir(1, 0)), (98, 99, 100, 0));

        // La cuenta: mismo nonce y saldo = base + lo bajado, justo.
        assert!(explica(Some(h(4)), Some(2), h(6)) && explica(Some(h(4)), Some(0), h(4)) && explica(None, Some(3), h(3)));
        assert!(!explica(Some(h(4)), Some(2), h(7)), "la huella sabe de algo que no se bajó");
        assert!(!explica(Some(h(4)), Some(2), h(5)), "se bajó algo que la huella no tiene");
        assert!(!explica(Some(h(4)), None, h(4)), "un valor que no se entendió");
        assert!(!explica(Some(hn(4, 1)), Some(2), hn(6, 2)), "salió algo de la dirección");
        assert!(explica(Some(hn(4, 1)), Some(2), hn(6, 1)) && !explica(None, Some(6), hn(6, 1)));
        assert!(!explica(Some(h(u128::MAX)), Some(1), h(0)));
        assert_eq!((sumada(hn(4, 7), Some(2)), sumada(h(4), None), sumada(h(u128::MAX), Some(1))), (Some(hn(6, 7)), None, None));
        // Lo que suma un bloque: las tx a la dirección, con su valor (hex o decimal).
        let bloque = json!({ "transactions": [tx(&OTRA, Some("0x9"), None), tx(&SALA, Some("0x0"), None), tx(&SALA, Some("0x1"), None), tx(&SALA, Some("31"), None)] });
        assert_eq!((suma_de_bloque(&bloque, &SALA), suma_de_bloque(&bloque, &OTRA), suma_de_bloque(&bloque, &[7; 20])), (Some(32), Some(9), Some(0)));
        assert_eq!(suma_de_bloque(&json!({ "transactions": [tx(&SALA, Some("mucho"), None)] }), &SALA), None);
        assert_eq!(suma_de_bloque(&json!({ "transactions": [tx(&SALA, None, None)] }), &SALA), None);
        assert_eq!(suma_de_bloque(&json!({ "transactions": [tx(&SALA, Some(&format!("0x1{}", "0".repeat(40))), None)] }), &SALA), None);

        // Después de bajar la punta. Cabeza 100, lo asentado 98; se pidió hasta la cabeza.
        let q = lectura(97, 99, Some(h(4)), 100);
        let cierre = |q: &Lectura, base: (u64, Option<Huella>), huella: (Huella, bool), bajado: (u64, Option<u128>)| cerrar_punta(q, 98, base, huella, bajado);
        let queda = |hasta: u64, firme: u64, huella: Option<Huella>| Cierre::Queda(Marca { hasta, firme, huella });
        // Regla 2: lo bajado explica la huella → firme hasta la cabeza, con esa huella.
        assert_eq!(cierre(&q, (97, Some(h(4))), (h(6), false), (100, Some(2))), queda(100, 100, Some(h(6))));
        // Regla 3: no la explica (acá, la huella sabe de un bloque que no se bajó) → ancla en lo asentado.
        let no_explica = cierre(&q, (97, Some(h(4))), (h(7), false), (100, Some(2)));
        assert_eq!(no_explica, Cierre::Anclar { en: 98, hasta: 100, si_falla: Marca { hasta: 100, firme: 100, huella: Some(h(6)) } });
        // Si lo firme estaba más arriba que lo asentado, retrocede hasta ahí... pero no por debajo del piso:
        let arriba = Lectura { firme: 99, piso: 99, ..q };
        assert_eq!(cierre(&arriba, (99, Some(h(4))), (h(7), false), (100, Some(2))), queda(100, 99, Some(h(4))));
        let arriba = Lectura { firme: 99, ..q };
        assert!(matches!(cierre(&arriba, (99, Some(h(4))), (h(7), false), (100, Some(2))), Cierre::Anclar { en: 98, .. }));
        // Sin huella vista no hay de qué dudar: lo firme no retrocede, y espera a tener un bloque asentado.
        let nueva = Lectura { firme: 99, vista: None, ..q };
        assert_eq!(cierre(&nueva, (99, None), (h(7), false), (100, Some(2))), queda(100, 99, None));
        let nueva = Lectura { firme: 97, vista: None, ..q };
        assert_eq!(cierre(&nueva, (97, None), (h(7), false), (100, Some(2))), Cierre::Anclar { en: 98, hasta: 100, si_falla: Marca { hasta: 100, firme: 100, huella: Some(h(2)) } });
        // ...salvo que lo bajado sea todo lo que hay: ahí la explica.
        assert_eq!(cierre(&nueva, (97, None), (h(2), false), (100, Some(2))), queda(100, 100, Some(h(2))));
        // Sin la suma no hay cuenta, ni vista de reemplazo si falla el ancla.
        assert_eq!(cierre(&q, (97, Some(h(4))), (h(6), false), (100, None)), Cierre::Anclar { en: 98, hasta: 100, si_falla: Marca { hasta: 100, firme: 97, huella: Some(h(4)) } });
        // Con la parte asentada recién cubierta (base 98, con su huella): esa huella es el ancla.
        assert_eq!(cierre(&q, (98, Some(h(5))), (h(7), false), (100, Some(1))), queda(100, 98, Some(h(5))));
        assert_eq!(cierre(&q, (98, Some(h(5))), (h(6), false), (100, Some(1))), queda(100, 100, Some(h(6))));
        // En firme: lo bajado queda firme entero; sin cuenta que cierre, sin huella.
        let atras = Lectura { en_firme: true, ..q };
        assert_eq!(cierre(&atras, (97, Some(h(4))), (h(7), false), (100, Some(2))), queda(100, 100, None));
        assert_eq!(cierre(&atras, (98, Some(h(4))), (h(4), false), (100, Some(0))), queda(100, 100, Some(h(4))));
        assert_eq!(cierre(&atras, (98, Some(h(4))), (h(4), false), (100, Some(1))), queda(100, 100, None), "la huella igual escondía una tx");
        // Parcial: firme hasta lo bajado, con la vista de la base más lo bajado. Nada bajado: como estaba.
        assert_eq!(cierre(&q, (97, Some(h(4))), (h(6), false), (98, Some(1))), queda(99, 98, Some(h(5))));
        assert_eq!(cierre(&q, (97, Some(h(4))), (h(6), false), (99, None)), queda(99, 99, Some(h(4))));
        assert_eq!(cierre(&nueva, (97, None), (h(6), false), (98, Some(1))), queda(99, 98, None));
        assert_eq!(cierre(&q, (97, Some(h(4))), (h(6), false), (97, Some(0))), queda(99, 97, Some(h(4))));
        // Lo pedido ya estaba asentado (la cabeza pasó): la huella es la de ese bloque, explique o no.
        let viejo = lectura(97, 97, Some(h(4)), 100);
        assert_eq!(cerrar_punta(&viejo, 100, (97, Some(h(4))), (h(9), false), (100, Some(2))), queda(100, 100, Some(h(9))));
        // Con huella tardía no hay cuenta ni huella.
        assert_eq!(cerrar_punta(&viejo, 100, (97, Some(h(4))), (h(6), true), (100, Some(2))), queda(100, 100, None));
        // Lo revisado no retrocede aunque se pida menos.
        let pasado = lectura(97, 105, Some(h(4)), 100);
        assert_eq!(cierre(&pasado, (97, Some(h(4))), (h(6), false), (100, Some(2))), queda(105, 100, Some(h(6))));
    }

    // ───────────── un nodo que no es exacto en la punta ─────────────

    /// Números al azar que se repiten con la misma semilla (xorshift).
    struct Azar(u64);

    impl Azar {
        fn sig(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        /// Un número de 0 a n − 1.
        fn hasta(&mut self, n: u64) -> u64 {
            self.sig() % n
        }

        /// Sí, una de cada `n` veces.
        fn una_de(&mut self, n: u64) -> bool {
            self.hasta(n) == 0
        }
    }

    /// Un bloque de la cadena de mentira, visto desde `SALA`.
    #[derive(Clone, Default)]
    struct Bloque {
        /// (hash, wei) de cada tx a `SALA`.
        llegan: Vec<(String, u128)>,
        /// Lo que `SALA` manda en una tx propia (le sube el nonce), si manda.
        sale: Option<u128>,
        /// Saldo que le llega sin una tx a su nombre (un contrato que le paga).
        regalo: u128,
    }

    /// La cadena de verdad y un nodo que la cuenta como un nodo de verdad: exacto sobre los bloques
    /// que ya quedaron `MARGEN` atrás de su punta, y corrido sobre los últimos.
    #[derive(Default)]
    struct Mundo {
        /// `bloques[n]` es el bloque n (el 0, el génesis).
        bloques: Vec<Bloque>,
        /// La cabeza que dice el nodo: la de verdad menos esto.
        atraso_cabeza: u64,
        /// "La huella en N", con N en la punta, sale con el estado del bloque N + esto.
        corrimiento: i64,
        /// Bloques que entran justo después de contestar la cabeza (lo que mina anvil mientras la app pregunta).
        entran: Vec<Bloque>,
        /// El nodo todavía no tiene los últimos tantos bloques (los de arriba de su cabeza de verdad).
        sin_bloques: u64,
        /// El nodo solo sabe el estado de su punta (ni el ancla puede dar).
        sin_historia: bool,
        /// Con semilla: la cabeza, los corrimientos, los bloques que faltan y lo que se mina mientras
        /// la app pregunta salen al azar, dentro de lo que hace un nodo de verdad.
        azar: Option<Azar>,
        /// `SALA` tiene dueño: a veces manda algo.
        con_dueno: bool,
        /// El bloque cuyo estado se usó para el último saldo (el nonce que se pide después es del mismo).
        reflejado: u64,
        serie: u64,
        huellas: RefCell<Vec<Huella>>,
        pedidos: Vec<String>,
    }

    impl Mundo {
        fn punta(&self) -> u64 {
            self.bloques.len() as u64 - 1
        }

        /// La huella de verdad de `SALA` en el bloque `n`.
        fn huella(&self, n: u64) -> Huella {
            // Se lleva la cuenta bloque por bloque (los bloques solo se agregan; `reorganizar` la tira).
            let mut hechas = self.huellas.borrow_mut();
            for b in &self.bloques[hechas.len()..] {
                let antes = hechas.last().copied().unwrap_or_default();
                let entra = b.regalo + b.llegan.iter().map(|l| l.1).sum::<u128>();
                hechas.push(Huella { saldo: antes.saldo + entra - b.sale.unwrap_or(0), nonce: antes.nonce + u64::from(b.sale.is_some()) });
            }
            hechas[n as usize]
        }

        /// Un bloque nuevo con tantas tx a `SALA`, de 1 wei cada una. Devuelve sus hashes.
        fn minar(&mut self, llegadas: u64) -> Vec<String> {
            let llegan: Vec<(String, u128)> = (0..llegadas).map(|_| (self.hash_nuevo(), 1)).collect();
            self.bloques.push(Bloque { llegan: llegan.clone(), ..Default::default() });
            llegan.into_iter().map(|l| l.0).collect()
        }

        fn hash_nuevo(&mut self) -> String {
            self.serie += 1;
            format!("0x{:064x}", self.serie)
        }

        /// Lo que pasa en una cadena con una sala activa: casi siempre nada, a veces una tx o dos (de
        /// 1 wei, o de más), cada tanto un pago que no es una tx y, si la dirección tiene dueño, un gasto.
        fn minar_al_azar(&mut self) {
            let mut b = Bloque::default();
            let Some(a) = self.azar.as_mut() else { return };
            let cuantas = [0, 0, 0, 0, 0, 1, 1, 1, 2, 3][a.hasta(10) as usize];
            let valores: Vec<u128> = (0..cuantas).map(|_| if a.una_de(8) { 1 + u128::from(a.hasta(5)) } else { 1 }).collect();
            let (regalo, gasta) = (a.una_de(25), a.una_de(12));
            b.llegan = valores.into_iter().map(|v| (self.hash_nuevo(), v)).collect();
            b.regalo = u128::from(regalo);
            let saldo = self.huella(self.punta()).saldo;
            if self.con_dueno && gasta && saldo > 0 {
                b.sale = Some(1 + u128::from(self.azar.as_mut().unwrap().hasta(saldo.min(3) as u64)));
            }
            self.bloques.push(b);
        }

        /// Saca los últimos `n` bloques y pone estos en su lugar.
        fn reorganizar(&mut self, n: usize, nuevos: Vec<Bloque>) {
            self.bloques.truncate(self.bloques.len() - n);
            self.bloques.extend(nuevos);
            self.huellas.borrow_mut().clear();
        }

        /// Las tx a `SALA` que están en la cadena hasta ese bloque.
        fn llegadas_hasta(&self, n: u64) -> Vec<String> {
            self.llegadas_entre(0, n).cloned().collect()
        }

        /// Las de los bloques `desde..=hasta`.
        fn llegadas_entre(&self, desde: u64, hasta: u64) -> impl Iterator<Item = &String> {
            let hasta = hasta.min(self.punta()) as usize;
            self.bloques[(desde as usize).min(hasta + 1)..=hasta].iter().flat_map(|b| b.llegan.iter().map(|l| &l.0))
        }

        /// El bloque cuyo estado contesta el nodo cuando le piden el de `b`.
        fn refleja(&mut self, b: u64) -> u64 {
            let punta = self.punta();
            if b + MARGEN <= punta {
                return b;
            }
            let corrido = match self.azar.as_mut() {
                Some(a) => b as i64 + a.hasta(2 * MARGEN + 2) as i64 - MARGEN as i64,
                None => b as i64 + self.corrimiento,
            };
            (corrido.max(b.saturating_sub(MARGEN) as i64) as u64).min(punta)
        }

        fn contestar(&mut self, metodo: &str, p: &Value) -> R<Value> {
            self.pedidos.push(metodo.to_string());
            // Mientras la app pregunta, la cadena sigue.
            if self.azar.as_mut().is_some_and(|a| a.una_de(5)) {
                self.minar_al_azar();
            }
            let punta = self.punta();
            let numero_de = |v: &Value| v.as_str().and_then(|s| u64::from_str_radix(s.strip_prefix("0x")?, 16).ok());
            match metodo {
                "eth_blockNumber" => {
                    let atraso = self.azar.as_mut().map_or(self.atraso_cabeza, |a| a.hasta(MARGEN + 1));
                    let cabeza = punta.saturating_sub(atraso);
                    for b in std::mem::take(&mut self.entran) {
                        self.bloques.push(b);
                    }
                    Ok(json!(q(cabeza)))
                }
                "eth_getBalance" | "eth_getTransactionCount" => {
                    let b = numero_de(&p[1]).unwrap_or(punta);
                    if b > punta {
                        return Err("header not found".into());
                    }
                    if self.sin_historia && b + MARGEN <= punta {
                        return Err("missing trie node".into());
                    }
                    if metodo == "eth_getBalance" {
                        self.reflejado = self.refleja(b);
                        return Ok(json!(format!("0x{:x}", self.huella(self.reflejado).saldo)));
                    }
                    Ok(json!(q(self.huella(self.reflejado.min(punta)).nonce)))
                }
                "eth_getBlockByNumber" => {
                    let n = numero_de(&p[0]).ok_or("?")?;
                    let faltan = self.azar.as_mut().map_or(self.sin_bloques, |a| if a.una_de(6) { 1 + a.hasta(MARGEN) } else { 0 });
                    if n > punta.saturating_sub(faltan) {
                        return Ok(Value::Null);
                    }
                    let b = &self.bloques[n as usize];
                    // Una tx de otro, las de la sala y, si gasta, la suya.
                    let mut txs = vec![json!({ "to": hex_dir(&OTRA), "from": hex_dir(&[0x22; 20]), "input": "0x", "value": "0x5", "transactionIndex": "0x0", "hash": format!("0x{:064x}", n + (1 << 40)) })];
                    for (hash, valor) in &b.llegan {
                        txs.push(json!({ "to": hex_dir(&SALA), "from": hex_dir(&[0x11; 20]), "input": "0x00", "value": format!("0x{valor:x}"), "transactionIndex": q(txs.len() as u64), "hash": hash }));
                    }
                    if let Some(valor) = b.sale {
                        txs.push(json!({ "to": hex_dir(&OTRA), "from": hex_dir(&SALA), "input": "0x", "value": format!("0x{valor:x}"), "transactionIndex": q(txs.len() as u64), "hash": format!("0x{:064x}", n + (2 << 40)) }));
                    }
                    Ok(json!({ "number": q(n), "timestamp": q(1_700_000_000 + n), "transactions": txs }))
                }
                _ => Err("method not found".into()),
            }
        }
    }

    /// Un mundo con `n` bloques vacíos después del génesis.
    fn con_mundo(n: u64, mundo: Mundo) -> Rc<RefCell<Mundo>> {
        let mundo = Rc::new(RefCell::new(Mundo { bloques: vec![Bloque::default(); n as usize + 1], ..mundo }));
        let m = mundo.clone();
        simulacro::poner(move |_, metodo, p| m.borrow_mut().contestar(metodo, p));
        mundo
    }

    /// La lectura de `SALA` como la lleva la app de una pasada a otra (`Modelo::cursores`,
    /// `Modelo::pedido_contenido`, `Modelo::aplicar_contenido`), y lo que ya entregó.
    struct Lee {
        q: Lectura,
        /// Lo pedido queda estos bloques detrás de la cabeza (el contenido va hasta donde se revisó el
        /// control, que pudo quedar corto).
        atras: u64,
        /// El tramo terminó en este bloque: se lee en firme, hasta ahí.
        fin: Option<u64>,
        /// Las tx entregadas, en el orden en que llegaron (cada una, una vez).
        entregadas: Vec<String>,
        vistas: std::collections::HashSet<String>,
    }

    impl Lee {
        /// Una sala que se empieza a leer después del bloque `desde`.
        fn desde(desde: u64, sin_dueno: bool) -> Lee {
            let q = Lectura { dir: SALA, sin_dueno, firme: desde, escaneado: desde, vista: None, hasta: 0, en_firme: false, piso: desde };
            Lee { q, atras: 0, fin: None, entregadas: vec![], vistas: Default::default() }
        }

        /// Una pasada: la cabeza y, si hay algo que pedir, la revisión. Devuelve los pedidos que hizo.
        fn pasada(&mut self, mundo: &Rc<RefCell<Mundo>>) -> Vec<String> {
            let antes = mundo.borrow().pedidos.len();
            let l = Lector("nodo".into());
            let cabeza = esperar(cabeza(&l)).unwrap();
            self.q.hasta = cabeza.saturating_sub(self.atras);
            if let Some(fin) = self.fin {
                (self.q.hasta, self.q.en_firme) = (self.q.hasta.min(fin), true);
            }
            if hay_que_revisar(&self.q, cabeza)
                && let Ok(r) = esperar(revisar_sin_firmas(&l, None, &self.q, cabeza, LEJOS))
            {
                assert!(r.hasta >= self.q.escaneado && r.firme <= r.hasta, "lo revisado retrocedió: {r:?}");
                assert!(r.firme >= self.q.piso, "lo firme bajó del piso: {r:?}");
                assert!(r.cartas.windows(2).all(|w| (w[0].bloque, w[0].indice) < (w[1].bloque, w[1].indice)), "desordenadas");
                for c in r.cartas {
                    if self.vistas.insert(c.tx.clone()) {
                        self.entregadas.push(c.tx);
                    }
                }
                (self.q.firme, self.q.escaneado, self.q.vista) = (r.firme, r.hasta, r.huella);
            }
            mundo.borrow().pedidos[antes..].to_vec()
        }

        /// Como al cerrar y abrir la app: de lo firme queda lo que sale de lo guardado.
        fn reabrir(&mut self) {
            self.q.firme = firme_al_abrir(self.q.escaneado, self.q.piso);
            self.q.vista = None;
        }

        /// Lo que tiene que valer siempre: todo lo de los bloques hasta `firme` ya se entregó, y la
        /// huella vista no sabe de más (con su nonce, su saldo no pasa del de verdad en `firme`).
        fn comprobar(&self, mundo: &Mundo, cuando: &str) {
            let firme = self.q.firme.min(mundo.punta());
            for tx in mundo.llegadas_entre(0, firme) {
                assert!(self.vistas.contains(tx), "{cuando}: la tx {tx} quedó atrás de lo firme ({firme}) sin entregar");
            }
            if let Some(v) = self.q.vista {
                let verdad = mundo.huella(firme);
                assert!(v.nonce != verdad.nonce || v.saldo <= verdad.saldo, "{cuando}: la huella vista {v:?} sabe de más que el bloque {firme} ({verdad:?})");
            }
        }

        fn tiene(&self, txs: &[String]) -> bool {
            txs.iter().all(|t| self.vistas.contains(t))
        }
    }

    const UNA: &str = "eth_getBalance";
    const BLOQUE: &str = "eth_getBlockByNumber";

    /// La carrera de anvil: se pide "el saldo en N" mientras se mina N+1 y sale el de N+1. El lector de
    /// antes anotaba esa huella para N y en la pasada siguiente no veía nada nuevo: N+1 no se leía nunca.
    #[test]
    fn carrera_de_anvil() {
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (7, 9, Some(h(0))));
        // Bloque 10, vacío. Mientras la app pregunta por él entra el 11, con una tx, y el nodo contesta
        // "el saldo en 10" con el estado del 11.
        mundo.borrow_mut().minar(0);
        let tx = (mundo.borrow_mut().hash_nuevo(), 1);
        mundo.borrow_mut().entran = vec![Bloque { llegan: vec![tx.clone()], ..Default::default() }];
        mundo.borrow_mut().corrimiento = 1;
        // La huella cambió y lo bajado (hasta el 10) no la explica: no se le cree. Se ancla en lo
        // asentado (el 8) y la punta queda para leer de nuevo.
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE, UNA]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista, lee.entregadas.len()), (8, 10, Some(h(0)), 0));
        lee.comprobar(&mundo.borrow(), "después de la carrera");
        // La pasada siguiente, con el nodo ya en el 11: se baja la punta y ahí está.
        mundo.borrow_mut().corrimiento = 0;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (11, 11, Some(h(1))));
        assert_eq!(lee.entregadas, [tx.0]);
        // Y vuelve a costar una consulta por pasada.
        mundo.borrow_mut().minar(0);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
        // Lo mismo si la carrera sigue pasada tras pasada (el nodo siempre un bloque adelantado): cada
        // tx se entrega a más tardar una pasada después de que su bloque sea la cabeza.
        mundo.borrow_mut().corrimiento = 1;
        for vuelta in 0..20 {
            let antes = mundo.borrow().llegadas_hasta(u64::MAX);
            let mut b = Bloque::default();
            if vuelta % 3 != 2 {
                b.llegan = vec![(mundo.borrow_mut().hash_nuevo(), 1)];
            }
            mundo.borrow_mut().entran = vec![b];
            lee.pasada(&mundo);
            lee.comprobar(&mundo.borrow(), "carrera seguida");
            assert!(lee.tiene(&antes), "vuelta {vuelta}: falta una tx de un bloque que ya era la cabeza");
        }
    }

    /// Un nodo que va atrás: lo que dice de la cabeza es de uno o dos bloques antes, y a veces todavía
    /// no tiene el bloque que se le pide.
    #[test]
    fn nodo_atrasado() {
        for atraso in 1..=MARGEN as i64 {
            let mundo = con_mundo(9, Mundo { corrimiento: -atraso, ..Default::default() });
            let mut lee = Lee::desde(5, true);
            lee.pasada(&mundo);
            // Una tx en el bloque 10. El nodo dice que en el 10 no hay nada nuevo (cuenta el estado de antes).
            let tx = mundo.borrow_mut().minar(1);
            assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
            // Revisado hasta el 10, pero firme solo hasta el 8: el 10 no se da por leído.
            assert_eq!((lee.q.firme, lee.q.escaneado, lee.entregadas.len()), (8, 10, 0));
            lee.comprobar(&mundo.borrow(), "nodo atrasado");
            // Siguen pasando bloques; cuando el nodo llega a contar el 10, se lee desde lo firme.
            for _ in 0..atraso {
                mundo.borrow_mut().minar(0);
                lee.pasada(&mundo);
                lee.comprobar(&mundo.borrow(), "nodo atrasado");
            }
            assert!(lee.tiene(&tx), "atraso {atraso}");
        }
        // El nodo contesta la huella de la cabeza pero todavía no tiene ese bloque: lo que sí tiene se
        // baja y queda firme; el resto, en la pasada siguiente.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let primera = mundo.borrow_mut().minar(1);
        let segunda = mundo.borrow_mut().minar(1);
        mundo.borrow_mut().sin_bloques = 1;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE, BLOQUE]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (10, 10, Some(h(1))));
        assert!(lee.tiene(&primera) && !lee.tiene(&segunda));
        mundo.borrow_mut().sin_bloques = 0;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE]);
        assert!(lee.tiene(&segunda) && (lee.q.firme, lee.q.vista) == (11, Some(h(2))));
        // No tiene ni el primero de los que hay que bajar: es un error, y no se anota nada.
        let tercera = mundo.borrow_mut().minar(1);
        mundo.borrow_mut().sin_bloques = 1;
        let antes = lee.q;
        lee.pasada(&mundo);
        assert_eq!(lee.q, Lectura { hasta: 12, ..antes });
        mundo.borrow_mut().sin_bloques = 0;
        lee.pasada(&mundo);
        assert!(lee.tiene(&tercera));
    }

    /// La cabeza que da el nodo retrocede uno o dos bloques de una pasada a otra (contestó otro nodo).
    #[test]
    fn cabeza_que_retrocede() {
        let mundo = con_mundo(12, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let antes = lee.q;
        assert_eq!((antes.firme, antes.escaneado), (10, 12));
        // Con una cabeza de más atrás no hay nada que pedir, y los cursores no se mueven.
        for atraso in [1, 2] {
            mundo.borrow_mut().atraso_cabeza = atraso;
            assert_eq!(lee.pasada(&mundo), ["eth_blockNumber"]);
            assert_eq!(lee.q, Lectura { hasta: 12 - atraso, ..antes });
        }
        // Llega una tx en el 13 y la cabeza que se ve sigue atrás (el 11, después el 12): nada todavía.
        let tx = mundo.borrow_mut().minar(1);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber"]);
        mundo.borrow_mut().atraso_cabeza = 1;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber"]);
        assert_eq!((lee.q.firme, lee.q.escaneado), (10, 12));
        // Apenas el 13 es la cabeza, aparece.
        mundo.borrow_mut().atraso_cabeza = 0;
        lee.pasada(&mundo);
        assert!(lee.tiene(&tx));
        // Y si la cabeza retrocede justo después de leerla, lo leído no se pierde ni se repite.
        mundo.borrow_mut().atraso_cabeza = 2;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber"]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.entregadas.len()), (13, 13, 1));
    }

    /// Lo pedido puede quedar en la punta pero detrás de la cabeza (el contenido va hasta donde se revisó
    /// el control, o un tramo termina ahí). La huella de ese bloque también puede ser de hasta `MARGEN`
    /// bloques antes que él: igual a la vista, no prueba nada más allá de eso.
    #[test]
    fn lo_pedido_detras_de_la_cabeza() {
        for en_firme in [false, true] {
            let mundo = con_mundo(9, Mundo::default());
            let mut lee = Lee::desde(5, true);
            lee.pasada(&mundo);
            assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (7, 9, Some(h(0))));
            // Una tx en el 10; el 11 y el 12, vacíos. Se pide hasta el 11 con la cabeza en el 12, y el nodo
            // da "la huella en el 11" con el estado del 9.
            let tx = mundo.borrow_mut().minar(1);
            mundo.borrow_mut().minar(0);
            mundo.borrow_mut().minar(0);
            mundo.borrow_mut().corrimiento = -(MARGEN as i64);
            (lee.atras, lee.q.en_firme) = (1, en_firme);
            lee.pasada(&mundo);
            assert_eq!(lee.q.hasta, 11);
            lee.comprobar(&mundo.borrow(), &format!("en firme: {en_firme}"));
            // Lo firme, a lo sumo el 9: el 10 se lee en cuanto la huella lo cuenta (o se baja, en firme).
            assert!(lee.q.firme <= 9 || lee.tiene(&tx), "en firme: {en_firme}: {:?}", lee.q);
            mundo.borrow_mut().corrimiento = 0;
            mundo.borrow_mut().minar(0);
            lee.pasada(&mundo);
            assert!(lee.tiene(&tx), "en firme: {en_firme}: {:?}", lee.q);
        }
    }

    /// Una reorganización de un bloque que saca uno ya leído: qué se garantiza y qué no.
    #[test]
    fn reorganizacion_de_un_bloque() {
        let una = |mundo: &Rc<RefCell<Mundo>>| vec![Bloque { llegan: vec![(mundo.borrow_mut().hash_nuevo(), 1)], ..Default::default() }];
        // (a) El bloque leído traía una tx y el que lo reemplaza no: la tx ya entregada queda (el
        // lector no saca nada), pero la huella vista, que ahora sabe de más, no se queda: como nada de
        // lo que se baja la explica, se ancla de nuevo en un bloque asentado de la cadena que quedó.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let huerfana = mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        assert_eq!((lee.q.firme, lee.q.vista, lee.tiene(&huerfana)), (10, Some(h(1)), true));
        mundo.borrow_mut().reorganizar(1, vec![Bloque::default(), Bloque::default()]);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, UNA]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (9, 11, Some(h(0))));
        // De ahí en más lee bien la cadena nueva, y vuelve a una consulta por pasada.
        let nueva = mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        assert!(lee.tiene(&nueva) && (lee.q.firme, lee.q.vista) == (12, Some(h(1))));
        mundo.borrow_mut().minar(0);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
        lee.comprobar(&mundo.borrow(), "después de la reorganización");

        // (b) El bloque que lo reemplaza trae OTRA tx más (cambia el saldo): lo bajado desde lo firme no
        // explica la huella, se vuelve a lo asentado y la pasada siguiente lee el bloque nuevo.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let primera = mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        assert_eq!((lee.q.firme, lee.q.escaneado), (10, 10));
        let reemplazo = Bloque { llegan: vec![(primera[0].clone(), 1), (mundo.borrow_mut().hash_nuevo(), 1)], ..Default::default() };
        let otra = vec![reemplazo.llegan[1].0.clone()];
        mundo.borrow_mut().reorganizar(1, vec![reemplazo, Bloque::default()]);
        lee.pasada(&mundo);
        assert!(!lee.tiene(&otra) && (lee.q.firme, lee.q.vista) == (9, Some(h(0))));
        mundo.borrow_mut().minar(0);
        lee.pasada(&mundo);
        assert!(lee.tiene(&otra) && lee.entregadas.len() == 2, "{:?}", lee.entregadas);
        lee.comprobar(&mundo.borrow(), "reorganización con otra tx");
        // Lo mismo si el bloque reemplazado estaba revisado solo por la huella (vacío, sin bajar).
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        mundo.borrow_mut().minar(0);
        lee.pasada(&mundo);
        let reemplazo = una(&mundo);
        let otra = vec![reemplazo[0].llegan[0].0.clone()];
        mundo.borrow_mut().reorganizar(1, reemplazo);
        mundo.borrow_mut().minar(0);
        lee.pasada(&mundo);
        assert!(lee.tiene(&otra));

        // (c) Lo que NO se garantiza: si el reemplazo deja el mismo saldo (sale una tx y entra otra del
        // mismo valor), la huella no cambia y nadie vuelve a mirar ese bloque. La que salió queda
        // entregada y la que entró no se lee (hasta un "read again").
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        let reemplazo = una(&mundo);
        let cambiada = vec![reemplazo[0].llegan[0].0.clone()];
        mundo.borrow_mut().reorganizar(1, reemplazo);
        for _ in 0..4 {
            mundo.borrow_mut().minar(0);
            assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
        }
        assert!(!lee.tiene(&cambiada) && lee.entregadas.len() == 1);
    }

    /// Lo que se deja atrás (un tramo con fin) se lee en firme: la punta se baja aunque la huella diga
    /// que no hay nada, y no hace falta esperar a que pasen bloques.
    #[test]
    fn en_firme_no_alcanza_la_huella() {
        // El nodo atrasa: dice que en el 10 no hay nada, y hay una tx.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let tx = mundo.borrow_mut().minar(1);
        mundo.borrow_mut().corrimiento = -1;
        lee.q.en_firme = true;
        // La huella da igual: firme hasta lo asentado (el 8); el 9 y el 10 se bajan.
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE]);
        assert!(lee.tiene(&tx));
        // Lo bajado queda firme; la huella, que no cerraba, no se guarda.
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (10, 10, None));
        // Ya no hay nada que pedir, pase lo que pase con la cabeza.
        assert!(!hay_que_revisar(&lee.q, 10) && !hay_que_revisar(&Lectura { hasta: 10, ..lee.q }, 500));
        // Sin nada en la punta: se baja igual, y queda firme con su huella.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        mundo.borrow_mut().minar(0);
        lee.q.en_firme = true;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (10, 10, Some(h(0))));
        // Con lo pedido ya asentado (el fin del tramo quedó atrás) alcanza con la huella, como siempre.
        for _ in 0..5 {
            mundo.borrow_mut().minar(0);
        }
        let q = Lectura { firme: 8, escaneado: 10, hasta: 12, ..lee.q };
        let antes = mundo.borrow().pedidos.len();
        let r = esperar(revisar_sin_firmas(&Lector("nodo".into()), None, &q, 15, LEJOS)).unwrap();
        assert_eq!((r.hasta, r.firme, mundo.borrow().pedidos.len() - antes), (12, 12, 1));
        // Si el bloque de la punta no se puede bajar, es un error (así un tramo viejo en una cadena que
        // no contesta se termina salteando), y no queda firme.
        mundo.borrow_mut().sin_bloques = 2;
        let q = Lectura { firme: 13, escaneado: 13, hasta: 15, ..lee.q };
        assert!(esperar(revisar_sin_firmas(&Lector("nodo".into()), None, &q, 15, LEJOS)).is_err());
        // Lo mismo con un rango largo: la parte asentada queda firme, la punta no (aunque haya fallado
        // después de cubrir lo asentado).
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        for n in 10..=19 {
            mundo.borrow_mut().minar(u64::from(n == 18));
        }
        let tx = mundo.borrow().llegadas_hasta(18);
        (lee.q.en_firme, mundo.borrow_mut().sin_bloques) = (true, MARGEN);
        lee.pasada(&mundo);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.tiene(&tx)), (17, 17, false));
        lee.comprobar(&mundo.borrow(), "rango largo en firme, sin la punta");
        mundo.borrow_mut().sin_bloques = 0;
        lee.pasada(&mundo);
        assert_eq!((lee.q.firme, lee.tiene(&tx)), (19, true));
    }

    /// Un nodo que no guarda el estado de los bloques de atrás (no puede dar el ancla): la huella vista
    /// pasa a ser la de antes más lo bajado, y todo sigue andando.
    #[test]
    fn sin_ancla() {
        let mundo = con_mundo(9, Mundo { sin_historia: true, ..Default::default() });
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        // La carrera de anvil, con una tx en el 10 y otra en el 11.
        let primera = mundo.borrow_mut().minar(1);
        let segunda = (mundo.borrow_mut().hash_nuevo(), 1);
        mundo.borrow_mut().entran = vec![Bloque { llegan: vec![segunda.clone()], ..Default::default() }];
        mundo.borrow_mut().corrimiento = 1;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE, UNA]);
        // Sin ancla: firme hasta lo bajado, con la vista de antes (0) más lo bajado (1).
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (10, 10, Some(h(1))));
        assert!(lee.tiene(&primera));
        lee.comprobar(&mundo.borrow(), "sin ancla");
        mundo.borrow_mut().corrimiento = 0;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE]);
        assert!(lee.tiene(&[segunda.0]) && (lee.q.firme, lee.q.vista) == (11, Some(h(2))));
    }

    /// Al abrir la app, de lo firme solo se sabe lo guardado: se parte de `MARGEN` bloques antes de lo
    /// revisado y sin la huella guardada. Lo que el nodo no había contado antes de cerrar, aparece.
    #[test]
    fn al_abrir_no_se_confia_en_la_punta() {
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        let vieja = mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        // Una tx en el 11 que el nodo, atrasado, no cuenta; la app se cierra así.
        let tx = mundo.borrow_mut().minar(1);
        mundo.borrow_mut().corrimiento = -1;
        lee.pasada(&mundo);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista, lee.tiene(&tx)), (10, 11, Some(h(1)), false));
        lee.reabrir();
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (9, 11, None));
        // Abrir dos veces seguidas da lo mismo. Con la misma cabeza no hay nada que pedir.
        lee.reabrir();
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (9, 11, None));
        mundo.borrow_mut().corrimiento = 0;
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber"]);
        // Con el bloque siguiente: la huella no es la de una dirección vacía, así que se baja desde lo
        // firme (el 10 otra vez, el 11 y el 12). Todo lo que hay está ahí: la cuenta cierra.
        mundo.borrow_mut().minar(0);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE]);
        assert!(lee.tiene(&tx) && lee.tiene(&vieja) && lee.entregadas.len() == 2);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (12, 12, Some(h(2))));
        // Con más historia que la que se baja, la cuenta no cierra: ancla en lo asentado, y a la pasada
        // siguiente queda todo firme.
        lee.reabrir();
        lee.q.piso = 11;
        lee.q.firme = 11;
        mundo.borrow_mut().minar(0);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, UNA]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (11, 13, Some(h(2))));
        mundo.borrow_mut().minar(1);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, BLOQUE, BLOQUE, BLOQUE]);
        assert_eq!((lee.q.firme, lee.q.vista, lee.entregadas.len()), (14, Some(h(3)), 3));
        // Abrir mucho después, sin nada nuevo: la huella, la de lo asentado y la del punto de partida.
        for _ in 0..3 {
            mundo.borrow_mut().minar(0);
            lee.pasada(&mundo);
        }
        lee.reabrir();
        for _ in 0..500 {
            mundo.borrow_mut().minar(0);
        }
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA, UNA, UNA]);
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista, lee.entregadas.len()), (515, 517, Some(h(3)), 3));
        // Si el último mensaje había llegado justo antes de cerrar (en el margen), se lo encuentra de
        // nuevo (una bisección, una vez) y no se repite.
        let ultima = mundo.borrow_mut().minar(1);
        lee.pasada(&mundo);
        lee.reabrir();
        for _ in 0..500 {
            mundo.borrow_mut().minar(0);
        }
        let pedidos = lee.pasada(&mundo);
        assert!(pedidos.len() <= 16 && lee.tiene(&ultima) && lee.entregadas.len() == 4, "{pedidos:?}");
        assert_eq!((lee.q.firme, lee.q.escaneado, lee.q.vista), (1016, 1018, Some(h(4))));
        // Una dirección a la que nunca le llegó nada: una consulta, como siempre.
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        lee.pasada(&mundo);
        lee.reabrir();
        mundo.borrow_mut().minar(0);
        assert_eq!(lee.pasada(&mundo), ["eth_blockNumber", UNA]);
    }

    /// Lo que cuesta cada pasada de una sala (por dirección, sin contar la cabeza).
    #[test]
    fn lo_que_cuesta_una_pasada() {
        let mundo = con_mundo(9, Mundo::default());
        let mut lee = Lee::desde(5, true);
        let costo = |lee: &mut Lee| lee.pasada(&mundo)[1..].to_vec();
        lee.pasada(&mundo);
        // Quieta, con la cabeza quieta: nada. Quieta, con la cabeza que se movió: una consulta.
        assert_eq!(costo(&mut lee), [""; 0]);
        for _ in 0..5 {
            mundo.borrow_mut().minar(0);
            assert_eq!(costo(&mut lee), [UNA]);
        }
        // Llega un mensaje después de un rato quieta: la huella y los bloques desde lo firme (el de la
        // cabeza y los `MARGEN` de antes). Ninguna consulta más: lo bajado explica la huella.
        mundo.borrow_mut().minar(1);
        assert_eq!(costo(&mut lee), [UNA, BLOQUE, BLOQUE, BLOQUE]);
        // Otro en la pasada siguiente: la huella y el bloque nuevo, como antes.
        mundo.borrow_mut().minar(1);
        assert_eq!(costo(&mut lee), [UNA, BLOQUE]);
        // Y vuelve a una consulta.
        mundo.borrow_mut().minar(0);
        assert_eq!(costo(&mut lee), [UNA]);
        assert_eq!(costo(&mut lee), [""; 0]);
        // Una cadena rápida (15 bloques entre dos pasadas), quieta: una consulta.
        for _ in 0..15 {
            mundo.borrow_mut().minar(0);
        }
        assert_eq!(costo(&mut lee), [UNA]);
        // Llega un mensaje en uno de esos 15: la huella, la de lo asentado y la bisección (acá, 3 huellas
        // y 2 bloques). La punta no trae nada: su huella es la de lo asentado.
        for n in 0..15 {
            mundo.borrow_mut().minar(u64::from(n == 6));
        }
        let pedidos = costo(&mut lee);
        assert_eq!((pedidos.iter().filter(|p| *p == UNA).count(), pedidos.iter().filter(|p| *p == BLOQUE).count()), (5, 2), "{pedidos:?}");
        assert_eq!(lee.entregadas.len(), 3);
    }

    /// Ninguna mezcla de respuestas corridas saltea una tx: cadenas al azar con un nodo que, sobre la
    /// punta, contesta la huella de hasta `MARGEN` bloques antes o de cualquiera de después, da una
    /// cabeza de hasta `MARGEN` bloques atrás, a veces no tiene todavía los bloques que se le piden, y
    /// mina mientras la app pregunta. Cada tanto la app se cierra y se abre, a veces lo pedido queda
    /// detrás de la cabeza (como el contenido cuando el control quedó corto) y en algunas el tramo termina
    /// (de ahí en más se lee en firme hasta su fin). En cada pasada vale lo de
    /// `Lee::comprobar`; y cuando la cadena sigue un poco más, todo lo que llegó está entregado.
    #[test]
    fn ninguna_respuesta_corrida_saltea_una_tx() {
        let mut total = (0, 0);
        for semilla in 1..=400u64 {
            let sin_dueno = semilla % 3 != 0;
            let mundo = con_mundo(6, Mundo { azar: Some(Azar(semilla.wrapping_mul(0x9e37_79b9_7f4a_7c15))), con_dueno: !sin_dueno, ..Default::default() });
            let mut lee = Lee::desde(3, sin_dueno);
            let mut dado = Azar(semilla ^ 0xdead_beef);
            // En una de cada cuatro, el tramo termina en algún momento (en la punta o un poco antes).
            let se_cierra = (semilla % 4 == 1).then(|| dado.hasta(80));
            for pasada in 0..80 {
                // Entre dos pasadas: ninguno, uno o varios bloques (hasta una cadena de 200 ms).
                for _ in 0..[0, 1, 1, 1, 2, 3, 9, 16][dado.hasta(8) as usize] {
                    mundo.borrow_mut().minar_al_azar();
                }
                if dado.una_de(15) {
                    lee.reabrir();
                }
                // A veces lo pedido queda detrás de la cabeza (el control quedó corto).
                lee.atras = [0, 0, 0, 1, 2][dado.hasta(5) as usize];
                if se_cierra == Some(pasada) {
                    lee.fin = Some(mundo.borrow().punta().saturating_sub(dado.hasta(4)).max(lee.q.piso));
                }
                lee.pasada(&mundo);
                lee.comprobar(&mundo.borrow(), &format!("semilla {semilla}, pasada {pasada}"));
            }
            // La cadena sigue (vacía) y el nodo deja de errar: en pocas pasadas está todo.
            mundo.borrow_mut().azar = None;
            lee.atras = 0;
            for _ in 0..=MARGEN {
                mundo.borrow_mut().minar(0);
                lee.pasada(&mundo);
            }
            let todas = mundo.borrow().llegadas_hasta(lee.fin.unwrap_or(u64::MAX));
            let faltan: Vec<&String> = todas.iter().filter(|t| !lee.vistas.contains(*t)).collect();
            assert!(faltan.is_empty(), "semilla {semilla}: {} de {} tx sin entregar ({faltan:?}); quedó en {:?}", faltan.len(), todas.len(), lee.q);
            let en_la_cadena: std::collections::HashSet<String> = mundo.borrow().llegadas_hasta(u64::MAX).into_iter().collect();
            assert!(lee.entregadas.iter().all(|t| en_la_cadena.contains(t)), "semilla {semilla}: se entregó algo que no está en la cadena");
            // Un tramo con fin queda leído en firme hasta su fin, y no se pide nada más.
            assert!(lee.fin.is_none_or(|fin| lee.q.firme >= fin), "semilla {semilla}: el tramo no quedó leído hasta su fin ({:?})", lee.q);
            // Y vuelve a costar una consulta por pasada.
            mundo.borrow_mut().minar(0);
            mundo.borrow_mut().minar(0);
            lee.pasada(&mundo);
            mundo.borrow_mut().minar(0);
            let por_pasada = if lee.fin.is_some() { 1 } else if sin_dueno { 2 } else { 3 };
            assert_eq!(lee.pasada(&mundo).len(), por_pasada, "semilla {semilla}: no volvió a una consulta por pasada ({:?})", lee.q);
            total = (total.0 + todas.len(), total.1 + mundo.borrow().pedidos.len());
        }
        println!("400 cadenas al azar: {} tx, todas entregadas; {} pedidos al nodo", total.0, total.1);
    }

    /// S7.4: el envío de prueba exige que el saldo alcance para la comisión (el nodo no lo mira).
    #[test]
    fn probar_envio_exige_gas() {
        // gas = 28 040 × 6/5 = 33 648; tope = 2 × 1 gwei + 1 000 000.
        const HACE_FALTA: u128 = 33_648 * 2_001_000_000 + SENIAL;
        let saldo = Rc::new(std::cell::Cell::new(0u128));
        let s = saldo.clone();
        simulacro::poner(move |_, metodo, p| match metodo {
            "eth_getTransactionCount" => Ok(json!("0x0")),
            "eth_getBlockByNumber" => Ok(json!({ "baseFeePerGas": "0x3b9aca00" })),
            "eth_maxPriorityFeePerGas" => Ok(json!("0xf4240")),
            "eth_estimateGas" => {
                // Como un nodo de verdad: sin comisiones en el pedido, solo mira que alcance el valor.
                assert!(p[0].get("maxFeePerGas").is_none() && p[0]["data"].as_str().unwrap().len() == 2 + 2 * LARGO_PRUEBA);
                if s.get() == 0 { Err("insufficient funds".into()) } else { Ok(json!("0x6d88")) }
            }
            "eth_getBalance" => Ok(json!(format!("0x{:x}", s.get()))),
            _ => Err("method not found".into()),
        });
        let probar = || esperar(probar_envio(&Lector("nodo".into()), &[0x11; 20], 10, &SALA));
        // Sin nada: se dice sin esperar a lo que conteste el nodo al estimar.
        assert_eq!(probar(), Err(SIN_GAS.into()));
        // Lo que deja `retirar` en una cadena ya usada: el nodo estima igual, pero no alcanza.
        for poco in [1_000, HACE_FALTA - 1] {
            saldo.set(poco);
            assert_eq!(probar(), Err(SIN_GAS.into()), "{poco}");
        }
        saldo.set(HACE_FALTA);
        assert_eq!(probar(), Ok(()));
        // Un nodo que no estima porque no alcanza lo dice a su manera: es el mismo error. Otro error pasa como viene.
        for (del_nodo, queda) in [
            ("Insufficient funds for gas * price + value", SIN_GAS),
            ("EVM error: OutOfFunds", SIN_GAS),
            ("execution reverted", "execution reverted"),
        ] {
            let s = saldo.clone();
            simulacro::poner(move |_, metodo, _| match metodo {
                "eth_getTransactionCount" => Ok(json!("0x0")),
                "eth_getBlockByNumber" => Ok(json!({ "baseFeePerGas": "0x3b9aca00" })),
                "eth_maxPriorityFeePerGas" => Ok(json!("0xf4240")),
                "eth_estimateGas" => Err(del_nodo.into()),
                "eth_getBalance" => Ok(json!(format!("0x{:x}", s.get()))),
                _ => Err("method not found".into()),
            });
            assert_eq!(probar(), Err(queda.into()), "{del_nodo}");
        }
    }

    /// S3: el recibo se espera 3 minutos de reloj, tarde lo que tarde cada pedido.
    #[test]
    fn recibo_espera_tres_minutos() {
        simulacro::poner_reloj(Some(5_000_000.0));
        let pedidos = Rc::new(std::cell::Cell::new(0u32));
        // Un nodo colgado: cada pedido vence a los 8 s.
        let n = pedidos.clone();
        simulacro::poner(move |_, _, _| {
            n.set(n.get() + 1);
            simulacro::adelantar(8_000.0);
            Err(red::VENCIDO.into())
        });
        let l = Lector("nodo".into());
        assert_eq!(esperar(esperar_recibo(&l, "0xab")), None);
        // 19 pedidos de 8 s con 2 s entre uno y otro: 188 s (antes eran 90 vueltas: 15 minutos).
        assert_eq!((simulacro::reloj().unwrap() - 5_000_000.0, pedidos.get()), (188_000.0, 19));
        // Un nodo que contesta "todavía no" en el acto: un pedido cada 2 s.
        simulacro::poner_reloj(Some(0.0));
        let n = pedidos.clone();
        n.set(0);
        simulacro::poner(move |_, _, _| {
            n.set(n.get() + 1);
            Ok(Value::Null)
        });
        assert_eq!(esperar(esperar_recibo(&l, "0xab")), None);
        assert_eq!((simulacro::reloj(), pedidos.get()), (Some(180_000.0), 91));
        // Llegó: bloque y si salió bien.
        simulacro::poner(|_, metodo, _| {
            assert_eq!(metodo, "eth_getTransactionReceipt");
            Ok(json!({ "blockNumber": "0x7", "status": "0x1" }))
        });
        assert_eq!(esperar(esperar_recibo(&l, "0xab")), Some((Some(7), true)));
        simulacro::poner(|_, _, _| Ok(json!({ "blockNumber": "0x8", "status": "0x0" })));
        assert_eq!(esperar(esperar_recibo(&l, "0xab")), Some((Some(8), false)));
        simulacro::poner_reloj(None);
    }

    #[test]
    fn costo_y_hash() {
        assert_eq!(gas_estimado(0), 25_200);
        assert_eq!(gas_estimado(112), (21_000 + 4_480) * 6 / 5);
        // El hash que se guarda es el Keccak-256 de la tx firmada.
        assert_eq!(hash_de(&[]), "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
        assert!(nada_llego(None, h(0)) && !nada_llego(None, h(1)) && nada_llego(Some(h(4)), h(4)));
        assert!(!nada_llego(Some(Huella { saldo: 4, nonce: 1 }), h(4)));
        assert_eq!(eth(1_234_500_000_000_000_000), "1.2345 ETH");
        assert!(parsear_dir("0x52908400098527886E0F7030069857D2E4169EE7").is_ok());
        assert!(parsear_dir("0x52908400098527886E0F7030069857D2E4169Ee7").is_err());
    }
}
