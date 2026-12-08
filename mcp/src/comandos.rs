//! Los comandos de la terminal. Lo que da acceso (crear lo guardado, entrar a una sala, importar un
//! respaldo, salir de una sala) lo hace la persona acá, nunca el asistente: `serve` solo ofrece las
//! herramientas de `herramientas`.
//!
//! Ningún secreto va en los argumentos (quedarían en el historial de la terminal): las invitaciones y los
//! respaldos van en un archivo, y las contraseñas por `PHUNES_MCP_PASSWORD` o pedidas sin mostrarlas.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use phunes_cliente::invitacion::{self, MAX_ARCHIVO};
use phunes_cliente::modelo::{Eleccion, Importado, MAX_RESPALDO, Union, nombre_medio};
use phunes_cliente::motor::{self, Importe, Unido, con};
use phunes_cliente::{cadena, nodo};
use phunes_nucleo::sala5::PREFIJO_SALA5;
use zeroize::Zeroizing;

use crate::guardado::{self, AGENTE, VARIABLE_CONTRASENA, VARIABLE_RESPALDO};
use crate::herramientas::{OyenteMcp, Sesion, Topes};
use crate::servidor::Servidor;

pub const AYUDA: &str = "\
phunes-mcp: use Phunes rooms from an AI assistant (MCP over stdio)

  phunes-mcp init                 create the store and the agent wallet (shows its address)
  phunes-mcp join <invite-file>   join a room with the agent wallet (a .phunes file, or a file
                                   holding a PHUNES: invite) [--name <name>] [--node <url>]
  phunes-mcp import <backup-file> add the rooms and wallets of a PHUNES-BACKUP: file
  phunes-mcp rooms                list the rooms
  phunes-mcp leave <room>         post a leave notice and delete the room [--no-notice]
  phunes-mcp serve                the MCP server (stdio), for the assistant

