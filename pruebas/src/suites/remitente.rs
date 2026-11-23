//! remitente: quién mandó un marco sale de la firma de su tx, no del `from` que dice el nodo. Una cuenta
//! de anvil con la invitación (el "forjador") sella marcos con el secreto verdadero como si fuera ana: en
//! la sala y en el canal de ana, donde ana es la única autora. Son marcos válidos para la wallet de ana
//! (se comprueba con `phunes-nucleo`), mandados desde la del forjador. cata y un agente MCP leen por un
//! nodo (`Proxy::reescribe`) que dice que las tx del forjador las mandó ana. Nadie los ve: ni cata ni el
//! agente, ni bea (que lee del anvil); cata ve el aviso de una tx falsificada, una sola notificación (la
//! del mensaje de verdad), y lo que manda ana después llega igual.

use std::sync::atomic::Ordering;

use phunes_nucleo::Wallet;
use phunes_nucleo::sala5::{Cuerpo, Hecho, Recorrido};
use serde_json::{Value, json};

use super::{CLAVE_A, CLAVE_B, app_con_contrasena, cadena_de, crear_sala, texto_de_a, unirse};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto, hasta};
use crate::mcp::{Servidor, cli, json_de, salida};
use crate::proxy::Proxy;

const CONTRASENA_MCP: &str = "the password of the agent";
const AVISO_FALSA: &str = "node sent a forged transaction: ignored";

/// `x` entra con el archivo leyendo por `nodo` (ya puesto para esa cadena); se le da gas.
fn unirse_por(c: &Corrida, x: &mut App, anvil: &Anvil, archivo: &str, nombre: &str) -> R<String> {
    let u = x.op("unirse", json!({ "archivo": archivo, "nombre": nombre }))?;
    c.igual(u["sala"].as_str(), Some(nombre), format!("{}: joined \"{nombre}\" through the lying node", x.rol))?;
    let w = u["wallet"].as_str().unwrap_or_default().to_string();
    anvil.fondear(&w)?;
    x.op("al_dia", json!({}))?;
    Ok(w)
}

/// Sella `texto` con el secreto de la invitación de `archivo` como si lo mandara `ana`, y lo manda desde
/// la cuenta 1 de anvil (firmado por anvil con su clave). Comprueba que el marco es válido para ana: solo
/// la firma de la tx dice que no es de ella. Devuelve el hash.
fn forjar(c: &Corrida, anvil: &Anvil, archivo: &str, ana: &str, texto: &str) -> R<String> {
    let contenido = std::fs::read_to_string(archivo).map_err(|e| e.to_string())?;
    let inv = contenido.lines().find(|l| l.starts_with("PHUNES:")).ok_or("no invite in the file")?;
    let r = Recorrido::de_invitacion(inv).map_err(|e| e.to_string())?;
    let de_ana: [u8; 20] = hex::decode(ana.trim_start_matches("0x")).ok().and_then(|b| b.try_into().ok()).ok_or("odd address")?;
    let mut como_ana = Wallet::desde_clave(&super::CUENTA_1.1).map_err(|e| e.to_string())?;
    como_ana.direccion = de_ana;
    let sellado = r.sellar(&como_ana, "", &Cuerpo::Texto(texto.into()), false, None).map_err(|e| e.to_string())?;
    let hash = super::mandar_desde(anvil, super::CUENTA_1.0, &sellado.para.direccion, &sellado.datos)?;
    let tx = anvil.tx(&hash)?;
    let pos = (crate::numero(&tx["blockNumber"]).unwrap_or(0), crate::numero(&tx["transactionIndex"]).unwrap_or(0));
    let t = r.vivo().ok_or("no live segment")?;
    c.exigir(matches!(r.leer(t, &de_ana, &sellado.datos, pos), Hecho::Mensaje { .. }), format!("\"{texto}\": a frame sealed with the real secret, valid for ana's wallet"))?;
    c.igual(tx["from"].as_str().map(str::to_lowercase), Some(super::CUENTA_1.0.to_lowercase()), format!("…sent and signed by {} (tx {})", corto(super::CUENTA_1.0), &hash[..10]))?;
    Ok(hash)
}

/// Los textos de la sala elegida.
fn textos(x: &mut App) -> R<Vec<String>> {
    Ok(x.op("textos", json!({}))?.as_array().cloned().unwrap_or_default().iter().filter_map(|m| m["texto"].as_str().map(str::to_string)).collect())
}

