//! humo: lo básico de punta a punta. Dos apps (ana y bea), cada una con su contraseña; ana pone el nodo
//! de la cadena en los ajustes, crea la sala y guarda la invitación en un `.phunes`; bea entra con ese
//! archivo ("join" → "choose file", que le ofrece el nodo que trae); las dos con gas; texto en las dos
//! direcciones; la lista de salas y las personas; ana cierra y vuelve a abrir con su contraseña y todo
//! sigue ahí, y escribe de nuevo.

use serde_json::json;

use super::{CLAVE_A, cadena_de, dos_en_una_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, corto, hasta};

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(1, 0), &[])?;
    let mut s = dos_en_una_sala(c, &anvil, "plaza", Opciones::default(), Opciones::default())?;
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, "hola desde ana", None)?;
    texto_de_a(c, &mut s.b, &mut s.a, &s.wb, "hola desde bea, ¿me ves?", None)?;
    let otra_linea = "dos renglones:\nel segundo";
    texto_de_a(c, &mut s.a, &mut s.b, &s.wa, otra_linea, None)?;
    // Las dos ven lo mismo, en el mismo orden; lo propio es "you".
    for (x, propio) in [(&mut s.a, "hola desde ana"), (&mut s.b, "hola desde bea, ¿me ves?")] {
        let t = x.op("textos", json!({}))?;
        let textos: Vec<&str> = t.as_array().map(|v| v.iter().filter_map(|m| m["texto"].as_str()).collect()).unwrap_or_default();
        c.igual(textos, vec!["hola desde ana", "hola desde bea, ¿me ves?", otra_linea], format!("{}: the three messages, in order", x.rol))?;
        let mio = t.as_array().and_then(|v| v.iter().find(|m| m["texto"] == propio).cloned()).unwrap_or_default();
        c.exigir(mio["propia"] == true && mio["quien"] == "you" && mio["estado"] == "confirmado", format!("{}: its own message is \"you\", confirmed", x.rol))?;
        let e = x.op("estado", json!({}))?;
        c.igual(e["elegida"]["personas"].as_u64(), Some(2), format!("{}: 2 people in the room", x.rol))?;
        let salas = x.op("salas", json!({}))?;
        c.igual(salas[0]["nombre"].as_str(), Some("plaza"), format!("{}: the room in the list", x.rol))?;
    }
    let salas = s.b.op("salas", json!({}))?;
    c.igual(salas[0]["vista"].as_str(), Some(format!("{}: dos renglones: el segundo", corto(&s.wa)).as_str()), "bea: the list shows the last message in one line")?;
    // bea crea otra sala (con el nodo que le quedó de la invitación) y la mira: lo nuevo de "plaza" le
    // llega como aviso del sistema, sin el texto (así viene de fábrica), y como no leído en la lista.
    let e = s.b.op("estado", json!({}))?;
    c.exigir(e["nodos"].as_array().is_some_and(|v| v.iter().any(|n| n[0] == anvil.cadena)), "bea: the node from the invite file stayed in her settings")?;
    s.b.op("crear_sala", json!({ "nombre": "otra", "cadena": anvil.cadena }))?;
    c.ok("bea: a second room, now the one in sight");
    s.a.op("mandar", json!({ "texto": "¿seguís ahí?" }))?;
    let aviso = s.b.op("esperar_aviso", json!({ "titulo": "Phunes · plaza" }))?;
    c.exigir(aviso["cuerpo"] == "New message" && aviso["sonido"] == true, format!("bea: system notification \"{}\" / \"{}\" (no message text by default), with sound", aviso["titulo"], aviso["cuerpo"]))?;
    // (La lista se redibuja con la foto siguiente del motor, un momento después del aviso.)
    let plaza = |b: &mut App| b.op("salas", json!({})).ok().and_then(|v| v.as_array().and_then(|v| v.iter().find(|x| x["nombre"] == "plaza").cloned()));
    let fila = hasta(10, 200, "plaza with 1 unread", || plaza(&mut s.b).filter(|p| p["derecha"] == "●1"));
    let visto = plaza(&mut s.b).unwrap_or_default();
    c.exigir(fila.is_ok_and(|p| p["no_leidos"] == true), format!("bea: \"plaza\" shows 1 unread in the list ({visto})"))?;
    s.b.op("elegir_sala", json!({ "nombre": "plaza" }))?;
    s.b.op("esperar_texto", json!({ "texto": "¿seguís ahí?" }))?;
    c.ok("bea: back in \"plaza\": the message is there");
    // ana cierra la app y la vuelve a abrir: su contraseña, la sala y la historia.
    let dir = s.a.dir.clone();
    s.a.salir()?;
    let mut a = App::en(c, "ana", &dir, Opciones::default())?;
    let salas = a.op("entrar", json!({ "contrasena": CLAVE_A }))?;
    c.igual(salas, json!(["plaza"]), "ana: reopened with its password: the room is there")?;
    a.op("elegir_sala", json!({ "nombre": "plaza" }))?;
    let v = a.op("esperar_texto", json!({ "texto": "hola desde bea, ¿me ves?" }))?;
    c.igual(v["quien"].as_str(), Some(corto(&s.wb).as_str()), "ana: the history is still there after reopening")?;
    a.op("al_dia", json!({}))?;
    texto_de_a(c, &mut a, &mut s.b, &s.wa, "de vuelta", None)?;
    texto_de_a(c, &mut s.b, &mut a, &s.wb, "bienvenida", None)?;
    Ok(())
}
