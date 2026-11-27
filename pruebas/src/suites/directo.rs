//! directo: una charla de a dos, sin invitación. ana y bea hacen cada una su wallet (en los ajustes) y se
//! pasan las direcciones. ana abre la charla con la de bea: sin caja, esperando su clave; saluda (una tx de
//! 112 bytes a la dirección de la charla, la que sale de las dos direcciones). bea abre la suya con la de
//! ana, después: lee la dirección desde el bloque 1, encuentra el saludo y ya puede escribir. Con su primer
//! mensaje a ana le llega la clave de bea: la línea, el mensaje y la caja. Charlan; una tercera wallet que
//! manda a la misma dirección no deja nada. Cerrar y abrir: sigue la charla.

use phunes_nucleo::sala5::lugar_directo;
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
    c.exigir(r["espera"] == true && r["wallet"].as_str() == Some(wa.as_str()), format!("ana: + new → kind 1:1 → bea's address: no invite, waiting for her key ({})", r["nombre"]))?;
    c.igual(r["nombre"].as_str(), Some(corto(&wb).as_str()), "ana: with no name, the chat takes bea's short address")?;
    let e = a.op("estado", json!({}))?;
    c.exigir(e["caja"] == false && e["elegida"]["directo"] == true, "ana: no message box until bea's key arrives")?;
    // ana saluda: una tx chica a la dirección de la charla.
    let desde = anvil.bloque()?;
    let nonce = anvil.nonce(&wa)?;
    a.op("saludar", json!({}))?;
    hasta(60, 300, "ana's hello mined", || (anvil.nonce(&wa).ok()? > nonce).then_some(()))?;
    let txs = anvil.txs_entre(desde + 1, anvil.bloque()?)?;
    let saludo: Vec<_> = txs.iter().filter(|t| t.0 == wa.to_lowercase()).collect();
    c.exigir(saludo.len() == 1 && saludo[0].1 == charla && saludo[0].2 == 112, format!("ana: say hi → one tx of 112 bytes to the chat's address {}", corto(&charla)))?;

    // bea abre la suya después, con la dirección de ana: encuentra el saludo y ya puede escribir.
    let r = b.op("crear_directo", json!({ "con": wa, "cadena": anvil.cadena, "wallet": wb, "nombre": "ana" }))?;
    c.ok(format!("bea: + new → kind 1:1 → ana's address (waiting: {})", r["espera"]));
    hasta(60, 300, "bea: ana's key from her hello", || b.op("estado", json!({})).ok().filter(|e| e["elegida"]["escribir"] == true && e["caja"] == true))?;
    c.ok("bea: finds ana's hello from block 1 on: the message box shows");
    // bea escribe; a ana le llega su clave con ese mensaje.
    texto_de_a(c, &mut b, &mut a, &wb, "hola ana, soy bea", None)?;
    let linea = format!("{} is here · only you two can read this chat", corto(&wb));
    a.op("esperar_linea", json!({ "linea": linea }))?;
    c.ok(format!("ana: \"{linea}\""));
    let e = a.op("estado", json!({}))?;
    c.exigir(e["caja"] == true && e["nudge"] == true, "ana: the message box (and nudge) once bea's key arrived")?;
    texto_de_a(c, &mut a, &mut b, &wa, "hola bea", None)?;

    // Una tercera wallet manda a la dirección de la charla: no deja nada en ninguna.
    let intrusa = super::mandar_desde(&anvil, super::CUENTA_0.0, &lugar.direccion, &[0x42; 112])?;
    c.ok(format!("the harness sent 112 bytes to the chat from anvil's account 0: tx {}", &intrusa[..10]));
    texto_de_a(c, &mut b, &mut a, &wb, "sigo acá", None)?;
    for x in [&mut a, &mut b] {
        let m = x.op("mensajes", json!({}))?;
        c.igual(m.as_array().map(Vec::len), Some(3), format!("{}: three messages, nothing from the third wallet", x.rol))?;
    }

    // Cerrar y abrir: la clave de bea quedó guardada.
    let dir_a = a.dir.clone();
    a.salir()?;
    let mut a = App::en(c, "ana", &dir_a, Opciones::default())?;
    a.op("entrar", json!({ "contrasena": CLAVE_A }))?;
    a.op("al_dia", json!({}))?;
    texto_de_a(c, &mut a, &mut b, &wa, "de nuevo", None)?;
    Ok(())
}
