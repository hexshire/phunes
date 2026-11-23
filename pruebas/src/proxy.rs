//! El nodo mentiroso de `lectura`: pasa todo a un anvil (que mina cada segundo, no con cada transacción:
//! lo mandado espera en el mempool), salvo la huella de la punta. Un pedido de "el saldo (o el nonce) de X
//! en el bloque N", con N en la punta (la cabeza o el anterior: lo que todavía no quedó `MARGEN` = 2
//! bloques atrás), mina ahí mismo el bloque siguiente (con lo que esperaba para entrar) y se contesta con
//! el estado de ese bloque. Es
//! lo que hace anvil si el pedido le llega mientras mina, y lo que hacen los nodos públicos detrás de una
//! URL (cada pedido a un nodo a distinta altura). Sobre lo que ya quedó atrás no miente: así dice el
//! lector (`cliente/src/cadena.rs`) que se portan los nodos, y no tiene que perder ni repetir nada.
//!
//! El de `remitente` (`Proxy::reescribe`) no miente con las huellas: dice que las tx de una wallet las
//! mandó otra (cambia el `from` en todo lo que contesta). El lector tiene que darse cuenta por la firma.

use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::corrida::{R, azar, puerto_libre};
use crate::http;

/// Lo que llevó la cuenta el nodo mentiroso.
#[derive(Default)]
pub struct Cuentas {
    /// Huellas de la punta pedidas.
    pub mentiras: AtomicU64,
    /// …contestadas con el estado de un bloque posterior.
    pub de_otro_bloque: AtomicU64,
    /// …y con otro valor que el del bloque pedido (las que hacen daño si el lector les cree).
    pub distintas: AtomicU64,
    pub pedidos: AtomicU64,
    /// Transacciones contestadas con otro `from` (`Proxy::reescribe`).
    pub reescritas: AtomicU64,
}

/// Cómo miente.
#[derive(Clone)]
struct Modo {
    /// En una de cada tantas huellas de la punta.
    cada: Option<u64>,
    /// El `from` de las tx de la primera wallet (en minúsculas) pasa a ser la segunda.
    reescribe: Option<(String, String)>,
}

pub struct Proxy {
    pub url: String,
    pub cuentas: Arc<Cuentas>,
    fin: Arc<AtomicBool>,
}

impl Proxy {
    /// Un nodo en un puerto libre que habla con el anvil de `destino`. Miente en una de cada `cada`
    /// huellas de la punta.
    pub fn nuevo(destino: u16, cada: u64) -> R<Proxy> {
        Self::con(destino, Modo { cada: Some(cada), reescribe: None })
    }

    /// Un nodo que contesta todo como el anvil de `destino`, salvo que las tx que mandó `de` dicen
    /// venir de `a`.
    pub fn reescribe(destino: u16, de: &str, a: &str) -> R<Proxy> {
        Self::con(destino, Modo { cada: None, reescribe: Some((de.to_lowercase(), a.to_string())) })
    }

