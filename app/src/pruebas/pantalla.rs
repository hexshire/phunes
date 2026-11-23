//! La app de punta a punta, sin ventana: contraseña, salas, mensajes, respuestas, imágenes, el visor,
//! los temas y el respaldo.

use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use phunes_cliente::imagen::{a_bits, comprimir};
use phunes_cliente::modelo::{Carga, Estado};
use phunes_nucleo::sala5::FORMATO_1BIT;

use super::{OTRO, Prueba, png_de_prueba};
use crate::foto::{CitaFila, Cuerpo};
use crate::galeria::Vista;

const CONTRASENA: &str = "una contraseña larga";

#[test]
fn contrasena_sala_y_mensaje_confirmado() {
    let mut p = Prueba::nueva("mensaje");
    // Una contraseña corta no abre nada.
    p.esperar("la pantalla de la contraseña", |p| p.hay("new password"));
    assert!(p.hay("restore backup") && !p.hay("forgot it: start over"));
    p.escribir("new password", "corta");
    p.escribir("repeat", "corta");
    p.tocar("create");
    p.esperar("el aviso", |p| p.hay("password needs at least 8 characters"));
    // Las dos tienen que ser iguales.
    p.escribir("new password", " larga larga");
    p.tocar("create");
    p.esperar("el aviso", |p| p.hay("passwords don't match"));
    p.escribir("repeat", " larga larga");
    p.tocar("create");
    p.esperar("las salas", |p| p.hay("+ new"));
    assert!(p.hay("no rooms yet"));
    p.crear_sala("amigos");
    p.mandar("hola **mundo**");
    p.esperar("el mensaje confirmado", |p| p.confirmado("hola **mundo**"));
    // La caja quedó vacía, y el mensaje se ve con su formato (la negrita, sin las marcas).
    assert!(p.hay("hola mundo"));
    assert!(p.hay("✓"));
    assert_eq!(p.h.state().caja.texto, "");
    let f = p.h.state().foto();
    assert_eq!(f.salas.len(), 1);
    assert_eq!(f.salas[0].vista, "you: hola mundo");
    assert!(f.wallet.as_ref().is_some_and(|w| w.rotulo.ends_with("ETH")));
    // Shift+Enter es un renglón nuevo, no manda.
    p.escribir("message", "uno");
    p.h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
    p.pasos(3);
    p.h.get_by_label("message").type_text("dos");
    p.pasos(3);
    assert_eq!(p.h.state().caja.texto, "uno\ndos");
    p.tecla(egui::Key::Enter);
    p.esperar("el de dos renglones", |p| p.confirmado("uno\ndos"));
    // Se está mirando la sala: nada queda sin leer.
    assert_eq!(p.h.state().foto().total_no_leidos, 0);
}

#[test]
fn entrar_con_archivo_de_invitacion_y_agendar() {
    let mut p = Prueba::nueva("unirse");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("den.phunes");
    p.otro_crea_sala(&archivo);
    // "join" → "choose file": la invitación se lee del archivo y dice dónde está la sala.
    p.tocar("join");
    p.esperar("la ventana", |p| p.hay("join a room"));
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("lo que dice la invitación", |p| p.hay("✓ Anvil (local)"));
    // La cadena tiene nodo de fábrica: no se pide.
    assert!(!p.hay("node"));
    p.escribir("room name", "den");
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == "den"));
    p.esperar("el aviso", |p| p.hay("joined"));
    // La otra persona escribe: se ve con su dirección corta.
    p.otro_dice("hola, ¿están?");
    p.esperar("lo de la otra persona", |p| p.burbuja("hola, ¿están?").is_some_and(|b| !b.propia));
    let b = p.burbuja("hola, ¿están?").unwrap();
    assert!(b.quien.starts_with("0x") && b.quien.contains('…'));
    // Un toque en el nombre: agendarla.
    p.tocar(&b.quien);
    p.esperar("la de agendar", |p| p.h.state().contacto.is_some());
    p.escribir("name", "bea");
    p.tecla(egui::Key::Enter);
    p.esperar("el nombre", |p| p.burbuja("hola, ¿están?").is_some_and(|b| b.quien == "bea"));
    assert!(p.h.state().contacto.is_none());
    // Y lo mismo soltando el archivo sobre "join" (la sala ya está: lo dice).
    p.tocar("join");
    p.esperar("la ventana", |p| p.hay("join a room"));
    p.h.input_mut().dropped_files.push(egui::DroppedFile { path: Some(archivo.clone()), ..Default::default() });
    p.pasos(3);
    p.esperar("la sala que ya está", |p| p.hay("✓ den"));
    p.tocar("cancel");
    assert!(p.h.state().modal.is_none());
}

