//! Banco de pruebas del motor: cadenas de mentira que guardan lo que se les manda, un oyente que anota
//! lo que le avisa el motor, un ejecutor para las tareas que el motor deja corriendo, un reloj de mentira
//! (`simulacro`: `dormir` lo adelanta y cede el turno) y lo guardado en memoria (`deposito`). Todo eso es
//! una `Plataforma` más (`instalar`): el motor no sabe que es de mentira.
//!
//! Está en las pruebas del motor y, con la función `banco`, en las de quien lo usa (la app, el MCP).

use std::cell::{Cell, RefCell, RefMut};
use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use phunes_nucleo::Wallet;
use serde_json::{Value, json};
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

use crate::cadena::{self, hex_dir, q};
use crate::modelo::{self, AudioLeido, Carga, Despacho, ImagenLeida, Modelo, Nuevo, Paso, Pedido, ahora};
use crate::motor::{self, Oyente, con};
use crate::plataforma::{Futuro, Plataforma};
use crate::{envio, vigia};

pub use simulacro::esperar;

/// Tiene nodo de fábrica y no tiene índice.
pub const ANVIL: u64 = 31337;
const NODO_ANVIL: &str = "http://127.0.0.1:8545";
/// No tiene nodo de fábrica.
pub const OTRA: u64 = 777;
/// Donde arranca el reloj de mentira (ms).
pub const T0: f64 = 1_700_000_000_000.0;
/// Saldo de sobra para mandar.
pub const MUCHO: u128 = 1_000_000_000_000_000_000;

type Tarea = Pin<Box<dyn Future<Output = ()>>>;
type Gancho = Box<dyn FnMut(u64, &str, &Value)>;

thread_local! {
    static TAREAS: RefCell<VecDeque<Tarea>> = const { RefCell::new(VecDeque::new()) };
    static MUNDO: RefCell<HashMap<u64, &'static RefCell<Cadena>>> = RefCell::new(HashMap::new());
    static GANCHO: RefCell<Option<Gancho>> = const { RefCell::new(None) };
}

// ───────────── la plataforma de mentira ─────────────

/// La plataforma del banco: el nodo y el reloj de `simulacro`, las tareas de `ronda` y lo guardado de `deposito`.
pub struct Banco;

/// Pone el banco como la plataforma de este hilo.
pub fn instalar() {
    crate::plataforma::instalar(Rc::new(Banco));
}