/// Un `phunes-mcp` en su carpeta, unido a la sala con el archivo y leyendo por `nodo`.
fn agente(c: &Corrida, anvil: &Anvil, archivo: &str, nodo: &str) -> R<Servidor> {
    let dir = c.carpeta("mcp");
    let clave = [("PHUNES_MCP_PASSWORD", CONTRASENA_MCP)];
    let (cod, out, _) = salida(&cli(c, &dir, &["init"], &clave)?);
    let w = out.lines().find_map(|l| l.strip_prefix("agent wallet: ")).unwrap_or_default().trim().to_string();
    c.exigir(cod == 0 && w.len() == 42, format!("agent: init, wallet {w}"))?;
    anvil.fondear(&w)?;
    let (cod, out, _) = salida(&cli(c, &dir, &["join", archivo, "--name", "remitente", "--node", nodo], &clave)?);
    c.exigir(cod == 0 && out.starts_with("joined room 1 \"remitente\""), "agent: join <file> --node <the lying node>")?;
    let mut s = Servidor::nuevo(c, &dir, &clave)?;
    s.pedir("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "punta", "version": "1" } }), 60)?;
    s.avisar("notifications/initialized")?;
    Ok(s)
}

/// Los textos que `read_messages` da de la sala.
fn leidos(s: &mut Servidor) -> R<Vec<(String, String)>> {
    let r = s.llamar("read_messages", json!({ "room": "remitente", "limit": 50 }), 60)?;
    let v: Value = json_de(&r);
    Ok(v["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|m| m["kind"] == "text")
        .map(|m| (m["text"].as_str().unwrap_or_default().to_string(), m["sender_address"].as_str().unwrap_or_default().to_lowercase()))
        .collect())
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(13, 0), &[])?;
    let mut a = app_con_contrasena(c, "ana", CLAVE_A, Opciones::default())?;
    let (wa, archivo) = crear_sala(c, &mut a, &anvil, "remitente")?;
    let nodo = Proxy::reescribe(anvil.puerto, super::CUENTA_1.0, &wa)?;
    c.ok(format!("a node ({}) that says {}'s transactions come from ana", nodo.url, corto(super::CUENTA_1.0)));
    let mut b = app_con_contrasena(c, "bea", CLAVE_B, Opciones::default())?;
    unirse(c, &mut b, &anvil, &archivo, "remitente")?;
    let mut cata = app_con_contrasena(c, "cata", "the password of cata", Opciones::default())?;
    cata.op("nodo", json!({ "cadena": anvil.cadena, "url": nodo.url }))?;
    c.ok(format!("cata: settings → NODES: chain {} through the lying node", anvil.cadena));
    unirse_por(c, &mut cata, &anvil, &archivo, "remitente")?;
    for x in [&mut a, &mut b] {
        x.op("al_dia", json!({}))?;
    }
    let mut mcp = agente(c, &anvil, &archivo, &nodo.url)?;
    hasta(90, 1000, "agent: the room synced", || mcp.llamar("list_rooms", json!({}), 30).ok().map(|r| json_de(&r)["rooms"][0].clone()).filter(|v| v["synced"] == true))?;
    c.ok("agent: list_rooms says synced");

    // En la sala: un marco "de ana" que firmó el forjador.
    cata.op("foco", json!({ "si": false }))?;
    let notificaciones = cata.op("avisos", json!({}))?.as_array().map_or(0, Vec::len);
    forjar(c, &anvil, &archivo, &wa, "forged as ana")?;
    cata.op("esperar_zumbido", json!({ "texto": AVISO_FALSA }))?;
    c.ok(format!("cata: \"{AVISO_FALSA}\""));
    texto_de_a(c, &mut a, &mut cata, &wa, "after the forgery", None)?;
    b.op("esperar_texto", json!({ "texto": "after the forgery" }))?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    let n = cata.op("avisos", json!({}))?.as_array().map_or(0, Vec::len);
    c.igual(n, notificaciones + 1, "cata: one notification (ana's real message), none for the forged one")?;
    cata.op("foco", json!({ "si": true }))?;
    for x in [&mut cata, &mut b, &mut a] {
        x.op("no_llega", json!({ "texto": "forged as ana", "segundos": 3 }))?;
        let t = textos(x)?;
        c.exigir(t.iter().any(|t| t == "after the forgery") && !t.iter().any(|t| t == "forged as ana"), format!("{}: the forged frame is not there; ana's next message is", x.rol))?;
    }
    let leido = hasta(90, 1000, "agent: read_messages with ana's message", || leidos(&mut mcp).ok().filter(|v| v.iter().any(|m| m.0 == "after the forgery")))?;
    c.exigir(!leido.iter().any(|m| m.0 == "forged as ana"), "agent: read_messages has ana's message and not the forged one")?;
    c.exigir(leido.iter().all(|m| m.1 == wa.to_lowercase()), "agent: every message it reads is from ana's address")?;
    c.igual(mcp.cerrar(), Some(0), "agent: exits cleanly")?;

    // En un canal de ana (la única autora): un anuncio "de ana" que firmó el forjador.
    let s = a.op("crear_sala", json!({ "nombre": "anuncios", "cadena": anvil.cadena, "canal": true }))?;
    let archivo_canal = s["archivo"].as_str().unwrap_or_default().to_string();
    c.exigir(s["invitacion"].as_str().is_some_and(|i| i.starts_with("PHUNES:")), "ana: + new → kind: channel → \"anuncios\"")?;
    c.igual(s["wallet"].as_str().map(str::to_lowercase), Some(wa.to_lowercase()), "ana: the channel uses her same wallet (its only author)")?;
    unirse_por(c, &mut cata, &anvil, &archivo_canal, "anuncios")?;
    a.op("al_dia", json!({}))?;
    forjar(c, &anvil, &archivo_canal, &wa, "forged post")?;
    texto_de_a(c, &mut a, &mut cata, &wa, "real post", None)?;
    cata.op("no_llega", json!({ "texto": "forged post", "segundos": 3 }))?;
    let t = textos(&mut cata)?;
    c.exigir(t.iter().any(|t| t == "real post") && !t.iter().any(|t| t == "forged post"), "cata: the channel has ana's post and not the forged one")?;
    let reescritas = nodo.cuentas.reescritas.load(Ordering::SeqCst);
    c.anotar(&format!("the node answered {} requests and rewrote the sender of {reescritas} transactions", nodo.cuentas.pedidos.load(Ordering::SeqCst)));
    c.exigir(reescritas > 0, format!("the node really lied: {reescritas} transactions answered with ana as the sender"))
}
