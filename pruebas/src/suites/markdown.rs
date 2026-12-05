//! markdown + responder: el formato de los mensajes como lo dibuja cada lado (los bloques que arma la lista
//! y el texto que se ve, sin las marcas), lo que parece un programa o un link queda como texto, el tope de
//! 16 000 bytes (uno justo sale en una transacción, comprimido, y llega entero; uno más no sale), y las respuestas: cada
//! lado ve la cita del original, con "you" donde corresponde y sin las marcas del formato.

use serde_json::{Value, json};

use super::{cadena_de, dos_en_una_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::Opciones;
use crate::corrida::{Corrida, R, corto};

fn t(s: &str) -> Value {
    json!({ "t": s })
}

/// Los trozos de texto seguidos, juntos (el árbol puede partir un texto en varios sin que cambie lo que
/// se dibuja).
fn juntar(v: &Value) -> Value {
    match v {
        Value::Array(a) => {
            let mut out: Vec<Value> = vec![];
            for x in a.iter().map(juntar) {
                if let (Some(nuevo), Some(Value::Object(ultimo))) = (x.get("t").and_then(Value::as_str), out.last_mut())
                    && ultimo.len() == 1
                    && let Some(Value::String(previo)) = ultimo.get_mut("t")
                {
                    previo.push_str(nuevo);
                    continue;
                }
                out.push(x);
            }
            Value::Array(out)
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), juntar(x))).collect()),
        otro => otro.clone(),
    }
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(2, 0), &[])?;
    let mut s = dos_en_una_sala(c, &anvil, "formato", Opciones::default(), Opciones::default())?;
    // (lo que se escribe, los bloques que se dibujan, los renglones que se ven tal cual)
    let casos: Vec<(&str, Value, Vec<&str>)> = vec![
        (
            "hola **negrita** y *cursiva*, _también_, __subrayado__, ~~tachado~~ y `código`",
            json!([{ "p": [t("hola "), { "b": [t("negrita")] }, t(" y "), { "i": [t("cursiva")] }, t(", "), { "i": [t("también")] }, t(", "), { "u": [t("subrayado")] }, t(", "), { "s": [t("tachado")] }, t(" y "), { "code": "código" }] }]),
            vec!["hola negrita y cursiva, también, subrayado, tachado y código"],
        ),
        ("**negrita con *cursiva* adentro**", json!([{ "p": [{ "b": [t("negrita con "), { "i": [t("cursiva")] }, t(" adentro")] }] }]), vec!["negrita con cursiva adentro"]),
        (
            "> una cita\n- uno\n- *dos*\n```rust\nlet x = 1; // **no es negrita**\n```",
            json!([{ "quote": [t("una cita")] }, { "list": [[t("uno")], [{ "i": [t("dos")] }]] }, { "pre": "let x = 1; // **no es negrita**" }]),
            vec!["una cita", "uno", "dos", "let x = 1; // **no es negrita**"],
        ),
        (
            "**sin cerrar <img src=x onerror=alert(1)> [x](javascript:alert(1)) https://example.com/a_b_c*d",
            json!([{ "p": [t("**sin cerrar <img src=x onerror=alert(1)> [x](javascript:alert(1)) https://example.com/a_b_c*d")] }]),
            vec!["**sin cerrar <img src=x onerror=alert(1)> [x](javascript:alert(1)) https://example.com/a_b_c*d"],
        ),
        ("\\*sin cursiva\\* y \\`sin código\\`", json!([{ "p": [t("*sin cursiva* y `sin código`")] }]), vec!["*sin cursiva* y `sin código`"]),
    ];
    for (i, (texto, bloques, visibles)) in casos.iter().enumerate() {
        let (de, a, w) = if i % 2 == 0 { (&mut s.a, &mut s.b, s.wa.clone()) } else { (&mut s.b, &mut s.a, s.wb.clone()) };
        texto_de_a(c, de, a, &w, texto, None)?;
        for x in [&mut *de, &mut *a] {
            let f = x.op("formato", json!({ "texto": texto }))?;
            c.igual(juntar(&f["bloques"]), juntar(bloques), format!("{}: drawn as {}", x.rol, bloques))?;
            for v in visibles {
                c.exigir(x.op("hay", json!({ "rotulo": v }))? == true, format!("{}: the line reads \"{v}\" (no marks)", x.rol))?;
            }
        }
    }
    // El tope: 16 001 bytes no salen; con una letra menos (16 000) sale en una transacción y llega entero.
    let justo = format!("{}{}", "ñ".repeat(7_999), "xx");
    c.igual(justo.len(), 16_000, "a 16 000-byte text")?;
    let pasado = format!("{justo}x");
    let nonce = anvil.nonce(&s.wa)?;
    let e = s.a.op("escribir", json!({ "texto": pasado }))?;
    c.igual(e["cuenta"].as_str(), Some("16001/16000"), "ana: 16 001 bytes: the counter says so (in red)")?;
    c.exigir(e["caja"].as_str().is_some_and(|t| t.len() == 16_001), "ana: Enter does not send it: the text stays in the box")?;
    s.b.op("no_llega", json!({ "texto": pasado, "segundos": 4 }))?;
    c.igual(anvil.nonce(&s.wa)?, nonce, "ana: nothing went out")?;
    let e = s.a.op("tecla", json!({ "tecla": "Backspace", "caja": true }))?;
    c.igual(e["caja"].as_str().map(str::len), Some(16_000), "ana: one letter less: 16 000 bytes")?;
    let antes = anvil.bloque()?;
    s.a.op("tecla", json!({ "tecla": "Enter", "caja": true }))?;
    s.a.op("esperar_confirmado", json!({ "texto": justo }))?;
    c.ok("ana: Enter: sent and confirmed");
    let v = s.b.op("esperar_texto", json!({ "texto": justo }))?;
    c.igual(v["quien"].as_str(), Some(corto(&s.wa).as_str()), "bea: the 16 000-byte text arrives whole")?;
    let txs = anvil.txs_entre(antes + 1, anvil.bloque()?)?;
    let de_ana: Vec<_> = txs.iter().filter(|t| t.0 == s.wa.to_lowercase()).collect();
    // Se repite mucho: va comprimido, en mucho menos que sus 16 000 bytes.
    c.exigir(
        de_ana.len() == 1 && de_ana[0].2 < 1_000,
        format!("ana: it went in one transaction, compressed ({} bytes of data for 16 000 of text)", de_ana.first().map_or(0, |t| t.2)),
    )?;
    // Respuestas, en las dos direcciones.
    let original = "¿dónde nos vemos? **a las 8**";
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, original, None)?;
    let r = s.b.op("responder", json!({ "a": original, "texto": "en la plaza" }))?;
    c.igual(r["cita"].as_str(), Some(format!("↩ {}: ¿dónde nos vemos? a las 8", corto(&s.wa)).as_str()), "bea: ↩ on ana's message: its reply quotes it (plain, no marks)")?;
    let v = s.a.op("esperar_texto", json!({ "texto": "en la plaza" }))?;
    c.igual(v["cita"].as_str(), Some("↩ you: ¿dónde nos vemos? a las 8"), "ana: the reply arrives quoting its own message as \"you\"")?;
    let r = s.a.op("responder", json!({ "a": "en la plaza", "texto": "dale" }))?;
    c.igual(r["cita"].as_str(), Some(format!("↩ {}: en la plaza", corto(&s.wb)).as_str()), "ana: ↩ on bea's reply: quoted")?;
    let v = s.b.op("esperar_texto", json!({ "texto": "dale" }))?;
    c.igual(v["cita"].as_str(), Some("↩ you: en la plaza"), "bea: ana's reply quotes bea's message as \"you\"")?;
    // Un texto sin respuesta no trae cita.
    let v = texto_de_a(c, &mut s.b, &mut s.a, &s.wb, "sin cita", None)?;
    c.igual(v["cita"].clone(), Value::Null, "ana: a plain message has no quote")?;
    Ok(())
}