impl Plataforma for Banco {
    fn traer(&self, url: &str, cuerpo: Option<&str>, _ms: u32) -> Futuro<Result<(u16, String), String>> {
        let r = match cuerpo.and_then(|c| serde_json::from_str::<Value>(c).ok()) {
            Some(v) => {
                let metodo = v["method"].as_str().unwrap_or_default().to_string();
                match simulacro::pedir(url, &metodo, &v["params"]) {
                    Ok(r) => Ok((200, json!({ "jsonrpc": "2.0", "id": 1, "result": r }).to_string())),
                    Err(e) => Ok((200, json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": e } }).to_string())),
                }
            }
            None => simulacro::pedir(url, "GET", &Value::Null).map(|v| (200, v.as_str().map_or_else(|| v.to_string(), str::to_string))),
        };
        Box::pin(std::future::ready(r))
    }

    fn rpc(&self, url: &str, metodo: &str, params: Value, _ms: u32) -> Futuro<Result<Value, String>> {
        Box::pin(std::future::ready(simulacro::pedir(url, metodo, &params)))
    }

    fn get_json(&self, url: &str, _ms: u32) -> Futuro<Result<Value, String>> {
        Box::pin(std::future::ready(simulacro::pedir(url, "GET", &Value::Null)))
    }

    fn ahora_ms(&self) -> f64 {
        simulacro::reloj().unwrap_or_else(|| {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
        })
    }

    fn dormir(&self, ms: u32) -> Futuro<()> {
        Box::pin(async move {
            // Como un reloj de verdad: mientras una tarea duerme, corren las otras.
            simulacro::adelantar(f64::from(ms));
            simulacro::ceder().await;
        })
    }

    fn lanzar(&self, tarea: Futuro<()>) {
        encolar_tarea(tarea);
    }

    fn leer(&self, llave: &str) -> Result<Option<String>, String> {
        deposito::leer(llave)
    }

    fn escribir(&self, llave: &str, texto: &str) -> Result<(), String> {
        deposito::escribir(llave, texto)
    }

    fn quitar(&self, llave: &str) -> Result<(), String> {
        deposito::quitar(llave)
    }
}

/// Un nodo y un reloj de mentira para las pruebas.
pub mod simulacro {
    use std::cell::{Cell, RefCell};

    use serde_json::Value;

    type Nodo = Box<dyn FnMut(&str, &str, &Value) -> Result<Value, String>>;

    thread_local! {
        static NODO: RefCell<Option<Nodo>> = const { RefCell::new(None) };
        static RELOJ: Cell<Option<f64>> = const { Cell::new(None) };
    }

    /// Con `Some(ms)`, `red::ahora_ms` devuelve eso en este hilo y `red::dormir` lo adelanta en vez de esperar.
    pub fn poner_reloj(ms: Option<f64>) {
        super::instalar();
        RELOJ.with(|r| r.set(ms));
    }

    pub fn reloj() -> Option<f64> {
        RELOJ.with(Cell::get)
    }

    /// Pasa el tiempo en el reloj de mentira (lo que tarda un pedido, por ejemplo).
    pub fn adelantar(ms: f64) {
        RELOJ.with(|r| r.set(r.get().map(|t| t + ms)));
    }

    /// `f(url, método, parámetros)`. Para los GET el método es `"GET"`.
    pub fn poner(f: impl FnMut(&str, &str, &Value) -> Result<Value, String> + 'static) {
        super::instalar();
        NODO.with(|n| *n.borrow_mut() = Some(Box::new(f)));
    }

    pub fn activo() -> bool {
        NODO.with(|n| n.borrow().is_some())
    }

    pub fn pedir(url: &str, metodo: &str, params: &Value) -> Result<Value, String> {
        NODO.with(|n| match n.borrow_mut().as_mut() {
            Some(f) => f(url, metodo, params),
            None => Err("no node".into()),
        })
    }

    /// Devuelve el control una vez (el que duerme deja pasar a los demás).
    pub async fn ceder() {
        let mut cedio = false;
        std::future::poll_fn(|cx| {
            if std::mem::replace(&mut cedio, true) {
                return std::task::Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        })
        .await
    }

    /// Saca el nodo de mentira.
    pub fn quitar() {
        NODO.with(|n| *n.borrow_mut() = None);
    }

    /// Corre un futuro que no espera nada de afuera (el nodo de mentira contesta en el acto).
    pub fn esperar<F: Future>(f: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        let mut f = std::pin::pin!(f);
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..1_000_000 {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
        }
        panic!("el futuro no termina");
    }
}

/// Lo guardado, en un mapa en memoria con un tope de tamaño.
pub mod deposito {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    type R<T> = Result<T, String>;

    thread_local! {
        pub static MEMORIA: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
        /// Cuántos caracteres entran en total.
        pub static TOPE: Cell<usize> = const { Cell::new(usize::MAX) };
        /// Una llave en la que no se puede escribir.
        pub static VEDADA: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    pub fn leer(llave: &str) -> R<Option<String>> {
        Ok(MEMORIA.with(|m| m.borrow().get(llave).cloned()))
    }

    pub fn escribir(llave: &str, texto: &str) -> R<()> {
        MEMORIA.with(|m| {
            let mut m = m.borrow_mut();
            let otros: usize = m.iter().filter(|(k, _)| k.as_str() != llave).map(|(_, v)| v.len()).sum();
            if otros.saturating_add(texto.len()) > TOPE.get() || VEDADA.get() == Some(llave) {
                return Err("cannot save (storage full?)".to_string());
            }
            m.insert(llave.to_string(), texto.to_string());
            Ok(())
        })
    }

    pub fn quitar(llave: &str) -> R<()> {
        MEMORIA.with(|m| m.borrow_mut().remove(llave));
        Ok(())
    }
}

// ───────────── el oyente ─────────────

/// Un oyente que anota todo lo que le avisa el motor.
#[derive(Default)]
pub struct Registro {
    pub toques: Cell<u32>,
    pub latidos: Cell<u32>,
    pub avisos: RefCell<Vec<(String, bool)>>,
    pub nuevos: RefCell<Vec<(u64, Vec<Nuevo>)>>,
    pub audios: RefCell<Vec<(u64, Vec<AudioLeido>)>>,
    pub imagenes: RefCell<Vec<(u64, Vec<ImagenLeida>)>>,
    pub zumbidos: RefCell<Vec<(u64, Vec<[u8; 20]>)>>,
}

impl Oyente for Registro {
    fn tocar(&self) {
        // Como la pantalla: al redibujar lee el modelo. Si el motor avisara desde adentro de un `con`, acá revienta.
        con(|_| ());
        self.toques.set(self.toques.get() + 1);
    }

    fn latir(&self) {
        con(|_| ());
        self.latidos.set(self.latidos.get() + 1);
    }

    fn avisar(&self, texto: &str, error: bool) {
        con(|_| ());
        self.avisos.borrow_mut().push((texto.to_string(), error));
    }

    fn nuevos(&self, sala: u64, mensajes: &[Nuevo]) {
        con(|_| ());
        self.nuevos.borrow_mut().push((sala, mensajes.to_vec()));
    }

    fn audios(&self, sala: u64, notas: Vec<AudioLeido>) {
        con(|_| ());
        self.audios.borrow_mut().push((sala, notas));
    }

    fn imagenes(&self, sala: u64, fotos: Vec<ImagenLeida>) {
        con(|_| ());
        self.imagenes.borrow_mut().push((sala, fotos));
    }

    fn zumbidos(&self, sala: u64, de: &[[u8; 20]]) {
        con(|_| ());
        self.zumbidos.borrow_mut().push((sala, de.to_vec()));
    }
}

// ───────────── las tareas ─────────────

pub fn encolar_tarea(t: Tarea) {
    TAREAS.with(|q| q.borrow_mut().push_back(t));
}

/// Cuántas tareas siguen corriendo.
pub fn tareas() -> usize {
    TAREAS.with(|q| q.borrow().len())
}

/// Como cerrar la app: las tareas que corrían se pierden.
pub fn soltar_tareas() {
    TAREAS.with(|q| q.borrow_mut().clear());
}

/// Le da un turno a cada tarea.
pub fn ronda() {
    let tanda: Vec<Tarea> = TAREAS.with(|q| q.borrow_mut().drain(..).collect());
    let mut cx = Context::from_waker(Waker::noop());
    let mut siguen = VecDeque::new();
    for mut t in tanda {
        if t.as_mut().poll(&mut cx).is_pending() {
            siguen.push_back(t);
        }
    }
    // Las que nacieron en esta ronda van después de las que ya estaban.
    TAREAS.with(|q| {
        siguen.extend(q.borrow_mut().drain(..));
        *q.borrow_mut() = siguen;
    });
}

pub fn rondas(n: usize) {
    for _ in 0..n {
        ronda();
    }
}

/// Da turnos hasta que se cumpla `listo`.
pub fn hasta(listo: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if listo() {
            return;
        }
        ronda();
    }
    panic!("no pasó lo que se esperaba");
}

/// Corre un futuro hasta el final, dándoles turnos a las tareas mientras espera.
pub fn correr<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..10_000 {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        ronda();
    }
    panic!("el futuro no termina");
}

// ───────────── las cadenas de mentira ─────────────

#[derive(Clone)]
pub struct TxFalsa {
    /// `None` = todavía sin minar.
    pub bloque: Option<u64>,
    pub indice: u64,
    pub de: [u8; 20],
    pub para: [u8; 20],
    pub datos: Vec<u8>,
    pub hash: String,
    pub revirtio: bool,
    /// La tx firmada, como viajó: de acá salen los campos (y la firma) que da el nodo.
    pub crudo: Vec<u8>,
}

impl TxFalsa {
    /// Una tx de verdad de la wallet de `clave` (1 wei a `para`, con esos datos), sin minar.
    pub fn firmada(clave: &[u8; 32], chain_id: u64, nonce: u64, para: [u8; 20], datos: Vec<u8>) -> TxFalsa {
        let tx = crate::tx::Tx { chain_id, nonce, prioridad: 1_000_000, max_fee: 2_000_000_000, gas: 100_000, to: para, valor: 1, datos: datos.clone() };
        let crudo = tx.firmar(clave).expect("clave de prueba");
        let de = Wallet::desde_clave(clave).expect("clave de prueba").direccion;
        TxFalsa { bloque: None, indice: 0, de, para, datos, hash: format!("0x{}", hex::encode(Keccak256::digest(&crudo))), revirtio: false, crudo }
    }
}

/// Los campos de una tx tipo 2 como los da un nodo (anvil, geth), a partir de la tx firmada.
pub fn json_1559(crudo: &[u8]) -> Value {
    let (items, resto) = rlp_lista(&crudo[1..]).unwrap();
    assert!(crudo[0] == 2 && resto.is_empty() && items.len() == 12);
    let q = |b: &[u8]| format!("0x{}", if b.is_empty() { "0".into() } else { hex::encode(b).trim_start_matches('0').to_string() });
    let h = |b: &[u8]| format!("0x{}", hex::encode(b));
    json!({
        "type": "0x2", "chainId": q(&items[0]), "nonce": q(&items[1]), "maxPriorityFeePerGas": q(&items[2]),
        "maxFeePerGas": q(&items[3]), "gas": q(&items[4]), "to": h(&items[5]), "value": q(&items[6]),
        "input": h(&items[7]), "accessList": [], "yParity": q(&items[9]), "v": q(&items[9]),
        "r": q(&items[10]), "s": q(&items[11]), "hash": h(&Keccak256::digest(crudo)),
    })
}

/// Una lista RLP de cadenas (la de acceso, vacía, sale como cadena vacía): (items, lo que sobra).
fn rlp_lista(b: &[u8]) -> Option<(Vec<Vec<u8>>, &[u8])> {
    let largo = |b: &[u8], corto: u8, largo_: u8| -> Option<(usize, usize)> {
        let p = *b.first()?;
        if p <= largo_ {
            Some((1, usize::from(p - corto)))
        } else {
            let n = usize::from(p - largo_);
            Some((1 + n, b.get(1..1 + n)?.iter().fold(0usize, |a, x| a * 256 + usize::from(*x))))
        }
    };
    let (cab, n) = largo(b, 0xc0, 0xf7)?;
    let (mut cuerpo, resto) = (b.get(cab..cab + n)?, &b[cab + n..]);
    let mut items = vec![];
    while let Some(&p) = cuerpo.first() {
        let (cab, n) = match p {
            0..=0x7f => (0, 1),
            0x80..=0xbf => largo(cuerpo, 0x80, 0xb7)?,
            _ => largo(cuerpo, 0xc0, 0xf7)?,
        };
        items.push(if p >= 0xc0 { vec![] } else { cuerpo.get(cab..cab + n)?.to_vec() });
        cuerpo = &cuerpo[cab + n..];
    }
    Some((items, resto))
}


/// Una cadena con su único nodo (de archivo: sabe el saldo en cualquier bloque).
#[derive(Default)]
pub struct Cadena {
    pub id: u64,
    pub cabeza: u64,
    pub txs: Vec<TxFalsa>,
    /// El saldo de las wallets (las demás direcciones tienen 1 wei por tx recibida).
    pub saldos: HashMap<[u8; 20], u128>,
    pub con_codigo: HashSet<[u8; 20]>,
    /// Lo que tarda cada pedido (ms del reloj de mentira).
    pub demora: f64,
    /// El nodo no contesta nada: todo pedido da este error.
    pub caida: Option<String>,
    /// Método → error.
    pub fallas: HashMap<String, String>,
    /// Direcciones cuyo saldo el nodo no sabe decir.
    pub sin_saldo: HashSet<[u8; 20]>,
    /// Lo que contesta `eth_chainId`, si miente.
    pub dice_ser: Option<u64>,
    /// Lo que se mande de ahora en más revierte.
    pub revierte: bool,
    /// Como anvil mientras mina: "el saldo en la cabeza" sale con el estado del bloque siguiente.
    pub adelanta: bool,
    /// El nodo miente sobre quién mandó estas tx (hash → el `from` que dice).
    pub falsos: HashMap<String, [u8; 20]>,
    pub pedidos: Vec<(String, Value)>,
    estimado: Option<Value>,
}

fn dir(v: &Value) -> [u8; 20] {
    cadena::parsear_dir(v.as_str().unwrap_or_default()).unwrap_or_default()
}

fn hex_datos(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap_or_default().trim_start_matches("0x")).unwrap_or_default()
}

impl Cadena {
    /// El bloque de un parámetro: un número, o la cabeza (`latest`, `pending`).
    fn bloque(&self, v: &Value) -> u64 {
        v.as_str().and_then(|s| u64::from_str_radix(s.strip_prefix("0x")?, 16).ok()).unwrap_or(self.cabeza)
    }

