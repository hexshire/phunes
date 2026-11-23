//! abrir: la app abierta con un `.phunes` (`phunes <archivo>`, como lo abren Windows y Linux, y como llega
//! el doble clic de macOS): mientras está la pantalla de la contraseña no se abre nada; al abrir lo
//! guardado, "join" aparece sola con la invitación del archivo y el nodo que trae; se entra y la sala anda.

use serde_json::json;

use super::{CLAVE_B, app_con_contrasena, cadena_de, crear_sala, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R};

pub fn correr(c: &Corrida) -> R<()> {
    let anvil = Anvil::nuevo(c, cadena_de(11, 0), &[])?;
    let mut a = app_con_contrasena(c, "ana", super::CLAVE_A, Opciones::default())?;
    let (wa, archivo) = crear_sala(c, &mut a, &anvil, "abierta")?;
    let mut b = App::nueva(c, "bea", Opciones { archivos: vec![archivo.clone().into()], ..Default::default() })?;
    c.ok("bea: the app starts with the .phunes file as its argument");
    let e = b.op("estado", json!({}))?;
    c.exigir(e["modal"] == false, "bea: on the password screen nothing opens yet")?;
    b.op("crear_contrasena", json!({ "contrasena": CLAVE_B }))?;
    let u = b.op("unirse_abierto", json!({ "nombre": "abierta" }))?;
    c.igual(u["estado"].as_str(), Some(format!("✓ chain {}", anvil.cadena).as_str()), "bea: after the password, join opens by itself with the invite from the file")?;
    c.igual(u["nodo"].as_str(), Some(anvil.url.as_str()), "bea: …and the node the file carries")?;
    c.igual(u["sala"].as_str(), Some("abierta"), "bea: joined")?;
    let wb = u["wallet"].as_str().unwrap_or_default().to_string();
    anvil.fondear(&wb)?;
    b.op("saldo", json!({}))?;
    b.op("al_dia", json!({}))?;
    texto_de_a(c, &mut a, &mut b, &wa, "¿entraste con el archivo?", None)?;
    texto_de_a(c, &mut b, &mut a, &wb, "sí, con doble clic", None)?;
    Ok(())
}
