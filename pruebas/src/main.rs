//! `punta`: las pruebas de punta a punta de Phunes. Apps de verdad sin ventana (el conductor de
//! `phunes-app`) y el servidor MCP de verdad (`phunes-mcp`) contra anvils locales propios: sin
//! navegador, sin node. Solo hace falta `anvil` (Foundry) en el PATH.
//!
//! `cargo run --release -p phunes-pruebas -- [-j N] [-v] [--no-build] [suite…]` (sin suites: todas).
//! Cada suite tiene sus puertos y su carpeta (se borra si pasa; si falla queda, y se dice dónde): pueden
//! correr a la vez (`-j`). Imprime `<suite>: N checks ok` o `FALLO: <suite>: …`; sale con 1 si algo falló.

mod anvil;
mod app;
mod corrida;
mod http;
mod mcp;
mod proxy;
mod suites;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use corrida::{Binarios, Corrida, R};
use serde_json::Value;

type Suite = fn(&Corrida) -> R<()>;

/// Las suites, en el orden en que corren.
const SUITES: &[(&str, Suite, &str)] = &[
    ("humo", suites::humo::correr, "passwords, nodes, a room, join with the .phunes file, text both ways, reopen"),
    ("markdown", suites::markdown::correr, "Markdown as drawn on both sides, the 16 000-byte cap, replies and their quotes"),
    ("imagenes", suites::imagenes::correr, "1-bit, gray and colour images, thumbnails and viewer, multi-tx messages up to the size cap"),
    ("voz", suites::voz::correr, "voice notes both ways (fake mic and speaker), in one and in several txs"),
    ("zumbido", suites::zumbido::correr, "nudges: shake, sound, notification; a stale one does not ring"),
    ("acuses", suites::acuses::correr, "manual read receipts, nothing automatic"),
    ("sala", suites::sala::correr, "new key, removing someone, moving the room to another chain; only the creator"),
    ("respaldo", suites::respaldo::correr, "backup and restore: rooms, wallets, contacts, nodes, themes, history"),
    ("lectura", suites::lectura::correr, "the chain reader against a node that answers the tip with a later block"),
    ("mcp", suites::mcp::correr, "phunes-mcp over stdio in a room with an app; caps; no secrets in argv"),
    ("abrir", suites::abrir::correr, "starting the app with a .phunes file opens join after unlocking"),
    ("canal", suites::canal::correr, "channels: only authors write; readers follow; forged frames ignored; MCP author"),
    ("remitente", suites::remitente::correr, "senders come from each tx's signature: a node that rewrites `from` gets nothing past apps or MCP"),
    ("directo", suites::directo::correr, "1:1 chats: no invite, the other's address; one says hi; only the two wallets read or write"),
];

