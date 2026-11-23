//! lectura: el lector de la cadena (`cliente/src/cadena.rs`) contra un nodo que contesta la huella de la
//! punta con el estado de un bloque posterior (`proxy`: lo que hace anvil si el pedido le llega mientras
//! mina, y los nodos públicos a distinta altura detrás de una URL). ana y bea leen y mandan por ese nodo
//! (la cadena saca un bloque por segundo, y otro cada vez que el nodo miente); las dos mandan a la vez
//! `PUNTA_LECTURA` mensajes (100 por defecto) en ráfagas de 3. Al final no falta ni sobra ninguno en ningún lado (lo propio
//! confirmado, lo ajeno recibido una vez), también después de cerrar y abrir las dos apps, y un mensaje
//! más de cada lado llega. Si esta suite falla, el problema es del lector: no se toca para que pase.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};

use super::{CLAVE_A, CLAVE_B, cadena_de, texto_de_a};
use crate::anvil::Anvil;
use crate::app::{App, Opciones};
use crate::corrida::{Corrida, R, azar};
use crate::proxy::Proxy;

/// Lo que ve una app: (propios confirmados, propios sin confirmar, ajenos), cada texto con cuántas veces.
fn cuenta(v: &Value) -> (BTreeMap<String, usize>, Vec<String>, BTreeMap<String, usize>) {
    let mut propios = BTreeMap::new();
    let mut pendientes = vec![];
    let mut ajenos = BTreeMap::new();
    for m in v.as_array().cloned().unwrap_or_default() {
        let t = m["texto"].as_str().unwrap_or_default().to_string();
        match (m["propia"] == true, m["estado"] == "confirmado") {
            (true, true) => *propios.entry(t).or_insert(0) += 1,
            (true, false) => pendientes.push(t),
            (false, _) => *ajenos.entry(t).or_insert(0) += 1,
        }
    }
    (propios, pendientes, ajenos)
}

fn una_vez(textos: &[String]) -> BTreeMap<String, usize> {
    textos.iter().map(|t| (t.clone(), 1)).collect()
}

