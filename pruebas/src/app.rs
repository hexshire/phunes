//! Una app de verdad sin ventana: el conductor (`phunes-app`, ejemplo `conductor`), siempre con su
//! `--dir` en la carpeta de la corrida. Se le manda una orden por renglón (JSON) y contesta una por
//! renglón; lo que cuenta va a `conductor_<rol>.log`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

use crate::corrida::{Corrida, R};

pub struct App {
    pub rol: String,
    pub dir: PathBuf,
    hijo: Child,
    entrada: ChildStdin,
    salida: Receiver<Value>,
}

/// Lo que se le pasa al conductor además de sus carpetas.
#[derive(Default, Clone)]
pub struct Opciones {
    /// El micrófono de mentira, cuántas veces más rápido que el reloj.
    pub microfono_x: Option<f64>,
    /// Archivos de invitación, como los que se pasan al abrir la app.
    pub archivos: Vec<PathBuf>,
}

impl App {
    /// Una app nueva (o la misma carpeta otra vez: `reabrir`) con el rol `rol`.
    pub fn nueva(c: &Corrida, rol: &str, o: Opciones) -> R<App> {
        let dir = c.dir.join(format!("app_{rol}"));
        App::en(c, rol, &dir, o)
    }

    pub fn en(c: &Corrida, rol: &str, dir: &Path, o: Opciones) -> R<App> {
        let archivos = c.carpeta(&format!("archivos_{rol}"));
        let log = std::fs::OpenOptions::new().create(true).append(true).open(c.dir.join(format!("conductor_{rol}.log"))).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&c.bin.conductor);
        cmd.arg("--dir").arg(dir).arg("--archivos").arg(&archivos).arg("--fotos").arg(c.dir.join("fotos"));
        if let Some(x) = o.microfono_x {
            cmd.args(["--microfono-x", &x.to_string()]);
        }
        cmd.args(&o.archivos);
        // Nada de afuera elige otra carpeta.
        cmd.env_remove("PHUNES_DIR").env_remove("PHUNES_FOTOS");
        let mut hijo = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(log).spawn().map_err(|e| format!("cannot start the conductor: {e}"))?;
        let entrada = hijo.stdin.take().ok_or("no stdin")?;
        let stdout = hijo.stdout.take().ok_or("no stdout")?;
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
        let mut app = App { rol: rol.to_string(), dir: dir.to_path_buf(), hijo, entrada, salida };
        let v = app.siguiente(180)?;
        if v["ok"] != "listo" {
            return Err(format!("{rol}: the conductor did not start: {v}"));
        }
        c.anotar(&format!("{rol}: app up (--dir {})", dir.display()));
        Ok(app)
    }

    fn siguiente(&mut self, segundos: u64) -> R<Value> {
        self.salida.recv_timeout(Duration::from_secs(segundos)).map_err(|_| format!("{}: the app did not answer in {segundos} s (see conductor_{}.log)", self.rol, self.rol))
    }

    /// Una orden (`{"op": …}`); lo que contesta, o su error.
    pub fn pedir(&mut self, orden: Value) -> R<Value> {
        let espera = orden["espera"].as_u64().unwrap_or(120);
        writeln!(self.entrada, "{orden}").and_then(|_| self.entrada.flush()).map_err(|e| format!("{}: the app is gone: {e}", self.rol))?;
        let v = self.siguiente(espera + 60)?;
        match v.get("error") {
            Some(e) => Err(format!("{}: {}: {}", self.rol, orden["op"].as_str().unwrap_or("?"), e.as_str().unwrap_or(&e.to_string()))),
            None => Ok(v.get("ok").cloned().unwrap_or(Value::Null)),
        }
    }

    /// `pedir` con el nombre de la orden y sus campos.
    pub fn op(&mut self, op: &str, campos: Value) -> R<Value> {
        let mut o = campos;
        if !o.is_object() {
            o = json!({});
        }
        o["op"] = json!(op);
        self.pedir(o)
    }

    /// Cierra la app (como quien la cierra: lo guardado queda).
    pub fn salir(mut self) -> R<()> {
        let _ = self.pedir(json!({ "op": "salir" }));
        for _ in 0..100 {
            if let Ok(Some(_)) = self.hijo.try_wait() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.hijo.kill();
        Ok(())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Ok(None) = self.hijo.try_wait() {
            let _ = writeln!(self.entrada, "{}", json!({ "op": "salir" }));
            let _ = self.entrada.flush();
            for _ in 0..60 {
                if let Ok(Some(_)) = self.hijo.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.hijo.kill();
            let _ = self.hijo.wait();
        }
    }
}