    fn json(&self, t: &TxFalsa) -> Value {
        let mut v = json_1559(&t.crudo);
        // Lo que dice el nodo: si una prueba le cambió los datos, miente (la firma es de los de antes).
        v["input"] = json!(format!("0x{}", hex::encode(&t.datos)));
        v["from"] = json!(hex_dir(self.falsos.get(&t.hash).unwrap_or(&t.de)));
        v["transactionIndex"] = json!(q(t.indice));
        v["blockNumber"] = json!(t.bloque.map(q));
        v
    }

    fn por_hash(&self, v: &Value) -> Option<&TxFalsa> {
        let hash = v.as_str()?;
        self.txs.iter().find(|t| t.hash.eq_ignore_ascii_case(hash))
    }

    fn contestar(&mut self, metodo: &str, p: &Value) -> Result<Value, String> {
        self.pedidos.push((metodo.to_string(), p.clone()));
        simulacro::adelantar(self.demora);
        if let Some(e) = self.caida.clone().or_else(|| self.fallas.get(metodo).cloned()) {
            return Err(e);
        }
        match metodo {
            "eth_chainId" => Ok(json!(q(self.dice_ser.unwrap_or(self.id)))),
            "eth_blockNumber" => Ok(json!(q(self.cabeza))),
            "eth_getCode" => Ok(json!(if self.con_codigo.contains(&dir(&p[0])) { "0x6000" } else { "0x" })),
            "eth_maxPriorityFeePerGas" => Ok(json!("0xf4240")),
            "eth_getBalance" => {
                let (a, b) = (dir(&p[0]), self.bloque(&p[1]));
                if b > self.cabeza || self.sin_saldo.contains(&a) {
                    return Err("header not found".into());
                }
                let b = if self.adelanta && b == self.cabeza { b + 1 } else { b };
                // Una tx que revirtió no dejó su wei.
                let llegadas = self.txs.iter().filter(|t| t.para == a && !t.revirtio && t.bloque.is_some_and(|x| x <= b)).count() as u128;
                Ok(json!(format!("0x{:x}", self.saldos.get(&a).copied().unwrap_or(llegadas))))
            }
            "eth_getTransactionCount" => {
                let (a, b) = (dir(&p[0]), self.bloque(&p[1]));
                let pendientes = p[1].as_str() == Some("pending");
                Ok(json!(q(self.txs.iter().filter(|t| t.de == a && t.bloque.map_or(pendientes, |x| x <= b)).count() as u64)))
            }
            "eth_getBlockByNumber" if p[0].as_str() == Some("latest") => {
                Ok(json!({ "number": q(self.cabeza), "baseFeePerGas": "0x3b9aca00", "transactions": [] }))
            }
            "eth_getBlockByNumber" => {
                let b = self.bloque(&p[0]);
                if b > self.cabeza {
                    return Ok(Value::Null);
                }
                let mut txs: Vec<&TxFalsa> = self.txs.iter().filter(|t| t.bloque == Some(b)).collect();
                txs.sort_by_key(|t| t.indice);
                let txs: Vec<Value> = txs.into_iter().map(|t| self.json(t)).collect();
                Ok(json!({ "number": q(b), "timestamp": q(1_700_000_000 + b), "transactions": txs }))
            }
            "eth_estimateGas" => {
                if self.saldos.get(&dir(&p[0]["from"])).copied().unwrap_or(0) == 0 {
                    return Err("insufficient funds for transfer".into());
                }
                self.estimado = Some(p[0].clone());
                Ok(json!("0x6d88"))
            }
            "eth_sendRawTransaction" => {
                // Lo que se manda es lo último que se estimó (así no hace falta decodificar la tx).
                let e = self.estimado.take().ok_or("nothing was estimated")?;
                let crudo = hex_datos(&p[0]);
                let hash = format!("0x{}", hex::encode(Keccak256::digest(&crudo)));
                let tx = TxFalsa { bloque: None, indice: 0, de: dir(&e["from"]), para: dir(&e["to"]), datos: hex_datos(&e["data"]), hash: hash.clone(), revirtio: self.revierte, crudo };
                self.txs.push(tx);
                Ok(json!(hash))
            }
            "eth_getTransactionByHash" => Ok(self.por_hash(&p[0]).map_or(Value::Null, |t| self.json(t))),
            "eth_getTransactionReceipt" => Ok(match self.por_hash(&p[0]) {
                Some(TxFalsa { bloque: Some(b), revirtio, .. }) => json!({ "blockNumber": q(*b), "status": if *revirtio { "0x0" } else { "0x1" } }),
                _ => Value::Null,
            }),
            _ => Err("method not found".into()),
        }
    }
}

/// La cadena de mentira con ese id (se crea vacía la primera vez). No guardarla en una variable: se
/// presta mientras dure la expresión, y el motor la necesita para cada pedido.
pub fn cadena(id: u64) -> RefMut<'static, Cadena> {
    let c: &'static RefCell<Cadena> =
        MUNDO.with(|m| *m.borrow_mut().entry(id).or_insert_with(|| Box::leak(Box::new(RefCell::new(Cadena { id, ..Default::default() })))));
    c.borrow_mut()
}

