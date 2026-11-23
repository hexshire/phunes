//! canal: un canal de difusión. ana lo crea ("kind: channel"); bea y cata entran a leer: sin caja, con la
//! línea "read-only channel", sin "new key" ni "remove" ni "add author". ana publica y las dos lo leen,
//! sin ↩ ni ✓. Un marco que arma la prueba con el secreto verdadero de la invitación (`phunes-nucleo`),
//! mandado desde una wallet que no es autora, no lo ve nadie (ni avisa), y lo de después llega igual.
//! ana suma a bea como autora: bea escribe (sin "nudge") y cata lo ve. Un agente MCP que no es autor no
//! puede mandar (un error claro, sin gastar); ana lo suma y publica; otro agente sigue sin poder. ana muda
//! el canal a otro anvil: las lectoras lo siguen, y los autores siguen siendo los mismos.

use phunes_nucleo::Wallet;
use phunes_nucleo::sala5::{Cuerpo, Recorrido};
use serde_json::{Value, json};

use super::{app_con_contrasena, cadena_de, unirse};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto, hasta};
use crate::mcp::{Servidor, cli, json_de, salida};

const CONTRASENA_MCP: &str = "the password of the agent";
const SOLO_AUTORES: &str = "read-only channel: this server's wallet is not one of its authors";

/// `a` crea el canal `nombre` en la cadena de `anvil` (con su nodo) y guarda la invitación; se le da gas.
fn crear_canal(c: &Corrida, a: &mut App, anvil: &Anvil, nombre: &str) -> R<(String, String)> {
    let nodos = a.op("nodo", json!({ "cadena": anvil.cadena, "url": anvil.url }))?;
    c.exigir(nodos.as_array().is_some_and(|v| v.iter().any(|n| n[0] == anvil.cadena)), format!("{}: settings → NODES: chain {}", a.rol, anvil.cadena))?;
    let s = a.op("crear_sala", json!({ "nombre": nombre, "cadena": anvil.cadena, "canal": true }))?;
    let wallet = s["wallet"].as_str().unwrap_or_default().to_string();
    let invitacion = s["invitacion"].as_str().unwrap_or_default().to_string();
    // Un canal de un autor: 7 de "PHUNES:" + 2 × (174 + 1 + 20).
    c.exigir(invitacion.starts_with("PHUNES:") && invitacion.len() == 397, format!("{}: + new → kind: channel → \"{nombre}\"; its invite carries the author ({} chars)", a.rol, invitacion.len()))?;
    anvil.fondear(&wallet)?;
    a.op("saldo", json!({}))?;
    Ok((wallet, s["archivo"].as_str().unwrap_or_default().to_string()))
}

/// Lo de abajo de la sala elegida (`estado`).
fn abajo(x: &mut App) -> R<Value> {
    x.op("estado", json!({}))
}

/// Quien solo lee: sin caja ni "nudge", con la línea; en la ventana, nada que cambiar.
fn solo_lee(c: &Corrida, x: &mut App, autores: usize) -> R<()> {
    let e = hasta(60, 300, &format!("{}: read-only", x.rol), || abajo(x).ok().filter(|e| e["elegida"]["solo_lectura"] == true && e["elegida"]["autores"].as_u64() == Some(autores as u64)))?;
    c.exigir(e["caja"] == false && e["nudge"] == false && e["linea_solo_lectura"] == true, format!("{}: no message box and no nudge; \"read-only channel\" instead", x.rol))?;
    let v = x.op("sala", json!({}))?;
    c.exigir(
        v["canal"] == true && v["admin"] == false && v["nueva_clave"] == false && v["quitar"] == 0 && v["sumar_autor"] == false && v["solo_quien_creo"] == true,
        format!("{}: the channel window has no \"new key\", \"remove\" or \"add author\"", x.rol),
    )?;
    c.igual(v["autores"].as_array().map(Vec::len), Some(autores), format!("{}: it lists {autores} author(s)", x.rol))
}

