//! Las fotos del README y de la documentación (`docs/img/`, con los mismos nombres, achicadas a la mitad):
//! una sala con charla de mentira (Bea y Cata), un canal de Ana y una sala propia, en los temas claro,
//! oscuro y classic, la ventana de la sala y el canal visto por quien lee. Sin `PHUNES_FOTOS` recorre lo
//! mismo como prueba (también el visor). Todo en inglés: es lo que se publica.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use eframe::egui;
use egui_kittest::kittest::Queryable;
use phunes_cliente::banco::{ANVIL, Otro, billetera};
use phunes_cliente::modelo::{self, Carga, Estado, Modelo};
use phunes_nucleo::sala5::CODEC_OPUS;

use super::Prueba;
use crate::galeria::Vista;
use crate::sonido::{opus, webm};

const CONTRASENA: &str = "una contraseña larga";

thread_local! {
    /// La gente de las fotos (en el hilo del motor), por nombre.
    static GENTE: RefCell<HashMap<&'static str, Otro>> = RefCell::new(HashMap::new());
}

/// Corre `f` con esa persona en el hilo del motor.
fn con(p: &mut Prueba, quien: &'static str, f: impl FnOnce(&mut Otro) + Send + 'static) {
    p.en_el_motor(move || GENTE.with(|g| f(g.borrow_mut().get_mut(quien).unwrap())));
}

fn dice(p: &mut Prueba, quien: &'static str, texto: &str) {
    let t = texto.to_string();
    con(p, quien, move |o| {
        o.dice(&t);
    });
    p.esperar(texto, |p| p.burbuja(texto).is_some());
}

/// Agenda con ese nombre a quien escribió `texto`.
fn agendar(p: &mut Prueba, texto: &str, nombre: &str) {
    let quien = p.burbuja(texto).unwrap().quien;
    p.tocar(&quien);
    p.escribir("name", nombre);
    p.tecla(egui::Key::Enter);
    p.esperar("el nombre", |p| p.burbuja(texto).is_some_and(|b| b.quien == nombre));
}

/// Entra con el archivo de invitación `archivo` y le pone `nombre`.
fn entrar(p: &mut Prueba, archivo: &Path, nombre: &str) {
    p.tocar("join");
    p.guion.proximo(archivo);
    p.tocar("choose file");
    p.esperar("la invitación", |p| p.hay("✓ Anvil (local)"));
    p.escribir("room name", nombre);
    p.tocar("join");
    p.esperar("la sala", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == nombre));
}

/// Una nota de voz como la que graba la app (Opus en WebM).
fn nota_webm(segundos: f64) -> Vec<u8> {
    let mut c = opus::Codificador::nuevo().unwrap();
    let mut paquetes = vec![];
    c.empujar(&opus::pruebas::tono(segundos, opus::TASA), &mut paquetes).unwrap();
    c.terminar(&mut paquetes).unwrap();
    webm::armar(&paquetes, opus::CUADRO_MS, c.pre_skip, segundos * 1000.0)
}

