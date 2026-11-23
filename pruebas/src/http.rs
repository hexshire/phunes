//! HTTP/1.1 lo justo para hablar JSON-RPC con un anvil en 127.0.0.1 (sin TLS) y para el nodo mentiroso
//! de `lectura` (`proxy`): un pedido POST con su cuerpo, y leer pedidos y respuestas con `Content-Length`
//! (o en trozos).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{Value, json};

/// Un mensaje HTTP leído (sin su primera línea): sus cabeceras (nombres en minúscula) y su cuerpo.
pub struct Mensaje {
    pub cabeceras: Vec<(String, String)>,
    pub cuerpo: Vec<u8>,
}

impl Mensaje {
    pub fn cabecera(&self, nombre: &str) -> Option<&str> {
        self.cabeceras.iter().find(|c| c.0 == nombre).map(|c| c.1.as_str())
    }
}

/// Lee un mensaje entero. `Ok(None)`: la conexión se cerró antes de empezar uno.
pub fn leer<R: BufRead>(r: &mut R) -> Result<Option<Mensaje>, String> {
    let mut primera = String::new();
    if r.read_line(&mut primera).map_err(|e| e.to_string())? == 0 {
        return Ok(None);
    }
    let mut cabeceras = vec![];
    loop {
        let mut l = String::new();
        if r.read_line(&mut l).map_err(|e| e.to_string())? == 0 {
            return Err("connection closed in the headers".into());
        }
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':') {
            cabeceras.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let m = Mensaje { cabeceras, cuerpo: vec![] };
    let cuerpo = if m.cabecera("transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked")) {
        let mut cuerpo = vec![];
        loop {
            let mut l = String::new();
            r.read_line(&mut l).map_err(|e| e.to_string())?;
            let n = usize::from_str_radix(l.trim().split(';').next().unwrap_or("0"), 16).map_err(|_| format!("bad chunk size: {l:?}"))?;
            let mut trozo = vec![0; n + 2];
            r.read_exact(&mut trozo).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            cuerpo.extend_from_slice(&trozo[..n]);
        }
        cuerpo
    } else {
        let n: usize = m.cabecera("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut cuerpo = vec![0; n];
        r.read_exact(&mut cuerpo).map_err(|e| e.to_string())?;
        cuerpo
    };
    Ok(Some(Mensaje { cuerpo, ..m }))
}

/// POST de un JSON a `http://127.0.0.1:<puerto>/`; el JSON que contesta.
pub fn post(puerto: u16, cuerpo: &Value) -> Result<Value, String> {
    let mut s = TcpStream::connect(("127.0.0.1", puerto)).map_err(|e| format!("node on {puerto}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
    let datos = cuerpo.to_string();
    let pedido = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1:{puerto}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{datos}", datos.len());
    s.write_all(pedido.as_bytes()).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let m = leer(&mut r)?.ok_or("node closed the connection")?;
    serde_json::from_slice(&m.cuerpo).map_err(|e| format!("node answered no JSON ({e}): {}", String::from_utf8_lossy(&m.cuerpo).chars().take(200).collect::<String>()))
}

/// Un pedido JSON-RPC; su `result` (o su `error`, como error).
pub fn rpc(puerto: u16, metodo: &str, params: Value) -> Result<Value, String> {
    let v = post(puerto, &json!({ "jsonrpc": "2.0", "id": 1, "method": metodo, "params": params }))?;
    if let Some(e) = v.get("error") {
        return Err(format!("{metodo}: {e}"));
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// Escribe una respuesta 200 con ese JSON (la conexión sigue abierta).
pub fn responder<W: Write>(w: &mut W, cuerpo: &[u8]) -> std::io::Result<()> {
    let cabecera = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", cuerpo.len());
    w.write_all(cabecera.as_bytes())?;
    w.write_all(cuerpo)?;
    w.flush()
}