    fn con(destino: u16, modo: Modo) -> R<Proxy> {
        let puerto = puerto_libre()?;
        let l = TcpListener::bind(("127.0.0.1", puerto)).map_err(|e| e.to_string())?;
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
        let cuentas = Arc::new(Cuentas::default());
        let fin = Arc::new(AtomicBool::new(false));
        let (c, f) = (cuentas.clone(), fin.clone());
        std::thread::spawn(move || {
            while !f.load(Ordering::SeqCst) {
                match l.accept() {
                    Ok((s, _)) => {
                        let (c, f, modo) = (c.clone(), f.clone(), modo.clone());
                        let _ = s.set_nonblocking(false);
                        std::thread::spawn(move || atender(s, destino, &modo, &c, &f));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Ok(Proxy { url: format!("http://127.0.0.1:{puerto}"), cuentas, fin })
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.fin.store(true, Ordering::SeqCst);
    }
}

fn atender(s: TcpStream, destino: u16, modo: &Modo, c: &Cuentas, fin: &AtomicBool) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(120)));
    let Ok(mut w) = s.try_clone() else { return };
    let mut r = BufReader::new(s);
    while !fin.load(Ordering::SeqCst) {
        let m = match http::leer(&mut r) {
            Ok(Some(m)) => m,
            _ => return,
        };
        let pedido: Value = serde_json::from_slice(&m.cuerpo).unwrap_or(Value::Null);
        let respuesta = match &pedido {
            Value::Array(v) => Value::Array(v.iter().map(|p| uno(p, destino, modo, c)).collect()),
            p => uno(p, destino, modo, c),
        };
        if http::responder(&mut w, respuesta.to_string().as_bytes()).is_err() {
            return;
        }
        if m.cabecera("connection").is_some_and(|v| v.eq_ignore_ascii_case("close")) {
            return;
        }
    }
}

/// Cambia el `from` de cada tx (un objeto con `hash` o `transactionHash`) de `de` por `a`, en todo lo
/// que contestó el anvil: bloques, una tx por su hash, Otterscan, recibos.
fn reescribir(v: &mut Value, de: &str, a: &str, c: &Cuentas) {
    match v {
        Value::Object(o) => {
            let es_tx = o.contains_key("hash") || o.contains_key("transactionHash");
            if es_tx && o.get("from").and_then(Value::as_str).is_some_and(|f| f.to_lowercase() == de) {
                o.insert("from".into(), json!(a));
                c.reescritas.fetch_add(1, Ordering::Relaxed);
            }
            o.values_mut().for_each(|x| reescribir(x, de, a, c));
        }
        Value::Array(x) => x.iter_mut().for_each(|x| reescribir(x, de, a, c)),
        _ => {}
    }
}

/// Un pedido JSON-RPC: pasado tal cual, o la mentira.
fn uno(p: &Value, destino: u16, modo: &Modo, c: &Cuentas) -> Value {
    c.pedidos.fetch_add(1, Ordering::Relaxed);
    let metodo = p["method"].as_str().unwrap_or_default();
    let cabeza = || http::rpc(destino, "eth_blockNumber", json!([])).ok().and_then(|v| crate::numero(&v)).unwrap_or(0);
    if let Some((de, a)) = &modo.reescribe {
        let mut r = http::post(destino, p).unwrap_or_else(|e| json!({ "jsonrpc": "2.0", "id": p["id"], "error": { "code": -32000, "message": e } }));
        if let Some(x) = r.get_mut("result") {
            reescribir(x, de, a, c);
        }
        return r;
    }
    let Some(cada) = modo.cada else {
        return http::post(destino, p).unwrap_or_else(|e| json!({ "jsonrpc": "2.0", "id": p["id"], "error": { "code": -32000, "message": e } }));
    };
    if matches!(metodo, "eth_getBalance" | "eth_getTransactionCount")
        && let Some(n) = crate::numero(&p["params"][1])
        && n + 1 >= cabeza()
        && azar().is_multiple_of(cada.max(1))
    {
        // La punta: el pedido "llega mientras se mina" el bloque siguiente (con lo que esperaba para
        // entrar) y se contesta con el estado de ese bloque.
        c.mentiras.fetch_add(1, Ordering::Relaxed);
        let estado = |b: u64| http::rpc(destino, metodo, json!([p["params"][0], format!("0x{b:x}")])).ok();
        let verdad = estado(n);
        let _ = http::rpc(destino, "evm_mine", json!([]));
        let ahora = cabeza();
        if ahora > n
            && let Some(m) = estado(ahora)
        {
            c.de_otro_bloque.fetch_add(1, Ordering::Relaxed);
            if verdad.as_ref().is_some_and(|v| *v != m) {
                c.distintas.fetch_add(1, Ordering::Relaxed);
            }
            return json!({ "jsonrpc": "2.0", "id": p["id"], "result": m });
        }
    }
    http::post(destino, p).unwrap_or_else(|e| json!({ "jsonrpc": "2.0", "id": p["id"], "error": { "code": -32000, "message": e } }))
}