#[test]
fn abrir_un_archivo_de_invitacion_con_la_app() {
    let mut p = Prueba::nueva("abrir");
    let archivo = p.carpeta.join("abierta.phunes");
    p.otro_crea_sala(&archivo);
    // Llega con la contraseña a la vista (así abre la app un doble clic): espera a que se abra lo guardado.
    p.h.state_mut().abrir_archivo(archivo);
    p.pasos(3);
    assert!(p.h.state().modal.is_none());
    p.crear_contrasena(CONTRASENA);
    // Ahí, "join" con la invitación del archivo, como al soltarlo.
    p.esperar("la ventana", |p| p.hay("join a room"));
    p.esperar("lo que dice la invitación", |p| p.hay("✓ Anvil (local)"));
    p.escribir("room name", "abierta");
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == "abierta"));
    // Uno que no se puede leer: "join" dice por qué.
    let falta = p.carpeta.join("no-esta.phunes");
    p.h.state_mut().abrir_archivo(falta);
    p.esperar("la ventana", |p| p.hay("join a room"));
    assert!(matches!(&p.h.state().modal, Some(crate::ui::Modal::Unirse(_))));
    p.tocar("cancel");
    assert!(p.h.state().modal.is_none());
}

#[test]
fn marcar_como_leido() {
    let mut p = Prueba::nueva("leido");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("l.phunes");
    p.otro_crea_sala(&archivo);
    p.tocar("join");
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.is_some());
    p.otro_dice("¿venís?");
    p.esperar("el mensaje", |p| p.burbuja("¿venís?").is_some_and(|b| b.acusar.is_some()));
    // El `✓` aparece al pasar por el mensaje, al lado del `↩`.
    p.h.remove_cursor();
    p.pasos(3);
    assert!(!p.hay("mark read"));
    let r = p.h.get_by_label("¿venís?").rect();
    p.pasar(r);
    p.esperar("el ✓", |p| p.hay("mark read") && p.hay("↩"));
    p.foto("marcar-como-leido");
    p.tocar("mark read");
    // Se va enseguida y no deja nada en el chat; a la otra persona le llega hasta qué mensaje leíste.
    p.esperar("sin ✓", |p| p.burbuja("¿venís?").is_some_and(|b| b.acusar.is_none()));
    let tx = p.burbuja("¿venís?").unwrap().entrada.tx.unwrap();
    let referencia = phunes_cliente::modelo::referencia_de(&tx).unwrap().to_string();
    let hasta = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let (r, (enviar, recibir)) = (referencia.clone(), std::sync::mpsc::channel());
        p.en_el_motor(move || {
            let visto = OTRO.with(|o| {
                let mut o = o.borrow_mut();
                let otro = o.as_mut().unwrap();
                otro.lee();
                otro.m.ver(otro.id).unwrap().acuses.iter().any(|a| a.referencia == r)
            });
            let _ = enviar.send(visto);
        });
        if recibir.recv().unwrap() {
            break;
        }
        assert!(std::time::Instant::now() < hasta, "el acuse no llegó");
        p.pasos(3);
    }
    let filas = p.h.state().foto().elegida.as_ref().unwrap().filas.clone();
    assert_eq!(filas.iter().filter(|f| matches!(f, crate::foto::Fila::Mensaje(_))).count(), 1, "el acuse no deja nada en el chat");
    // Lo propio que la otra persona marca como leído lleva `✓✓`, y el título dice quién.
    p.mandar("voy");
    p.esperar("el mensaje confirmado", |p| p.confirmado("voy"));
    let mio = p.burbuja("voy").unwrap().entrada.tx.unwrap();
    p.en_el_motor(move || {
        OTRO.with(|o| o.borrow_mut().as_mut().unwrap().lee_hasta(&mio));
    });
    p.esperar("el ✓✓", |p| p.hay("✓✓"));
    p.foto("leido");
    let b = p.burbuja("voy").unwrap();
    assert!(matches!(&b.marca, crate::foto::Marca::Normal { marca: "✓✓", titulo, .. } if titulo.contains(" · read by 0x")), "{:?}", b.marca);
    assert!(b.acusar.is_none(), "lo propio no se marca");
}