/// Un marco de texto armado a mano con el secreto de la invitación, desde una wallet que no es autora,
/// mandado a la dirección del canal (1 wei, como la app). Devuelve su hash.
fn marco_intruso(c: &Corrida, anvil: &Anvil, archivo: &str, texto: &str) -> R<String> {
    let contenido = std::fs::read_to_string(archivo).map_err(|e| e.to_string())?;
    let inv = contenido.lines().find(|l| l.starts_with("PHUNES:")).ok_or("no invite in the file")?;
    let mut r = Recorrido::de_invitacion(inv).map_err(|e| e.to_string())?;
    // Sin la lista de autores, el sellado no se niega: es lo que haría cualquiera con la invitación.
    for t in &mut r.tramos {
        t.autores.clear();
    }
    let intruso = Wallet::desde_clave(&[0x5a; 32]).map_err(|e| e.to_string())?;
    let sellado = r.sellar(&intruso, "", &Cuerpo::Texto(texto.into()), false, None).map_err(|e| e.to_string())?;
    let de = format!("0x{}", hex::encode(intruso.direccion));
    anvil.fondear(&de)?;
    anvil.rpc("anvil_impersonateAccount", json!([de]))?;
    let hash = anvil.rpc(
        "eth_sendTransaction",
        json!([{ "from": de, "to": format!("0x{}", hex::encode(sellado.para.direccion)), "value": "0x1", "data": format!("0x{}", hex::encode(&sellado.datos)) }]),
    )?;
    let hash = hash.as_str().ok_or("no tx hash")?.to_string();
    hasta(30, 300, "the forged frame mined", || anvil.tx(&hash).ok().filter(|t| !t["blockNumber"].is_null()))?;
    c.ok(format!("the harness sent a frame sealed with the real room secret from {} (not an author): tx {}", corto(&de), &hash[..10]));
    Ok(hash)
}