/// Una foto de un lago al atardecer, sin grano (para que la imagen pese poco en el README).
fn lago(ruta: &Path) {
    let (w, h) = (1200u32, 900u32);
    let mezcla = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    };
    let (sol_x, sol_y, horizonte) = (0.66f32, 0.30f32, 0.58f32);
    let cielo = |fy: f32, fx: f32| {
        let base = mezcla([96.0, 140.0, 214.0], [250.0, 196.0, 150.0], fy / horizonte);
        let d = ((fx - sol_x).powi(2) + ((fy - sol_y) * 0.75).powi(2)).sqrt();
        mezcla(base, [255.0, 226.0, 170.0], 0.55 - d * 1.6)
    };
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let lejos = 0.40 + 0.07 * (fx * 4.0 + 0.6).sin() + 0.025 * (fx * 11.0).cos();
        let cerca = 0.50 + 0.04 * (fx * 7.0 + 2.0).sin() + 0.015 * (fx * 23.0).sin();
        let arboles = 0.555 - 0.012 * ((fx * 140.0).sin().abs() + (fx * 57.0).cos().abs());
        let c = if fy < horizonte {
            let d = ((fx - sol_x).powi(2) + ((fy - sol_y) * 0.75).powi(2)).sqrt();
            if fy > arboles {
                [34.0, 58.0, 48.0]
            } else if fy > cerca {
                mezcla([70.0, 84.0, 118.0], [52.0, 64.0, 92.0], (fy - cerca) * 8.0)
            } else if fy > lejos {
                mezcla([140.0, 136.0, 170.0], [112.0, 112.0, 150.0], (fy - lejos) * 6.0)
            } else if d < 0.045 {
                [255.0, 236.0, 190.0]
            } else {
                cielo(fy, fx)
            }
        } else {
            // El agua refleja el cielo, más oscuro, con la estela del sol.
            let t = (fy - horizonte) / (1.0 - horizonte);
            let reflejo = cielo((2.0 * horizonte - fy).max(0.0), fx);
            let agua = mezcla(mezcla(reflejo, [40.0, 70.0, 110.0], 0.45), [24.0, 44.0, 78.0], t);
            let ola = (fy * 260.0 + (fx * 31.0).sin() * 2.0).sin();
            let ancho = 0.025 + 0.09 * t;
            if (fx - sol_x).abs() < ancho * (0.6 + 0.4 * ola) && ola > 0.1 { mezcla(agua, [255.0, 222.0, 170.0], 0.75 - t * 0.4) } else { agua }
        };
        image::Rgb(c.map(|v| v.clamp(0.0, 255.0) as u8))
    });
    img.save(ruta).unwrap();
}

/// Elige un tema de fábrica (0 light, 1 dark, 2 classic) y deja que se dibuje.
fn tema(p: &mut Prueba, cual: usize) {
    let t = crate::tema::de_fabrica().swap_remove(cual);
    let carpeta = p.carpeta.clone();
    p.h.state_mut().tema.elegir(Some(t), Some(&carpeta)).unwrap();
    p.h.remove_cursor();
    p.pasos(12);
}