#[test]
fn responder_y_volver_al_original() {
    let mut p = Prueba::nueva("responder");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("r.phunes");
    p.otro_crea_sala(&archivo);
    p.tocar("join");
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.is_some());
    p.otro_dice("¿dónde nos vemos?");
    p.esperar("el mensaje", |p| p.burbuja("¿dónde nos vemos?").is_some_and(|b| b.responder.is_some()));
    // `↩` aparece al pasar por el mensaje.
    p.h.remove_cursor();
    p.pasos(3);
    assert!(!p.hay("↩"));
    let r = p.h.get_by_label("¿dónde nos vemos?").rect();
    p.pasar(r);
    p.esperar("el ↩", |p| p.hay("↩"));
    p.tocar("↩");
    p.esperar("la barra de respuesta", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.respondiendo.is_some()));
    // Escape la saca; se vuelve a elegir.
    p.h.key_press(egui::Key::Escape);
    p.esperar("sin respuesta", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.respondiendo.is_none()));
    p.pasar(r);
    p.esperar("el ↩", |p| p.hay("↩"));
    p.tocar("↩");
    p.esperar("la barra", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.respondiendo.is_some()));
    p.mandar("en la plaza");
    p.esperar("la respuesta confirmada", |p| p.confirmado("en la plaza"));
    let b = p.burbuja("en la plaza").unwrap();
    let Some(CitaFila::Original { renglon, referencia }) = b.cita else { panic!("sin cita") };
    assert!(renglon.starts_with("↩ ") && renglon.ends_with(": ¿dónde nos vemos?"), "{renglon}");
    // Lo que sigue ya no responde a nada.
    assert!(p.h.state().foto().elegida.as_ref().unwrap().respondiendo.is_none());
    // Un toque en la cita lleva al original (y lo marca).
    p.tocar(&renglon);
    p.pasos(3);
    assert_eq!(p.h.state().chat.destello.as_ref().map(|d| d.0.clone()), Some(referencia));
}

