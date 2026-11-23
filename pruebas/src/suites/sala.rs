//! sala: lo que solo puede hacer quien creó la sala. ana la crea, bea y cata entran y las tres escriben.
//! bea y cata no tienen "new key", "move" ni "remove" (y la ventana lo dice); ana sí. ana cambia la clave:
//! las tres siguen. ana saca a bea: cata lee lo nuevo, bea no (y su caja queda cerrada). ana muda la sala
//! a otra cadena (un segundo anvil, otro chain id, con "other…"): cata pone el nodo con "add node" y la
//! sigue, con la conversación de antes; los mensajes nuevos están en la otra cadena.

use serde_json::json;

use super::{app_con_contrasena, cadena_de, dos_en_una_sala, texto_de_a, unirse};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, hasta};

fn sin_mando(c: &Corrida, x: &mut App) -> R<()> {
    let v = x.op("sala", json!({}))?;
    c.exigir(v["admin"] == false && v["solo_quien_creo"] == true, format!("{}: the room window says only the creator can move it or change the key", x.rol))?;
    c.exigir(v["nueva_clave"] == false && v["mudar"] == false && v["quitar"] == 0, format!("{}: no \"new key\", \"move\" or \"remove\" there", x.rol))
}

pub fn correr(c: &Corrida) -> R<()> {
    let uno = Anvil::nuevo(c, cadena_de(7, 0), &[])?;
    let otro = Anvil::nuevo(c, cadena_de(7, 1), &[])?;
    let mut s = dos_en_una_sala(c, &uno, "club", Opciones::default(), Opciones::default())?;
    let mut cata = app_con_contrasena(c, "cata", "the password of cata", Opciones::default())?;
    let wc = unirse(c, &mut cata, &uno, &s.archivo, "club")?;
    cata.op("al_dia", json!({}))?;
    // Las tres escriben (quien nunca escribió queda afuera de una clave nueva).
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "hola a todas", None)?;
    cata.op("esperar_texto", json!({ "texto": "hola a todas" }))?;
    texto_de_a(c, &mut s.b, &mut cata, &s.wb, "soy bea", None)?;
    texto_de_a(c, &mut cata, &mut s.a, &wc, "soy cata", None)?;
    s.b.op("esperar_texto", json!({ "texto": "soy cata" }))?;

    // Solo quien creó la sala.
    sin_mando(c, &mut s.b)?;
    sin_mando(c, &mut cata)?;
    let v = s.a.op("sala", json!({}))?;
    c.exigir(v["admin"] == true && v["nueva_clave"] == true && v["mudar"] == true && v["quitar"] == 2, "ana (creator): \"new key\", \"move\" and a \"remove\" for each of the other two")?;
    c.igual(v["personas"].as_array().map(Vec::len), Some(3), "ana: 3 people")?;

    // Clave nueva para todas.
    let t = s.a.op("clave", json!({}))?;
    c.igual(t.as_str(), Some("sure? keeps 3 of 3"), "ana: new key, second tap: \"sure? keeps 3 of 3\"; confirmed")?;
    for x in [&mut s.b, &mut cata] {
        x.op("esperar_linea", json!({ "linea": "new key" }))?;
        c.ok(format!("{}: \"new key\"", x.rol));
    }
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "con la clave nueva", None)?;
    cata.op("esperar_texto", json!({ "texto": "con la clave nueva" }))?;
    c.ok("cata: reads with the new key");
    texto_de_a(c, &mut s.b, &mut s.a, &s.wb, "bea sigue", None)?;
    texto_de_a(c, &mut cata, &mut s.a, &wc, "cata sigue", None)?;

    // ana saca a bea.
    let t = s.a.op("quitar", json!({ "wallet": s.wb }))?;
    c.igual(t.as_str(), Some("sure? keeps 2 of 3"), "ana: remove bea, second tap: \"sure? keeps 2 of 3\"; confirmed")?;
    texto_de_a(c, &mut s.a, &mut cata, &s.wa, "ya sin bea", None)?;
    c.ok("cata (stays): reads what comes after");
    s.b.op("no_llega", json!({ "texto": "ya sin bea", "segundos": 12 }))?;
    c.ok("bea (removed): does not get it");
    hasta(60, 500, "bea's box closed", || s.b.op("estado", json!({})).ok().filter(|e| e["elegida"]["escribir"] == false && e["elegida"]["bloqueada"] == true))?;
    c.ok("bea: the key changed without her: the box is replaced by the notice");
    texto_de_a(c, &mut cata, &mut s.a, &wc, "cata con la clave sin bea", None)?;

    // La mudanza a otra cadena.
    for w in [&s.wa, &wc, &s.wb] {
        otro.fondear(w)?;
    }
    let t = s.a.op("mudar", json!({ "cadena": otro.cadena, "url": otro.url }))?;
    c.igual(t.as_str(), Some(format!("sure? move to chain {}", otro.cadena).as_str()), format!("ana: move → other… chain {} and its node → \"you moved the room to chain {}\"", otro.cadena, otro.cadena))?;
    let e = s.a.op("estado", json!({}))?;
    c.igual(e["elegida"]["cadena"].as_u64(), Some(otro.cadena), "ana: the room is on the other chain")?;
    cata.op("esperar_linea", json!({ "linea": format!("room moved to chain {}", otro.cadena) }))?;
    c.ok(format!("cata: \"room moved to chain {}\"", otro.cadena));
    let e = hasta(60, 300, "cata: add node", || cata.op("estado", json!({})).ok().filter(|e| e["elegida"]["sin_nodo"].as_u64() == Some(otro.cadena)))?;
    c.igual(e["elegida"]["sin_nodo"].as_u64(), Some(otro.cadena), "cata: no node for that chain: the header offers \"add node\"")?;
    let nodos = cata.op("nodo", json!({ "url": otro.url }))?;
    c.exigir(nodos.as_array().is_some_and(|v| v.iter().any(|n| n[0] == otro.cadena)), "cata: add node → settings with the chain id filled in → its URL → add")?;
    cata.op("al_dia", json!({}))?;
    let v = texto_de_a(c, &mut s.a, &mut cata, &s.wa, "desde la otra cadena", None)?;
    let tx = s.a.op("esperar_texto", json!({ "texto": "desde la otra cadena", "propia": true }))?;
    let hash = tx["tx"].as_str().or(v["tx"].as_str()).unwrap_or_default().to_string();
    let en_otra = otro.tx(&hash)?;
    c.igual(crate::numero(&en_otra["chainId"]), Some(otro.cadena), format!("that message is a transaction on chain {}", otro.cadena))?;
    c.exigir(uno.tx(&hash)?.is_null(), format!("…and not on chain {}", uno.cadena))?;
    texto_de_a(c, &mut cata, &mut s.a, &wc, "cata en la otra cadena", None)?;
    let textos = cata.op("textos", json!({}))?;
    let tiene = |t: &str| textos.as_array().is_some_and(|v| v.iter().any(|m| m["texto"] == t));
    c.exigir(tiene("hola a todas") && tiene("con la clave nueva") && tiene("ya sin bea"), "cata: the conversation from before is still there")?;
    sin_mando(c, &mut cata)?;
    s.b.op("no_llega", json!({ "texto": "desde la otra cadena", "segundos": 3 }))?;
    c.ok("bea: nothing from the new place either");
    Ok(())
}