#[test]
fn fotos_del_readme() {
    let mut p = Prueba::nueva("readme");
    p.h.set_size(egui::vec2(1100.0, 800.0));
    p.crear_contrasena(CONTRASENA);

    // Una sala propia, la más vieja de la lista.
    p.crear_sala("family");
    p.mandar("Dinner at Grandma's on Sunday?");
    p.esperar("confirmado", |p| p.confirmado("Dinner at Grandma's on Sunday?"));

    // El canal de Ana, de solo lectura acá.
    let canal = p.carpeta.join("trail-news.phunes");
    let ruta = canal.clone();
    p.en_el_motor(move || {
        let mut m = Modelo::default();
        let id = m.crear_canal("canal", ANVIL, 100, billetera(11)).unwrap();
        let ana = Otro { m, id };
        std::fs::write(&ruta, phunes_cliente::invitacion::texto_de_archivo(&ana.invitacion(), None)).unwrap();
        GENTE.with(|g| g.borrow_mut().insert("ana", ana));
    });
    entrar(&mut p, &canal, "trail news");
    let aviso = "**Trail report**, Saturday\n- North loop: *open*\n- South loop: ~~open~~ closed after the storm\n- Ferry: every 30 min until `18:00`\n> The water is cold. Bring a jacket.";
    dice(&mut p, "ana", aviso);
    agendar(&mut p, aviso, "Ana");

    // La sala de Bea, con Cata.
    let sala = p.carpeta.join("lake-trip.phunes");
    let ruta = sala.clone();
    p.en_el_motor(move || {
        let bea = Otro::creador(ANVIL);
        let invitacion = bea.invitacion();
        std::fs::write(&ruta, phunes_cliente::invitacion::texto_de_archivo(&invitacion, None)).unwrap();
        let mut m = Modelo::default();
        let id = m.agregar("sala", modelo::leer_invitacion(&invitacion).unwrap(), billetera(10)).unwrap();
        GENTE.with(|g| {
            g.borrow_mut().insert("bea", bea);
            g.borrow_mut().insert("cata", Otro { m, id });
        });
    });
    entrar(&mut p, &sala, "lake trip");
    let hola = "Who's up for the lake on **Saturday**?";
    dice(&mut p, "bea", hola);
    agendar(&mut p, hola, "Bea");
    let manejo = "Me! I can drive, leaving at 8.";
    dice(&mut p, "cata", manejo);
    agendar(&mut p, manejo, "Cata");

    // Una foto propia, en color.
    let png = p.carpeta.join("lake.png");
    lago(&png);
    p.guion.proximo(&png);
    p.tocar("img");
    p.esperar("la vista previa", |p| p.h.state().elegida.as_ref().and_then(|e| e.hecha()).and_then(|h| h.nivel()).is_some_and(|n| n.previa.is_some()));
    p.esperar("lo que cuesta", |p| p.h.state().elegida.as_ref().and_then(|e| e.hecha()).is_some_and(|h| h.costo_actual().is_some()));
    p.tocar("send");
    p.esperar("la foto confirmada", |p| p.imagenes().first().is_some_and(|b| b.entrada.estado == Estado::Confirmado));

    let lista = "Packing list:\n- *sunscreen* and two `paddles`\n- ~~speaker~~ __snacks__\n> Last ferry back is at 6.";
    dice(&mut p, "bea", lista);
    let nota = nota_webm(14.0);
    con(&mut p, "cata", move |o| {
        o.manda(Carga::Audio { codec: CODEC_OPUS, ds: 140 }, Some(&nota));
    });
    p.esperar("la nota", |p| p.notas().len() == 1);

    // Una respuesta, desde el ↩ de la lista de Bea (el puntero, quieto encima hasta que deja de moverse). La
    // cita es la que resuelva el motor por los 16 bytes del hash: con tx de mentira que empiezan todas en
    // cero sale la primera de Bea; con tx firmadas de verdad, la lista. Las dos quedan bien en la foto.
    // Después Bea la marca como leída.
    let donde = |p: &Prueba| p.h.query_all_by_label_contains("Packing list").last().unwrap().rect();
    let mut r = donde(&p);
    loop {
        p.pasar(r);
        p.pasos(8);
        if donde(&p) == r {
            break;
        }
        r = donde(&p);
    }
    p.esperar("el ↩", |p| p.hay("↩"));
    p.tocar("↩");
    p.esperar("la barra de respuesta", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.respondiendo.as_ref().is_some_and(|c| c.quien == "Bea")));
    let respuesta = "I'll bring the **tent**.";
    p.mandar(respuesta);
    p.esperar("confirmada", |p| p.confirmado(respuesta));
    let tx = p.burbuja(respuesta).unwrap().entrada.tx.unwrap();
    con(&mut p, "bea", move |o| {
        o.lee_hasta(&tx);
    });
    p.esperar("el ✓✓", |p| p.hay("✓✓"));

    // Ana publica otra vez: el canal queda con algo sin leer.
    con(&mut p, "ana", |o| {
        o.dice("Parking at the north gate fills up by 9. Come early.");
    });
    p.pasos(20);
    let sel = p.h.state().foto().sel.unwrap();
    p.esperar("la miniatura", |p| {
        let imgs = p.imagenes();
        let g = &mut p.h.state_mut().galeria;
        imgs.iter().all(|b| matches!(g.vista(sel, &b.entrada), Vista::Lista(_)))
    });

    tema(&mut p, 0);
    p.foto("chat-light");
    tema(&mut p, 1);
    p.foto("chat-dark");
    // El visor (sin foto) y la ventana de la sala, en oscuro.
    p.tocar("image");
    p.esperar("la imagen entera", |p| p.h.state().visor.is_some() && p.h.query_all_by_label("image").count() >= 2);
    p.h.key_press(egui::Key::Escape);
    p.pasos(3);
    p.tocar("ⓘ");
    p.esperar("la ventana de la sala", |p| p.hay("PEOPLE"));
    p.foto("room-window");
    p.tocar("close");
    tema(&mut p, 2);
    p.foto("theme-classic");

    // El canal, como lo ve quien lee.
    tema(&mut p, 0);
    p.tocar("trail news");
    p.esperar("el canal", |p| p.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == "trail news"));
    p.esperar("la línea de solo lectura", |p| p.hay("read-only channel"));
    p.h.remove_cursor();
    p.pasos(8);
    p.foto("channel-reader");
}
