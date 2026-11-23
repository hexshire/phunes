//! Dónde y cómo guarda el MCP: una carpeta propia (`--dir`, `PHUNES_MCP_DIR`, o la de configuración del
//! usuario), con lo guardado de siempre (el mismo sobre que la app: Argon2id y XChaCha20-Poly1305, con la
//! contraseña) en un archivo solo para su dueño, y un candado para que dos procesos no se pisen.
//!
//! La contraseña llega por `PHUNES_MCP_PASSWORD` (así la recibe `serve`, de la configuración del
//! asistente) o se pide en la terminal sin mostrarla. Nunca por un argumento.

use std::fs::File;
use std::path::{Path, PathBuf};

use phunes_cliente::modelo::{self, Modelo};
use phunes_cliente::motor::con;
use phunes_cliente::nativo;
use zeroize::Zeroizing;

/// La carpeta del MCP (la de todo lo guardado), si no se da otra.
pub const VARIABLE_CARPETA: &str = "PHUNES_MCP_DIR";
/// La contraseña de lo guardado: la que usa `serve`; los demás comandos también la toman (para usarlos
/// desde un script o una prueba), y si no está la piden.
pub const VARIABLE_CONTRASENA: &str = "PHUNES_MCP_PASSWORD";
/// La contraseña del respaldo que se importa (para un script o una prueba); si no está, se pide.
pub const VARIABLE_RESPALDO: &str = "PHUNES_MCP_BACKUP_PASSWORD";
/// El nombre de la wallet del agente en lo guardado.
pub const AGENTE: &str = "agent";
/// Como en la app.
const MINIMO: usize = 8;

/// La carpeta: la dada, la de `PHUNES_MCP_DIR`, o la de configuración del usuario (`phunes-mcp`).
pub fn carpeta(dada: Option<&str>) -> Result<PathBuf, String> {
    if let Some(c) = dada.filter(|c| !c.is_empty()) {
        return Ok(PathBuf::from(c));
    }
    if let Some(c) = std::env::var_os(VARIABLE_CARPETA).filter(|c| !c.is_empty()) {
        return Ok(PathBuf::from(c));
    }
    let casa = || std::env::var_os("HOME").filter(|c| !c.is_empty()).map(PathBuf::from).ok_or("cannot find the home folder: set PHUNES_MCP_DIR");
    let base = if cfg!(target_os = "macos") {
        casa()?.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).ok_or("cannot find APPDATA: set PHUNES_MCP_DIR")?
    } else {
        match std::env::var_os("XDG_CONFIG_HOME").filter(|c| !c.is_empty()) {
            Some(c) => PathBuf::from(c),
            None => casa()?.join(".config"),
        }
    };
    Ok(base.join("phunes-mcp"))
}

/// El archivo de lo guardado (el de la llave del motor, `phunes:v5`).
pub fn archivo(carpeta: &Path) -> PathBuf {
    carpeta.join("phunes-v5")
}

/// El candado de la carpeta: mientras vive, ningún otro proceso usa lo guardado.
pub struct Candado(#[allow(dead_code)] File);

/// Toma el candado de la carpeta (la crea si falta). Si otro `phunes-mcp` la está usando, un error.
pub fn candado(carpeta: &Path) -> Result<Candado, String> {
    nativo::crear_carpeta(carpeta)?;
    let ruta = carpeta.join("lock");
    let mut opciones = std::fs::OpenOptions::new();
    opciones.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opciones, 0o600);
    let archivo = opciones.open(&ruta).map_err(|e| format!("cannot open {}: {e}", ruta.display()))?;
    match archivo.try_lock() {
        Ok(()) => Ok(Candado(archivo)),
        Err(std::fs::TryLockError::WouldBlock) => Err("another phunes-mcp is using this store (stop the server first)".into()),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", ruta.display())),
    }
}

/// La contraseña de `PHUNES_MCP_PASSWORD`, si está y no está vacía.
pub fn contrasena_del_entorno(variable: &str) -> Option<Zeroizing<String>> {
    let valor = Zeroizing::new(std::env::var(variable).ok()?);
    (!valor.is_empty()).then_some(valor)
}

/// Pide una contraseña en la terminal, sin mostrarla. Con `repetir`, dos veces (una nueva).
pub fn pedir_contrasena(pregunta: &str, repetir: bool) -> Result<Zeroizing<String>, String> {
    let leer = |p: &str| rpassword::prompt_password(p).map(Zeroizing::new).map_err(|_| "cannot read a password from the terminal: set PHUNES_MCP_PASSWORD".to_string());
    let primera = leer(pregunta)?;
    if repetir && *leer("repeat: ")? != *primera {
        return Err("passwords don't match".into());
    }
    Ok(primera)
}

/// La contraseña de lo guardado: la del entorno o, si no, la pedida. `nueva`: se pide dos veces.
pub fn contrasena(nueva: bool) -> Result<Zeroizing<String>, String> {
    let c = match contrasena_del_entorno(VARIABLE_CONTRASENA) {
        Some(c) => c,
        None => pedir_contrasena(if nueva { "new password for the phunes-mcp store: " } else { "phunes-mcp store password: " }, nueva)?,
    };
    if nueva && c.chars().count() < MINIMO {
        return Err(format!("password needs at least {MINIMO} characters"));
    }
    Ok(c)
}

/// Pone la plataforma nativa con lo guardado en esa carpeta.
pub fn preparar(carpeta: &Path) -> Result<(), String> {
    nativo::instalar(Some(carpeta.to_path_buf()))
}

/// ¿Ya hay algo guardado en esa carpeta?
pub fn hay(carpeta: &Path) -> bool {
    archivo(carpeta).is_file()
}

/// Crea lo guardado con esa contraseña y la wallet del agente (nueva, de una frase que no se muestra).
/// Devuelve su dirección.
pub fn crear(contrasena: &str) -> Result<[u8; 20], String> {
    let abierto = modelo::crear(contrasena)?;
    con(|m| {
        m.instalar(abierto);
        m.guardar()?;
        m.sumar_wallet("", AGENTE)
    })
}

/// Abre lo guardado con esa contraseña y lo deja en el motor.
pub fn abrir(contrasena: &str) -> Result<(), String> {
    let abierto = modelo::abrir(contrasena)?;
    con(|m| {
        if m.instalar(abierto) {
            m.guardar_anotando();
        }
    });
    Ok(())
}

/// La wallet del agente (la que se llama `agent`).
pub fn agente(m: &Modelo) -> Option<[u8; 20]> {
    m.almacen.wallets.iter().find(|w| w.nombre == AGENTE).map(|w| w.direccion)
}
