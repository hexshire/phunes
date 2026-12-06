//! Canales (desde 6.1): quien solo lee no tiene caja ni puede cambiar nada; quien lo creó escribe y
//! suma o saca autores; un autor sumado escribe, sin zumbidos ni acuses.

use egui_kittest::kittest::{NodeT, Queryable};
use phunes_cliente::cadena;

use super::Prueba;

const CONTRASENA: &str = "una contraseña larga";

/// Cuántos botones con ese rótulo hay en pantalla.
fn botones(p: &super::Manejo, rotulo: &str) -> usize {
    p.h.query_all_by_label(rotulo).filter(|n| n.accesskit_node().role() == eframe::egui::accesskit::Role::Button).count()
}

/// Abre la ventana de la sala ("ⓘ").
fn abrir_sala(p: &mut Prueba) {
    p.tocar("ⓘ");
    p.esperar("la ventana de la sala", |p| p.h.state().foto().detalle.is_some() && p.hay("PEOPLE"));
}

fn cerrar(p: &mut Prueba) {
    if let Some(n) = p.h.query_all_by_label("close").last() {
        n.scroll_to_me();
    }
    p.pasos(4);
    p.tocar("close");
    p.esperar("la ventana cerrada", |p| p.h.state().modal.is_none());
}

#[test]
fn canal_como_lector_y_despues_como_autor() {
    let mut p = Prueba::nueva("canal-lector");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("canal.phunes");
    p.otro_crea_canal(&archivo);
    p.tocar("join");
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.escribir("room name", "boletín");
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.is_some());
    p.otro_dice("bienvenidos al **canal**");
    p.esperar("el mensaje", |p| p.burbuja("bienvenidos al **canal**").is_some());
    // Quien lee: sin caja (ni "nudge", ni ↩, ni ✓), con la línea de solo lectura; la marca de canal en
    // la lista y en el encabezado.
    p.esperar("la línea de solo lectura", |p| p.hay("read-only channel"));
    assert!(!p.hay("message") && !p.hay("nudge"));
    let b = p.burbuja("bienvenidos al **canal**").unwrap();
    assert!(b.responder.is_none() && b.acusar.is_none());
    let f = p.h.state().foto();
    assert!(f.salas[0].canal);
    assert_eq!(f.elegida.as_ref().unwrap().cabecera.autores, Some(1));
    assert!(p.hay(" · channel · 1 author"));
    p.foto("canal-lector");
    // Su ventana: sin "new key" ni "remove", sin sumar autores; la lista de autores, de solo mirar.
    abrir_sala(&mut p);
    assert!(p.hay("AUTHORS") && p.hay("Only the creator can move it or change its authors."));
    assert_eq!((botones(&p, "new key"), botones(&p, "remove"), p.hay("add author")), (0, 0, false));
    p.foto("canal-lector-ventana");
    cerrar(&mut p);

    // La otra persona suma a esta wallet como autora: aparece la caja (sin "nudge"), y lo que se manda
    // le llega. Las respuestas sí; los acuses, no.
    let mia = cadena::parsear_dir(&p.h.state().foto().wallet.as_ref().unwrap().completa).unwrap();
    p.otro_autores(vec![mia]);
    p.esperar("la caja", |p| p.hay("message"));
    assert!(!p.hay("read-only channel") && !p.hay("nudge"));
    p.esperar("la línea del cambio", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.autores == Some(2)));
    p.mandar("gracias, ya escribo");
    p.esperar("confirmado", |p| p.confirmado("gracias, ya escribo"));
    let b = p.burbuja("bienvenidos al **canal**").unwrap();
    assert!(b.responder.is_some() && b.acusar.is_none());
    p.foto("canal-autor-sumado");
}

