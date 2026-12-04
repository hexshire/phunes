//! El conductor de las pruebas de punta a punta (`pruebas/`, `punta`): la app de verdad (el motor
//! nativo, la red, lo guardado en una carpeta de la corrida), sin ventana, manejada con egui_kittest
//! por sus rótulos de accesibilidad (`manejo`). Lee órdenes de la entrada estándar (una por renglón, en
//! JSON) y contesta en la salida estándar (una por renglón, en JSON: `{"ok": …}` o `{"error": "…"}`).
//! Lo que cuenta va por la salida de errores.
//!
//! Las órdenes son pasos de alguien que usa la app (crear la contraseña, una sala, mandar, responder,
//! elegir una imagen, grabar y escuchar notas de voz, zumbar, cambiar la clave, sacar a alguien, mudar
//! la sala, poner un nodo, agendar, los temas, el respaldo) y preguntas sobre lo que se ve. Cada paso se
//! hace tocando la pantalla, nunca llamando al motor por atrás; las preguntas leen la foto que dibuja la
//! pantalla.
//!
//! El micrófono, el parlante y los avisos del sistema son los de mentira (`aparatos::mentira`): un tono
//! (`--microfono-x`: cuántas veces más rápido que el reloj) y un registro de lo que sonó y se avisó.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use phunes_cliente::cadena;
use phunes_cliente::formato::{Bloque, Trozo};
use phunes_cliente::invitacion::leer_archivo;
use phunes_cliente::modelo::Estado;
use serde_json::{Value, json};

use crate::aparatos::Aparatos;
use crate::aparatos::mentira::Compartido;
use crate::archivos::Guion;
use crate::foto::{Burbuja, CitaFila, Cuerpo, Fila, Marca};
use crate::galeria::Vista;
use crate::manejo::Manejo;
use crate::sonido::grabar::Grabacion;
use crate::ui::{App, Modal, Opciones};

