//! Las notas de voz, el zumbido y los avisos del sistema en la pantalla, sin ventana: con el micrófono,
//! el parlante y los avisos de mentira (`aparatos::mentira`), que anotan lo que les llega.

use eframe::egui;
use phunes_cliente::modelo::{Carga, Estado};
use phunes_nucleo::sala5::{CODEC_MP4, CODEC_OPUS};

use super::{OTRO, Prueba};
use crate::aparatos::Notificacion;
use crate::aparatos::mentira::Compartido;
use crate::manejo::Manejo;
use crate::foto::Cuerpo;
use crate::sonido::grabar::Grabacion;
use crate::sonido::{opus, webm};

const CONTRASENA: &str = "una contraseña larga";

/// Entra (contraseña) y se une a la sala de la otra persona, "amigos".
fn en_la_sala(nombre: &str) -> Prueba {
    let mut p = Prueba::nueva(nombre);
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
    p
}

/// Una nota como la que graba la app: Opus en WebM (la arma su mismo código).
fn nota_webm(segundos: f64) -> Vec<u8> {
    let mut c = opus::Codificador::nuevo().unwrap();
    let mut p = vec![];
    c.empujar(&opus::pruebas::tono(segundos, opus::TASA), &mut p).unwrap();
    c.terminar(&mut p).unwrap();
    webm::armar(&p, opus::CUADRO_MS, c.pre_skip, segundos * 1000.0)
}

fn otro_manda(p: &mut Prueba, carga: Carga, bytes: Option<Vec<u8>>) {
    p.en_el_motor(move || {
        OTRO.with(|o| {
            o.borrow_mut().as_mut().unwrap().manda(carga, bytes.as_deref());
        });
    });
}

fn grabacion(p: &Manejo) -> Grabacion {
    let sala = p.h.state().foto().sel.unwrap_or_default();
    p.h.state().grabador.grabacion(sala)
}

fn tocadas(r: &Compartido) -> Vec<crate::aparatos::mentira::Tocada> {
    r.lock().unwrap().tocadas.clone()
}

fn avisos(r: &Compartido) -> Vec<Notificacion> {
    r.lock().unwrap().avisos.clone()
}

#[test]
fn notas_de_voz_escuchar_grabar_y_mandar() {
    let mut p = en_la_sala("notas");
    let r = p.registro.clone();
    // Una nota de la otra persona (Opus en WebM): suena por el parlante, lo que dura.
    otro_manda(&mut p, Carga::Audio { codec: CODEC_OPUS, ds: 20 }, Some(nota_webm(2.0)));
    p.esperar("la nota", |p| p.notas().iter().any(|b| !b.propia && b.cuerpo == Cuerpo::Nota { ds: 20 }));
    assert!(p.hay("► 0:02"));
    p.tocar("► 0:02");
    p.esperar("que suene", |_| !tocadas(&r).is_empty());
    p.esperar("■ mientras suena", |p| p.hay_parte("■ 0:0"));
    let t = tocadas(&r)[0].clone();
    assert!((t.segundos - 2.0).abs() < 0.01 && t.energia > 0.1 && t.tasa == 48_000, "{t:?}");
    // Termina sola y vuelve a ►.
    p.esperar("terminó", |p| p.hay("► 0:02"));
    // Una en MP4 (códec 2): su duración y "can't play here"; el toque no hace nada.
    otro_manda(&mut p, Carga::Audio { codec: CODEC_MP4, ds: 35 }, Some(vec![0, 0, 0, 24, b'f', b't', b'y', b'p']));
    p.esperar("la de MP4", |p| p.hay("► 0:04") && p.hay("can't play here"));
    p.tocar("► 0:04");
    p.pasos(10);
    assert_eq!(tocadas(&r).len(), 1);
    p.foto("nota_chat_recibida");

    // Grabar: `voice` → la cuenta regresiva desde el tope (25:00) y `stop`; `img` y `nudge` no están.
    p.tocar("voice");
    p.esperar("grabando", |p| matches!(grabacion(p), Grabacion::Grabando { .. }) && p.hay_parte("● "));
    assert!(p.hay("stop") && !p.hay("img") && !p.hay("nudge") && !p.hay("voice"));
    assert!(p.hay("● 25:00"));
    // Cuando mide (un segundo de sonido), la cuenta baja a lo que queda de verdad (unos 15 minutos).
    p.esperar("la cuenta medida", |p| matches!(grabacion(p), Grabacion::Grabando { quedan } if quedan < 1200));
    p.foto("nota_grabando");
    std::thread::sleep(std::time::Duration::from_millis(900));
    p.tocar("stop");
    p.esperar("la vista previa con lo que cuesta", |p| matches!(grabacion(p), Grabacion::Lista { costo: Some(_), .. }));
    let Grabacion::Lista { ds, bytes, txs, .. } = grabacion(&p.m) else { unreachable!() };
    assert!(ds >= 20 && txs == 1 && bytes > 1000, "{ds} {bytes} {txs}");
    let previa = format!("► {}", phunes_cliente::adjunto::duracion(ds));
    assert!(p.hay(&previa) && p.hay("discard") && p.hay("send") && p.hay_parte("1 tx · ≈ "));
    p.foto("nota_previa");
    // Escucharla.
    p.tocar(&previa);
    p.esperar("la previa suena", |p| tocadas(&r).len() == 2 && p.h.state().notas.previa_sonando());
    assert!((tocadas(&r)[1].segundos * 10.0 - f64::from(ds)).abs() <= 1.0);
    // Descartar y grabar de nuevo; esta vez se manda.
    p.tocar("discard");
    p.esperar("sin vista previa", |p| grabacion(p) == Grabacion::Nada && p.hay("voice"));
    p.tocar("voice");
    p.esperar("grabando", |p| matches!(grabacion(p), Grabacion::Grabando { .. }));
    std::thread::sleep(std::time::Duration::from_millis(800));
    p.tocar("stop");
    p.esperar("la vista previa", |p| matches!(grabacion(p), Grabacion::Lista { costo: Some(_), .. }));
    let Grabacion::Lista { ds, .. } = grabacion(&p.m) else { unreachable!() };
    p.tocar("send");
    p.esperar("la nota propia confirmada", |p| {
        p.notas().iter().any(|b| b.propia && b.cuerpo == Cuerpo::Nota { ds } && b.entrada.estado == Estado::Confirmado)
    });
    assert_eq!(grabacion(&p.m), Grabacion::Nada);
    // La propia también se escucha (sus bytes quedaron en memoria bajo su tx).
    let propia = format!("► {}", phunes_cliente::adjunto::duracion(ds));
    p.tocar(&propia);
    p.esperar("la propia suena", |_| tocadas(&r).len() == 3);
    p.foto("nota_chat");
    // El mismo chat, la grabación y la vista previa en el tema oscuro.
    let oscuro = crate::tema::de_fabrica().swap_remove(1);
    let carpeta = p.carpeta.clone();
    p.h.state_mut().tema.elegir(Some(oscuro), Some(&carpeta)).unwrap();
    p.pasos(4);
    p.foto("nota_chat_oscuro");
    p.tocar("voice");
    p.esperar("grabando", |p| matches!(grabacion(p), Grabacion::Grabando { quedan } if quedan < 1200));
    p.foto("nota_grabando_oscuro");
    p.tocar("stop");
    p.esperar("la vista previa", |p| matches!(grabacion(p), Grabacion::Lista { costo: Some(_), .. }));
    p.foto("nota_previa_oscuro");
    p.tocar("discard");
}

