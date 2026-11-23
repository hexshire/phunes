//! imagenes + partes: una foto (PNG con grano) mandada en cada modo del deslizador: donde arranca (el mejor
//! JPEG en color que entra en una transacción), 1 bit (el extremo izquierdo), grises y color en el nivel
//! más alto (varias transacciones: un ÍNDICE y sus PARTES); del otro lado llega entera y comprobada, con
//! su miniatura cuadrada, y el visor la abre. En las dos direcciones. Después, una nota de voz que se
//! graba hasta que corta sola en el tope de tamaño (casi 1 MB): sale en el máximo de transacciones de un
//! adjunto (17, debajo del tope de 20 marcos), llega entera y suena.

use serde_json::json;

use super::{cadena_de, dos_en_una_sala};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

const MAX_ADJUNTO: u64 = 1_000_000;
const TROZO: u64 = 61_296;

/// Manda la foto en ese modo y la mira llegar del otro lado. Devuelve las transacciones.
fn una(c: &Corrida, de: &mut App, a: &mut App, wallet_de: &str, png: &str, modo: serde_json::Value, cuantas: u64) -> R<u64> {
    let mut orden = modo.clone();
    orden["archivo"] = json!(png);
    let i = de.op("imagen", orden)?;
    let (txs, formato) = (i["txs"].as_u64().unwrap_or(0), i["formato"].as_u64().unwrap_or(0));
    let boton = if txs > 1 { format!("send {txs} txs") } else { "send".into() };
    c.igual(i["boton"].as_str(), Some(boton.as_str()), format!("{}: img → {modo} → \"{boton}\": formato {formato}, {}×{}, confirmed", de.rol, i["ancho"], i["alto"]))?;
    let r = a.op("esperar_imagen", json!({ "cuantas": cuantas }))?;
    c.igual((r["formato"].as_u64(), r["ancho"].as_u64(), r["alto"].as_u64()), (Some(formato), i["ancho"].as_u64(), i["alto"].as_u64()), format!("{}: the image arrives whole and verified ({} bytes)", a.rol, r["bytes"]))?;
    c.igual(r["marcos"].as_u64(), Some(txs), format!("{}: in {txs} transaction(s)", a.rol))?;
    c.igual(r["quien"].as_str(), Some(corto(wallet_de).as_str()), format!("{}: from {}", a.rol, corto(wallet_de)))?;
    let lado = (r["miniatura"][0].as_f64().unwrap_or(0.0), r["miniatura"][1].as_f64().unwrap_or(0.0));
    c.exigir(lado.0 > 50.0 && (lado.0 - lado.1).abs() < 0.5, format!("{}: square thumbnail ({:.0}×{:.0} pt)", a.rol, lado.0, lado.1))?;
    let v = a.op("visor", json!({}))?;
    let rect = (v["rect"][0].as_f64().unwrap_or(0.0), v["rect"][1].as_f64().unwrap_or(0.0));
    let (w, h) = (i["ancho"].as_f64().unwrap_or(1.0), i["alto"].as_f64().unwrap_or(1.0));
    c.exigir(rect.0 > 100.0 && (rect.0 / rect.1 - w / h).abs() < 0.03, format!("{}: the viewer opens it whole ({:.0}×{:.0} pt, its {w}×{h} shape); Escape closes it", a.rol, rect.0, rect.1))?;
    Ok(txs)
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(3, 0), &[])?;
    let rapido = Opciones { microfono_x: Some(48.0), ..Default::default() };
    let mut s = dos_en_una_sala(c, &anvil, "fotos", rapido.clone(), rapido)?;
    let png = c.dir.join("foto.png").display().to_string();
    s.a.op("png", json!({ "archivo": png, "ancho": 1600, "alto": 1200 }))?;
    // ana → bea, en cada modo.
    let txs = una(c, &mut s.a, &mut s.b, &s.wa, &png, json!({}), 1)?;
    c.igual(txs, 1, "where the slider starts: the best colour JPEG that fits in one transaction")?;
    let i = s.b.op("mensajes", json!({}))?;
    c.igual(i.as_array().map(|v| v.len()), Some(1), "bea: one image in the chat")?;
    una(c, &mut s.a, &mut s.b, &s.wa, &png, json!({ "nivel": "min" }), 2)?;
    let gris = una(c, &mut s.a, &mut s.b, &s.wa, &png, json!({ "nivel": "max", "gris": true }), 3)?;
    let color = una(c, &mut s.a, &mut s.b, &s.wa, &png, json!({ "nivel": "max" }), 4)?;
    c.exigir(color >= 2 && color as usize <= 17, format!("the best colour level goes in {color} transactions (index + parts)"))?;
    c.exigir(gris >= 1, format!("the best gray level: {gris} transaction(s)"))?;
    // Los formatos que llegaron, en orden.
    let m = s.b.op("mensajes", json!({}))?;
    c.igual(m.as_array().map(|v| v.iter().filter(|x| x["tipo"] == "imagen" && x["propia"] == false).count()), Some(4), "bea: four images from ana")?;
    // bea → ana, la de más calidad (varias transacciones).
    let png_b = c.dir.join("foto_b.png").display().to_string();
    s.b.op("png", json!({ "archivo": png_b, "ancho": 1300, "alto": 1300 }))?;
    let txs_b = una(c, &mut s.b, &mut s.a, &s.wb, &png_b, json!({ "nivel": "max" }), 1)?;
    c.exigir(txs_b >= 2, format!("bea → ana: {txs_b} transactions"))?;

    // partes: la nota más larga que entra (corta sola en el tope de tamaño).
    let g = s.a.op("grabar", json!({ "hasta_el_tope": true, "espera": 300 }))?;
    let (bytes, txs, ds) = (g["bytes"].as_u64().unwrap_or(0), g["txs"].as_u64().unwrap_or(0), g["ds"].as_u64().unwrap_or(0));
    c.exigir(bytes > 900_000 && bytes <= MAX_ADJUNTO, format!("ana: voice → the recording stops by itself at the size cap: {bytes} bytes ({} s)", ds / 10))?;
    c.igual(txs, bytes.div_ceil(TROZO), format!("ana: \"{}\" ({txs} transactions: index + parts, max 20)", g["boton"].as_str().unwrap_or_default()))?;
    c.exigir((15..=20).contains(&txs), "near the 20-transaction cap")?;
    let antes = anvil.bloque()?;
    let n = s.a.op("mandar_nota", json!({ "espera": 300 }))?;
    c.igual(n["marcos"].as_u64(), Some(txs), format!("ana: the voice note went out in {txs} transactions, confirmed"))?;
    let enviadas = anvil.txs_entre(antes + 1, anvil.bloque()?)?.into_iter().filter(|t| t.0 == s.wa.to_lowercase()).count() as u64;
    c.igual(enviadas, txs, "the chain has exactly those transactions from ana")?;
    let r = s.b.op("esperar_nota", json!({ "espera": 300 }))?;
    c.igual((r["bytes"].as_u64(), r["marcos"].as_u64(), r["ds"].as_u64()), (Some(bytes), Some(txs), Some(ds)), "bea: the voice note arrives whole (all its parts)")?;
    let e = s.b.op("escuchar_nota", json!({ "espera": 300 }))?;
    let segundos = e["segundos"].as_f64().unwrap_or(0.0);
    c.exigir((segundos - ds as f64 / 10.0).abs() < 0.5 && e["energia"].as_f64().unwrap_or(0.0) > 0.003, format!("bea: ► decodes and plays it: {segundos:.1} s of sound"))?;
    Ok(())
}
