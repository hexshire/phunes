//! `phunes-mcp` de verdad: sus comandos de terminal (siempre con `--dir` en la carpeta de la corrida, la
//! contraseña por la variable, nunca en los argumentos) y `serve`, con un cliente MCP chico (JSON-RPC 2.0,
//! un mensaje por renglón en stdin/stdout).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::corrida::{Corrida, R};

/// El comando, sin nada de afuera que lo cambie (`PHUNES_MCP_*` solo lo que se da en `con`).
fn comando(c: &Corrida, dir: &Path, con: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(&c.bin.mcp);
    for (k, _) in std::env::vars() {
        if k.starts_with("PHUNES_") {
            cmd.env_remove(k);
        }
    }
    for (k, v) in con {
        cmd.env(k, v);
    }
    let _ = dir;
    cmd
}

/// Un comando de terminal: `phunes-mcp <args…> --dir <dir>`.
pub fn cli(c: &Corrida, dir: &Path, args: &[&str], con: &[(&str, &str)]) -> R<Output> {
    let mut cmd = comando(c, dir, con);
    cmd.args(args).arg("--dir").arg(dir).stdin(Stdio::null());
    let o = cmd.output().map_err(|e| format!("cannot run phunes-mcp: {e}"))?;
    c.anotar(&format!(
        "phunes-mcp {} → {:?}\n  stdout: {}\n  stderr: {}",
        args.join(" "),
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).trim(),
        String::from_utf8_lossy(&o.stderr).trim()
    ));
    Ok(o)
}

pub fn salida(o: &Output) -> (i32, String, String) {
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// `phunes-mcp serve --dir <dir>` y su cliente.
pub struct Servidor {
    hijo: Child,
    entrada: Option<ChildStdin>,
    salida: Receiver<Value>,
    id: u64,
    pub err: Arc<Mutex<String>>,
}

impl Servidor {
    pub fn nuevo(c: &Corrida, dir: &Path, con: &[(&str, &str)]) -> R<Servidor> {
        let mut cmd = comando(c, dir, con);
        let mut hijo = cmd.arg("serve").arg("--dir").arg(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start phunes-mcp serve: {e}"))?;
        let entrada = hijo.stdin.take();
        let stdout = hijo.stdout.take().ok_or("no stdout")?;
        let mut stderr = hijo.stderr.take().ok_or("no stderr")?;
        let (envia, salida) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&l)
                    && envia.send(v).is_err()
                {
                    break;
                }
            }
        });
        let err = Arc::new(Mutex::new(String::new()));
        let e = err.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut b) {
                if n == 0 {
                    break;
                }
                if let Ok(mut s) = e.lock() {
                    s.push_str(&String::from_utf8_lossy(&b[..n]));
                }
            }
        });
        Ok(Servidor { hijo, entrada, salida, id: 0, err })
    }

    fn escribir(&mut self, v: &Value) -> R<()> {
        let e = self.entrada.as_mut().ok_or("stdin closed")?;
        writeln!(e, "{v}").and_then(|_| e.flush()).map_err(|e| format!("phunes-mcp is gone: {e}"))
    }

    /// Un pedido; su `result` (o su `error`).
    pub fn pedir(&mut self, metodo: &str, params: Value, segundos: u64) -> R<Value> {
        self.id += 1;
        let id = self.id;
        self.escribir(&json!({ "jsonrpc": "2.0", "id": id, "method": metodo, "params": params }))?;
        loop {
            let v = self.salida.recv_timeout(Duration::from_secs(segundos)).map_err(|_| format!("phunes-mcp did not answer {metodo} in {segundos} s; stderr: {}", self.err.lock().map(|s| s.clone()).unwrap_or_default()))?;
            if v["id"] != id {
                continue;
            }
            if let Some(e) = v.get("error") {
                return Err(format!("MCP {metodo}: {e}"));
            }
            return Ok(v["result"].clone());
        }
    }

    pub fn avisar(&mut self, metodo: &str) -> R<()> {
        self.escribir(&json!({ "jsonrpc": "2.0", "method": metodo }))
    }

    /// `tools/call`: el resultado de la herramienta (`content`, `isError`).
    pub fn llamar(&mut self, herramienta: &str, args: Value, segundos: u64) -> R<Value> {
        self.pedir("tools/call", json!({ "name": herramienta, "arguments": args }), segundos)
    }

    /// Cierra la entrada estándar y espera que termine: su código de salida.
    pub fn cerrar(&mut self) -> Option<i32> {
        self.entrada = None;
        for _ in 0..200 {
            if let Ok(Some(s)) = self.hijo.try_wait() {
                return s.code();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.hijo.kill();
        None
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        if let Ok(None) = self.hijo.try_wait() {
            let _ = self.hijo.kill();
            let _ = self.hijo.wait();
        }
    }
}

/// El JSON del primer contenido de texto de un resultado de herramienta (después del aviso, si lo hay).
pub fn json_de(r: &Value) -> Value {
    let t = r["content"][0]["text"].as_str().unwrap_or_default();
    // El texto puede empezar con el aviso de contenido ajeno en su propio renglón.
    let desde = t.find('{').unwrap_or(0);
    serde_json::from_str(&t[desde..]).unwrap_or(Value::Null)
}
