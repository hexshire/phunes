//! Lo que el motor le pide a donde corre: pedidos HTTP con tope, el reloj, dormir, dejar tareas corriendo
//! y lo guardado (un texto por llave). La app y el MCP ponen la suya (`nativo`) con `instalar`, una vez,
//! antes de usar el motor; las pruebas, el banco (`banco`).
//!
//! El motor es de un solo hilo: el estado vive en este hilo (`thread_local`) y las tareas se dejan
//! corriendo en él (un `LocalSet` de tokio). Por eso nada de acá pide `Send`: un hilo alcanza para una
//! persona y unas salas.
//!
//! Solo `traer` y lo guardado son obligatorios. `rpc` y `get_json` tienen su forma de siempre
//! (JSON-RPC y GET sobre `traer`); el banco de pruebas las cambia por contestaciones sin texto de por medio.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use serde_json::{Value, json};

/// Un futuro de este hilo.
pub type Futuro<T> = Pin<Box<dyn Future<Output = T>>>;

pub trait Plataforma {
    /// Un pedido HTTP con tope de `ms`: con `cuerpo`, un POST de JSON; sin él, un GET. Devuelve el estado
    /// HTTP y el texto. Si vence el tope, `Err(red::VENCIDO)`; sin conexión, el texto que sea.
    fn traer(&self, url: &str, cuerpo: Option<&str>, ms: u32) -> Futuro<Result<(u16, String), String>>;

    /// Milisegundos desde 1970.
    fn ahora_ms(&self) -> f64;

    /// Espera `ms` milisegundos (mientras tanto corren las otras tareas).
    fn dormir(&self, ms: u32) -> Futuro<()>;

    /// Deja corriendo una tarea en este hilo.
    fn lanzar(&self, tarea: Futuro<()>);

    /// Lo guardado bajo esa llave (`None`: nada).
    fn leer(&self, llave: &str) -> Result<Option<String>, String>;
    fn escribir(&self, llave: &str, texto: &str) -> Result<(), String>;
    fn quitar(&self, llave: &str) -> Result<(), String>;

    /// Un pedido JSON-RPC (`method` y `params`): el `result`, o el mensaje del `error`.
    fn rpc(&self, url: &str, metodo: &str, params: Value, ms: u32) -> Futuro<Result<Value, String>> {
        let cuerpo = json!({ "jsonrpc": "2.0", "id": 1, "method": metodo, "params": params }).to_string();
        let pedido = self.traer(url, Some(&cuerpo), ms);
        Box::pin(async move {
            let (estado, texto) = pedido.await?;
            let v: Value = serde_json::from_str(&texto).map_err(|_| format!("node did not answer JSON (HTTP {estado})"))?;
            if let Some(e) = v.get("error") {
                return Err(e.get("message").and_then(|m| m.as_str()).unwrap_or("node error").to_string());
            }
            Ok(v.get("result").cloned().unwrap_or(Value::Null))
        })
    }

    /// GET que devuelve JSON (el índice de respaldo, Blockscout).
    fn get_json(&self, url: &str, ms: u32) -> Futuro<Result<Value, String>> {
        let pedido = self.traer(url, None, ms);
        Box::pin(async move {
            let (estado, texto) = pedido.await?;
            if !(200..300).contains(&estado) {
                return Err(format!("index answered HTTP {estado}"));
            }
            serde_json::from_str(&texto).map_err(|_| "index did not answer JSON".to_string())
        })
    }
}

thread_local! {
    static ACTUAL: RefCell<Option<Rc<dyn Plataforma>>> = const { RefCell::new(None) };
}

/// Pone la plataforma de este hilo (reemplaza la que hubiera).
pub fn instalar(p: Rc<dyn Plataforma>) {
    ACTUAL.with(|a| *a.borrow_mut() = Some(p));
}

/// ¿Hay una plataforma puesta en este hilo?
pub fn instalada() -> bool {
    ACTUAL.with(|a| a.borrow().is_some())
}

/// La plataforma de este hilo. Sin ninguna puesta, el motor no puede hacer nada: es un error de quien
/// lo usa (salvo en las pruebas, donde queda el banco).
pub(crate) fn actual() -> Rc<dyn Plataforma> {
    if let Some(p) = ACTUAL.with(|a| a.borrow().clone()) {
        return p;
    }
    #[cfg(any(test, feature = "banco"))]
    {
        crate::banco::instalar();
        if let Some(p) = ACTUAL.with(|a| a.borrow().clone()) {
            return p;
        }
    }
    panic!("phunes-cliente: no platform installed (plataforma::instalar)")
}

/// La hora, aunque no haya plataforma: en nativo, la del sistema.
pub(crate) fn ahora_ms() -> f64 {
    if let Some(p) = ACTUAL.with(|a| a.borrow().clone()) {
        return p.ahora_ms();
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}
