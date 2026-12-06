//! "new room": el tipo en tres botones con lo que es cada uno; la cadena en botones (Base y Ethereum con
//! su logo, y "more chains" para las demás de fábrica, las de tus nodos o una escrita a mano con su nodo).

use phunes_cliente::banco::OTRA;

use super::Prueba;
use crate::ui::Modal;
use crate::vista;

const CONTRASENA: &str = "una contraseña larga";

/// La cadena elegida en la ventana abierta: (chain id, escrita a mano).
fn elegida(p: &super::Manejo) -> (u64, bool) {
    match &p.h.state().modal {
        Some(Modal::Nueva(v)) => v.cadena_elegida(),
        _ => panic!("sin la ventana de sala nueva"),
    }
}

#[test]
fn sala_nueva_tipo_y_cadena() {
    let mut p = Prueba::nueva("nueva");
    p.crear_contrasena(CONTRASENA);
    p.tocar("+ new");
    p.esperar("la ventana de sala nueva", |p| p.hay("new room"));
    // El tipo: tres botones; debajo, lo que es cada uno.
    assert!(p.hay("room") && p.hay("channel") && p.hay(vista::DIRECTO));
    assert!(p.hay(vista::AYUDA_SALA) && !p.hay("their address"));
    p.tocar("channel");
    p.esperar("lo que dice un canal", |p| p.hay(vista::AYUDA_CANAL) && !p.hay(vista::AYUDA_SALA));
    p.tocar(vista::DIRECTO);
    p.esperar("lo que dice un 1:1", |p| p.hay(vista::AYUDA_DIRECTO) && p.hay("their address"));
    p.tocar("room");
    p.esperar("de vuelta a sala", |p| p.hay(vista::AYUDA_SALA));
    // La cadena: Base viene elegida; Ethereum, con su botón; las demás, en "more chains".
    assert!(p.hay("Base") && p.hay("Ethereum") && p.hay(vista::MAS_CADENAS) && !p.hay(vista::OTRA_CADENA));
    assert_eq!(elegida(&p), (8453, false));
    p.foto("nueva-base");
    p.tocar("Ethereum");
    p.esperar("Ethereum", |p| elegida(p) == (1, false));
    p.tocar(vista::MAS_CADENAS);
    p.esperar("la lista de las demás", |p| p.hay(vista::OTRA_CADENA));
    assert_eq!(elegida(&p), (10, false), "se abre con la primera de las demás (Optimism)");
    p.elegir(vista::OTRA_CADENA, "Polygon · 137");
    p.esperar("Polygon", |p| elegida(p) == (137, false));
    p.foto("nueva-mas");
    // Volver a Base cierra la lista.
    p.tocar("Base");
    p.esperar("Base", |p| elegida(p) == (8453, false) && !p.hay(vista::OTRA_CADENA));
    // Una escrita a mano: sin nodo para ella, pide la URL; con la URL, se guarda el nodo y se crea ahí.
    p.escribir("room name", "propia");
    p.tocar(vista::MAS_CADENAS);
    p.esperar("la lista", |p| p.hay(vista::OTRA_CADENA));
    p.elegir(vista::OTRA_CADENA, "custom…");
    p.esperar("los campos", |p| p.hay("chain id") && p.hay("node"));
    p.escribir("chain id", &OTRA.to_string());
    p.tocar("create");
    p.esperar("el error", |p| p.hay(&format!("paste a node URL for chain {OTRA}")));
    p.escribir("node", &format!("https://nodo/{OTRA}"));
    p.foto("nueva-propia");
    p.tocar("create");
    p.esperar("la invitación", |p| p.hay("invite to propia"));
    let f = p.h.state().foto();
    assert!(f.nodos.iter().any(|(c, url)| *c == OTRA && url == &format!("https://nodo/{OTRA}")));
    assert_eq!(f.elegida.as_ref().map(|s| s.cadena), Some(OTRA));
}