/// Revisa lo que ve `x`: lo suyo (`mios`), confirmado y una vez; lo del otro (`otros`), una vez.
fn revisar(c: &Corrida, x: &mut App, mios: &[String], otros: &[String], cuando: &str) -> R<()> {
    // Hasta que esté todo (o 4 minutos): después se dice qué falta o qué sobra.
    let fin = std::time::Instant::now() + Duration::from_secs(240);
    let (propios, pendientes, ajenos) = loop {
        let v = x.op("textos", json!({}))?;
        let (propios, pendientes, ajenos) = cuenta(&v);
        let listo = pendientes.is_empty() && propios.len() >= mios.len() && ajenos.len() >= otros.len();
        if listo || std::time::Instant::now() > fin {
            break (propios, pendientes, ajenos);
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    c.igual(pendientes, Vec::<String>::new(), format!("{}{cuando}: nothing of its own left unconfirmed", x.rol))?;
    let propios_bien = propios == una_vez(mios);
    c.exigir(propios_bien, format!("{}{cuando}: its {} messages, all confirmed, each once (got {} distinct, {} total)", x.rol, mios.len(), propios.len(), propios.values().sum::<usize>()))?;
    let faltan: Vec<&String> = otros.iter().filter(|t| !ajenos.contains_key(*t)).collect();
    let dobles: Vec<(&String, &usize)> = ajenos.iter().filter(|(_, n)| **n > 1).collect();
    c.exigir(faltan.is_empty() && dobles.is_empty() && ajenos.len() == otros.len(), format!("{}{cuando}: the other's {} messages, each once (missing {faltan:?}, twice {dobles:?})", x.rol, otros.len()))
}

pub fn correr(c: &Corrida) -> R<()> {
    let n: usize = std::env::var("PUNTA_LECTURA").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    // Un bloque por segundo (lo mandado espera en el mempool): el nodo mentiroso mina el siguiente
    // cuando le piden la huella de la punta.
    let anvil = Anvil::nuevo(c, cadena_de(9, 0), &["--block-time".into(), "1".into()])?;
    // Miente en todas las huellas de la punta.
    let nodo = Proxy::nuevo(anvil.puerto, 1)?;
    // Las apps leen y mandan por el nodo mentiroso; el gas se da en el anvil de verdad.
    let falso = AnvilVisto { cadena: anvil.cadena, url: nodo.url.clone() };
    let s = dos_por(c, &anvil, &falso)?;
    let de_a: Vec<String> = (1..=n).map(|i| format!("ana {i:03}")).collect();
    let de_b: Vec<String> = (1..=n).map(|i| format!("bea {i:03}")).collect();
    // Las dos a la vez, en ráfagas de 3, con pausas al azar (cada app en su hilo).
    let mandar = |mut x: App, textos: Vec<String>| {
        std::thread::spawn(move || -> R<App> {
            for r in textos.chunks(3) {
                x.op("escribir", json!({ "textos": r }))?;
                std::thread::sleep(Duration::from_millis(100 + azar() % 600));
            }
            Ok(x)
        })
    };
    let (ha, hb) = (mandar(s.a, de_a.clone()), mandar(s.b, de_b.clone()));
    let mut a = ha.join().map_err(|_| "ana's thread panicked")??;
    let mut b = hb.join().map_err(|_| "bea's thread panicked")??;
    c.ok(format!("both typed {n} messages in bursts of 3, at the same time, while blocks keep coming"));
    revisar(c, &mut a, &de_a, &de_b, "")?;
    revisar(c, &mut b, &de_b, &de_a, "")?;
    let (mentiras, otro_bloque, distintas) = (nodo.cuentas.mentiras.load(Ordering::SeqCst), nodo.cuentas.de_otro_bloque.load(Ordering::SeqCst), nodo.cuentas.distintas.load(Ordering::SeqCst));
    c.anotar(&format!("the node answered {} requests; {mentiras} tip fingerprints answered later, {otro_bloque} from a later block, {distintas} with a different value", nodo.cuentas.pedidos.load(Ordering::SeqCst)));
    c.exigir(distintas > 0, format!("the node really lied: {distintas} tip fingerprints answered with a later block's different state ({otro_bloque} from a later block)"))?;
    // Cerrar y abrir las dos: lo mismo, y un mensaje más de cada lado.
    let (da, db) = (a.dir.clone(), b.dir.clone());
    a.salir()?;
    b.salir()?;
    let mut a = App::en(c, "ana", &da, Opciones::default())?;
    let mut b = App::en(c, "bea", &db, Opciones::default())?;
    for (x, clave) in [(&mut a, CLAVE_A), (&mut b, CLAVE_B)] {
        x.op("entrar", json!({ "contrasena": clave }))?;
        x.op("elegir_sala", json!({ "nombre": "carrera" }))?;
        x.op("al_dia", json!({}))?;
    }
    revisar(c, &mut a, &de_a, &de_b, " (reopened)")?;
    revisar(c, &mut b, &de_b, &de_a, " (reopened)")?;
    texto_de_a(c, &mut a, &mut b, &s.wa, "una más de ana", None)?;
    texto_de_a(c, &mut b, &mut a, &s.wb, "una más de bea", None)?;
    Ok(())
}

/// El nodo que ven las apps (el mentiroso), con la cadena de verdad.
struct AnvilVisto {
    cadena: u64,
    url: String,
}

/// Como `dos_en_una_sala`, pero el nodo de las apps es el mentiroso y el gas se da en el anvil de verdad.
fn dos_por(c: &Corrida, anvil: &Anvil, visto: &AnvilVisto) -> R<super::Sala> {
    let mut a = super::app_con_contrasena(c, "ana", CLAVE_A, Opciones::default())?;
    a.op("nodo", json!({ "cadena": visto.cadena, "url": visto.url }))?;
    c.ok(format!("ana: settings → NODES: chain {} through the lying node {}", visto.cadena, visto.url));
    let r = a.op("crear_sala", json!({ "nombre": "carrera", "cadena": visto.cadena }))?;
    let wa = r["wallet"].as_str().unwrap_or_default().to_string();
    let archivo = r["archivo"].as_str().unwrap_or_default().to_string();
    c.igual(r["nodo"].as_str(), Some(visto.url.as_str()), "ana: room created; the invite file carries the lying node")?;
    anvil.fondear(&wa)?;
    a.op("saldo", json!({}))?;
    let mut b = super::app_con_contrasena(c, "bea", CLAVE_B, Opciones::default())?;
    let u = b.op("unirse", json!({ "archivo": archivo, "nombre": "carrera" }))?;
    c.igual(u["nodo"].as_str(), Some(visto.url.as_str()), "bea: joins with the file, through the same node")?;
    let wb = u["wallet"].as_str().unwrap_or_default().to_string();
    anvil.fondear(&wb)?;
    b.op("saldo", json!({}))?;
    for x in [&mut a, &mut b] {
        x.op("al_dia", json!({}))?;
    }
    Ok(super::Sala { a, b, wa, wb, archivo })
}