Options: --dir <folder>  where the store lives (default: PHUNES_MCP_DIR, or the user's config folder)

Environment:
  PHUNES_MCP_PASSWORD       store password (serve needs it; the other commands ask if it is not set)
  PHUNES_MCP_MAX_MESSAGES   messages the assistant may send per session (default 20)
  PHUNES_MCP_MAX_FEE        total fee per session, in the chain's coin (default 0.002)
  PHUNES_MCP_BACKUP_PASSWORD  backup password for import (asked if not set)
";

/// Un comando de la terminal, ya leído.
#[derive(Debug, PartialEq, Eq)]
pub enum Comando {
    Ayuda,
    Iniciar,
    Unirse { archivo: PathBuf, nombre: Option<String>, nodo: Option<String> },
    Importar { archivo: PathBuf },
    Salas,
    Salir { sala: String, sin_aviso: bool },
    Servir,
}

/// ¿Ese argumento lleva una invitación o un respaldo? Nunca van en la línea de comandos.
fn lleva_secreto(a: &str) -> bool {
    let t = a.to_ascii_uppercase();
    t.contains(PREFIJO_SALA5) || t.contains("PHUNES-BACKUP:") || t.contains("PHUNES-NODE:")
}

/// Lee los argumentos (sin el nombre del programa): el comando y la carpeta (`--dir`).
pub fn leer(args: &[String]) -> Result<(Comando, Option<String>), String> {
    if args.iter().any(|a| lleva_secreto(a)) {
        return Err("never put an invite or a backup on the command line (it stays in the shell history): save it to a file and pass the file".into());
    }
    let mut dir = None;
    let mut opciones: Vec<(String, String)> = vec![];
    let mut banderas: Vec<String> = vec![];
    let mut sueltos: Vec<String> = vec![];
    let mut i = 0;
    while let Some(a) = args.get(i) {
        i += 1;
        match a.as_str() {
            "--dir" | "--name" | "--node" => {
                let valor = args.get(i).ok_or_else(|| format!("missing value for {a}"))?.clone();
                i += 1;
                if a == "--dir" {
                    dir = Some(valor);
                } else {
                    opciones.push((a.clone(), valor));
                }
            }
            "--no-notice" => banderas.push(a.clone()),
            "-h" | "--help" => return Ok((Comando::Ayuda, dir)),
            a if a.starts_with("--") => return Err(format!("unknown option: {a}")),
            _ => sueltos.push(a.clone()),
        }
    }
    let opcion = |n: &str| opciones.iter().find(|o| o.0 == n).map(|o| o.1.clone());
    let (comando, resto) = match sueltos.split_first() {
        Some((c, resto)) => (c.as_str(), resto),
        None => ("help", &[][..]),
    };
    let uno = |que: &str| match resto {
        [x] => Ok(x.clone()),
        [] => Err(format!("missing {que}")),
        _ => Err(format!("one {que} only")),
    };
    let nada = || if resto.is_empty() { Ok(()) } else { Err(format!("unexpected argument: {}", resto[0])) };
    let permitidas = |validas: &[&str]| match opciones.iter().map(|o| o.0.as_str()).chain(banderas.iter().map(String::as_str)).find(|o| !validas.contains(o)) {
        Some(o) => Err(format!("{o} does not go with {comando}")),
        None => Ok(()),
    };
    let c = match comando {
        "help" => Comando::Ayuda,
        "init" => {
            nada()?;
            permitidas(&[])?;
            Comando::Iniciar
        }
        "join" => {
            permitidas(&["--name", "--node"])?;
            Comando::Unirse { archivo: PathBuf::from(uno("invite file")?), nombre: opcion("--name"), nodo: opcion("--node") }
        }
        "import" => {
            permitidas(&[])?;
            Comando::Importar { archivo: PathBuf::from(uno("backup file")?) }
        }
        "rooms" => {
            nada()?;
            permitidas(&[])?;
            Comando::Salas
        }
        "leave" => {
            permitidas(&["--no-notice"])?;
            Comando::Salir { sala: uno("room")?, sin_aviso: banderas.iter().any(|b| b == "--no-notice") }
        }
        "serve" => {
            nada()?;
            permitidas(&[])?;
            Comando::Servir
        }
        otro => return Err(format!("unknown command: {otro}. Try: phunes-mcp help")),
    };
    Ok((c, dir))
}

/// Un archivo de texto, con tope.
fn leer_archivo(ruta: &Path, tope: usize) -> Result<Zeroizing<String>, String> {
    use std::io::Read;
    let archivo = std::fs::File::open(ruta).map_err(|e| format!("cannot read {}: {e}", ruta.display()))?;
    let mut bytes = Zeroizing::new(vec![]);
    archivo.take(tope as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("cannot read {}: {e}", ruta.display()))?;
    if bytes.len() > tope {
        return Err(format!("{} is too big", ruta.display()));
    }
    String::from_utf8(bytes.to_vec()).map(Zeroizing::new).map_err(|_| format!("{} is not text", ruta.display()))
}

/// Corre un comando (dentro de un `LocalSet` de tokio: el motor deja ahí sus tareas).
pub async fn correr(comando: Comando, dir: Option<String>) -> Result<(), String> {
    if comando == Comando::Ayuda {
        print!("{AYUDA}");
        return Ok(());
    }
    let carpeta = guardado::carpeta(dir.as_deref())?;
    // `serve` sin la contraseña no arranca: no hay a quién preguntarle.
    if comando == Comando::Servir && guardado::contrasena_del_entorno(VARIABLE_CONTRASENA).is_none() {
        return Err(format!("{VARIABLE_CONTRASENA} is not set: put the store password in the MCP server's environment (see docs/mcp.md)"));
    }
    let _candado = guardado::candado(&carpeta)?;
    guardado::preparar(&carpeta)?;
    if comando == Comando::Iniciar {
        return iniciar(&carpeta);
    }
    if !guardado::hay(&carpeta) {
        return Err(format!("no store in {}: run phunes-mcp init first", carpeta.display()));
    }
    let contrasena = guardado::contrasena(false)?;
    guardado::abrir(&contrasena)?;
    drop(contrasena);
    match comando {
        Comando::Unirse { archivo, nombre, nodo } => unirse(&archivo, nombre.as_deref(), nodo.as_deref()).await,
        Comando::Importar { archivo } => importar(&archivo).await,
        Comando::Salas => {
            salas();
            Ok(())
        }
        Comando::Salir { sala, sin_aviso } => salir(&sala, sin_aviso).await,
        Comando::Servir => servir().await,
        Comando::Ayuda | Comando::Iniciar => Ok(()),
    }
}

fn iniciar(carpeta: &Path) -> Result<(), String> {
    if guardado::hay(carpeta) {
        return Err(format!("{} already has a store: nothing done", carpeta.display()));
    }
    let contrasena = guardado::contrasena(true)?;
    let agente = guardado::crear(&contrasena)?;
    println!("store: {}", guardado::archivo(carpeta).display());
    println!("agent wallet: {}", cadena::checksum(&agente));
    println!("Fund it with a little gas on the chain of each room it joins, then: phunes-mcp join <invite-file>");
    Ok(())
}

fn agente() -> Result<[u8; 20], String> {
    con(|m| guardado::agente(m)).ok_or_else(|| format!("the store has no '{AGENTE}' wallet"))
}

async fn unirse(archivo: &Path, nombre: Option<&str>, nodo_dado: Option<&str>) -> Result<(), String> {
    let texto = leer_archivo(archivo, MAX_ARCHIVO)?;
    let leido = invitacion::leer_archivo(&texto)?;
    drop(texto);
    let agente = agente()?;
    let nodo_url = nodo_dado.map(str::to_string).or(leido.nodo.clone()).unwrap_or_default();
    if !nodo_url.is_empty() && !nodo::url_valida(&nodo_url) {
        return Err("--node must be an http(s) URL".into());
    }
    let union = match motor::unir(&leido.invitacion, nombre.unwrap_or(""), &Eleccion::Lista(agente), &nodo_url).await? {
        Unido::Sala(u) => u,
        Unido::FaltaNodo(c) => return Err(format!("no built-in node for chain {c}: pass --node <url>")),
    };
    let (id, que) = match union {
        Union::Nueva(id) => (id, "joined"),
        Union::Actualizada(id) => (id, "updated"),
        Union::YaEstaba(id) => (id, "already in"),
    };
    let (sala, cadena_id, wallet) = con(|m| m.ver(id).map(|s| (s.nombre.clone(), s.vivo().map(|t| t.lugar.chain_id), s.mi_wallet))).ok_or("room is gone")?;
    let cadena_nombre = cadena_id.map(nombre_medio).unwrap_or_else(|| "?".into());
    println!("{que} room {id} \"{sala}\" on {cadena_nombre}, wallet {}", cadena::checksum(&wallet));
    if let Some(c) = cadena_id
        && let Some(l) = con(|m| m.lector(c))
    {
        match cadena::saldo(&l, &wallet).await {
            Ok(0) => println!("its balance there is 0: fund it before the assistant can send"),
            Ok(s) => println!("balance: {}", cadena::eth(s)),
            Err(_) => {}
        }
    }
    Ok(())
}

async fn importar(archivo: &Path) -> Result<(), String> {
    let texto = leer_archivo(archivo, MAX_RESPALDO)?;
    let hecho = match motor::importar_respaldo(&texto, None)? {
        Importe::Hecho(h) => h,
        Importe::FaltaContrasena => {
            let c = match guardado::contrasena_del_entorno(VARIABLE_RESPALDO) {
                Some(c) => c,
                None => guardado::pedir_contrasena("backup password: ", false)?,
            };
            match motor::importar_respaldo(&texto, Some(&c))? {
                Importe::Hecho(h) => h,
                Importe::FaltaContrasena => return Err("wrong password".into()),
            }
        }
    };
    let Importado { nuevas, actualizadas, salteadas, wallets, .. } = hecho;
    println!("imported: {nuevas} new rooms, {actualizadas} updated, {salteadas} skipped, {wallets} wallets");
    Ok(())
}

fn salas() {
    let lineas: Vec<String> = con(|m| {
        let agente = guardado::agente(m);
        m.almacen
            .salas
            .iter()
            .map(|s| {
                let cadena_nombre = s.vivo().map(|t| nombre_medio(t.lugar.chain_id)).unwrap_or_else(|| "key changed".into());
                let quien = if Some(s.mi_wallet) == agente { "agent wallet" } else { "wallet" };
                format!("{}  {}  ({}, {} people, {quien} {})", s.id, s.nombre, cadena_nombre, s.personas().len(), cadena::checksum(&s.mi_wallet))
            })
            .collect()
    });
    if lineas.is_empty() {
        println!("no rooms: phunes-mcp join <invite-file>");
    }
    for l in lineas {
        println!("{l}");
    }
}

/// La sala por su id o su nombre exacto.
fn buscar_sala(sala: &str) -> Result<u64, String> {
    con(|m| {
        let por_id = sala.parse::<u64>().ok().filter(|id| m.ver(*id).is_some());
        por_id.or_else(|| m.almacen.salas.iter().find(|s| s.nombre == sala).map(|s| s.id))
    })
    .ok_or_else(|| format!("no room {sala}: see phunes-mcp rooms"))
}

async fn salir(sala: &str, sin_aviso: bool) -> Result<(), String> {
    let id = buscar_sala(sala)?;
    if sin_aviso {
        motor::borrar(id)?;
        println!("deleted room {id} (no leave notice)");
        return Ok(());
    }
    // El aviso sale cuando la sala está al día: hay que leer la cadena.
    motor::escuchar(Rc::new(OyenteMcp));
    motor::arrancar();
    motor::salir(id).await.map_err(|e| format!("{e} (to delete it without a leave notice: phunes-mcp leave {sala} --no-notice)"))?;
    println!("left room {id}: leave notice sent, room deleted");
    Ok(())
}

async fn servir() -> Result<(), String> {
    use rmcp::ServiceExt;
    let topes = Topes::del_entorno()?;
    motor::escuchar(Rc::new(OyenteMcp));
    motor::arrancar();
    let salas = con(|m| m.almacen.salas.len());
    eprintln!("phunes-mcp: serving {salas} rooms (caps: {} messages, {} fee per session)", topes.mensajes, cadena::eth(topes.comision));
    let servicio = Servidor::nuevo(Sesion::nueva(topes)).serve(rmcp::transport::stdio()).await.map_err(|e| format!("MCP start failed: {e}"))?;
    servicio.waiting().await.map_err(|e| format!("MCP server stopped: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn nada_secreto_en_los_argumentos() {
        let inv = "PHUNES:05F35D5BAD4E19580AF86CAD6716999B";
        for v in [vec!["join", inv], vec!["join", &format!("https://x/#{inv}")], vec!["join", "f", "--name", inv], vec!["import", "PHUNES-BACKUP:abc"], vec!["join", "phunes:abc"]] {
            let e = leer(&args(&v)).unwrap_err();
            assert!(e.starts_with("never put an invite or a backup on the command line"), "{v:?}: {e}");
        }
        assert_eq!(leer(&args(&["join", "sala.phunes"])).unwrap().0, Comando::Unirse { archivo: "sala.phunes".into(), nombre: None, nodo: None });
    }

    #[test]
    fn comandos_y_opciones() {
        let c = |v: &[&str]| leer(&args(v));
        assert_eq!(c(&[]).unwrap(), (Comando::Ayuda, None));
        assert_eq!(c(&["init", "--dir", "/tmp/x"]).unwrap(), (Comando::Iniciar, Some("/tmp/x".into())));
        assert_eq!(c(&["serve"]).unwrap().0, Comando::Servir);
        assert_eq!(c(&["rooms"]).unwrap().0, Comando::Salas);
        assert_eq!(c(&["leave", "3", "--no-notice"]).unwrap().0, Comando::Salir { sala: "3".into(), sin_aviso: true });
        assert_eq!(
            c(&["join", "a.phunes", "--name", "team", "--node", "https://n"]).unwrap().0,
            Comando::Unirse { archivo: "a.phunes".into(), nombre: Some("team".into()), nodo: Some("https://n".into()) }
        );
        assert_eq!(c(&["join"]).unwrap_err(), "missing invite file");
        assert_eq!(c(&["join", "a", "b"]).unwrap_err(), "one invite file only");
        assert_eq!(c(&["init", "x"]).unwrap_err(), "unexpected argument: x");
        assert_eq!(c(&["serve", "--name", "x"]).unwrap_err(), "--name does not go with serve");
        assert_eq!(c(&["leave", "x", "--node", "y"]).unwrap_err(), "--node does not go with leave");
        assert_eq!(c(&["fly"]).unwrap_err(), "unknown command: fly. Try: phunes-mcp help");
        assert_eq!(c(&["init", "--dir"]).unwrap_err(), "missing value for --dir");
        assert_eq!(c(&["init", "--password", "x"]).unwrap_err(), "unknown option: --password");
    }
}