fn cadena_de(url: &str) -> Option<u64> {
    if url == NODO_ANVIL {
        return Some(ANVIL);
    }
    url.strip_prefix("https://nodo/")?.split('/').next()?.parse().ok()
}

fn atender(url: &str, metodo: &str, p: &Value) -> Result<Value, String> {
    if metodo == "GET" {
        // Ningún índice contesta en el banco.
        return Err("index answered HTTP 404".into());
    }
    let id = cadena_de(url).ok_or("no connection")?;
    // El gancho corre antes de contestar, con la cadena sin prestar: puede tocar el mundo y el modelo.
    if let Some(mut g) = GANCHO.with(|g| g.borrow_mut().take()) {
        g(id, metodo, p);
        GANCHO.with(|x| {
            x.borrow_mut().get_or_insert(g);
        });
    }
    cadena(id).contestar(metodo, p)
}

/// `f(cadena, método, parámetros)` corre antes de cada pedido a un nodo: para hacer algo "mientras
/// la pasada espera al nodo".
pub fn antes(f: impl FnMut(u64, &str, &Value) + 'static) {
    GANCHO.with(|g| *g.borrow_mut() = Some(Box::new(f)));
}

pub fn sin_gancho() {
    GANCHO.with(|g| *g.borrow_mut() = None);
}

