//! Charlas de a dos (desde 6.2): se crean con la dirección de la otra wallet, sin invitación. Mientras
//! no está su clave no hay caja: la barra dice qué falta, da tu dirección y deja saludar. Con el saludo,
//! la otra persona tiene tu clave y escribe; con su mensaje llega la suya, y desde ahí es un chat más.

use egui_kittest::kittest::Queryable;
use phunes_cliente::banco::billetera;
use phunes_cliente::cadena;
use phunes_cliente::modelo::Clase;

use super::Prueba;
use crate::foto::Fila;
use crate::vista::{self, Barra};

const CONTRASENA: &str = "una contraseña larga";

/// Cierra la ventana de la sala (su "close" puede estar más abajo de lo que se ve).
fn cerrar(p: &mut Prueba) {
    if let Some(n) = p.h.query_all_by_label("close").last() {
        n.scroll_to_me();
    }
    p.pasos(4);
    p.tocar("close");
    p.esperar("la ventana cerrada", |p| p.h.state().modal.is_none());
}

#[test]
fn charla_de_a_dos_de_punta_a_punta() {
    let mut p = Prueba::nueva("directo");
    p.crear_contrasena(CONTRASENA);
    let ella = billetera(9).0.direccion;
    // "+ new", tipo 1:1: la dirección de la otra wallet; sin nombre, el de su dirección.
    p.tocar("+ new");
    p.esperar("la ventana de sala nueva", |p| p.hay("new room"));
    p.elegir("kind", &format!("{} · only you and one address", vista::DIRECTO));
    p.esperar("el campo de la dirección", |p| p.hay("their address") && p.hay(vista::AYUDA_DIRECTO));
    p.escribir("their address", &cadena::checksum(&ella));
    p.elegir("chain", "Anvil (local) · 31337");
    p.tocar("create");
    // Sin invitación: la ventana se cierra y queda elegida, esperando.
    p.esperar("la charla elegida", |p| p.h.state().modal.is_none() && p.h.state().foto().elegida.as_ref().is_some_and(|s| s.barra == Barra::Espera));
    let f = p.h.state().foto();
    let s = f.elegida.clone().unwrap();
    assert_eq!(s.cabecera.nombre, phunes_cliente::modelo::corto(&ella));
    assert!(f.salas[0].directo && !f.salas[0].canal && s.cabecera.directo && !s.cabecera.invita);
    assert_eq!(f.salas[0].vista, phunes_cliente::modelo::ESPERANDO_CLAVE);
    let mia = f.wallet.as_ref().unwrap().completa.clone();
    assert_eq!(s.espera.as_ref().unwrap().mi_direccion, mia);
    assert!(p.hay("say hi · 1 tx") && p.hay("copy my address") && p.hay(" · 1:1"));
    assert!(!p.hay("message") && !p.hay("nudge") && !p.hay("invite"));
    p.foto("directo-espera");
    // Saludar: una tx; la barra lo dice.
    p.tocar("say hi · 1 tx");
    p.esperar("el saludo", |p| p.hay("say hi again") && p.hay_parte("You said hi."));
    // La ventana: con quién, y que falta su clave; sin nada que cambiar.
    p.tocar("ⓘ");
    p.esperar("la ventana de la sala", |p| p.h.state().foto().detalle.is_some() && p.hay("PEOPLE"));
    assert!(p.hay("1:1 with") && p.hay(vista::rotulo_de_llave(false)) && p.hay(vista::DIRECTO_FIJO));
    assert!(!p.hay("new key") && !p.hay("move"));
    cerrar(&mut p);

    // Del otro lado abren la charla con esta dirección: ven el saludo, tienen la clave y escriben.
    let mi_dir = cadena::parsear_dir(&mia).unwrap();
    p.otro_crea_directo(mi_dir);
    p.otro_lee(|s| assert!(s.esperando().is_none() && s.puedo_escribir()));
    p.otro_dice("hola, soy **bea**");
    // Acá: con su mensaje llega su clave; la línea, el mensaje y la caja.
    p.esperar("su mensaje", |p| p.burbuja("hola, soy **bea**").is_some());
    let s = p.h.state().foto().elegida.clone().unwrap();
    assert_eq!(s.barra, Barra::Escribir);
    let linea = format!("{} is here · only you two can read this chat", phunes_cliente::modelo::corto(&ella));
    assert!(s.filas.iter().any(|f| matches!(f, Fila::Linea(t) if *t == linea)), "{linea}");
    assert!(p.hay("message") && p.hay("nudge") && !p.hay("say hi again"));
    // En una charla de a dos se responde y se marca como leído.
    let b = p.burbuja("hola, soy **bea**").unwrap();
    assert!(b.responder.is_some() && b.acusar.is_some());
    p.mandar("hola, bea");
    p.esperar("confirmado", |p| p.confirmado("hola, bea"));
    p.foto("directo");
    // Y del otro lado se lee.
    p.otro_lee(|s| {
        let textos: Vec<(Clase, &str)> = s.historial.iter().map(|e| (e.clase, e.texto.as_str())).collect();
        assert!(textos.contains(&(Clase::Texto, "hola, bea")), "{textos:?}");
    });
    // La ventana, ya con su clave.
    p.tocar("ⓘ");
    p.esperar("la ventana de la sala", |p| p.h.state().foto().detalle.is_some() && p.hay("PEOPLE"));
    assert!(p.hay(vista::rotulo_de_llave(true)));
}