#[test]
fn imagen_en_una_transaccion_y_el_visor() {
    let mut p = Prueba::nueva("imagen");
    p.crear_contrasena(CONTRASENA);
    p.crear_sala("fotos");
    let png = p.carpeta.join("foto.png");
    png_de_prueba(&png, 1200, 900);
    p.guion.proximo(&png);
    p.tocar("img");
    p.esperar("la vista previa", |p| p.hay("quality"));
    // Arranca en el mejor nivel que entra en una transacción, en color.
    let (nivel, una_tx, txs, formato) = {
        let h = p.h.state().elegida.as_ref().unwrap().hecha().unwrap();
        let n = h.nivel().unwrap();
        (h.elegido, h.una_tx, n.nivel.txs(), n.nivel.formato)
    };
    assert_eq!((nivel, txs, formato), (una_tx, 1, phunes_nucleo::sala5::FORMATO_JPEG_COLOR));
    assert!(p.hay("1 tx") && p.hay("send") && !p.hay("img") && !p.hay("nudge"));
    p.esperar("la vista previa armada", |p| p.h.state().elegida.as_ref().and_then(|e| e.hecha()).and_then(|h| h.nivel()).is_some_and(|n| n.previa.is_some()));
    // Un nivel más arriba ya va en varias: el botón lo dice.
    p.h.state_mut().elegida.as_mut().unwrap().mover(una_tx + 1);
    p.esperar("el rótulo", |p| p.hay_parte("send ") && p.hay_parte(" txs"));
    p.h.state_mut().elegida.as_mut().unwrap().mover(una_tx);
    p.esperar("de nuevo en 1 tx", |p| p.hay("send"));
    p.tocar("send");
    p.esperar("la imagen confirmada en la lista", |p| p.imagenes().first().is_some_and(|b| b.propia && b.entrada.estado == Estado::Confirmado));
    let b = p.imagenes().remove(0);
    let sala = p.h.state().foto().sel.unwrap();
    p.esperar("su miniatura", |p| matches!(p.h.state_mut().galeria.vista(sala, &b.entrada), Vista::Lista(_)));
    assert!(matches!(b.cuerpo, Cuerpo::Imagen(f) if f.formato == formato));
    // Un toque la abre en el visor; `save` la guarda en PNG; Escape lo cierra.
    p.tocar("image");
    p.esperar("el visor", |p| p.h.state().visor.is_some() && p.hay("save"));
    p.esperar("la imagen entera", |p| p.h.query_all_by_label("image").count() >= 2);
    p.tocar("save");
    let guardada = p.guion.ultimo_guardado().expect("no se guardó");
    let bytes = std::fs::read(&guardada).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert!(guardada.file_name().unwrap().to_string_lossy().starts_with("phunes-"));
    p.h.key_press(egui::Key::Escape);
    p.esperar("sin visor", |p| p.h.state().visor.is_none());
}

#[test]
fn cambiar_de_tema() {
    let mut p = Prueba::nueva("tema");
    p.crear_contrasena(CONTRASENA);
    let claro = p.h.ctx.style().visuals.panel_fill;
    p.tocar("settings");
    p.esperar("los ajustes", |p| p.hay("theme"));
    p.elegir("theme", "dark");
    p.pasos(4);
    let oscuro = crate::tema::Paleta::de(&crate::tema::de_fabrica()[1]);
    assert_eq!(p.h.ctx.style().visuals.panel_fill, oscuro.superficie);
    assert_ne!(claro, oscuro.superficie);
    assert!(p.h.ctx.style().visuals.dark_mode);
    // Queda anotado (sin cifrar) en la carpeta de la app.
    assert_eq!(crate::tema::leer_elegido(&p.carpeta).map(|t| t.nombre), Some("dark".into()));
    // `classic`: la fuente pixel.
    p.elegir("theme", "classic");
    p.pasos(4);
    assert_eq!(p.h.state().tema.paleta.fuente, phunes_cliente::tema::Fuente::Pixel);
    // Exportar da el JSON del tema; importarlo de nuevo con otro nombre lo deja elegido.
    p.tocar("export");
    let json = std::fs::read_to_string(p.guion.ultimo_guardado().unwrap()).unwrap();
    assert!(json.contains("\"name\": \"classic\""));
    let otro = p.carpeta.join("ocean.json");
    std::fs::write(&otro, json.replace("\"classic\"", "\"ocean\"")).unwrap();
    p.tocar("import");
    p.esperar("importar tema", |p| p.hay("import theme"));
    p.guion.proximo(&otro);
    p.tocar("choose file");
    p.tocar("import");
    p.esperar("de vuelta en los ajustes", |p| p.hay("settings") && p.h.state().tema.nombre() == "ocean");
    assert!(p.hay("delete"));
    // `system` vuelve al de fábrica y borra lo anotado.
    p.elegir("theme", "system");
    p.pasos(4);
    assert_eq!(p.h.ctx.style().visuals.panel_fill, claro);
    assert!(crate::tema::leer_elegido(&p.carpeta).is_none());
}