/// Pasa un bloque: entra lo que estaba pendiente.
pub fn minar(id: u64) -> u64 {
    let mut c = cadena(id);
    c.cabeza += 1;
    let b = c.cabeza;
    let mut indice = c.txs.iter().filter(|t| t.bloque == Some(b)).count() as u64;
    for t in c.txs.iter_mut().filter(|t| t.bloque.is_none()) {
        t.bloque = Some(b);
        t.indice = indice;
        indice += 1;
    }
    b
}

/// Pasan `n` bloques vacíos (lo pendiente sigue pendiente).
pub fn avanzar(id: u64, n: u64) {
    cadena(id).cabeza += n;
}

/// Un marco de otra persona, minado en un bloque nuevo. Devuelve su hash.
pub fn llega(id: u64, d: &Despacho) -> String {
    let mut c = cadena(id);
    c.cabeza += 1;
    let nonce = c.txs.iter().filter(|t| t.de == d.de).count() as u64;
    let tx = TxFalsa { bloque: Some(c.cabeza), ..TxFalsa::firmada(&d.clave, d.chain_id, nonce, d.para, d.datos.clone()) };
    let hash = tx.hash.clone();
    c.txs.push(tx);
    hash
}

/// Un texto propio en esa sala, ya minado y confirmado por la lectura. Devuelve su hash.
pub fn confirmar_texto(id: u64, texto: &str) -> String {
    let c = con(|m| m.ver(id).unwrap().vivo().unwrap().lugar.chain_id);
    motor::enviar_texto(id, texto).unwrap();
    rondas(2);
    minar(c);
    rondas(2);
    esperar(vigia::pasada(c));
    let e = con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.texto == texto).cloned()).unwrap();
    assert_eq!(e.estado, modelo::Estado::Confirmado);
    e.tx.unwrap()
}