#[test]
fn zumbido_sacude_y_suena() {
    let mut p = en_la_sala("zumbido");
    let r = p.registro.clone();
    otro_manda(&mut p, Carga::Zumbido, None);
    p.esperar("el aviso", |p| p.hay_parte("nudged you"));
    assert_eq!(p.h.state().sacudidas, 1);
    let t = tocadas(&r);
    assert!(t.len() == 1 && (t[0].segundos - 0.6).abs() < 0.01 && t[0].energia > 0.05, "{t:?}");
    // Con el foco puesto, sin aviso del sistema.
    assert!(avisos(&r).is_empty());
    // Sin "notification sound": se sacude, pero no suena.
    p.tocar("settings");
    p.esperar("los ajustes", |p| p.hay("notification sound"));
    p.tocar("notification sound");
    p.esperar("apagado", |p| !p.h.state().foto().avisos.sonido);
    p.tecla(egui::Key::Escape);
    p.esperar("sin ventana", |p| p.h.state().modal.is_none());
    p.h.state_mut().sin_aviso();
    p.pasos(2);
    otro_manda(&mut p, Carga::Zumbido, None);
    p.esperar("el segundo", |p| p.h.state().sacudidas == 2);
    p.pasos(5);
    assert_eq!(tocadas(&r).len(), 1);
    // La sacudida corre el contenido y vuelve a su lugar.
    assert_eq!(crate::ui::desplazamiento(0.0), egui::Vec2::ZERO);
    assert_eq!(crate::ui::desplazamiento(0.08), egui::vec2(-9.0, 3.0));
    assert_eq!(crate::ui::desplazamiento(1.0), egui::Vec2::ZERO);
}

#[test]
fn avisos_del_sistema() {
    let mut p = en_la_sala("avisos");
    let r = p.registro.clone();
    // Mirando la sala: nada.
    p.otro_dice("hola");
    p.esperar("el mensaje", |p| p.burbuja("hola").is_some());
    assert!(avisos(&r).is_empty());
    // Con los ajustes abiertos encima, ya no se la mira: el aviso del sistema, sin el texto (de fábrica).
    p.tocar("settings");
    p.esperar("los ajustes", |p| p.hay("notifications") && p.hay("message text in notifications") && p.hay("notification sound"));
    p.otro_dice("¿estás?");
    p.esperar("el aviso", |_| !avisos(&r).is_empty());
    assert_eq!(avisos(&r)[0], Notificacion { titulo: "Phunes · amigos".into(), cuerpo: "New message".into(), sonido: true });
    // Con el texto: quién y qué.
    p.tocar("message text in notifications");
    p.esperar("prendido", |p| p.h.state().foto().avisos.texto);
    p.otro_dice("*mirá* esto");
    p.esperar("el segundo", |_| avisos(&r).len() == 2);
    let a = avisos(&r)[1].clone();
    assert!(a.cuerpo.ends_with(": mirá esto") && a.cuerpo.starts_with("0x"), "{a:?}");
    // Apagados: nada.
    p.tocar("notifications");
    p.esperar("apagados", |p| !p.h.state().foto().avisos.sistema);
    p.otro_dice("¿y ahora?");
    p.esperar("llegó", |p| p.h.state().foto().total_no_leidos >= 3);
    p.pasos(5);
    assert_eq!(avisos(&r).len(), 2);
    p.foto("ajustes_avisos");
}
