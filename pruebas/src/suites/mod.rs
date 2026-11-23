//! Las suites y lo que comparten: armar una sala con dos (o más) apps en un anvil propio.

pub mod abrir;
pub mod acuses;
pub mod canal;
pub mod humo;
pub mod imagenes;
pub mod lectura;
pub mod markdown;
pub mod mcp;
pub mod respaldo;
pub mod sala;
pub mod voz;
pub mod zumbido;

use serde_json::{Value, json};

use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

/// Una sala que creó `a` en `anvil`, con `b` adentro (los dos con gas y al día).
pub struct Sala {
    pub a: App,
    pub b: App,
    pub wa: String,
    pub wb: String,
    /// El archivo `.phunes` de la invitación.
    pub archivo: String,
}

pub const CLAVE_A: &str = "the password of ana";
pub const CLAVE_B: &str = "the password of bea";

/// Una app nueva con su contraseña.
pub fn app_con_contrasena(c: &Corrida, rol: &str, clave: &str, o: Opciones) -> R<App> {
    let mut x = App::nueva(c, rol, o)?;
    x.op("crear_contrasena", json!({ "contrasena": clave }))?;
    c.ok(format!("{rol}: new password, rooms screen"));
    Ok(x)
}

/// `a` crea la sala `nombre` en la cadena de `anvil` (con su nodo puesto en los ajustes) y guarda la
/// invitación en un archivo; se le da gas. Devuelve (wallet, archivo).
pub fn crear_sala(c: &Corrida, a: &mut App, anvil: &Anvil, nombre: &str) -> R<(String, String)> {
    if !a.op("estado", json!({}))?["nodos"].as_array().is_some_and(|v| v.iter().any(|n| n[0] == anvil.cadena)) {
        let nodos = a.op("nodo", json!({ "cadena": anvil.cadena, "url": anvil.url }))?;
        c.exigir(nodos.as_array().is_some_and(|v| v.iter().any(|n| n[0] == anvil.cadena && n[1] == anvil.url.as_str())), format!("{}: settings → NODES: chain {} at {}", a.rol, anvil.cadena, anvil.url))?;
    }
    let s = a.op("crear_sala", json!({ "nombre": nombre, "cadena": anvil.cadena }))?;
    let wallet = s["wallet"].as_str().unwrap_or_default().to_string();
    c.exigir(s["invitacion"].as_str().is_some_and(|i| i.starts_with("PHUNES:")) && wallet.len() == 42, format!("{}: room \"{nombre}\" on chain {}; the .phunes file holds a PHUNES: invite", a.rol, anvil.cadena))?;
    c.igual(s["nodo"].as_str(), Some(anvil.url.as_str()), format!("{}: the invite file carries the node of its chain", a.rol))?;
    anvil.fondear(&wallet)?;
    let saldo = a.op("saldo", json!({}))?;
    c.exigir(saldo.as_str().is_some_and(|s| s.ends_with("ETH")), format!("{}: the funded wallet shows its balance ({saldo})", a.rol))?;
    Ok((wallet, s["archivo"].as_str().unwrap_or_default().to_string()))
}

/// `b` entra con el archivo de invitación ("join" → "choose file"): la ventana ofrece el nodo que trae;
/// se le da gas. Devuelve su wallet.
pub fn unirse(c: &Corrida, b: &mut App, anvil: &Anvil, archivo: &str, nombre: &str) -> R<String> {
    let u = b.op("unirse", json!({ "archivo": archivo, "nombre": nombre }))?;
    c.igual(u["estado"].as_str(), Some(format!("✓ chain {}", anvil.cadena).as_str()), format!("{}: join → choose file: the invite says where the room is", b.rol))?;
    if let Some(n) = u["nodo"].as_str() {
        c.igual(n, anvil.url.as_str(), format!("{}: no node here for that chain: join offers the one in the file", b.rol))?;
    }
    c.igual(u["sala"].as_str(), Some(nombre), format!("{}: joined \"{nombre}\"", b.rol))?;
    let wallet = u["wallet"].as_str().unwrap_or_default().to_string();
    anvil.fondear(&wallet)?;
    let saldo = b.op("saldo", json!({}))?;
    c.exigir(saldo.as_str().is_some_and(|s| s.ends_with("ETH")), format!("{}: the funded wallet shows its balance ({saldo})", b.rol))?;
    Ok(wallet)
}

/// Dos apps en una sala nueva: `a` la crea, `b` entra con el archivo. Las dos quedan al día.
pub fn dos_en_una_sala(c: &Corrida, anvil: &Anvil, nombre: &str, oa: Opciones, ob: Opciones) -> R<Sala> {
    let mut a = app_con_contrasena(c, "ana", CLAVE_A, oa)?;
    let (wa, archivo) = crear_sala(c, &mut a, anvil, nombre)?;
    let mut b = app_con_contrasena(c, "bea", CLAVE_B, ob)?;
    let wb = unirse(c, &mut b, anvil, &archivo, nombre)?;
    for x in [&mut a, &mut b] {
        x.op("al_dia", json!({}))?;
        c.ok(format!("{}: room synced", x.rol));
    }
    Ok(Sala { a, b, wa, wb, archivo })
}

/// `de` manda `texto` y `a` lo recibe de esa wallet (con su dirección corta, o el nombre `como`).
pub fn texto_de_a(c: &Corrida, de: &mut App, a: &mut App, wallet_de: &str, texto: &str, como: Option<&str>) -> R<Value> {
    de.op("mandar", json!({ "texto": texto }))?;
    c.ok(format!("{}: sent and confirmed: {texto}", de.rol));
    let v = a.op("esperar_texto", json!({ "texto": texto }))?;
    let quien = como.map(str::to_string).unwrap_or_else(|| corto(wallet_de));
    c.igual(v["quien"].as_str(), Some(quien.as_str()), format!("{}: receives \"{texto}\" from {quien}", a.rol))?;
    Ok(v)
}

/// El chain id de las suites: uno por suite, lejos de los de fábrica de la app.
pub fn cadena_de(suite: usize, cual: u64) -> u64 {
    424_200 + 100 * cual + suite as u64
}