/// El manual: `?` en la pantalla de la contraseña y `help` en los ajustes lo abren; una entrada del
/// índice lleva a su sección, `contents` vuelve al índice, y Escape o `✕` lo cierran.
#[test]
fn el_manual() {
    let mut p = Prueba::nueva("manual");
    p.esperar("la pantalla de la contraseña", |p| p.hay("new password"));
    p.tocar("?");
    p.esperar("el manual", |p| p.hay("Phunes manual"));
    assert!(p.hay("contents") && p.hay("FAQ") && p.hay("Getting started"));
    p.foto("manual");
    p.tecla(egui::Key::Escape);
    p.esperar("se cierra con Escape", |p| p.h.state().modal.is_none());
    p.crear_contrasena(CONTRASENA);
    p.tocar("settings");
    p.esperar("los ajustes", |p| p.hay("help"));
    p.tocar("help");
    p.esperar("el manual, desde los ajustes", |p| p.hay("Phunes manual"));
    assert!(!p.hay("theme"), "el manual ocupa el lugar de los ajustes");
    // Cada sección está dos veces: en el índice (la primera) y como título.
    // Cada sección está dos veces: en el índice (un botón) y como título (un texto). Lo que se ve queda
    // entre la barra del manual y el borde de abajo de la ventana.
    use egui::accesskit::Role;
    let alto = p.h.ctx.content_rect().height() * p.h.ctx.pixels_per_point();
    let barra = p.h.get_by_label("contents").rect().bottom();
    let rect = |p: &super::Manejo, t: &str, rol: Role| p.h.query_all_by_label(t).find(|n| n.accesskit_node().role() == rol).map(|n| n.rect());
    let a_la_vista = |r: Option<egui::Rect>| r.is_some_and(|r| r.top() >= barra && r.bottom() <= alto * 0.97);
    assert!(!a_la_vista(rect(&p, "FAQ", Role::Label)), "el FAQ empieza fuera de la vista");
    assert!(a_la_vista(rect(&p, "What Phunes is", Role::Button)));
    let entrada = rect(&p, "FAQ", Role::Button).unwrap();
    p.clic(entrada);
    p.esperar("el índice lleva al FAQ", |p| a_la_vista(rect(p, "FAQ", Role::Label)));
    // Arriba de la vista, debajo de la barra.
    assert!(rect(&p, "FAQ", Role::Label).unwrap().top() < barra + 120.0);
    assert!(p.hay("Is Phunes audited?"));
    assert!(!a_la_vista(rect(&p, "What Phunes is", Role::Button)), "el índice quedó arriba, fuera de la vista");
    p.foto("manual_faq");
    p.tocar("contents");
    p.esperar("`contents` vuelve al índice", |p| a_la_vista(rect(p, "What Phunes is", Role::Button)));
    // Otra sección, con los símbolos de la pantalla (✓, ✕, ⓘ…) en el texto.
    let entrada = rect(&p, "Chatting", Role::Button).unwrap();
    p.clic(entrada);
    p.esperar("el índice lleva a Chatting", |p| a_la_vista(rect(p, "Chatting", Role::Label)));
    p.foto("manual_chatting");
    p.tocar("✕");
    p.esperar("se cierra con ✕", |p| p.h.state().modal.is_none());
}