#[test]
fn canal_propio_sumar_y_sacar_autores() {
    let mut p = Prueba::nueva("canal-propio");
    p.crear_contrasena(CONTRASENA);
    // "+ new", tipo canal.
    p.tocar("+ new");
    p.esperar("la ventana de sala nueva", |p| p.hay("new room"));
    p.escribir("room name", "anuncios");
    p.tocar("channel");
    p.esperar("lo que dice un canal", |p| p.hay(crate::vista::AYUDA_CANAL));
    p.elegir_cadena(31337);
    p.tocar("create");
    p.esperar("la invitación", |p| p.hay("invite to anuncios"));
    p.tocar("done");
    p.esperar("el canal elegido", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == "anuncios"));
    // Escribe, sin "nudge".
    assert!(p.hay("message") && !p.hay("nudge"));
    p.mandar("primer anuncio");
    p.esperar("confirmado", |p| p.confirmado("primer anuncio"));
    assert!(p.h.state().foto().salas[0].canal);
    p.foto("canal-autor");
    // Su ventana: autores (uno, sin "remove"), "add author"; sin "new key"; "move", sí.
    abrir_sala(&mut p);
    assert!(p.hay("AUTHORS") && p.hay("add author") && p.hay("A channel has no new key: to cut readers off, make a new channel."));
    assert_eq!((botones(&p, "new key"), botones(&p, "remove"), botones(&p, "move")), (0, 0, 1));
    let otra = cadena::checksum(&[0x33; 20]);
    // Una dirección que no es: el error, sin cambio.
    p.escribir("add author", "no");
    p.tocar("add");
    p.esperar("el error", |p| p.hay("invalid address"));
    let campo = p.h.query_all_by_label("add author").find(|n| n.accesskit_node().role() == eframe::egui::accesskit::Role::TextInput).unwrap().rect();
    p.clic(campo);
    for _ in 0..2 {
        p.tecla(eframe::egui::Key::Backspace);
    }
    p.escribir("add author", &otra);
    p.tocar("add");
    p.esperar("el autor nuevo", |p| p.h.state().foto().detalle.as_ref().is_some_and(|d| d.cambio.is_none() && d.autores.len() == 2));
    assert_eq!(p.h.state().foto().detalle.as_ref().unwrap().autores.iter().filter(|a| cadena::checksum(&a.1) == otra).count(), 1);
    // Con dos, cada uno tiene su "remove"; el de la otra, dos toques.
    p.esperar("los remove", |p| botones(p, "remove") == 2);
    p.foto("canal-autores");
    let fila = p.h.query_all_by_label(&otra).last().unwrap().rect();
    let boton = |p: &super::Manejo, rotulo: &str| {
        let mut v: Vec<eframe::egui::Rect> = p.h.query_all_by_label(rotulo).filter(|n| n.accesskit_node().role() == eframe::egui::accesskit::Role::Button).map(|n| n.rect()).filter(|r| r.max.y >= fila.min.y).collect();
        v.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        v.first().copied()
    };
    let r = boton(&p, "remove").unwrap();
    p.clic(r);
    p.esperar("el segundo toque", |p| p.hay("sure? they can't write"));
    // Cabe en un renglón (no se parte): tan alto como "remove".
    let armado = p.h.query_all_by_label("sure? they can't write").next().unwrap().rect();
    assert!((armado.height() - r.height()).abs() < 1.0, "{armado:?} {r:?}");
    p.tocar("sure? they can't write");
    p.esperar("sin la otra", |p| p.h.state().foto().detalle.as_ref().is_some_and(|d| d.cambio.is_none() && d.autores.len() == 1));
    cerrar(&mut p);
    let lineas: Vec<String> = p.h.state().foto().elegida.as_ref().unwrap().filas.iter().filter_map(|f| match f {
        crate::foto::Fila::Linea(t) if t.starts_with("authors: ") => Some(t.clone()),
        _ => None,
    }).collect();
    assert_eq!(lineas.len(), 2, "{lineas:?}");
    assert_eq!(lineas[1], "authors: you");
}
