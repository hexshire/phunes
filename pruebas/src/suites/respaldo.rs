//! respaldo + identidad + temas: ana tiene dos salas con dos wallets (una nueva, con nombre), agenda a
//! bea (los nombres no viajan: bea sigue viendo la dirección corta de ana y nadie ve el nombre que le dio
//! otro), un nodo propio y un tema importado. "export chats" da un `PHUNES-BACKUP:` cifrado; "restore
//! backup" en una app vacía (otra carpeta) trae las salas, las wallets con sus nombres, la agenda, el nodo
//! y el tema, y la historia se lee de nuevo de la cadena (lo de ana es "you"). Desde la copia se escribe
//! con la misma wallet; el menú de wallets ("new") y la agenda (desde la ventana de la sala) andan.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{CLAVE_A, cadena_de, dos_en_una_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

fn wallets(v: &Value) -> BTreeSet<(String, String, u64)> {
    v.as_array().map_or_else(BTreeSet::new, |w| w.iter().map(|x| (x["direccion"].as_str().unwrap_or_default().to_string(), x["nombre"].as_str().unwrap_or_default().to_string(), x["salas"].as_u64().unwrap_or(0))).collect())
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(8, 0), &[])?;
    let mut s = dos_en_una_sala(c, &anvil, "amigos", Opciones::default(), Opciones::default())?;
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "hola bea", None)?;
    texto_de_a(c, &mut s.b, &mut s.a, &s.wb, "hola ana", None)?;

    // La agenda: cada uno nombra a los demás; los nombres no viajan.
    s.a.op("agendar", json!({ "texto": "hola ana", "nombre": "bea" }))?;
    c.ok("ana: names bea from her message");
    let v = s.b.op("esperar_texto", json!({ "texto": "hola bea" }))?;
    c.igual(v["quien"].as_str(), Some(corto(&s.wa).as_str()), "bea: ana is still her short address (names never travel)")?;
    let e = s.b.op("estado", json!({}))?;
    c.igual(e["agenda"].as_object().map(|o| o.len()), Some(0), "bea: her contacts are empty")?;

    // Otra sala, con una wallet nueva con nombre.
    let n = s.a.op("crear_sala", json!({ "nombre": "solo", "cadena": anvil.cadena, "wallet": "new wallet", "nombre_wallet": "segunda" }))?;
    let w2 = n["wallet"].as_str().unwrap_or_default().to_string();
    c.exigir(w2.len() == 42 && w2 != s.wa, format!("ana: a second room \"solo\" with a new wallet \"segunda\" ({w2})"))?;
    anvil.fondear(&w2)?;
    s.a.op("saldo", json!({}))?;
    s.a.op("mandar", json!({ "texto": "nota para mí" }))?;
    c.ok("ana: writes in \"solo\" with the second wallet");
    let wa_lista = s.a.op("wallets", json!({}))?;
    let nombres: BTreeSet<String> = wallets(&wa_lista).into_iter().map(|w| w.1).collect();
    c.exigir(wallets(&wa_lista).len() == 2 && nombres.contains("segunda") && wallets(&wa_lista).iter().all(|w| w.2 == 1), format!("ana: settings → wallets: two, one room each ({nombres:?})"))?;

    // Un tema importado.
    let base = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../cliente/src/temas/dark.json")).map_err(|e| e.to_string())?;
    let ocean = base.replacen("\"name\": \"dark\"", "\"name\": \"ocean\"", 1).replacen("\"surface\": \"#171c22\"", "\"surface\": \"#123456\"", 1);
    c.exigir(ocean.contains("\"ocean\"") && ocean.contains("#123456"), "a theme file \"ocean\"")?;
    let archivo_tema = c.dir.join("ocean.json");
    std::fs::write(&archivo_tema, ocean).map_err(|e| e.to_string())?;
    let t = s.a.op("importar_tema", json!({ "archivo": archivo_tema }))?;
    c.exigir(t["tema"] == "ocean" && t["temas"] == json!(["ocean"]), "ana: settings → theme → import → choose file: \"ocean\" is in the list and in use")?;
    let fondo_a = s.a.op("tema", json!({ "nombre": "ocean" }))?;
    c.exigir(fondo_a["fondo"].as_str().is_some_and(|f| f.to_lowercase().contains("123456")), format!("ana: its colours are on screen ({})", fondo_a["fondo"]))?;

    // El respaldo.
    let archivo = s.a.op("exportar_respaldo", json!({}))?.as_str().unwrap_or_default().to_string();
    let texto = std::fs::read_to_string(&archivo).map_err(|e| e.to_string())?;
    c.exigir(texto.starts_with("PHUNES-BACKUP:"), "ana: settings → export chats: a PHUNES-BACKUP: file")?;
    c.exigir(!["amigos", "solo", "bea", "segunda", "ocean", "hola"].iter().any(|p| texto.contains(p)), "…encrypted: no room, contact, wallet or theme name in it")?;
    let estado_a = s.a.op("estado", json!({}))?;
    s.a.salir()?;

    // Otra app, vacía: "restore backup".
    let mut copia = App::nueva(c, "copia", Opciones::default())?;
    let salas = copia.op("restaurar", json!({ "archivo": archivo, "contrasena": CLAVE_A }))?;
    let salas: BTreeSet<String> = salas.as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    c.igual(salas, ["amigos".to_string(), "solo".to_string()].into(), "copy: restore backup with ana's password: both rooms")?;
    let e = copia.op("estado", json!({}))?;
    c.igual(wallets(&json!(e["wallets"])), wallets(&estado_a["wallets"]), "copy: the same wallets, with their names")?;
    c.igual(&e["agenda"], &estado_a["agenda"], "copy: the same contacts (bea)")?;
    c.exigir(e["agenda"].get(s.wb.to_lowercase()).and_then(Value::as_str) == Some("bea"), "…bea by her wallet")?;
    c.igual(&e["nodos"], &json!([[anvil.cadena, anvil.url]]), "copy: the node of the chain")?;
    c.igual(&e["temas"], &json!(["ocean"]), "copy: the imported theme")?;
    copia.op("elegir_sala", json!({ "nombre": "amigos" }))?;
    let v = copia.op("esperar_texto", json!({ "texto": "hola ana" }))?;
    c.igual(v["quien"].as_str(), Some("bea"), "copy: the history is read again from the chain; bea by her name")?;
    let v = copia.op("esperar_texto", json!({ "texto": "hola bea", "propia": true }))?;
    c.exigir(v["propia"] == true && v["quien"] == "you", "copy: ana's messages are its own (\"you\")")?;
    copia.op("elegir_sala", json!({ "nombre": "solo" }))?;
    let v = copia.op("esperar_texto", json!({ "texto": "nota para mí", "propia": true }))?;
    c.exigir(v["propia"] == true, "copy: the second room too, with the second wallet")?;
    let t = copia.op("tema", json!({ "nombre": "ocean" }))?;
    c.igual(&t["fondo"], &fondo_a["fondo"], "copy: \"ocean\" looks the same")?;
    // Escribe con la misma wallet que ana.
    copia.op("elegir_sala", json!({ "nombre": "amigos" }))?;
    copia.op("al_dia", json!({}))?;
    texto_de_a(c, &mut copia, &mut s.b, &s.wa, "escribo desde la copia", None)?;
    c.ok("bea: it comes from ana's wallet");
    // El menú de wallets y la agenda.
    let w = copia.op("wallets", json!({ "nueva": true }))?;
    c.igual(w.as_array().map(Vec::len), Some(3), "copy: wallets → new: a third wallet")?;
    let personas = copia.op("agendar_persona", json!({ "wallet": s.wb, "nombre": "beatriz" }))?;
    c.exigir(personas.as_array().is_some_and(|v| v.iter().any(|p| p == "beatriz")), "copy: room window → people → name: bea is now \"beatriz\"")?;
    let v = copia.op("esperar_texto", json!({ "texto": "hola ana" }))?;
    c.igual(v["quien"].as_str(), Some("beatriz"), "copy: her messages say \"beatriz\"")?;
    let e = s.b.op("estado", json!({}))?;
    c.igual(e["agenda"].as_object().map(|o| o.len()), Some(0), "bea: still no names (they never travel)")?;
    Ok(())
}