/// `conductor --dir <carpeta de la app> --archivos <carpeta para guardar> [--fotos <carpeta>]
/// [--microfono-x <veces>] [<invitación.phunes>…]`. Los archivos sueltos llegan como los que se pasan
/// al abrir la app (`phunes <archivo>`): esperan a que se abra lo guardado y abren "join".
pub fn correr(args: &[String]) -> Result<(), String> {
    let mut opciones: Vec<(String, String)> = vec![];
    let mut sueltos: Vec<PathBuf> = vec![];
    let mut i = 0;
    while let Some(a) = args.get(i) {
        i += 1;
        if a.starts_with("--") {
            let v = args.get(i).ok_or_else(|| format!("missing value for {a}"))?.clone();
            i += 1;
            opciones.push((a.clone(), v));
        } else {
            sueltos.push(PathBuf::from(a));
        }
    }
    let valor = |nombre: &str| opciones.iter().find(|o| o.0 == nombre).map(|o| o.1.clone());
    let dir = PathBuf::from(valor("--dir").ok_or("missing --dir")?);
    let archivos = PathBuf::from(valor("--archivos").ok_or("missing --archivos")?);
    std::fs::create_dir_all(&archivos).map_err(|e| e.to_string())?;
    let guion = Guion::en(&archivos);
    let g = guion.clone();
    let candado = crate::candado(&dir)?;
    let velocidad = valor("--microfono-x").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0);
    let registro = Compartido::default();
    let r = registro.clone();
    let de_afuera = !sueltos.is_empty();
    for ruta in sueltos {
        crate::abrir::pedir(ruta);
    }
    let mut m = Manejo::con(guion, move |cc| {
        let mut app = App::nueva(cc, Opciones { carpeta: dir, elector: Box::new(g), aparatos: Aparatos::de_mentira(r, velocidad) });
        if de_afuera {
            app.escuchar_archivos();
        }
        app
    });
    let ctx = Contexto { registro, velocidad };
    m.paciencia = Duration::from_secs(120);
    m.fotos = valor("--fotos").map(PathBuf::from);
    // Las órdenes llegan por otro hilo: mientras tanto la app sigue dibujando (y el motor, leyendo).
    let (envia, recibe) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for renglon in std::io::stdin().lock().lines().map_while(Result::ok) {
            if envia.send(renglon).is_err() {
                break;
            }
        }
    });
    eprintln!("conductor: listo");
    contestar(&json!({ "ok": "listo" }));
    loop {
        match recibe.recv_timeout(Duration::from_millis(15)) {
            Ok(renglon) => {
                let orden: Value = match serde_json::from_str(&renglon) {
                    Ok(v) => v,
                    Err(e) => {
                        contestar(&json!({ "error": format!("not JSON: {e}") }));
                        continue;
                    }
                };
                if orden["op"] == "salir" {
                    contestar(&json!({ "ok": "chau" }));
                    break;
                }
                // Cada orden con su paciencia (`espera`, en segundos), o la de siempre.
                m.paciencia = Duration::from_secs(orden["espera"].as_u64().unwrap_or(120));
                // Un paso que falla (una espera que vence) entra en pánico: se cuenta como error y se sigue.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| atender(&mut m, &ctx, &orden)));
                match r {
                    Ok(Ok(v)) => contestar(&json!({ "ok": v })),
                    Ok(Err(e)) => contestar(&json!({ "error": e })),
                    Err(p) => {
                        let texto = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                        // Solo el primer renglón (el árbol de accesibilidad entero va al registro).
                        let corto: String = texto.lines().next().unwrap_or_default().chars().take(400).collect();
                        contestar(&json!({ "error": corto }));
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => m.pasos(1),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(m);
    drop(candado);
    Ok(())
}

fn contestar(v: &Value) {
    let mut salida = std::io::stdout().lock();
    let _ = writeln!(salida, "{v}");
    let _ = salida.flush();
}

fn texto<'a>(orden: &'a Value, campo: &str) -> Result<&'a str, String> {
    orden[campo].as_str().ok_or_else(|| format!("missing {campo}"))
}

/// Abre la ventana de la sala elegida ("ⓘ") y espera su detalle.
fn abrir_sala(m: &mut Manejo) {
    m.tocar("ⓘ");
    m.esperar("la ventana de la sala", |m| m.h.state().foto().detalle.is_some() && m.hay("PEOPLE"));
}

/// Toca un botón de una ventana que puede tener que correrse hasta él (las ventanas largas corren
/// adentro): primero lo trae a la vista.
fn tocar_visible(m: &mut Manejo, rotulo: &str) {
    m.pasos(2);
    if let Some(n) = m.h.query_all_by_label(rotulo).last() {
        n.scroll_to_me();
    }
    m.pasos(4);
    m.tocar(rotulo);
}

/// Cierra la ventana abierta con su `close` (o `done`) y espera que se vaya.
fn cerrar(m: &mut Manejo) {
    if m.h.state().modal.is_none() {
        return;
    }
    let boton = if m.hay("close") { "close" } else { "done" };
    tocar_visible(m, boton);
    m.esperar("la ventana cerrada", |m| m.h.state().modal.is_none());
}

/// Borra lo escrito en el campo con ese rótulo (al final, con la tecla de borrar, de a una letra).
fn vaciar_campo(m: &mut Manejo, rotulo: &str) {
    let campo = |m: &Manejo| m.h.query_all_by_label(rotulo).find(|n| matches!(n.accesskit_node().role(), egui::accesskit::Role::TextInput)).map(|n| (n.rect(), n.value().unwrap_or_default()));
    let Some((r, valor)) = campo(m) else { return };
    if valor.is_empty() {
        return;
    }
    m.clic(r);
    m.tecla(egui::Key::End);
    for _ in 0..valor.chars().count() {
        m.h.key_press(egui::Key::Backspace);
        m.h.step();
    }
    m.pasos(2);
}

/// Los ajustes ("settings").
fn ajustes(m: &mut Manejo) {
    if !matches!(m.h.state().modal, Some(Modal::Ajustes(_))) {
        cerrar(m);
        m.tocar("settings");
    }
    m.esperar("los ajustes", |m| matches!(m.h.state().modal, Some(Modal::Ajustes(_))) && m.hay("backup"));
}

/// Escribe en el campo vacío que tiene esa pista (los campos sin rótulo: el chain id y el nodo de los
/// ajustes y de la mudanza).
fn escribir_en_pista(m: &mut Manejo, pista: &str, valor: &str) {
    m.pasos(2);
    if let Some(n) = m.h.query_all_by(|n| n.placeholder() == Some(pista)).next() {
        n.scroll_to_me();
    }
    m.pasos(4);
    let r = m.h.query_all_by(|n| n.placeholder() == Some(pista)).next().map(|n| n.rect());
    let Some(r) = r else {
        m.foto("falla");
        panic!("no está el campo con la pista {pista}");
    };
    m.clic(r);
    m.h.query_all_by(|n| n.placeholder() == Some(pista)).find(|n| n.rect() == r).unwrap().type_text(valor);
    m.pasos(2);
}

/// El valor del campo con ese rótulo, si está.
fn valor_de_campo(m: &Manejo, rotulo: &str) -> Option<String> {
    m.h.query_all_by_label(rotulo).find(|n| matches!(n.accesskit_node().role(), egui::accesskit::Role::TextInput)).and_then(|n| n.value())
}

/// Dónde se ve el texto de un mensaje (como se dibuja: sin las marcas del formato).
fn en_pantalla(m: &Manejo, texto: &str) -> Option<egui::Rect> {
    let plano = phunes_cliente::formato::texto_plano(texto);
    [texto, plano.as_str()].into_iter().find_map(|t| m.h.query_all_by_label(t).next().map(|n| n.rect()))
}

fn lineas(m: &Manejo) -> Vec<String> {
    m.h.state().foto().elegida.as_ref().map_or(vec![], |s| {
        s.filas
            .iter()
            .filter_map(|f| match f {
                Fila::Linea(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    })
}

fn estado_de(e: Estado) -> &'static str {
    match e {
        Estado::Confirmado => "confirmado",
        Estado::Fallo => "fallo",
        _ => "pendiente",
    }
}

fn cita_de(b: &Burbuja) -> Option<String> {
    b.cita.as_ref().map(|c| match c {
        CitaFila::Original { renglon, .. } => renglon.clone(),
        CitaFila::SinOriginal => crate::vista::CITA_SIN_ORIGINAL.to_string(),
    })
}

/// Un mensaje como lo dibuja la lista.
fn burbuja_json(b: &Burbuja) -> Value {
    let (marca, titulo, error) = match &b.marca {
        Marca::Normal { marca, titulo, .. } => (marca.to_string(), titulo.clone(), None),
        Marca::Fallo { error, .. } => ("!".to_string(), String::new(), Some(error.clone())),
    };
    let tipo = match b.cuerpo {
        Cuerpo::Texto(_) => "texto",
        Cuerpo::Nota { .. } | Cuerpo::NotaSin => "nota",
        Cuerpo::Imagen(_) | Cuerpo::ImagenSin => "imagen",
    };
    json!({
        "texto": b.entrada.texto, "tipo": tipo, "propia": b.propia, "quien": b.quien, "wallet": b.wallet,
        "estado": estado_de(b.entrada.estado), "marca": marca, "titulo": titulo, "error": error,
        "cita": cita_de(b), "tx": b.entrada.tx, "progreso": b.progreso,
        "responder": b.responder.is_some(), "acusar": b.acusar.is_some(),
    })
}

fn mensajes(m: &Manejo) -> Vec<Value> {
    m.h.state().foto().elegida.as_ref().map_or(vec![], |s| {
        s.filas
            .iter()
            .filter_map(|x| match x {
                Fila::Mensaje(b) => Some(burbuja_json(b)),
                _ => None,
            })
            .collect()
    })
}

/// Los trozos de un renglón, como los dibuja `texto` (negrita, cursiva, subrayado, tachado, código).
fn trozos_json(t: &[Trozo]) -> Value {
    Value::Array(
        t.iter()
            .map(|x| match x {
                Trozo::Texto(s) => json!({ "t": s }),
                Trozo::Codigo(s) => json!({ "code": s }),
                Trozo::Negrita(h) => json!({ "b": trozos_json(h) }),
                Trozo::Cursiva(h) => json!({ "i": trozos_json(h) }),
                Trozo::Subrayado(h) => json!({ "u": trozos_json(h) }),
                Trozo::Tachado(h) => json!({ "s": trozos_json(h) }),
            })
            .collect(),
    )
}

fn bloques_json(b: &[Bloque]) -> Value {
    Value::Array(
        b.iter()
            .map(|x| match x {
                Bloque::Parrafo(t) => json!({ "p": trozos_json(t) }),
                Bloque::Codigo(c) => json!({ "pre": c }),
                Bloque::Cita(t) => json!({ "quote": trozos_json(t) }),
                Bloque::Lista(items) => json!({ "list": items.iter().map(|i| trozos_json(i)).collect::<Vec<_>>() }),
            })
            .collect(),
    )
}

/// Lo del conductor que no es de la app: el registro de los aparatos de mentira.
struct Contexto {
    registro: Compartido,
    velocidad: f64,
}

/// La cuenta regresiva que se ve ("● 24:59"), si se está grabando.
fn cuenta(m: &Manejo) -> Option<String> {
    let es_reloj = |t: &str| t.split_once(':').is_some_and(|(a, b)| !a.is_empty() && b.len() == 2 && a.chars().chain(b.chars()).all(|c| c.is_ascii_digit()));
    m.h.query_all_by_label_contains("● ")
        .filter_map(|n| n.accesskit_node().label().or_else(|| n.accesskit_node().value()))
        .filter_map(|t| t.strip_prefix("● ").map(str::to_string))
        .find(|t| es_reloj(t))
}

fn grabacion(m: &Manejo) -> Grabacion {
    let sala = m.h.state().foto().sel.unwrap_or_default();
    m.h.state().grabador.grabacion(sala)
}

/// El rótulo de una cadena en las listas ("Anvil (local) · 31337", "chain 424242").
fn rotulo_cadena(orden: &Value) -> String {
    crate::vista::rotulo_cadena(orden["cadena"].as_u64().unwrap_or(31337))
}

/// La imagen elegida como se ve en la vista previa.
struct Previa {
    txs: usize,
    formato: u8,
    ancho: u16,
    alto: u16,
    /// El mejor nivel que entra en una transacción (donde arranca el deslizador).
    una_tx: usize,
    niveles: usize,
    elegido: usize,
    gris: bool,
}

fn nivel_elegido(m: &Manejo) -> Option<Previa> {
    let h = m.h.state().elegida.as_ref().and_then(|e| e.hecha())?;
    let n = h.nivel()?;
    Some(Previa { txs: n.nivel.txs(), formato: n.nivel.formato, ancho: n.nivel.ancho, alto: n.nivel.alto, una_tx: h.una_tx, niveles: h.niveles.len(), elegido: h.elegido, gris: h.gris })
}

fn atender(m: &mut Manejo, ctx: &Contexto, orden: &Value) -> Result<Value, String> {
    let registro = &ctx.registro;
    match orden["op"].as_str().unwrap_or_default() {
        "crear_contrasena" => {
            m.crear_contrasena(texto(orden, "contrasena")?);
            Ok(json!(true))
        }
        "entrar" => {
            // Lo guardado que ya está: "password" y "open".
            let c = texto(orden, "contrasena")?;
            m.esperar("la pantalla de la contraseña", |m| m.hay("password") && m.hay("open"));
            m.escribir("password", c);
            m.tocar("open");
            m.esperar("las salas", |m| m.h.state().foto().abierto && m.hay("+ new"));
            Ok(json!(m.h.state().foto().salas.iter().map(|s| s.nombre.clone()).collect::<Vec<_>>()))
        }
        "crear_sala" => {
            // Como alguien: "+ new", nombre, la cadena, la wallet, "create"; de la invitación, "save file".
            let nombre = texto(orden, "nombre")?;
            m.tocar("+ new");
            m.esperar("la ventana de sala nueva", |m| m.hay("new room"));
            m.escribir("room name", nombre);
            if orden["canal"] == true {
                m.elegir("kind", "channel · only you can write");
            }
            m.elegir("chain", &rotulo_cadena(orden));
            if let Some(w) = orden["wallet"].as_str() {
                // Una de la lista (por su rótulo) o "new wallet" con ese nombre (`nombre_wallet`).
                m.elegir("wallet", w);
                if let Some(n) = orden["nombre_wallet"].as_str() {
                    m.escribir("wallet name", n);
                }
            }
            m.tocar("create");
            let titulo = format!("invite to {nombre}");
            m.esperar("la invitación", |m| m.hay(&titulo));
            m.tocar("save file");
            m.esperar("guardada", |m| m.hay("✓ saved"));
            let archivo = m.guion.ultimo_guardado().ok_or("no invite file")?;
            let leida = leer_archivo(&std::fs::read_to_string(&archivo).map_err(|e| e.to_string())?)?;
            m.tocar("done");
            m.esperar("la sala elegida", |m| m.h.state().foto().wallet.is_some() && m.h.state().modal.is_none());
            let wallet = m.h.state().foto().wallet.as_ref().map(|w| w.completa.clone()).unwrap_or_default();
            Ok(json!({ "invitacion": leida.invitacion, "archivo": archivo, "wallet": wallet, "nodo": leida.nodo }))
        }
        "crear_directo" => {
            // "+ new", kind 1:1, "their address" (`con`), la cadena, la wallet de la lista con esa dirección
            // (`wallet`, si se pide), "create": sin invitación, queda elegida esperando su clave.
            let con = texto(orden, "con")?;
            m.tocar("+ new");
            m.esperar("la ventana de sala nueva", |m| m.hay("new room"));
            if let Some(n) = orden["nombre"].as_str() {
                m.escribir("room name", n);
            }
            m.elegir("kind", &format!("{} · only you and one address", crate::vista::DIRECTO));
            m.esperar("el campo de la dirección", |m| m.hay("their address"));
            m.escribir("their address", con);
            m.elegir("chain", &rotulo_cadena(orden));
            if let Some(w) = orden["wallet"].as_str() {
                let w = cadena::parsear_dir(w)?;
                let rotulo = m.h.state().foto().wallets.iter().find(|x| x.direccion == w).map(|x| crate::vista::rotulo_de_opcion(&x.nombre, &x.direccion)).ok_or("not one of the wallets")?;
                m.elegir("wallet", &rotulo);
            }
            m.tocar("create");
            m.esperar("la charla elegida", |m| m.h.state().modal.is_none() && m.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.directo));
            let f = m.h.state().foto();
            let s = f.elegida.as_ref().ok_or("no chat")?;
            Ok(json!({ "nombre": s.cabecera.nombre, "wallet": f.wallet.as_ref().map(|w| w.completa.clone()), "espera": s.barra == crate::vista::Barra::Espera }))
        }
        "saludar" => {
            // El paso que toca en la barra de una charla de a dos que espera: "say hi · 1 tx" o, si la otra
            // wallet ya saludó, "answer · 1 tx". Espera a que salga (el botón deja de estar).
            m.esperar("el botón del saludo", |m| m.hay("say hi · 1 tx") || m.hay("answer · 1 tx"));
            let boton = if m.hay("answer · 1 tx") { "answer · 1 tx" } else { "say hi · 1 tx" };
            m.tocar(boton);
            m.esperar("el saludo", |m| !m.hay(boton) && !m.hay("sending …"));
            Ok(json!(boton))
        }
        "unirse" => {
            // "join" → "choose file" con el archivo de invitación (el nodo que trae, si acá no hay uno).
            let ruta = texto(orden, "archivo")?;
            m.tocar("join");
            m.esperar("la ventana", |m| m.hay("join a room"));
            m.guion.proximo(ruta);
            m.tocar("choose file");
            m.esperar("lo que dice la invitación", |m| m.hay_parte("✓ "));
            unirse_en_la_ventana(m, orden)
        }
        "unirse_abierto" => {
            // El archivo con que se abrió la app: "join" se abre solo, ya lleno, al abrir lo guardado.
            m.esperar("join, abierta sola", |m| matches!(m.h.state().modal, Some(Modal::Unirse(_))) && m.hay_parte("✓ "));
            unirse_en_la_ventana(m, orden)
        }
        "nodo" => {
            // Los ajustes, "NODES": el chain id (o el que trae "add node" del encabezado) y la URL, "add".
            let url = texto(orden, "url")?;
            match orden["cadena"].as_u64() {
                Some(c) => {
                    ajustes(m);
                    escribir_en_pista(m, "chain id", &c.to_string());
                }
                None => {
                    cerrar(m);
                    m.tocar("add node");
                    m.esperar("los ajustes", |m| matches!(m.h.state().modal, Some(Modal::Ajustes(_))) && m.hay("backup"));
                }
            }
            escribir_en_pista(m, "https://…", url);
            tocar_visible(m, "add");
            m.esperar("el nodo en la lista", |m| m.h.state().foto().nodos.iter().any(|n| n.1.trim_end_matches('/') == url.trim_end_matches('/')));
            let nodos = m.h.state().foto().nodos.clone();
            cerrar(m);
            Ok(json!(nodos))
        }
        "al_dia" => {
            m.esperar("la sala al día", |m| {
                m.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.siempre.is_empty() && s.cabecera.ancho.contains('#'))
            });
            Ok(json!(m.h.state().foto().elegida.as_ref().map(|s| s.cabecera.ancho.clone())))
        }
        "saldo" => {
            m.esperar("el saldo", |m| m.h.state().foto().wallet.as_ref().is_some_and(|w| w.rotulo.ends_with("ETH")));
            Ok(json!(m.h.state().foto().wallet.as_ref().map(|w| w.rotulo.clone())))
        }
        "mandar" => {
            let t = texto(orden, "texto")?.to_string();
            m.mandar(&t);
            m.esperar(&format!("confirmado: {t}"), |m| m.confirmado(&t));
            let b = m.burbuja(&t).ok_or("gone")?;
            Ok(burbuja_json(&b))
        }
        "escribir" => {
            // Lo escribe en la caja y aprieta Enter, sin esperar nada (`rafaga`: varios seguidos).
            let textos: Vec<String> = match orden["textos"].as_array() {
                Some(v) => v.iter().filter_map(|t| t.as_str().map(str::to_string)).collect(),
                None => vec![texto(orden, "texto")?.to_string()],
            };
            for t in &textos {
                m.mandar(t);
            }
            let caja = m.h.state().caja.texto.clone();
            let bytes = m.h.query_all_by_label_contains("/16000").next().and_then(|n| n.accesskit_node().value().or_else(|| n.accesskit_node().label()));
            Ok(json!({ "caja": caja, "cuenta": bytes }))
        }
        "tecla" => {
            // Una tecla (con la caja de escribir enfocada antes, si `caja`): "Enter", "Backspace", "Escape".
            // (Con mucho escrito, la caja corre adentro y su medio puede quedar fuera de la vista: se la
            // enfoca como lo haría un lector de pantalla.)
            if orden["caja"] == true && !m.h.query_all_by_label("message").next().is_some_and(|n| n.is_focused()) {
                m.h.query_all_by_label("message").next().ok_or("no message box")?.focus();
                m.pasos(3);
            }
            let k = egui::Key::from_name(texto(orden, "tecla")?).ok_or("unknown key")?;
            m.tecla(k);
            Ok(json!({ "caja": m.h.state().caja.texto.clone() }))
        }
        "esperar_texto" => {
            let t = texto(orden, "texto")?.to_string();
            m.esperar(&format!("llegó: {t}"), |m| m.burbuja(&t).is_some_and(|b| !b.propia || orden["propia"] == true));
            let b = m.burbuja(&t).ok_or("gone")?;
            Ok(burbuja_json(&b))
        }
        "no_llega" => {
            // Que en `segundos` no aparezca ese texto en la sala elegida.
            let t = texto(orden, "texto")?.to_string();
            let hasta = Instant::now() + Duration::from_secs_f64(orden["segundos"].as_f64().unwrap_or(10.0));
            while Instant::now() < hasta {
                m.pasos(1);
                if m.burbuja(&t).is_some() {
                    return Err(format!("it arrived: {t}"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(json!(true))
        }
        "esperar_confirmado" => {
            let t = texto(orden, "texto")?.to_string();
            m.esperar(&format!("confirmado: {t}"), |m| m.confirmado(&t));
            let b = m.burbuja(&t).ok_or("gone")?;
            Ok(burbuja_json(&b))
        }
        "responder" => {
            // Pasar por el mensaje, `↩`, escribir y Enter.
            let a = texto(orden, "a")?.to_string();
            let t = texto(orden, "texto")?.to_string();
            m.esperar("el original, respondible", |m| m.burbuja(&a).is_some_and(|b| b.responder.is_some()));
            let r = en_pantalla(m, &a).ok_or("original not on screen")?;
            m.pasar(r);
            m.esperar("el ↩", |m| m.hay("↩"));
            m.tocar("↩");
            m.esperar("la barra de respuesta", |m| m.h.state().foto().elegida.as_ref().is_some_and(|s| s.respondiendo.is_some()));
            m.mandar(&t);
            m.esperar(&format!("confirmado: {t}"), |m| m.confirmado(&t));
            let b = m.burbuja(&t).ok_or("gone")?;
            Ok(burbuja_json(&b))
        }
        "acusar" => {
            // Pasar por el mensaje ajeno y tocar su `✓` (marcar como leído hasta ahí).
            let t = texto(orden, "texto")?.to_string();
            m.esperar("el mensaje, con su ✓", |m| m.burbuja(&t).is_some_and(|b| b.acusar.is_some()));
            let r = en_pantalla(m, &t).ok_or("message not on screen")?;
            m.pasar(r);
            m.esperar("el ✓", |m| m.hay("mark read"));
            m.tocar("mark read");
            m.esperar("sin ✓", |m| m.burbuja(&t).is_some_and(|b| b.acusar.is_none()));
            Ok(json!({}))
        }
        "leido" => {
            // Un mensaje propio que alguien marcó como leído: su `✓✓` y su título.
            let t = texto(orden, "texto")?.to_string();
            let leido = |b: &Burbuja| matches!(&b.marca, Marca::Normal { marca: "✓✓", .. });
            m.esperar(&format!("✓✓ en {t}"), |m| m.burbuja(&t).is_some_and(|b| b.propia && leido(&b)));
            let Some(Marca::Normal { titulo, .. }) = m.burbuja(&t).map(|b| b.marca) else { return Err("gone".into()) };
            Ok(json!({ "titulo": titulo }))
        }
        "mensajes" => Ok(json!(mensajes(m))),
        "formato" => {
            // Un mensaje de texto como lo dibuja la lista: sus bloques y si cada renglón se ve.
            let t = texto(orden, "texto")?.to_string();
            m.esperar(&format!("el mensaje: {t}"), |m| m.burbuja(&t).is_some());
            let b = m.burbuja(&t).ok_or("gone")?;
            let Cuerpo::Texto(bloques) = &b.cuerpo else { return Err("not a text".into()) };
            Ok(json!({ "bloques": bloques_json(bloques), "propia": b.propia }))
        }
        "hay" => Ok(json!(m.hay(texto(orden, "rotulo")?))),
        "hay_parte" => Ok(json!(m.hay_parte(texto(orden, "parte")?))),
        "imagen" => {
            // `img` → el archivo → `gray` si se pide → el deslizador al nivel pedido ("max": el de más
            // calidad; "min": el de 1 bit; si no, donde arranca: el mejor que entra en una tx) → `send`.
            let ruta = texto(orden, "archivo")?;
            m.guion.proximo(ruta);
            m.tocar("img");
            m.esperar("la vista previa", |m| m.h.state().elegida.as_ref().and_then(|e| e.hecha()).and_then(|h| h.nivel()).is_some_and(|n| n.previa.is_some()));
            let una_tx = nivel_elegido(m).map(|n| n.una_tx).ok_or("no preview")?;
            if orden["gris"] == true {
                m.tocar("gray");
                m.esperar("en grises", |m| nivel_elegido(m).is_some_and(|n| n.gris) && m.h.state().elegida.as_ref().and_then(|e| e.hecha()).is_some_and(|h| !h.armando));
            }
            let niveles = nivel_elegido(m).map(|n| n.niveles).ok_or("no levels")?;
            let (tecla, meta) = match orden["nivel"].as_str() {
                Some("max") => (Some(egui::Key::ArrowRight), niveles - 1),
                Some("min") => (Some(egui::Key::ArrowLeft), 0),
                _ => (None, una_tx),
            };
            if let Some(k) = tecla {
                // Con el teclado, como alguien: el deslizador con el foco y la flecha.
                let r = m.h.query_all_by_label("quality").next().map(|n| n.rect()).ok_or("no slider")?;
                m.clic(r);
                for _ in 0..niveles {
                    m.tecla(k);
                }
            }
            m.esperar("el nivel", |m| nivel_elegido(m).is_some_and(|n| n.elegido == meta));
            m.esperar("la vista previa del nivel", |m| m.h.state().elegida.as_ref().and_then(|e| e.hecha()).and_then(|h| h.nivel()).is_some_and(|n| n.previa.is_some()));
            m.esperar("lo que cuesta", |m| m.h.state().elegida.as_ref().and_then(|e| e.hecha()).is_some_and(|h| h.costo_actual().is_some()));
            let Previa { txs, formato, ancho, alto, .. } = nivel_elegido(m).ok_or("no level")?;
            let boton = crate::vista::rotulo_de_envio(txs);
            m.tocar(&boton);
            let antes = m.imagenes().len();
            m.esperar("la imagen en la lista", |m| m.imagenes().len() > antes || m.h.state().elegida.is_none());
            m.esperar("la imagen confirmada", |m| {
                m.imagenes().last().is_some_and(|b| b.propia && b.entrada.estado == Estado::Confirmado && b.progreso.is_none())
            });
            Ok(json!({ "txs": txs, "una_tx": una_tx, "niveles": niveles, "formato": formato, "ancho": ancho, "alto": alto, "boton": boton }))
        }
        "esperar_imagen" => {
            // Una imagen de otra persona (la número `cuantas`), entera (todos sus marcos) y comprobada:
            // su miniatura se ve. Devuelve también el recuadro de la miniatura (en puntos).
            let cuantas = orden["cuantas"].as_u64().unwrap_or(1) as usize;
            let sala = m.h.state().foto().sel.ok_or("no room")?;
            m.esperar("la imagen de la otra persona", |m| {
                let ajenas: Vec<Burbuja> = m.imagenes().into_iter().filter(|b| !b.propia).collect();
                let Some(b) = ajenas.last().filter(|_| ajenas.len() >= cuantas) else { return false };
                let e = b.entrada.clone();
                b.progreso.is_none() && matches!(m.h.state_mut().galeria.vista(sala, &e), Vista::Lista(_))
            });
            m.pasos(4);
            let b = m.imagenes().into_iter().rev().find(|b| !b.propia).ok_or("gone")?;
            let Cuerpo::Imagen(f) = b.cuerpo else { return Err("not an image".into()) };
            let partes = b.entrada.partes.as_ref().map_or(1, |p| p.piezas.len());
            let ppp = m.h.ctx.pixels_per_point();
            let rect = m.h.query_all_by_label("image").filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).next_back().map(|n| n.rect());
            let (lado_x, lado_y) = rect.map_or((0.0, 0.0), |r| (r.width() / ppp, r.height() / ppp));
            Ok(json!({ "formato": f.formato, "ancho": f.ancho, "alto": f.alto, "bytes": f.bytes, "marcos": partes, "quien": b.quien, "miniatura": [lado_x, lado_y] }))
        }
        "visor" => {
            // La última imagen en el visor: se abre entera; Escape lo cierra. Devuelve el tamaño de la
            // imagen entera que se ve.
            let antes = m.h.query_all_by_label("image").count();
            m.tocar("image");
            m.esperar("el visor con la imagen entera", |m| m.h.state().visor.is_some() && m.h.query_all_by_label("image").count() > antes && m.hay("save"));
            if let Some(n) = orden["foto"].as_str() {
                m.foto(n);
            }
            let rect = m.h.query_all_by_label("image").filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Image).next_back().map(|n| n.rect());
            m.tecla(egui::Key::Escape);
            m.esperar("sin visor", |m| m.h.state().visor.is_none());
            let ppp = m.h.ctx.pixels_per_point();
            Ok(json!({ "rect": rect.map(|r| [r.width() / ppp, r.height() / ppp]) }))
        }
        "zumbido" => {
            m.tocar("nudge");
            m.esperar("nudge sent", |m| m.hay("nudge sent"));
            Ok(json!(true))
        }
        "grabar" => {
            // `voice` → la cuenta regresiva → `stop` cuando el tono lleva `segundos` (o hasta que corte
            // sola, con `hasta_el_tope`) → la vista previa con lo que cuesta.
            let segundos = orden["segundos"].as_f64().unwrap_or(3.0);
            m.tocar("voice");
            m.esperar("grabando", |m| matches!(grabacion(m), Grabacion::Grabando { .. }) && cuenta(m).is_some());
            let al_empezar = cuenta(m);
            let mut despues = None;
            if orden["hasta_el_tope"] == true {
                m.esperar("que corte sola", |m| {
                    if let Some(c) = cuenta(m) {
                        despues = Some(c);
                    }
                    !matches!(grabacion(m), Grabacion::Grabando { .. })
                });
            } else {
                let hasta = Instant::now() + Duration::from_secs_f64(segundos / ctx.velocidad);
                while Instant::now() < hasta {
                    m.pasos(1);
                }
                despues = cuenta(m);
                if let Some(n) = orden["foto"].as_str() {
                    m.foto(n);
                }
                m.tocar("stop");
            }
            m.esperar("la vista previa con lo que cuesta", |m| matches!(grabacion(m), Grabacion::Lista { costo: Some(_), .. }));
            let Grabacion::Lista { ds, bytes, txs, costo } = grabacion(m) else { return Err("no preview".into()) };
            let boton = crate::vista::rotulo_de_envio(txs);
            m.esperar("el botón de mandar", |m| m.hay(&boton));
            let previa = format!("► {}", phunes_cliente::adjunto::duracion(ds));
            m.esperar("el botón de la vista previa", |m| m.hay(&previa));
            Ok(json!({ "ds": ds, "bytes": bytes, "txs": txs, "boton": boton, "costo": costo.map(|c| c.to_string()), "al_empezar": al_empezar, "despues": despues, "previa": previa }))
        }
        "mandar_nota" => {
            // El botón de la vista previa (`send` o `send N txs`); la nota queda confirmada en la lista.
            let Grabacion::Lista { txs, .. } = grabacion(m) else { return Err("no preview".into()) };
            let antes = m.notas().iter().filter(|b| b.propia).count();
            m.tocar(&crate::vista::rotulo_de_envio(txs));
            m.esperar("la nota en la lista", |m| grabacion(m) == Grabacion::Nada && m.notas().iter().filter(|b| b.propia).count() > antes);
            m.esperar("la nota confirmada", |m| {
                m.notas().iter().rev().find(|b| b.propia).is_some_and(|b| b.entrada.estado == Estado::Confirmado && b.progreso.is_none())
            });
            let b = m.notas().into_iter().rev().find(|b| b.propia).ok_or("gone")?;
            let partes = b.entrada.partes.as_ref().map_or(1, |p| p.piezas.len());
            Ok(json!({ "ds": b.entrada.audio.map(|a| a.ds), "marcos": partes }))
        }
        "esperar_nota" => {
            // La nota número `cuantas` de otra persona, entera (todos sus marcos): su botón responde.
            let cuantas = orden["cuantas"].as_u64().unwrap_or(1) as usize;
            m.esperar("la nota de la otra persona", |m| {
                let ajenas: Vec<_> = m.notas().into_iter().filter(|b| !b.propia).collect();
                ajenas.len() >= cuantas && ajenas.last().is_some_and(|b| b.progreso.is_none())
            });
            let b = m.notas().into_iter().rev().find(|b| !b.propia).ok_or("gone")?;
            let a = b.entrada.audio.ok_or("not a voice note")?;
            let partes = b.entrada.partes.as_ref().map_or(1, |p| p.piezas.len());
            Ok(json!({ "ds": a.ds, "codec": a.codec, "bytes": a.bytes, "marcos": partes, "quien": b.quien }))
        }
        "escuchar_nota" => {
            // ► en la última nota de otra persona: se pide al nodo (o está en memoria), se abre y suena.
            let b = m.notas().into_iter().rev().find(|b| !b.propia).ok_or("no voice note")?;
            let ds = b.entrada.audio.map(|a| a.ds).ok_or("not a voice note")?;
            let antes = registro.lock().map(|r| r.tocadas.len()).unwrap_or(0);
            m.tocar(&format!("► {}", phunes_cliente::adjunto::duracion(ds)));
            m.esperar("que suene", |_| registro.lock().map(|r| r.tocadas.len()).unwrap_or(0) > antes);
            m.esperar("■ mientras suena", |m| m.hay_parte("■ "));
            if let Some(n) = orden["foto"].as_str() {
                m.foto(n);
            }
            let t = registro.lock().map_err(|e| e.to_string())?.tocadas.last().cloned().ok_or("nothing played")?;
            Ok(json!({ "ds": ds, "segundos": t.segundos, "energia": t.energia, "tasa": t.tasa }))
        }
        "zumbido_hecho" => {
            // Lo que hicieron los zumbidos hasta ahora: las sacudidas y el sonido (por el parlante de mentira).
            let sacudidas = m.h.state().sacudidas;
            let zumbidos = registro.lock().map_err(|e| e.to_string())?.tocadas.iter().filter(|t| (t.segundos - crate::sonido::zumbido::DURACION).abs() < 0.01 && t.energia > 0.01).count();
            Ok(json!({ "sacudidas": sacudidas, "zumbidos": zumbidos }))
        }
        "esperar_aviso" => {
            // Un aviso del sistema (de mentira) con ese título (y ese cuerpo, si se da).
            let titulo = texto(orden, "titulo")?.to_string();
            let cuerpo = orden["cuerpo"].as_str().map(str::to_string);
            let es = |a: &crate::aparatos::Notificacion| a.titulo == titulo && cuerpo.as_ref().is_none_or(|c| *c == a.cuerpo);
            m.esperar(&format!("el aviso: {titulo}"), |_| registro.lock().is_ok_and(|r| r.avisos.iter().any(es)));
            let a = registro.lock().map_err(|e| e.to_string())?.avisos.iter().rev().find(|a| es(a)).cloned().ok_or("gone")?;
            Ok(json!({ "titulo": a.titulo, "cuerpo": a.cuerpo, "sonido": a.sonido }))
        }
        "avisos" => {
            let r = registro.lock().map_err(|e| e.to_string())?;
            Ok(json!(r.avisos.iter().map(|a| json!({ "titulo": a.titulo, "cuerpo": a.cuerpo })).collect::<Vec<_>>()))
        }
        "foco" => {
            // La ventana gana o pierde el foco (como al pasar a otra app).
            let si = orden["si"] != false;
            m.h.input_mut().focused = si;
            m.h.event(egui::Event::WindowFocused(si));
            m.pasos(4);
            Ok(json!(si))
        }
        "elegir_sala" => {
            let nombre = texto(orden, "nombre")?.to_string();
            m.tocar(&nombre);
            m.esperar("la sala elegida", |m| m.h.state().foto().elegida.as_ref().is_some_and(|s| s.cabecera.nombre == nombre));
            Ok(json!(true))
        }
        "esperar_zumbido" => {
            // El aviso de la app ("… nudged you"; con `texto`, ese).
            match orden["texto"].as_str() {
                Some(t) => m.esperar(&format!("el zumbido: {t}"), |m| m.hay(t)),
                None => m.esperar("el zumbido", |m| m.hay_parte("nudged you")),
            }
            let aviso = m.h.query_all_by_label_contains("nudged you").next().and_then(|n| n.accesskit_node().label().or_else(|| n.accesskit_node().value())).unwrap_or_default();
            Ok(json!(aviso))
        }
        "sala" => {
            // La ventana de la sala ("ⓘ"): lo que dice y qué se puede tocar ahí. Se cierra.
            abrir_sala(m);
            let d = m.h.state().foto().detalle.clone().ok_or("no detail")?;
            let boton = |t: &str| m.h.query_all_by_label(t).filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).count();
            let personas: Vec<Value> = d.personas.iter().map(|p| json!({ "quien": p.quien, "wallet": cadena::checksum(&p.wallet), "con_llave": p.con_llave })).collect();
            let v = json!({
                "admin": d.admin, "solo_quien_creo": m.hay("Only the creator can move it or change the key.") || m.hay("Only the creator can move it or change its authors."),
                "nueva_clave": boton("new key") > 0, "mudar": boton("move") > 0, "quitar": boton("remove"),
                "canal": d.canal, "autores": d.autores.iter().map(|a| cadena::checksum(&a.1)).collect::<Vec<_>>(),
                "sumar_autor": m.hay("add author"),
                "personas": personas, "escaneado": d.escaneado_hasta, "cadena": d.lugar.map(|l| l.chain_id),
                "direccion": d.lugar.map(|l| cadena::checksum(&l.direccion)), "wallet": cadena::checksum(&d.mi_wallet), "restaurando": d.restaurando,
            });
            cerrar(m);
            Ok(v)
        }
        "leido_hasta" => {
            // Que la sala elegida esté leída hasta ese bloque ("synced to block N" en su ventana).
            let bloque = orden["bloque"].as_u64().ok_or("missing bloque")?;
            abrir_sala(m);
            m.esperar(&format!("leída hasta #{bloque}"), |m| m.h.state().foto().detalle.as_ref().is_some_and(|d| d.escaneado_hasta >= bloque));
            let hasta = m.h.state().foto().detalle.as_ref().map(|d| d.escaneado_hasta);
            cerrar(m);
            Ok(json!(hasta))
        }
        "clave" => {
            // Quien creó la sala: "new key", dos toques; la línea "new key" cuando la cadena lo muestra.
            abrir_sala(m);
            let antes = lineas(m).iter().filter(|l| *l == "new key").count();
            tocar_visible(m, "new key");
            m.esperar("el segundo toque", |m| m.hay_parte("sure? keeps"));
            let t = m.h.query_all_by_label_contains("sure? keeps").next().and_then(|n| n.accesskit_node().label()).unwrap_or_default();
            tocar_visible(m, &t);
            m.esperar("el cambio confirmado", |m| m.h.state().foto().detalle.as_ref().is_some_and(|d| d.cambio.is_none()) && lineas(m).iter().filter(|l| *l == "new key").count() > antes);
            cerrar(m);
            Ok(json!(t))
        }
        "quitar" => {
            // Quien creó la sala saca a alguien: su "remove" en la lista de personas, dos toques.
            let wallet = cadena::checksum(&cadena::parsear_dir(texto(orden, "wallet")?)?);
            abrir_sala(m);
            if let Some(n) = m.h.query_all_by_label(&wallet).next() {
                n.scroll_to_me();
            }
            m.pasos(4);
            let fila = m.h.query_all_by_label(&wallet).next().map(|n| n.rect()).ok_or("not in the people list")?;
            let boton = |m: &Manejo, rotulo: &str| {
                m.h.query_all_by_label_contains(rotulo).filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).map(|n| n.rect()).find(|r| r.min.y <= fila.max.y && r.max.y >= fila.min.y)
            };
            let antes = lineas(m).iter().filter(|l| *l == "new key").count();
            let r = boton(m, "remove").ok_or("no remove button on that row")?;
            m.clic(r);
            m.esperar("el segundo toque", |m| boton(m, "sure? keeps").is_some());
            let t = m.h.query_all_by_label_contains("sure? keeps").next().and_then(|n| n.accesskit_node().label()).unwrap_or_default();
            let armado = boton(m, "sure? keeps").ok_or("gone")?;
            // El segundo toque va en un renglón, como "remove" (antes se partía en tres).
            if (armado.height() - r.height()).abs() > 1.0 {
                return Err(format!("\"{t}\" wraps: {} px tall, \"remove\" is {}", armado.height(), r.height()));
            }
            m.clic(armado);
            m.esperar("el cambio confirmado", |m| m.h.state().foto().detalle.as_ref().is_some_and(|d| d.cambio.is_none()) && lineas(m).iter().filter(|l| *l == "new key").count() > antes);
            cerrar(m);
            Ok(json!(t))
        }
        "mudar" => {
            // "move": a una dirección nueva en la misma cadena (la que viene puesta) o, con `cadena` y
            // `url`, a otra cadena ("other…", su chain id y su nodo). Dos toques.
            abrir_sala(m);
            let destino = match orden["cadena"].as_u64() {
                Some(c) => {
                    if let Some(n) = m.h.query_all_by_label("chain").find(|n| n.accesskit_node().role() == egui::accesskit::Role::ComboBox) {
                        n.scroll_to_me();
                    }
                    m.pasos(4);
                    m.elegir("chain", "other…");
                    escribir_en_pista(m, "chain id", &c.to_string());
                    escribir_en_pista(m, "node https://…", texto(orden, "url")?);
                    m.esperar("la dirección nueva", |m| valor_de_campo(m, "address").is_some_and(|d| d.starts_with("0x")));
                    phunes_cliente::modelo::nombre_medio(c)
                }
                None => "a new address".to_string(),
            };
            tocar_visible(m, "move");
            m.esperar("el segundo toque", |m| m.hay_parte("sure? move to"));
            let t = m.h.query_all_by_label_contains("sure? move to").next().and_then(|n| n.accesskit_node().label()).unwrap_or_default();
            tocar_visible(m, &t);
            let linea = format!("you moved the room to {destino}");
            m.esperar("la mudanza confirmada", |m| lineas(m).contains(&linea));
            cerrar(m);
            Ok(json!(t))
        }
        "autores" => {
            // Quien creó el canal: los autores pasan a ser `autores` (direcciones). Uno nuevo se suma con
            // "add author" y "add"; uno que sobra, con su "remove" en la lista de autores (dos toques).
            // De a un cambio por orden, como lo haría alguien; espera la línea "authors: …".
            let quiere: Vec<[u8; 20]> = orden["autores"].as_array().ok_or("missing autores")?.iter().map(|a| cadena::parsear_dir(a.as_str().unwrap_or_default())).collect::<Result<_, _>>()?;
            abrir_sala(m);
            let hay: Vec<[u8; 20]> = m.h.state().foto().detalle.as_ref().map(|d| d.autores.iter().map(|a| a.1).collect()).unwrap_or_default();
            let antes = lineas(m).iter().filter(|l| l.starts_with("authors: ")).count();
            if let Some(nuevo) = quiere.iter().find(|a| !hay.contains(a)) {
                let campo = |m: &Manejo| m.h.query_all_by_label("add author").find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput).map(|n| n.scroll_to_me());
                campo(m).ok_or("no add author field")?;
                m.pasos(4);
                m.escribir("add author", &cadena::checksum(nuevo));
                tocar_visible(m, "add");
            } else if let Some(sobra) = hay.iter().find(|a| !quiere.contains(a)) {
                // Su fila es la última con su dirección (la lista de autores va después de la de personas).
                let rotulo = cadena::checksum(sobra);
                if let Some(n) = m.h.query_all_by_label(&rotulo).last() {
                    n.scroll_to_me();
                }
                m.pasos(4);
                let fila = m.h.query_all_by_label(&rotulo).last().map(|n| n.rect()).ok_or("not in the authors list")?;
                // Su botón: el primero desde su renglón para abajo (si no entra al lado, va en el siguiente).
                let boton = |m: &Manejo, rotulo: &str| {
                    let mut v: Vec<egui::Rect> = m.h.query_all_by_label(rotulo).filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).map(|n| n.rect()).filter(|r| r.max.y >= fila.min.y).collect();
                    v.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
                    v.first().copied()
                };
                let r = boton(m, "remove").ok_or("no remove button on that row")?;
                m.clic(r);
                m.esperar("el segundo toque", |m| boton(m, "sure? they can't write").is_some());
                let r = boton(m, "sure? they can't write").ok_or("gone")?;
                m.clic(r);
            } else {
                return Err("nothing to change".into());
            }
            m.esperar("el cambio confirmado", |m| {
                m.h.state().foto().detalle.as_ref().is_some_and(|d| d.cambio.is_none()) && lineas(m).iter().filter(|l| l.starts_with("authors: ")).count() > antes
            });
            let d = m.h.state().foto().detalle.clone().ok_or("no detail")?;
            cerrar(m);
            Ok(json!(d.autores.iter().map(|a| cadena::checksum(&a.1)).collect::<Vec<_>>()))
        }
        "lineas" => Ok(json!(lineas(m))),
        "esperar_linea" => {
            // Una línea de evento (clave nueva, la sala se mudó, alguien se fue) en la sala elegida.
            let l = texto(orden, "linea")?.to_string();
            m.esperar(&format!("la línea: {l}"), |m| lineas(m).contains(&l));
            Ok(json!(lineas(m)))
        }
        "textos" => {
            let v: Vec<Value> = mensajes(m).into_iter().filter(|b| b["tipo"] == "texto").collect();
            Ok(json!(v))
        }
        "salas" => Ok(json!(m.h.state().foto().salas.iter().map(|s| json!({ "nombre": s.nombre, "vista": s.vista, "derecha": s.derecha, "no_leidos": s.no_leidos, "problema": s.problema, "elegida": s.elegida, "canal": s.canal, "directo": s.directo })).collect::<Vec<_>>())),
        "estado" => {
            // Lo que muestra la pantalla principal: la sala elegida (encabezado, barra), tu wallet, tus
            // nodos, la agenda, los temas.
            let f = m.h.state().foto();
            let elegida = f.elegida.as_ref().map(|s| {
                json!({ "nombre": s.cabecera.nombre, "personas": s.cabecera.personas, "ancho": s.cabecera.ancho, "siempre": s.cabecera.siempre,
                        "bloqueada": s.cabecera.bloqueada, "sin_nodo": s.cabecera.sin_nodo, "cadena": s.cadena, "escribir": s.barra == crate::vista::Barra::Escribir,
                        "solo_lectura": s.barra == crate::vista::Barra::SoloLectura, "autores": s.cabecera.autores,
                        "espera": s.barra == crate::vista::Barra::Espera, "directo": s.cabecera.directo,
                        "responder": s.espera.as_ref().is_some_and(|e| e.paso == phunes_cliente::modelo::PasoSaludo::Responder) })
            });
            Ok(json!({
                "elegida": elegida, "wallet": f.wallet.as_ref().map(|w| w.completa.clone()), "nodos": f.nodos, "agenda": f.agenda,
                "temas": f.temas.iter().map(|t| t.nombre.clone()).collect::<Vec<_>>(), "tema": m.h.state().tema.nombre(),
                "wallets": f.wallets.iter().map(|w| json!({ "nombre": w.nombre, "direccion": cadena::checksum(&w.direccion), "salas": w.salas, "con_frase": w.con_frase })).collect::<Vec<_>>(),
                "modal": m.h.state().modal.is_some(),
                // Lo que se ve abajo: la caja de escribir (y su "nudge") o la línea de solo lectura.
                "caja": m.h.query_all_by_label("message").any(|n| n.accesskit_node().role() == egui::accesskit::Role::MultilineTextInput || n.accesskit_node().role() == egui::accesskit::Role::TextInput),
                "nudge": m.hay("nudge"), "linea_solo_lectura": m.hay(crate::vista::SOLO_LECTURA),
            }))
        }
        "agendar" => {
            // Un toque en el nombre de quien escribió ese mensaje: la ventanita de agendar, el nombre, Enter.
            let t = texto(orden, "texto")?.to_string();
            let nombre = texto(orden, "nombre")?.to_string();
            let quien = m.burbuja(&t).filter(|b| !b.propia).map(|b| b.quien).ok_or("no message from someone else with that text")?;
            m.tocar(&quien);
            m.esperar("la de agendar", |m| m.h.state().contacto.is_some());
            vaciar_campo(m, "name");
            m.escribir("name", &nombre);
            m.tecla(egui::Key::Enter);
            m.esperar("el nombre", |m| m.burbuja(&t).is_some_and(|b| b.quien == nombre) && m.h.state().contacto.is_none());
            Ok(json!(quien))
        }
        "agendar_persona" => {
            // Desde la ventana de la sala: "name" en la fila de esa wallet.
            let wallet = cadena::checksum(&cadena::parsear_dir(texto(orden, "wallet")?)?);
            let nombre = texto(orden, "nombre")?.to_string();
            abrir_sala(m);
            if let Some(n) = m.h.query_all_by_label(&wallet).next() {
                n.scroll_to_me();
            }
            m.pasos(4);
            let fila = m.h.query_all_by_label(&wallet).next().map(|n| n.rect()).ok_or("not in the people list")?;
            let r = m.h.query_all_by_label("name").filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).map(|n| n.rect()).find(|r| r.min.y <= fila.max.y && r.max.y >= fila.min.y).ok_or("no name button")?;
            m.clic(r);
            m.esperar("la de agendar", |m| m.h.state().contacto.is_some());
            vaciar_campo(m, "name");
            m.escribir("name", &nombre);
            m.tecla(egui::Key::Enter);
            let w = wallet.to_lowercase();
            m.esperar("agendada", |m| m.h.state().contacto.is_none() && m.h.state().foto().agenda.get(&w).is_some_and(|n| *n == nombre));
            let personas: Vec<String> = m.h.state().foto().detalle.as_ref().map_or(vec![], |d| d.personas.iter().map(|p| p.quien.clone()).collect());
            cerrar(m);
            Ok(json!(personas))
        }
        "wallets" => {
            // "settings" → "wallets": la lista (y "new" si se pide `nueva`).
            ajustes(m);
            tocar_visible(m, "wallets");
            m.esperar("las wallets", |m| matches!(m.h.state().modal, Some(Modal::Wallets(_))));
            if orden["nueva"] == true {
                let antes = m.h.state().foto().wallets.len();
                tocar_visible(m, "new");
                m.esperar("la wallet nueva", |m| m.h.state().foto().wallets.len() > antes);
            }
            let v: Vec<Value> = m.h.state().foto().wallets.iter().map(|w| json!({ "nombre": w.nombre, "direccion": cadena::checksum(&w.direccion), "salas": w.salas, "con_frase": w.con_frase })).collect();
            cerrar(m);
            Ok(json!(v))
        }
        "exportar_respaldo" => {
            // "settings" → "export chats": el archivo del respaldo.
            ajustes(m);
            let antes = m.guion.ultimo_guardado();
            tocar_visible(m, "export chats");
            m.esperar("guardado", |m| m.hay("✓ saved"));
            let archivo = m.guion.ultimo_guardado().filter(|a| Some(a) != antes.as_ref()).or(m.guion.ultimo_guardado()).ok_or("no backup file")?;
            cerrar(m);
            Ok(json!(archivo))
        }
        "tema" => {
            // "settings" → la lista de temas → ese.
            let nombre = texto(orden, "nombre")?.to_string();
            ajustes(m);
            m.elegir("theme", &nombre);
            m.esperar("el tema", |m| m.h.state().tema.nombre() == nombre);
            let oscuro = m.h.ctx.style().visuals.dark_mode;
            let fondo = m.h.ctx.style().visuals.panel_fill.to_hex();
            cerrar(m);
            Ok(json!({ "tema": nombre, "oscuro": oscuro, "fondo": fondo }))
        }
        "importar_tema" => {
            // "settings" → "import" → "choose file" → "import": queda elegido.
            let ruta = texto(orden, "archivo")?;
            ajustes(m);
            tocar_visible(m, "import");
            m.esperar("importar tema", |m| m.hay("import theme"));
            m.guion.proximo(ruta);
            m.tocar("choose file");
            m.tocar("import");
            m.esperar("de vuelta en los ajustes", |m| matches!(m.h.state().modal, Some(Modal::Ajustes(_))) && m.hay("backup"));
            let nombre = m.h.state().tema.nombre();
            let temas: Vec<String> = m.h.state().foto().temas.iter().map(|t| t.nombre.clone()).collect();
            cerrar(m);
            Ok(json!({ "tema": nombre, "temas": temas }))
        }
        "restaurar" => {
            // "restore backup" en la pantalla de la contraseña: el archivo y su contraseña.
            let ruta = texto(orden, "archivo")?;
            let contrasena = texto(orden, "contrasena")?;
            m.esperar("la pantalla de la contraseña", |m| m.hay("restore backup"));
            m.tocar("restore backup");
            m.esperar("la ventana", |m| m.hay("backup password"));
            m.guion.proximo(ruta);
            m.tocar("choose file");
            m.escribir("backup password", contrasena);
            m.tocar("import");
            m.esperar("las salas", |m| m.h.state().foto().abierto && !m.h.state().foto().salas.is_empty());
            let salas: Vec<String> = m.h.state().foto().salas.iter().map(|s| s.nombre.clone()).collect();
            // A la primera sala, como quien la toca en la lista.
            if m.h.state().foto().sel.is_none() {
                m.tocar(&salas[0]);
                m.esperar("la sala elegida", |m| m.h.state().foto().elegida.is_some());
            }
            Ok(json!(salas))
        }
        "foto" => {
            m.foto(texto(orden, "nombre")?);
            Ok(json!(true))
        }
        "png" => {
            // Una "foto" de prueba (con grano: sus mejores niveles van en varias transacciones).
            let ancho = orden["ancho"].as_u64().unwrap_or(1600) as u32;
            let alto = orden["alto"].as_u64().unwrap_or(1200) as u32;
            crate::manejo::png_de_prueba(std::path::Path::new(texto(orden, "archivo")?), ancho, alto);
            Ok(json!(true))
        }
        otra => Err(format!("unknown op: {otra}")),
    }
}

/// "join" ya con la invitación: el nombre (si se da), lo que dice, el nodo que ofrece; `join`.
fn unirse_en_la_ventana(m: &mut Manejo, orden: &Value) -> Result<Value, String> {
    let estado = m.h.query_all_by_label_contains("✓ ").find_map(|n| n.accesskit_node().label().or_else(|| n.accesskit_node().value()));
    let nodo = valor_de_campo(m, "node");
    if let Some(nombre) = orden["nombre"].as_str() {
        m.escribir("room name", nombre);
    }
    m.tocar("join");
    m.esperar("la sala", |m| m.h.state().modal.is_none() && m.h.state().foto().wallet.is_some());
    let wallet = m.h.state().foto().wallet.as_ref().map(|w| w.completa.clone()).unwrap_or_default();
    let sala = m.h.state().foto().elegida.as_ref().map(|s| s.cabecera.nombre.clone());
    Ok(json!({ "wallet": wallet, "estado": estado, "nodo": nodo, "sala": sala }))
}