// ───────────── el montaje ─────────────

pub fn billetera(b: u8) -> (Wallet, Option<Zeroizing<String>>) {
    (Wallet::desde_clave(&[b; 32]).unwrap(), None)
}

/// Deja todo como recién abierto: modelo vacío, sin tareas ni colas, reloj de mentira en `T0`, nodos
/// de mentira y un oyente nuevo.
pub fn limpiar() -> Rc<Registro> {
    motor::reiniciar();
    vigia::reiniciar();
    envio::reiniciar();
    soltar_tareas();
    sin_gancho();
    MUNDO.with(|m| m.borrow_mut().clear());
    deposito::MEMORIA.with(|m| m.borrow_mut().clear());
    deposito::TOPE.set(usize::MAX);
    deposito::VEDADA.set(None);
    instalar();
    simulacro::poner_reloj(Some(T0));
    simulacro::poner(atender);
    let registro = Rc::new(Registro::default());
    motor::escuchar(registro.clone());
    registro
}

/// Al terminar una prueba: nada de mentira queda puesto en este hilo.
pub fn cerrar() {
    limpiar();
    motor::reiniciar();
    simulacro::quitar();
    simulacro::poner_reloj(None);
}

/// Le pone a la app un nodo propio para esa cadena (el de mentira).
pub fn nodo(id: u64) {
    con(|m| m.almacen.nodos.insert(id, format!("https://nodo/{id}")));
}

