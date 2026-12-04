//! directo: una charla de a dos, sin invitación. ana y bea hacen cada una su wallet (en los ajustes) y se
//! pasan las direcciones. ana abre la charla con la de bea: sin caja, esperando; saluda (una tx con su clave
//! pública de FrodoKEM a la dirección de la charla, la que sale de las dos direcciones). bea abre la suya
//! con la de ana, después: lee la dirección desde el bloque 1, encuentra el saludo y responde (otra tx, con
//! lo encapsulado para esa clave). Con las dos en la cadena, las dos tienen la caja. Charlan; una tercera
//! wallet que manda a la misma dirección (basura, o un saludo bien formado) no deja nada. Cerrar y abrir:
//! sigue la charla.

use phunes_nucleo::sala5::{LARGO_RESPUESTA_PQ, LARGO_SALUDO, lugar_directo, saludo};
use serde_json::json;

use super::{CLAVE_A, CLAVE_B, app_con_contrasena, cadena_de, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto, hasta};

/// Una wallet nueva en los ajustes de `x`, con gas en `anvil`. Devuelve su dirección.
fn wallet_nueva(c: &Corrida, x: &mut App, anvil: &Anvil) -> R<String> {
    let v = x.op("wallets", json!({ "nueva": true }))?;
    let w = v.as_array().and_then(|v| v.last()).and_then(|w| w["direccion"].as_str()).unwrap_or_default().to_string();
    c.exigir(w.len() == 42, format!("{}: settings → wallets → new: {w}", x.rol))?;
    anvil.fondear(&w)?;
    Ok(w)
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(14, 0), &[])?;
    let mut a = app_con_contrasena(c, "ana", CLAVE_A, Opciones::default())?;
    let mut b = app_con_contrasena(c, "bea", CLAVE_B, Opciones::default())?;
    for x in [&mut a, &mut b] {
        x.op("nodo", json!({ "cadena": anvil.cadena, "url": anvil.url }))?;
    }
    let wa = wallet_nueva(c, &mut a, &anvil)?;
    let wb = wallet_nueva(c, &mut b, &anvil)?;
    let dir = |w: &str| -> R<[u8; 20]> { hex::decode(w.trim_start_matches("0x")).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| format!("not an address: {w}")) };
    let lugar = lugar_directo(anvil.cadena, &dir(&wa)?, &dir(&wb)?).map_err(|e| e.to_string())?;
    let charla = format!("0x{}", hex::encode(lugar.direccion));

    // ana abre la charla con la dirección de bea: sin invitación, esperando.
    let r = a.op("crear_directo", json!({ "con": wb, "cadena": anvil.cadena, "wallet": wa }))?;
    c.exigir(r["espera"] == true && r["wallet"].as_str() == Some(wa.as_str()), format!("ana: + new → kind 1:1 → bea's address: no invite, waiting ({})", r["nombre"]))?;
    c.igual(r["nombre"].as_str(), Some(corto(&wb).as_str()), "ana: with no name, the chat takes bea's short address")?;
    let e = a.op("estado", json!({}))?;
    c.exigir(e["caja"] == false && e["elegida"]["directo"] == true, "ana: no message box until the chat is set up")?;
    // ana saluda: una tx a la dirección de la charla con su clave pública de FrodoKEM.
    let desde = anvil.bloque()?;
    let nonce = anvil.nonce(&wa)?;
    a.op("saludar", json!({}))?;
    hasta(60, 300, "ana's hello mined", || (anvil.nonce(&wa).ok()? > nonce).then_some(()))?;
    let txs = anvil.txs_entre(desde + 1, anvil.bloque()?)?;
    let de_ana: Vec<_> = txs.iter().filter(|t| t.0 == wa.to_lowercase()).collect();
    c.exigir(
        de_ana.len() == 1 && de_ana[0].1 == charla && de_ana[0].2 == LARGO_SALUDO,
        format!("ana: say hi → one tx of {LARGO_SALUDO} bytes (her FrodoKEM public key) to the chat's address {}", corto(&charla)),
    )?;
    // Una tercera wallet manda un saludo bien formado a la misma dirección, antes de que bea abra la suya.
    let ajeno = super::mandar_desde(&anvil, super::CUENTA_0.0, &lugar.direccion, &saludo(&[0x55; 32]))?;
    c.ok(format!("the harness sent a well-formed hello to the chat from anvil's account 0: tx {}", &ajeno[..10]));

    // bea abre la suya después, con la dirección de ana: encuentra el saludo de ana y le toca responder.
    let r = b.op("crear_directo", json!({ "con": wa, "cadena": anvil.cadena, "wallet": wb, "nombre": "ana" }))?;
    c.ok(format!("bea: + new → kind 1:1 → ana's address (waiting: {})", r["espera"]));
    hasta(60, 300, "bea: ana's hello", || b.op("estado", json!({})).ok().filter(|e| e["elegida"]["responder"] == true && e["caja"] == false))?;
    c.ok("bea: finds ana's hello from block 1 on: \"answer · 1 tx\", still no message box");
    let desde = anvil.bloque()?;
    let nonce = anvil.nonce(&wb)?;
    let boton = b.op("saludar", json!({}))?;
    c.igual(boton.as_str(), Some("answer · 1 tx"), "bea: answers ana's hello")?;
    hasta(60, 300, "bea's answer mined", || (anvil.nonce(&wb).ok()? > nonce).then_some(()))?;
    let txs = anvil.txs_entre(desde + 1, anvil.bloque()?)?;
    let de_bea: Vec<_> = txs.iter().filter(|t| t.0 == wb.to_lowercase()).collect();
    c.exigir(
        de_bea.len() == 1 && de_bea[0].1 == charla && de_bea[0].2 == LARGO_RESPUESTA_PQ,
        format!("bea: one tx of {LARGO_RESPUESTA_PQ} bytes (what she encapsulated for ana's key) to the chat's address"),
    )?;
    // Con el saludo y la respuesta en la cadena, las dos tienen la caja.
    for x in [&mut a, &mut b] {
        hasta(60, 300, &format!("{}: the chat is set up", x.rol), || x.op("estado", json!({})).ok().filter(|e| e["elegida"]["escribir"] == true && e["caja"] == true && e["nudge"] == true))?;
        c.ok(format!("{}: hello and answer are on chain: the message box (and nudge)", x.rol));
    }
    let linea = format!("{} is here · only you two can read this chat", corto(&wb));
    a.op("esperar_linea", json!({ "linea": linea }))?;
    c.ok(format!("ana: \"{linea}\""));
    texto_de_a(c, &mut b, &mut a, &wb, "hola ana, soy bea", None)?;
    texto_de_a(c, &mut a, &mut b, &wa, "hola bea", None)?;

    // La tercera wallet manda basura a la dirección de la charla: no deja nada en ninguna.
    let intrusa = super::mandar_desde(&anvil, super::CUENTA_0.0, &lugar.direccion, &[0x42; 112])?;
    c.ok(format!("the harness sent 112 bytes to the chat from anvil's account 0: tx {}", &intrusa[..10]));
    texto_de_a(c, &mut b, &mut a, &wb, "sigo acá", None)?;
    for x in [&mut a, &mut b] {
        let m = x.op("mensajes", json!({}))?;
        c.igual(m.as_array().map(Vec::len), Some(3), format!("{}: three messages, nothing from the third wallet", x.rol))?;
    }

    // Cerrar y abrir: lo de la charla quedó guardado.
    let dir_a = a.dir.clone();
    a.salir()?;
    let mut a = App::en(c, "ana", &dir_a, Opciones::default())?;
    a.op("entrar", json!({ "contrasena": CLAVE_A }))?;
    a.op("al_dia", json!({}))?;
    texto_de_a(c, &mut a, &mut b, &wa, "de nuevo", None)?;
    Ok(())
}
