//! voz: notas de voz con el micrófono de mentira (un tono, 8 veces más rápido que el reloj) y el parlante
//! de mentira (anota lo que suena). Una corta (una transacción) de ana a bea y una larga (varias) de bea a
//! ana: la cuenta regresiva, la vista previa con lo que cuesta, el botón de mandar, la nota confirmada;
//! del otro lado llega entera (Opus en WebM), con la misma duración, y suena lo que dura (no silencio).

use serde_json::json;

use super::{cadena_de, dos_en_una_sala};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

fn nota(c: &Corrida, de: &mut App, a: &mut App, wallet_de: &str, segundos: f64, cuantas: u64) -> R<()> {
    let g = de.op("grabar", json!({ "segundos": segundos }))?;
    let (ds, txs) = (g["ds"].as_u64().unwrap_or(0), g["txs"].as_u64().unwrap_or(0));
    c.exigir(g["al_empezar"] == "25:00" && g["despues"].as_str().is_some_and(|d| d != "25:00"), format!("{}: voice → countdown {} → {}", de.rol, g["al_empezar"], g["despues"]))?;
    c.exigir(ds as f64 / 10.0 >= segundos && (ds as f64 / 10.0) < segundos + 10.0, format!("{}: stop → a {:.1} s note ({} bytes), preview \"{}\" with its cost ({} wei)", de.rol, ds as f64 / 10.0, g["bytes"], g["previa"].as_str().unwrap_or_default(), g["costo"].as_str().unwrap_or("?")))?;
    let boton = if txs > 1 { format!("send {txs} txs") } else { "send".into() };
    c.igual(g["boton"].as_str(), Some(boton.as_str()), format!("{}: the send button says \"{boton}\"", de.rol))?;
    let n = de.op("mandar_nota", json!({}))?;
    c.igual(n["marcos"].as_u64(), Some(txs), format!("{}: sent and confirmed in {txs} transaction(s)", de.rol))?;
    let r = a.op("esperar_nota", json!({ "cuantas": cuantas }))?;
    c.igual((r["ds"].as_u64(), r["codec"].as_u64(), r["marcos"].as_u64()), (Some(ds), Some(1), Some(txs)), format!("{}: the note arrives whole: Opus/WebM, same duration, {txs} transaction(s)", a.rol))?;
    c.igual(r["quien"].as_str(), Some(corto(wallet_de).as_str()), format!("{}: from {}", a.rol, corto(wallet_de)))?;
    let e = a.op("escuchar_nota", json!({}))?;
    let s = e["segundos"].as_f64().unwrap_or(0.0);
    c.exigir((s - ds as f64 / 10.0).abs() < 0.35 && e["energia"].as_f64().unwrap_or(0.0) > 0.003 && e["tasa"] == 48_000, format!("{}: ► plays it (■ while playing): {s:.2} s at 48 kHz, energy {:.4}", a.rol, e["energia"].as_f64().unwrap_or(0.0)))?;
    Ok(())
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(4, 0), &[])?;
    let x8 = Opciones { microfono_x: Some(8.0), ..Default::default() };
    let mut s = dos_en_una_sala(c, &anvil, "voces", x8.clone(), x8)?;
    nota(c, &mut s.a, &mut s.b, &s.wa, 4.0, 1)?;
    nota(c, &mut s.b, &mut s.a, &s.wb, 75.0, 1)?;
    let m = s.a.op("mensajes", json!({}))?;
    c.igual(m.as_array().map(|v| v.iter().filter(|x| x["tipo"] == "nota").count()), Some(2), "ana: the two voice notes in the chat")?;
    nota(c, &mut s.a, &mut s.b, &s.wa, 2.0, 2)?;
    Ok(())
}
