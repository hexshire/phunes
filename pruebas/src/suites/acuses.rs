//! acuses: los acuses de leído son a mano. bea mira los mensajes de ana y no sale nada (ni una
//! transacción, ni ✓✓); toca el ✓ del último: sale una sola transacción (chica, a la sala), no deja nada en
//! ningún chat, y ana ve ✓✓ en lo que va hasta ahí, con quién lo leyó en el título (con el nombre que le
//! dio ana en su agenda). Sobrevive a cerrar y abrir. Lo propio no se marca.

use serde_json::json;

use super::{CLAVE_A, cadena_de, dos_en_una_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

fn marca(x: &mut App, texto: &str) -> R<String> {
    let m = x.op("mensajes", json!({}))?;
    Ok(m.as_array().and_then(|v| v.iter().find(|b| b["texto"] == texto)).map(|b| b["marca"].as_str().unwrap_or_default().to_string()).unwrap_or_default())
}

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(6, 0), &[])?;
    let mut s = dos_en_una_sala(c, &anvil, "leidos", Opciones::default(), Opciones::default())?;
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "uno", None)?;
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "dos", None)?;
    // bea los tiene a la vista: nada sale solo.
    let nonce = anvil.nonce(&s.wb)?;
    s.a.op("no_llega", json!({ "texto": "-", "segundos": 8 }))?;
    c.igual(anvil.nonce(&s.wb)?, nonce, "bea is looking at both messages: no transaction goes out by itself")?;
    c.igual(marca(&mut s.a, "dos")?, "✓".to_string(), "ana: still ✓ (sent), not ✓✓")?;
    let m = s.b.op("mensajes", json!({}))?;
    c.exigir(m.as_array().is_some_and(|v| v.iter().all(|b| b["propia"] == false)), "bea: nothing of its own in the chat")?;
    // ana agenda a bea (para el título).
    texto_de_a(c, &mut s.b, &mut s.a, &s.wb, "hola ana", None)?;
    s.a.op("agendar", json!({ "texto": "hola ana", "nombre": "bea" }))?;
    c.ok("ana: names bea from her message");
    // bea toca el ✓ de "dos": leído hasta ahí.
    let desde = anvil.bloque()?;
    let nonce = anvil.nonce(&s.wb)?;
    s.b.op("acusar", json!({ "texto": "dos" }))?;
    c.ok("bea: ✓ on \"dos\" (mark read)");
    let l = s.a.op("leido", json!({ "texto": "dos" }))?;
    c.exigir(l["titulo"].as_str().is_some_and(|t| t.ends_with(" · read by bea")), format!("ana: ✓✓ on \"dos\"; its title says who: {}", l["titulo"]))?;
    let l = s.a.op("leido", json!({ "texto": "uno" }))?;
    c.exigir(l["titulo"].as_str().is_some_and(|t| t.contains("read by bea")), "ana: ✓✓ on \"uno\" too (read up to the last one)")?;
    c.igual(anvil.nonce(&s.wb)?, nonce + 1, "bea: exactly one transaction")?;
    let txs = anvil.txs_entre(desde + 1, anvil.bloque()?)?;
    let de_bea: Vec<_> = txs.iter().filter(|t| t.0 == s.wb.to_lowercase()).collect();
    c.exigir(de_bea.len() == 1 && de_bea[0].2 <= 512, format!("…a small frame ({} bytes of data)", de_bea.first().map_or(0, |t| t.2)))?;
    for x in [&mut s.a, &mut s.b] {
        let m = x.op("mensajes", json!({}))?;
        c.igual(m.as_array().map(Vec::len), Some(3), format!("{}: the receipt left nothing in the chat", x.rol))?;
    }
    // Lo propio no tiene ✓ para marcar; "hola ana" (de bea) sí, en ana.
    let r = s.a.op("acusar", json!({ "texto": "hola ana", "espera": 20 }));
    c.exigir(r.is_ok(), "ana: ✓ on bea's message works too")?;
    let l = s.b.op("leido", json!({ "texto": "hola ana" }))?;
    c.exigir(l["titulo"].as_str().is_some_and(|t| t.contains(&format!("read by {}", corto(&s.wa)))), format!("bea: ✓✓ on its message, read by {}", corto(&s.wa)))?;
    // Sobrevive a cerrar y abrir.
    let dir = s.a.dir.clone();
    s.a.salir()?;
    let mut a = App::en(c, "ana", &dir, Opciones::default())?;
    a.op("entrar", json!({ "contrasena": CLAVE_A }))?;
    a.op("elegir_sala", json!({ "nombre": "leidos" }))?;
    let l = a.op("leido", json!({ "texto": "dos" }))?;
    c.exigir(l["titulo"].as_str().is_some_and(|t| t.contains("read by bea")), "ana: after reopening, still ✓✓ read by bea")?;
    Ok(())
}
