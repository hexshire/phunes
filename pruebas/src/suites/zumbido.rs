//! zumbido: la cadena arranca con el reloj 15 minutos atrasado. Con bea cerrada, ana zumba (un zumbido
//! viejo: la hora de su bloque quedó atrás) y escribe; bea abre, se pone al día pasando ese bloque y no
//! pasa nada (ni sacudida, ni sonido, ni aviso); otro viejo con bea mirando, tampoco. Con el reloj al día:
//! un zumbido sacude la ventana de bea, suena (el parlante de mentira) y avisa en la app quién fue (con el
//! nombre de la agenda, si lo hay), sin aviso del sistema porque tiene el foco; a ana, que lo mandó, no la
//! sacude; sin el foco, también el aviso del sistema ("Phunes · <sala>" / "nudge", con sonido). Ningún
//! zumbido deja nada en el chat.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::{CLAVE_B, cadena_de, dos_en_una_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto};

fn ahora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn hecho(x: &mut App) -> R<(u64, u64)> {
    let z = x.op("zumbido_hecho", json!({}))?;
    Ok((z["sacudidas"].as_u64().unwrap_or(99), z["zumbidos"].as_u64().unwrap_or(99)))
}

fn avisos(x: &mut App) -> R<usize> {
    Ok(x.op("avisos", json!({}))?.as_array().map_or(99, Vec::len))
}

pub fn correr(c: &Corrida) -> R<()> {
    let atrasado = (ahora() - 900).to_string();
    let anvil = Anvil::nuevo(c, cadena_de(5, 0), &["--timestamp".into(), atrasado])?;
    let mut s = dos_en_una_sala(c, &anvil, "timbre", Opciones::default(), Opciones::default())?;
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "hola", None)?;

    // ═══ un zumbido viejo, leído al abrir: nada ═══
    let dir_b = s.b.dir.clone();
    s.b.salir()?;
    s.a.op("zumbido", json!({}))?;
    c.ok("ana: nudge → \"nudge sent\" (bea is closed)");
    let viejo = anvil.bloque()?;
    let bloque = anvil.rpc("eth_getBlockByNumber", json!([format!("0x{viejo:x}"), false]))?;
    let edad = ahora().saturating_sub(crate::numero(&bloque["timestamp"]).unwrap_or(0));
    c.exigir(edad > 800, format!("that nudge is in block #{viejo}, whose time is {edad} s old"))?;
    s.a.op("mandar", json!({ "texto": "después del zumbido viejo" }))?;
    let mut b = App::en(c, "bea", &dir_b, Opciones::default())?;
    b.op("entrar", json!({ "contrasena": CLAVE_B }))?;
    b.op("elegir_sala", json!({ "nombre": "timbre" }))?;
    b.op("esperar_texto", json!({ "texto": "después del zumbido viejo" }))?;
    b.op("leido_hasta", json!({ "bloque": viejo }))?;
    b.op("no_llega", json!({ "texto": "-", "segundos": 3 }))?;
    c.ok(format!("bea: reopened and caught up past block #{viejo}"));
    c.igual(hecho(&mut b)?, (0, 0), "bea: the old nudge did not shake the window nor sound")?;
    c.exigir(b.op("hay_parte", json!({ "parte": "nudged you" }))? == false, "bea: no \"… nudged you\"")?;
    c.igual(avisos(&mut b)?, 0, "bea: no system notification")?;
    // Otro viejo, con bea mirando.
    s.a.op("zumbido", json!({}))?;
    let viejo = anvil.bloque()?;
    b.op("leido_hasta", json!({ "bloque": viejo }))?;
    b.op("no_llega", json!({ "texto": "-", "segundos": 3 }))?;
    c.igual(hecho(&mut b)?, (0, 0), "bea: an old nudge read live does nothing either")?;

    // ═══ el reloj al día: zumbidos de ahora ═══
    anvil.rpc("anvil_setTime", json!([ahora()]))?;
    anvil.minar()?;
    c.ok("the chain clock is now on time");
    s.a.op("zumbido", json!({}))?;
    let quien = format!("{} nudged you", corto(&s.wa));
    let t = b.op("esperar_zumbido", json!({ "texto": quien }))?;
    c.igual(t.as_str(), Some(quien.as_str()), "bea: the app says who nudged")?;
    c.igual(hecho(&mut b)?, (1, 1), "bea: the window shook and the buzz sounded")?;
    c.igual(avisos(&mut b)?, 0, "bea: with the focus, no system notification")?;
    c.igual(hecho(&mut s.a)?.0, 0, "ana (who sent it): no shake")?;
    // Con nombre en la agenda.
    b.op("agendar", json!({ "texto": "hola", "nombre": "ana" }))?;
    c.ok("bea: names ana from her message");
    s.a.op("zumbido", json!({}))?;
    b.op("esperar_zumbido", json!({ "texto": "ana nudged you" }))?;
    c.ok("bea: \"ana nudged you\" (the name bea gave her)");
    c.igual(hecho(&mut b)?, (2, 2), "bea: shook and sounded again")?;
    // Sin el foco: el aviso del sistema.
    b.op("foco", json!({ "si": false }))?;
    s.a.op("zumbido", json!({}))?;
    let a = b.op("esperar_aviso", json!({ "titulo": "Phunes · timbre", "cuerpo": "nudge" }))?;
    c.igual(a["sonido"].clone(), Value::Bool(true), "bea (without the focus): system notification \"Phunes · timbre\" / \"nudge\", with sound")?;
    c.igual(hecho(&mut b)?, (3, 3), "bea: shook and sounded")?;
    b.op("foco", json!({ "si": true }))?;
    // Nada en el chat.
    for x in [&mut s.a, &mut b] {
        let m = x.op("mensajes", json!({}))?;
        c.igual(m.as_array().map(Vec::len), Some(2), format!("{}: the nudges left nothing in the chat (2 messages)", x.rol))?;
    }
    Ok(())
}