/// Un número de JSON-RPC ("0x1f").
pub fn numero(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

pub fn numero128(v: &Value) -> Option<u128> {
    u128::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

const AYUDA: &str = "\
punta: Phunes end-to-end tests (headless apps and phunes-mcp against local anvil chains)

  cargo run --release -p phunes-pruebas -- [-j N] [-v] [--no-build] [suite…]

  -j N         run N suites at a time (default 1; 0 = all at once)
  -v           print every check as it happens
  --no-build   use the binaries already built next to punta
  suite…       some of the suites (default: all):
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut paralelo = 1usize;
    let mut ver = false;
    let mut compilar = true;
    let mut elegidas: Vec<&'static str> = vec![];
    let mut i = 0;
    while let Some(a) = args.get(i) {
        i += 1;
        match a.as_str() {
            "-j" => {
                paralelo = args.get(i).and_then(|v| v.parse().ok()).unwrap_or_else(|| salir("-j needs a number"));
                i += 1;
            }
            "-v" => ver = true,
            "--no-build" => compilar = false,
            "-h" | "--help" => {
                print!("{AYUDA}");
                for (n, _, d) in SUITES {
                    println!("    {n:<10} {d}");
                }
                return;
            }
            otra => match SUITES.iter().find(|s| s.0 == otra) {
                Some(s) => elegidas.push(s.0),
                None => salir(&format!("unknown suite: {otra} (try --help)")),
            },
        }
    }
    if elegidas.is_empty() {
        elegidas = SUITES.iter().map(|s| s.0).collect();
    }
    if Command::new("anvil").arg("--version").output().is_err() {
        salir("anvil is not on PATH: install Foundry (https://getfoundry.sh)");
    }
    let bin = binarios(compilar).unwrap_or_else(|e| salir(&e));
    let base = std::env::var_os("PUNTA_CORRIDAS").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("phunes-punta"));
    let _ = std::fs::create_dir_all(&base);
    let paralelo = if paralelo == 0 { elegidas.len() } else { paralelo.min(elegidas.len()) };
    println!("punta: {} suite(s), {paralelo} at a time; runs in {}", elegidas.len(), base.display());
    let empezo = Instant::now();
    let cola = Arc::new(Mutex::new(elegidas.clone()));
    let (envia, recibe) = channel::<(&'static str, bool)>();
    let mut hilos = vec![];
    for _ in 0..paralelo {
        let (cola, envia, bin, base) = (cola.clone(), envia.clone(), bin.clone(), base.clone());
        hilos.push(std::thread::spawn(move || {
            loop {
                let Some(nombre) = cola.lock().ok().and_then(|mut c| if c.is_empty() { None } else { Some(c.remove(0)) }) else { break };
                let bien = una(nombre, &base, &bin, ver);
                let _ = envia.send((nombre, bien));
            }
        }));
    }
    drop(envia);
    let mut fallidas = vec![];
    for (nombre, bien) in recibe {
        if !bien {
            fallidas.push(nombre);
        }
    }
    for h in hilos {
        let _ = h.join();
    }
    let minutos = empezo.elapsed().as_secs_f64() / 60.0;
    if fallidas.is_empty() {
        println!("punta: all {} suite(s) passed ({minutos:.1} min)", elegidas.len());
    } else {
        println!("punta: {} of {} suite(s) FAILED: {} ({minutos:.1} min)", fallidas.len(), elegidas.len(), fallidas.join(", "));
        std::process::exit(1);
    }
}

/// Corre una suite y dice cómo le fue.
fn una(nombre: &'static str, base: &Path, bin: &Binarios, ver: bool) -> bool {
    let suite = SUITES.iter().find(|s| s.0 == nombre).map(|s| s.1).expect("suite");
    let c = match Corrida::nueva(nombre, base, bin.clone(), ver) {
        Ok(c) => c,
        Err(e) => {
            println!("FALLO: {nombre}: {e}");
            return false;
        }
    };
    println!("{nombre}: started");
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| suite(&c)));
    let segundos = c.empezo.elapsed().as_secs_f64();
    let r = match r {
        Ok(r) => r,
        Err(p) => Err(format!("panic: {}", p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())),
    };
    match r {
        Ok(()) => {
            println!("{nombre}: {} checks ok ({segundos:.0} s)", c.checks());
            let _ = std::fs::remove_dir_all(&c.dir);
            true
        }
        Err(e) => {
            c.anotar(&format!("FALLO: {e}"));
            println!("FALLO: {nombre}: {e}\n  after {} checks ok ({segundos:.0} s); folder kept: {}", c.checks(), c.dir.display());
            false
        }
    }
}

/// Compila (si se pide) el conductor y `phunes-mcp` con el mismo perfil que `punta`, y los busca al lado.
fn binarios(compilar: bool) -> R<Binarios> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let perfil = exe.parent().ok_or("no folder for punta")?.to_path_buf();
    let release = !cfg!(debug_assertions);
    if compilar {
        let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).parent().ok_or("no workspace")?;
        for args in [vec!["build", "-q", "-p", "phunes-app", "--example", "conductor", "--features", "conductor"], vec!["build", "-q", "-p", "phunes-mcp", "--bin", "phunes-mcp"]] {
            let mut cmd = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
            cmd.args(&args).current_dir(raiz);
            if release {
                cmd.arg("--release");
            }
            // Que compile en la carpeta de `punta` (la del perfil está en `target/<perfil>`).
            if let Some(target) = perfil.parent() {
                cmd.env("CARGO_TARGET_DIR", target);
            }
            println!("punta: cargo {}{}", args.join(" "), if release { " --release" } else { "" });
            let s = cmd.status().map_err(|e| format!("cannot run cargo: {e}"))?;
            if !s.success() {
                return Err(format!("cargo {} failed", args.join(" ")));
            }
        }
    }
    let b = Binarios { conductor: perfil.join("examples").join(format!("conductor{}", std::env::consts::EXE_SUFFIX)), mcp: perfil.join(format!("phunes-mcp{}", std::env::consts::EXE_SUFFIX)) };
    for p in [&b.conductor, &b.mcp] {
        if !p.exists() {
            return Err(format!("missing {} (run without --no-build)", p.display()));
        }
    }
    Ok(b)
}

fn salir(e: &str) -> ! {
    println!("FALLO: {e}");
    std::process::exit(2)
}
