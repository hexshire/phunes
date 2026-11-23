//! Lo de cada suite: su carpeta (se borra si pasa, queda si falla), la cuenta de lo comprobado, su
//! registro, los binarios y los puertos libres (cada suite los suyos: pueden correr a la vez).

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub type R<T> = Result<T, String>;

/// Los binarios que se prueban.
#[derive(Clone)]
pub struct Binarios {
    /// La app sin ventana (`phunes-app`, ejemplo `conductor`).
    pub conductor: PathBuf,
    pub mcp: PathBuf,
}

pub struct Corrida {
    pub nombre: &'static str,
    pub dir: PathBuf,
    pub bin: Binarios,
    pub ver: bool,
    checks: AtomicUsize,
    log: Mutex<File>,
    pub empezo: Instant,
}

impl Corrida {
    pub fn nueva(nombre: &'static str, base: &Path, bin: Binarios, ver: bool) -> R<Corrida> {
        let sello = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let dir = base.join(format!("{nombre}-{sello}-{}", azar() % 10_000));
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let log = File::create(dir.join("log.txt")).map_err(|e| e.to_string())?;
        Ok(Corrida { nombre, dir, bin, ver, checks: AtomicUsize::new(0), log: Mutex::new(log), empezo: Instant::now() })
    }

    /// Una carpeta adentro de la de la corrida (la crea).
    pub fn carpeta(&self, nombre: &str) -> PathBuf {
        let d = self.dir.join(nombre);
        let _ = std::fs::create_dir_all(&d);
        d
    }

    /// Anota algo en el registro (y en pantalla con `-v`).
    pub fn anotar(&self, t: &str) {
        let linea = format!("[{:>6.1}s] {t}", self.empezo.elapsed().as_secs_f64());
        if let Ok(mut f) = self.log.lock() {
            let _ = writeln!(f, "{linea}");
        }
        if self.ver {
            println!("{}: {linea}", self.nombre);
        }
    }

    /// Algo comprobado.
    pub fn ok(&self, que: impl AsRef<str>) {
        self.checks.fetch_add(1, Ordering::SeqCst);
        self.anotar(&format!("ok   {}", que.as_ref()));
    }

    /// Que se cumpla; si no, el error de la suite.
    pub fn exigir(&self, si: bool, que: impl AsRef<str>) -> R<()> {
        if si {
            self.ok(que);
            Ok(())
        } else {
            let e = format!("not true: {}", que.as_ref());
            self.anotar(&format!("FAIL {e}"));
            Err(e)
        }
    }

    /// Que dos cosas sean iguales.
    pub fn igual<T: PartialEq + std::fmt::Debug>(&self, dio: T, esperado: T, que: impl AsRef<str>) -> R<()> {
        if dio == esperado {
            self.ok(que);
            Ok(())
        } else {
            let e = format!("{}: got {dio:?}, expected {esperado:?}", que.as_ref());
            self.anotar(&format!("FAIL {e}"));
            Err(e)
        }
    }

    pub fn checks(&self) -> usize {
        self.checks.load(Ordering::SeqCst)
    }
}

/// Un puerto libre en 127.0.0.1 que esta corrida de `punta` todavía no dio (nunca 8545, 8598 ni 8599).
pub fn puerto_libre() -> R<u16> {
    static DADOS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let dados = DADOS.get_or_init(|| Mutex::new(HashSet::new()));
    for _ in 0..200 {
        let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let p = l.local_addr().map_err(|e| e.to_string())?.port();
        drop(l);
        if [8545, 8598, 8599].contains(&p) {
            continue;
        }
        if dados.lock().map_err(|e| e.to_string())?.insert(p) {
            return Ok(p);
        }
    }
    Err("no free port".into())
}

/// Un número al azar (xorshift sembrado con el reloj y el proceso): para nombres y para el nodo mentiroso.
pub fn azar() -> u64 {
    static ESTADO: OnceLock<Mutex<u64>> = OnceLock::new();
    let e = ESTADO.get_or_init(|| {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        Mutex::new(t ^ (u64::from(std::process::id()) << 32) | 1)
    });
    let mut x = e.lock().map(|g| *g).unwrap_or(0x9e37_79b9_7f4a_7c15);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    if let Ok(mut g) = e.lock() {
        *g = x;
    }
    x
}

/// Espera hasta que `listo` dé algo (probando cada `cada_ms`), o vence a los `segundos`.
pub fn hasta<T>(segundos: u64, cada_ms: u64, que: &str, mut listo: impl FnMut() -> Option<T>) -> R<T> {
    let fin = Instant::now() + std::time::Duration::from_secs(segundos);
    loop {
        if let Some(v) = listo() {
            return Ok(v);
        }
        if Instant::now() > fin {
            return Err(format!("timed out ({segundos} s): {que}"));
        }
        std::thread::sleep(std::time::Duration::from_millis(cada_ms));
    }
}

/// "0x1234…abcd": como muestra la app a quien no está agendado.
pub fn corto(w: &str) -> String {
    format!("{}…{}", &w[..6], &w[w.len() - 4..])
}