#[test]
fn respaldo_y_restaurar_en_otra_app() {
    let mut a = Prueba::nueva("respaldo-a");
    a.crear_contrasena(CONTRASENA);
    a.crear_sala("amigos");
    a.tocar("settings");
    a.esperar("los ajustes", |p| p.hay("export chats"));
    a.tocar("export chats");
    a.esperar("guardado", |p| p.hay("✓ saved"));
    let respaldo = a.guion.ultimo_guardado().unwrap();
    let texto = std::fs::read_to_string(&respaldo).unwrap();
    assert!(texto.starts_with("PHUNES-BACKUP:"));
    let copia = super::carpeta("respaldo-copia").join("respaldo.txt");
    std::fs::copy(&respaldo, &copia).unwrap();
    drop(a);
    // Otra app, sin nada guardado: "restore backup", con la contraseña equivocada primero.
    let mut b = Prueba::nueva("respaldo-b");
    b.esperar("la pantalla de la contraseña", |p| p.hay("restore backup"));
    b.tocar("restore backup");
    b.esperar("la ventana", |p| p.hay("backup password"));
    b.guion.proximo(&copia);
    b.tocar("choose file");
    b.escribir("backup password", "otra contraseña");
    b.tocar("import");
    b.esperar("el error", |p| p.h.state().modal.is_some() && p.hay("import"));
    assert!(!b.h.state().foto().abierto);
    // La de verdad (borrando lo escrito).
    let campo = b.h.get_by_label("backup password").rect();
    b.clic(campo);
    for _ in 0.."otra contraseña".chars().count() {
        b.h.key_press(egui::Key::Backspace);
    }
    b.pasos(2);
    b.h.get_by_label("backup password").type_text(CONTRASENA);
    b.pasos(2);
    b.tocar("import");
    b.esperar("las salas", |p| p.h.state().foto().abierto && p.h.state().foto().salas.iter().any(|s| s.nombre == "amigos"));
    b.esperar("el aviso", |p| p.hay("imported 1 room"));
    let _ = std::fs::remove_dir_all(copia.parent().unwrap());
}