/// Todo limpio y una sala creada acá (wallet 7, con saldo) en esa cadena, que va por el bloque 100.
pub fn con_sala(id_cadena: u64) -> (Rc<Registro>, u64) {
    let registro = limpiar();
    if id_cadena != ANVIL {
        nodo(id_cadena);
    }
    let wallet = billetera(7);
    cadena(id_cadena).cabeza = 100;
    cadena(id_cadena).saldos.insert(wallet.0.direccion, MUCHO);
    let id = con(|m| m.crear_sala("sala", id_cadena, 100, wallet)).unwrap();
    (registro, id)
}

/// Otra persona en la misma sala: un modelo aparte, que sella marcos y los deja en la cadena.
pub struct Otro {
    pub m: Modelo,
    pub id: u64,
}

impl Otro {
    /// Quien creó la sala (wallet 9) en esa cadena, desde el bloque 100.
    pub fn creador(id_cadena: u64) -> Otro {
        let mut m = Modelo::default();
        if id_cadena != ANVIL {
            m.almacen.nodos.insert(id_cadena, format!("https://nodo/{id_cadena}"));
        }
        let id = m.crear_sala("sala", id_cadena, 100, billetera(9)).unwrap();
        Otro { m, id }
    }

    /// Como `creador`, con un canal: solo la wallet 9 escribe.
    pub fn creador_de_canal(id_cadena: u64) -> Otro {
        let mut m = Modelo::default();
        if id_cadena != ANVIL {
            m.almacen.nodos.insert(id_cadena, format!("https://nodo/{id_cadena}"));
        }
        let id = m.crear_canal("canal", id_cadena, 100, billetera(9)).unwrap();
        Otro { m, id }
    }

    /// Una charla de a dos suya (wallet 9) con `con`, en esa cadena: empieza esperando la clave de `con`.
    pub fn directo(id_cadena: u64, con: &[u8; 20]) -> Otro {
        let mut m = Modelo::default();
        if id_cadena != ANVIL {
            m.almacen.nodos.insert(id_cadena, format!("https://nodo/{id_cadena}"));
        }
        let id = m.crear_directo("de a dos", id_cadena, billetera(9), con).unwrap();
        Otro { m, id }
    }

    /// En su charla de a dos, saluda o, si la otra wallet saludó primero, responde: una tx a la dirección
    /// de la charla, minada. Devuelve el hash.
    pub fn saluda(&mut self) -> String {
        self.lee();
        let envio = self.m.preparar_saludo(self.id).unwrap();
        let d = self.m.sellar_envio(&envio, None, ahora()).unwrap();
        let tx = llega(d.chain_id, &d);
        self.m.enviado(&envio, &tx, ahora());
        tx
    }

    /// Sella ese envío con lo que ya leyó (sin leer la cadena otra vez) y devuelve lo que saldría.
    pub fn sella(&mut self, envio: &modelo::Envio) -> Despacho {
        self.m.sellar_envio(envio, None, ahora()).unwrap()
    }

    pub fn invitacion(&self) -> String {
        self.m.ver(self.id).unwrap().recorrido.invitacion().unwrap().to_string()
    }