/// Un `phunes-mcp` nuevo en `dir`, unido al canal con el archivo; devuelve (servidor, wallet del agente).
fn agente(c: &Corrida, anvil: &Anvil, dir: &std::path::Path, archivo: &str, rol: &str) -> R<(Servidor, String)> {
    let clave = [("PHUNES_MCP_PASSWORD", CONTRASENA_MCP)];
    let (cod, out, _) = salida(&cli(c, dir, &["init"], &clave)?);
    let w = out.lines().find_map(|l| l.strip_prefix("agent wallet: ")).unwrap_or_default().trim().to_string();
    c.exigir(cod == 0 && w.len() == 42, format!("{rol}: init, agent wallet {w}"))?;
    anvil.fondear(&w)?;
    let (cod, out, _) = salida(&cli(c, dir, &["join", archivo, "--name", "anuncios"], &clave)?);
    c.exigir(cod == 0 && out.starts_with("joined room 1 \"anuncios\""), format!("{rol}: join <file>"))?;
    let mut s = Servidor::nuevo(c, dir, &clave)?;
    s.pedir("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "punta", "version": "1" } }), 60)?;
    s.avisar("notifications/initialized")?;
    Ok((s, w))
}

/// `list_rooms` cuando el canal ya está al día (y con la marca de canal).
fn sala_mcp(s: &mut Servidor, que: &str, listo: impl Fn(&Value) -> bool) -> R<Value> {
    hasta(90, 1000, que, || s.llamar("list_rooms", json!({}), 30).ok().map(|r| json_de(&r)["rooms"][0].clone()).filter(|v| v["synced"] == true && listo(v)))
}

pub fn correr(c: &Corrida) -> R<()> {
    let uno = Anvil::nuevo(c, cadena_de(12, 0), &[])?;
    let otro = Anvil::nuevo(c, cadena_de(12, 1), &[])?;
    let mut a = app_con_contrasena(c, "ana", super::CLAVE_A, Opciones::default())?;
    let (wa, archivo) = crear_canal(c, &mut a, &uno, "anuncios")?;
    let mut b = app_con_contrasena(c, "bea", super::CLAVE_B, Opciones::default())?;
    let wb = unirse(c, &mut b, &uno, &archivo, "anuncios")?;
    let mut cata = app_con_contrasena(c, "cata", "the password of cata", Opciones::default())?;
    let wc = unirse(c, &mut cata, &uno, &archivo, "anuncios")?;
    for x in [&mut a, &mut b, &mut cata] {
        x.op("al_dia", json!({}))?;
        let salas = x.op("salas", json!({}))?;
        c.exigir(salas[0]["canal"] == true, format!("{}: the room list marks it as a channel", x.rol))?;
    }

    // Quien lo creó escribe; las demás, no.
    let e = abajo(&mut a)?;
    c.exigir(e["elegida"]["escribir"] == true && e["caja"] == true && e["nudge"] == false, "ana (author): message box, no nudge")?;
    let v = a.op("sala", json!({}))?;
    c.exigir(v["canal"] == true && v["admin"] == true && v["nueva_clave"] == false && v["mudar"] == true && v["quitar"] == 0 && v["sumar_autor"] == true, "ana (creator): \"move\" and \"add author\"; no \"new key\" and no \"remove\"")?;
    c.igual(v["autores"].as_array().cloned(), Some(vec![json!(wa)]), "ana: the only author is her wallet")?;
    solo_lee(c, &mut b, 1)?;
    solo_lee(c, &mut cata, 1)?;

    // ana publica; bea y cata leen, sin ↩ ni ✓.
    a.op("mandar", json!({ "texto": "primer **anuncio**" }))?;
    c.ok("ana: sent and confirmed: primer anuncio");
    for x in [&mut b, &mut cata] {
        let m = x.op("esperar_texto", json!({ "texto": "primer **anuncio**" }))?;
        c.exigir(m["quien"] == corto(&wa).as_str() && m["responder"] == false && m["acusar"] == false, format!("{}: reads it from ana; no reply and no mark read", x.rol))?;
    }

    // Un intruso con el secreto verdadero: no lo ve nadie, no avisa, y lo de después llega. (bea y cata
    // sin el foco: lo nuevo del canal avisa.)
    let mut avisos_antes = vec![];
    for x in [&mut b, &mut cata] {
        x.op("foco", json!({ "si": false }))?;
        avisos_antes.push(x.op("avisos", json!({}))?.as_array().map_or(0, Vec::len));
    }
    marco_intruso(c, &uno, &archivo, "mensaje falso del intruso")?;
    a.op("mandar", json!({ "texto": "después del intruso" }))?;
    for (i, x) in [&mut b, &mut cata].into_iter().enumerate() {
        let aviso = x.op("esperar_aviso", json!({ "titulo": "Phunes · anuncios" }))?;
        std::thread::sleep(std::time::Duration::from_secs(2));
        let avisos = x.op("avisos", json!({}))?.as_array().map_or(0, Vec::len);
        c.exigir(avisos == avisos_antes[i] + 1 && aviso["cuerpo"] == "New message", format!("{}: one notification, \"{}\" (ana's message), none for the forged frame", x.rol, aviso["cuerpo"].as_str().unwrap_or_default()))?;
        x.op("foco", json!({ "si": true }))?;
        x.op("esperar_texto", json!({ "texto": "después del intruso" }))?;
    }
    for x in [&mut a, &mut b, &mut cata] {
        x.op("no_llega", json!({ "texto": "mensaje falso del intruso", "segundos": 3 }))?;
        let textos = x.op("textos", json!({}))?;
        c.igual(textos.as_array().map(Vec::len), Some(2), format!("{}: the forged frame is not there; what came after is", x.rol))?;
    }

    // ana suma a bea: bea escribe, cata lo ve; cata sigue leyendo nomás.
    let autores = a.op("autores", json!({ "autores": [wa, wb] }))?;
    c.igual(autores.as_array().map(Vec::len), Some(2), "ana: add author → bea's address → add; the authors line")?;
    let e = hasta(90, 300, "bea's message box", || abajo(&mut b).ok().filter(|e| e["elegida"]["escribir"] == true && e["caja"] == true))?;
    c.exigir(e["nudge"] == false && e["elegida"]["autores"] == 2, "bea (now an author): message box, still no nudge")?;
    b.op("mandar", json!({ "texto": "bea ya escribe" }))?;
    c.ok("bea: sent and confirmed: bea ya escribe");
    for x in [&mut cata, &mut a] {
        let m = x.op("esperar_texto", json!({ "texto": "bea ya escribe" }))?;
        c.igual(m["quien"].as_str(), Some(corto(&wb).as_str()), format!("{}: gets it from bea", x.rol))?;
    }
    let m = b.op("esperar_texto", json!({ "texto": "primer **anuncio**" }))?;
    c.exigir(m["responder"] == true && m["acusar"] == false, "bea (author): ↩ yes, mark read no")?;
    solo_lee(c, &mut cata, 2)?;
    let lineas = cata.op("lineas", json!({}))?;
    c.exigir(lineas.as_array().is_some_and(|v| v.iter().any(|l| l.as_str().is_some_and(|l| l.starts_with("authors: ")))), "cata: the \"authors: …\" line")?;

    // Un agente MCP: sin ser autor, un error claro; ana lo suma y publica; otro agente sigue sin poder.
    let (mut uno_mcp, agente1) = agente(c, &uno, &c.carpeta("mcp1"), &archivo, "agent 1")?;
    let sala = sala_mcp(&mut uno_mcp, "agent 1: the channel synced", |v| v["channel"] == true)?;
    c.exigir(sala["channel"] == true && sala["can_write"] == false, "agent 1: list_rooms says channel, can_write false")?;
    let nonce = uno.nonce(&agente1)?;
    let r = uno_mcp.llamar("send_message", json!({ "room": "anuncios", "text": "¿puedo?" }), 60)?;
    c.igual((r["isError"].as_bool(), r["content"][0]["text"].as_str()), (Some(true), Some(SOLO_AUTORES)), "agent 1 (not an author): send_message refused")?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    c.igual(uno.nonce(&agente1)?, nonce, "…and nothing left its wallet")?;
    a.op("autores", json!({ "autores": [wa, wb, agente1] }))?;
    c.ok("ana: adds agent 1 as an author");
    sala_mcp(&mut uno_mcp, "agent 1: can_write", |v| v["can_write"] == true)?;
    c.ok("agent 1: list_rooms says can_write true");
    let r = uno_mcp.llamar("send_message", json!({ "room": "anuncios", "text": "hola, soy el **agente**" }), 120)?;
    c.exigir(r["isError"] != true, format!("agent 1 (author): send_message: {}", r["content"][0]["text"].as_str().unwrap_or_default().chars().take(80).collect::<String>()))?;
    let tx = uno.tx(json_de(&r)["id"].as_str().unwrap_or_default())?;
    c.igual(tx["from"].as_str().map(str::to_lowercase), Some(agente1.to_lowercase()), "…a transaction from the agent wallet")?;
    for x in [&mut cata, &mut b] {
        let m = x.op("esperar_texto", json!({ "texto": "hola, soy el **agente**" }))?;
        c.igual(m["quien"].as_str(), Some(corto(&agente1).as_str()), format!("{}: gets the agent's message", x.rol))?;
    }
    let (mut dos_mcp, agente2) = agente(c, &uno, &c.carpeta("mcp2"), &archivo, "agent 2")?;
    let sala = sala_mcp(&mut dos_mcp, "agent 2: the channel synced, with 3 authors", |v| v["channel"] == true)?;
    c.exigir(sala["can_write"] == false, "agent 2 (not an author): can_write false")?;
    let nonce = uno.nonce(&agente2)?;
    let r = dos_mcp.llamar("send_message", json!({ "room": "anuncios", "text": "yo tampoco" }), 60)?;
    c.igual((r["isError"].as_bool(), r["content"][0]["text"].as_str()), (Some(true), Some(SOLO_AUTORES)), "agent 2: send_message refused")?;
    c.igual(uno.nonce(&agente2)?, nonce, "…and nothing left its wallet")?;
    c.igual((uno_mcp.cerrar(), dos_mcp.cerrar()), (Some(0), Some(0)), "both servers exit cleanly")?;

    // La mudanza a otro anvil: las lectoras siguen y los autores son los mismos.
    for w in [&wa, &wb, &wc] {
        otro.fondear(w)?;
    }
    let t = a.op("mudar", json!({ "cadena": otro.cadena, "url": otro.url }))?;
    c.igual(t.as_str(), Some(format!("sure? move to chain {}", otro.cadena).as_str()), format!("ana: move → chain {}", otro.cadena))?;
    for x in [&mut b, &mut cata] {
        x.op("esperar_linea", json!({ "linea": format!("room moved to chain {}", otro.cadena) }))?;
        hasta(60, 300, &format!("{}: add node", x.rol), || x.op("estado", json!({})).ok().filter(|e| e["elegida"]["sin_nodo"].as_u64() == Some(otro.cadena)))?;
        x.op("nodo", json!({ "url": otro.url }))?;
        x.op("al_dia", json!({}))?;
        c.ok(format!("{}: \"room moved to chain {}\", add node, synced there", x.rol, otro.cadena));
    }
    a.op("al_dia", json!({}))?;
    a.op("mandar", json!({ "texto": "desde la otra cadena" }))?;
    let m = cata.op("esperar_texto", json!({ "texto": "desde la otra cadena" }))?;
    c.igual(otro.tx(m["tx"].as_str().unwrap_or_default())?["chainId"].as_str().and_then(|h| u64::from_str_radix(h.trim_start_matches("0x"), 16).ok()), Some(otro.cadena), format!("cata: reads ana on chain {}", otro.cadena))?;
    b.op("mandar", json!({ "texto": "bea en la otra cadena" }))?;
    cata.op("esperar_texto", json!({ "texto": "bea en la otra cadena" }))?;
    c.ok("cata: bea is still an author after the move");
    solo_lee(c, &mut cata, 3)?;
    let textos = cata.op("textos", json!({}))?;
    let tiene = |t: &str| textos.as_array().is_some_and(|v| v.iter().any(|m| m["texto"] == t));
    c.exigir(tiene("primer **anuncio**") && tiene("bea ya escribe") && !tiene("mensaje falso del intruso"), "cata: the history from before is there, without the forged frame")?;
    Ok(())
}