#[test]
fn fotos_de_la_pantalla() {
    let mut p = Prueba::nueva("fotos");
    p.esperar("la pantalla de la contraseña", |p| p.hay("new password"));
    p.foto("inicio");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("amigos.phunes");
    p.otro_crea_sala(&archivo);
    p.tocar("join");
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.escribir("room name", "amigos");
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.is_some());
    p.otro_dice("hola, ¿dónde nos vemos?");
    p.esperar("el mensaje", |p| p.burbuja("hola, ¿dónde nos vemos?").is_some_and(|b| b.responder.is_some()));
    // Agendada como "bea".
    let quien = p.burbuja("hola, ¿dónde nos vemos?").unwrap().quien;
    p.tocar(&quien);
    p.escribir("name", "bea");
    p.tecla(egui::Key::Enter);
    p.esperar("el nombre", |p| p.burbuja("hola, ¿dónde nos vemos?").is_some_and(|b| b.quien == "bea"));
    let r = p.h.get_by_label("hola, ¿dónde nos vemos?").rect();
    p.pasar(r);
    p.esperar("el ↩", |p| p.hay("↩"));
    p.tocar("↩");
    p.mandar("en la plaza, **a las 8**");
    p.esperar("confirmado", |p| p.confirmado("en la plaza, **a las 8**"));
    p.otro_dice("dale. lo que llevo:\n- *pan*\n- `queso`\n> y no te olvides del ~~mate~~ __termo__");
    // Una imagen de 1 bit de bea y una en color propia.
    p.en_el_motor(|| {
        let (w, h) = (240u16, 180u16);
        let rgba: Vec<u8> = (0..usize::from(w) * usize::from(h))
            .flat_map(|i| {
                let (x, y) = (i % usize::from(w), i / usize::from(w));
                let g = if (x as i64 - 120).pow(2) + (y as i64 - 90).pow(2) < 3600 { 30 } else { (x * 255 / 240) as u8 };
                [g, g, g, 255]
            })
            .collect();
        let datos = comprimir(&a_bits(&rgba, w, h));
        OTRO.with(|o| o.borrow_mut().as_mut().unwrap().manda(Carga::Imagen { formato: FORMATO_1BIT, ancho: w, alto: h }, Some(&datos)));
    });
    p.esperar("la de bea", |p| p.imagenes().len() == 1);
    let png = p.carpeta.join("foto.png");
    png_de_prueba(&png, 1200, 900);
    p.guion.proximo(&png);
    p.tocar("img");
    p.esperar("la vista previa armada", |p| p.h.state().elegida.as_ref().and_then(|e| e.hecha()).and_then(|h| h.nivel()).is_some_and(|n| n.previa.is_some()));
    p.esperar("lo que cuesta", |p| p.h.state().elegida.as_ref().and_then(|e| e.hecha()).is_some_and(|h| h.costo_actual().is_some()));
    p.foto("deslizador");
    p.tocar("send");
    p.esperar("la propia confirmada", |p| p.imagenes().len() == 2 && p.imagenes()[1].entrada.estado == Estado::Confirmado);
    let sala = p.h.state().foto().sel.unwrap();
    p.esperar("las miniaturas", |p| {
        let imgs = p.imagenes();
        let g = &mut p.h.state_mut().galeria;
        imgs.iter().all(|b| matches!(g.vista(sala, &b.entrada), Vista::Lista(_)))
    });
    p.mandar("¡listo!");
    p.esperar("confirmado", |p| p.confirmado("¡listo!"));
    p.h.remove_cursor();
    p.foto("chat_claro");
    // El mismo chat en el tema oscuro.
    let oscuro = crate::tema::de_fabrica().swap_remove(1);
    let carpeta = p.carpeta.clone();
    p.h.state_mut().tema.elegir(Some(oscuro), Some(&carpeta)).unwrap();
    p.pasos(8);
    p.foto("chat_oscuro");
    // El visor.
    p.tocar("image");
    p.esperar("la imagen entera", |p| p.h.state().visor.is_some() && p.h.query_all_by_label("image").count() >= 3);
    p.foto("visor");
    p.h.key_press(egui::Key::Escape);
    p.pasos(3);
    // La ventana de la sala y los ajustes.
    p.tocar("ⓘ");
    p.esperar("la ventana de la sala", |p| p.hay("PEOPLE"));
    p.foto("sala");
    p.tocar("close");
    p.tocar("settings");
    p.esperar("los ajustes", |p| p.hay("backup"));
    p.foto("ajustes");
    p.tocar("close");
    // Y en `classic`, con la fuente pixel.
    let clasico = crate::tema::de_fabrica().swap_remove(2);
    p.h.state_mut().tema.elegir(Some(clasico), Some(&carpeta)).unwrap();
    p.h.remove_cursor();
    p.pasos(12);
    p.foto("chat_clasico");
}

#[test]
fn pasar_el_mouse_no_mueve_los_mensajes() {
    let mut p = Prueba::nueva("pasar");
    p.crear_contrasena(CONTRASENA);
    let archivo = p.carpeta.join("p.phunes");
    p.otro_crea_sala(&archivo);
    p.tocar("join");
    p.guion.proximo(&archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.is_some());
    for texto in ["uno", "dos", "tres"] {
        p.otro_dice(texto);
        p.esperar("el mensaje", |p| p.burbuja(texto).is_some_and(|b| b.acusar.is_some()));
    }
    p.h.remove_cursor();
    p.pasos(6);
    let lugares = |p: &Prueba| ["uno", "dos", "tres"].map(|t| p.h.get_by_label(t).rect());
    let antes = lugares(&p);
    // Con el mouse encima aparecen `↩` y `✓` al costado; lo de abajo no se mueve ni se encima.
    p.pasar(antes[0]);
    p.esperar("los botones", |p| p.hay("mark read") && p.hay("↩"));
    p.pasos(6);
    assert_eq!(lugares(&p), antes, "al pasar el mouse por un mensaje se movieron los demás");
    p.pasar(antes[1]);
    p.pasos(6);
    assert_eq!(lugares(&p), antes);
}