    /// En su canal, los autores pasan a ser estos: sella el cambio y lo deja minado. Devuelve el hash.
    pub fn autores(&mut self, autores: &[[u8; 20]]) -> String {
        self.lee();
        let envio = self.m.preparar_autores(self.id, autores, ahora()).unwrap();
        let d = self.m.sellar_envio(&envio, None, ahora()).unwrap();
        llega(d.chain_id, &d)
    }

    /// Una pasada suya sobre la cadena del tramo que lee (control y contenido), contra el nodo de mentira.
    pub fn lee(&mut self) -> Paso {
        let c = self.m.ver(self.id).unwrap().tramo().unwrap().lugar.chain_id;
        let (cabeza, t, l) = (cadena(c).cabeza, ahora(), self.m.lector(c).unwrap());
        let revisar = |m: &Modelo, p: &Pedido| {
            let filtro = m.filtro(self.id, p);
            let detecta = |de: &[u8; 20], datos: &[u8]| filtro.deja(de, datos);
            esperar(cadena::revisar(&l, None, &p.lectura(), cabeza, f64::MAX, &detecta))
        };
        self.m.red_arriba(c, cabeza, t);
        match self.m.pedido_control(self.id, cabeza) {
            Some(p) => {
                let r = revisar(&self.m, &p);
                self.m.aplicar_control(self.id, &p, r, cabeza, t);
            }
            None => {
                self.m.marcar_al_dia(self.id, cabeza, t);
            }
        }
        match self.m.pedido_contenido(self.id, cabeza).filter(|p| p.cadena == c) {
            Some(p) => {
                let r = revisar(&self.m, &p);
                self.m.aplicar_contenido(self.id, &p, r, cabeza, t)
            }
            None => Paso::default(),
        }
    }

    /// Sella y deja minado un marco suyo (`adjunto` = los bytes de su nota de voz o de su imagen). Devuelve el hash.
    pub fn manda(&mut self, carga: Carga, adjunto: Option<&[u8]>) -> String {
        self.lee();
        let envio = self.m.preparar_envio(self.id, carga, adjunto).unwrap();
        let d = self.m.sellar_envio(&envio, adjunto, ahora()).unwrap();
        llega(d.chain_id, &d)
    }

    pub fn dice(&mut self, texto: &str) -> String {
        self.manda(Carga::Texto(texto.into()), None)
    }

    /// Marca como leído hasta el mensaje de esa tx (un acuse) y lo deja minado. Devuelve el hash.
    pub fn lee_hasta(&mut self, tx: &str) -> String {
        self.lee();
        let envio = self.m.preparar_acuse(self.id, tx).unwrap();
        let d = self.m.sellar_envio(&envio, None, ahora()).unwrap();
        llega(d.chain_id, &d)
    }
}

/// Como `con_sala_de_otro`, con un canal suyo: acá se entró a leer (wallet 1, con saldo).
pub fn con_canal_de_otro(id_cadena: u64) -> (Rc<Registro>, u64, Otro) {
    let registro = limpiar();
    if id_cadena != ANVIL {
        nodo(id_cadena);
    }
    let otro = Otro::creador_de_canal(id_cadena);
    let wallet = billetera(1);
    cadena(id_cadena).cabeza = 100;
    cadena(id_cadena).saldos.insert(wallet.0.direccion, MUCHO);
    let recorrido = modelo::leer_invitacion(&otro.invitacion()).unwrap();
    let id = con(|m| m.agregar("canal", recorrido, wallet)).unwrap();
    (registro, id, otro)
}

/// Todo limpio y una sala que creó otro: acá se entró con su invitación (wallet 1, "bea", con saldo).
pub fn con_sala_ajena(id_cadena: u64) -> (Rc<Registro>, u64) {
    let (registro, id, _) = con_sala_de_otro(id_cadena);
    (registro, id)
}

pub fn con_sala_de_otro(id_cadena: u64) -> (Rc<Registro>, u64, Otro) {
    let registro = limpiar();
    if id_cadena != ANVIL {
        nodo(id_cadena);
    }
    let otro = Otro::creador(id_cadena);
    let wallet = billetera(1);
    cadena(id_cadena).cabeza = 100;
    cadena(id_cadena).saldos.insert(wallet.0.direccion, MUCHO);
    let recorrido = modelo::leer_invitacion(&otro.invitacion()).unwrap();
    let id = con(|m| m.agregar("sala", recorrido, wallet)).unwrap();
    (registro, id, otro)
}
