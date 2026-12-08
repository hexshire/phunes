//! La pantalla (egui). Dibuja la última foto del motor (`foto::Foto`) y le pide cambios con órdenes
//! (`hilo::Orden`); nada de acá espera al motor. Las respuestas llegan como eventos y cada una sabe qué
//! hacer con ella (`Espera`).

mod caja;
mod comun;
mod inicio;
mod manual;
mod principal;
mod ventanas;
mod visor;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use phunes_cliente::envio::Reenvio;
use phunes_cliente::modelo::Clase;
use phunes_cliente::motor::Unido;
use zeroize::Zeroizing;

use crate::aparatos::{Aparatos, Sonando};
use crate::archivos::Elector;
use crate::avisos::AlZumbido;
use crate::elegir::Elegida;
use crate::foto::Foto;
use crate::galeria::Galeria;
use crate::hilo::{Arranque, Evento, Motor, Orden, Pedido, Valor};
use crate::sonido::grabar::Grabador;
use crate::sonido::notas::Notas;
use crate::sonido::zumbido;
use crate::tema::{Paleta, TemaActual, tam};

pub use caja::Caja;
pub(crate) use comun::TACTIL;
#[cfg(target_os = "android")]
pub(crate) use caja::CAJA;
#[cfg(target_os = "android")]
pub(crate) use principal::angosta;
pub use ventanas::{Contacto, Modal};
pub use visor::Visor;

/// Cuánto dura un aviso a la vista.
const AVISO: Duration = Duration::from_secs(9);

/// La sacudida del zumbido: (fracción del tiempo, x, y) en píxeles.
const SACUDIDA: [(f32, f32, f32); 13] = [
    (0.0, 0.0, 0.0),
    (0.08, -9.0, 3.0),
    (0.16, 8.0, -4.0),
    (0.24, -7.0, -3.0),
    (0.32, 9.0, 4.0),
    (0.40, -8.0, 2.0),
    (0.48, 6.0, -3.0),
    (0.56, -6.0, 3.0),
    (0.64, 5.0, 2.0),
    (0.72, -4.0, -2.0),
    (0.80, 3.0, 1.0),
    (0.90, -2.0, 0.0),
    (1.0, 0.0, 0.0),
];

/// Dónde va el contenido en ese momento de la sacudida (`t` de 0 a 1).
pub fn desplazamiento(t: f32) -> egui::Vec2 {
    let t = t.clamp(0.0, 1.0);
    for par in SACUDIDA.windows(2) {
        let ((t0, x0, y0), (t1, x1, y1)) = (par[0], par[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return egui::vec2(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
        }
    }
    egui::Vec2::ZERO
}

/// Cómo arranca la app.
pub struct Opciones {
    /// Dónde va lo guardado (y el tema elegido).
    pub carpeta: PathBuf,
    /// Quién elige los archivos (los diálogos del sistema, o un guion en las pruebas).
    pub elector: Box<dyn Elector>,
    /// El micrófono, el parlante y los avisos del sistema (los de verdad, o los de mentira).
    pub aparatos: Aparatos,
}

/// Lo que se hace con la respuesta de una orden.
pub(crate) enum Espera {
    Entrar,
    Restaurar,
    EmpezarDeCero,
    /// Un texto: si lo escrito sigue igual, la caja se vacía.
    Texto { sala: u64, texto: String },
    /// Una imagen: lo mandado ya se ve en la lista (bajo su `local`).
    Imagen { formato: u8, ancho: u16, alto: u16, datos: Arc<Vec<u8>> },
    /// Si falla, un aviso.
    Avisar,
    Reintentar,
    CostoTexto { sala: u64 },
    CostoImagen { turno: u64, nivel: usize, gris: bool },
    /// Una nota de voz: lo grabado (de ese turno del micrófono) pasa a la entrada `local`.
    Audio { turno: u64 },
    CostoAudio { turno: u64 },
    /// Lo de las ventanas (`ventanas::respuesta`).
    Ventana(ventanas::Espera),
}

/// El aviso del momento (se va solo).
struct Aviso {
    texto: String,
    error: bool,
    desde: Instant,
}

/// Lo que la pantalla de la contraseña tiene escrito.
#[derive(Default)]
pub(crate) struct Inicio {
    pub contrasena: Zeroizing<String>,
    pub repetida: Zeroizing<String>,
    pub esperando: Option<Pedido>,
    /// "forgot it: start over" ya se tocó una vez.
    pub reiniciar: bool,
    pub enfocado: bool,
}

/// Cómo está la lista de mensajes.
#[derive(Default)]
pub(crate) struct Chat {
    /// La sala que se dibujó la última vez (al cambiar se baja y vuelve lo escrito en la otra).
    pub sel: Option<u64>,
    /// Estaba abajo de todo (solo entonces lo nuevo la baja).
    pub al_fondo: bool,
    /// Llegó algo mientras se leía para atrás: "↓ new".
    pub abajo: bool,
    /// Bajar en el próximo cuadro.
    pub bajar: bool,
    /// Cuántas filas había.
    pub filas: usize,
    /// Ir a ese mensaje (una cita tocada) y marcarlo un momento.
    pub ir_a: Option<String>,
    pub destello: Option<(String, Instant)>,
    /// El espacio arriba de los mensajes cuando son pocos (quedan abajo, junto a la caja).
    pub relleno: f32,
    /// En una pantalla angosta (`principal::angosta`) se ve la sala elegida; si no, la lista.
    pub en_sala: bool,
    /// En una pantalla táctil (`comun::TACTIL`): el mensaje tocado, con lo que se puede hacer con él abajo
    /// (responder, marcar leído, copiar), en lugar de los botones que en escritorio salen al pasar el mouse.
    pub tocado: Option<String>,
}

/// La app.
pub struct App {
    motor: Motor,
    pub(crate) foto: Arc<Foto>,
    carpeta: Option<PathBuf>,
    pub(crate) elector: Box<dyn Elector>,
    pub(crate) tema: TemaActual,
    aviso: Option<Aviso>,
    pub(crate) inicio: Inicio,
    pub(crate) modal: Option<Modal>,
    pub(crate) contacto: Option<Contacto>,
    pub(crate) visor: Option<Visor>,
    pub(crate) caja: Caja,
    pub(crate) galeria: Galeria,
    pub(crate) elegida: Option<Elegida>,
    turno_imagen: u64,
    esperas: HashMap<Pedido, Espera>,
    atencion: Option<(bool, bool)>,
    mirada: Option<Option<u64>>,
    titulo: String,
    pub(crate) chat: Chat,
    /// Salas cuyo aviso de salida está saliendo (su ventana dice "leaving…").
    pub(crate) saliendo: Vec<u64>,
    /// La ventana se cerró desde adentro de su dibujo.
    pub(crate) cerrada: bool,
    /// Lo que medía el contenido de la ventana abierta (en el cuadro anterior).
    pub(crate) alto_ventana: f32,
    pub(crate) aparatos: Aparatos,
    /// Las notas de voz que se pueden escuchar y la que suena.
    pub(crate) notas: Notas,
    /// El micrófono.
    pub(crate) grabador: Grabador,
    /// El zumbido que suena.
    zumbando: Option<Box<dyn Sonando>>,
    /// La sacudida en curso: desde cuándo y si es la quieta ("reducir movimiento").
    sacudida: Option<(Instant, bool)>,
    /// Cuántas sacudidas hubo (para las pruebas).
    pub(crate) sacudidas: u32,
    /// Archivos de invitación abiertos con la app que esperan a "join" (`abrir_archivo`).
    por_abrir: VecDeque<PathBuf>,
    /// ¿Toma los que llegan de afuera (`abrir`: los argumentos, el doble clic de macOS)? Solo la app de verdad.
    de_afuera: bool,
}

impl App {
    /// La app con el motor de verdad, lo guardado en `opciones.carpeta`.
    pub fn nueva(cc: &eframe::CreationContext<'_>, opciones: Opciones) -> App {
        let tema = TemaActual::nuevo(crate::tema::leer_elegido(&opciones.carpeta));
        let motor = Motor::nativo(Arranque { carpeta: opciones.carpeta.clone() }, cc.egui_ctx.clone());
        App::con_motor(motor, Some(opciones.carpeta), opciones.elector, tema, opciones.aparatos)
    }

    fn con_motor(motor: Motor, carpeta: Option<PathBuf>, elector: Box<dyn Elector>, tema: TemaActual, aparatos: Aparatos) -> App {
        App {
            notas: Notas::default(),
            grabador: Grabador::nuevo(aparatos.microfono.clone()),
            aparatos,
            zumbando: None,
            sacudida: None,
            sacudidas: 0,
            motor,
            foto: Arc::new(Foto::default()),
            carpeta,
            elector,
            tema,
            aviso: None,
            inicio: Inicio::default(),
            modal: None,
            contacto: None,
            visor: None,
            caja: Caja::default(),
            galeria: Galeria::default(),
            elegida: None,
            turno_imagen: 0,
            esperas: HashMap::new(),
            atencion: None,
            mirada: None,
            titulo: String::new(),
            chat: Chat { al_fondo: true, ..Default::default() },
            saliendo: vec![],
            cerrada: false,
            alto_ventana: 0.0,
            por_abrir: VecDeque::new(),
            de_afuera: false,
        }
    }

    /// Desde ahora toma los archivos de invitación que llegan de afuera (`abrir::pedir`).
    pub fn escuchar_archivos(&mut self) {
        self.de_afuera = true;
    }

    /// Un archivo de invitación abierto con la app: en cuanto se pueda (lo guardado abierto, nada encima
    /// salvo "join"), "join" con él, como si se lo soltara ahí.
    pub fn abrir_archivo(&mut self, ruta: PathBuf) {
        self.por_abrir.push_back(ruta);
    }

    /// La última foto del motor.
    pub fn foto(&self) -> &Foto {
        &self.foto
    }

    pub(crate) fn carpeta(&self) -> Option<&std::path::Path> {
        self.carpeta.as_deref()
    }

    /// Manda una orden y anota qué hacer con su respuesta.
    pub(crate) fn pedir(&mut self, orden: Orden, espera: Espera) -> Pedido {
        let p = self.motor.pedir(orden);
        self.esperas.insert(p, espera);
        p
    }

    /// Manda una orden cuya respuesta no importa (salvo un error, que va a un aviso).
    pub(crate) fn mandar(&mut self, orden: Orden) {
        self.pedir(orden, Espera::Avisar);
    }

    #[cfg(any(test, feature = "conductor"))]
    pub(crate) fn sin_aviso(&mut self) {
        self.aviso = None;
    }

    pub(crate) fn avisar(&mut self, texto: &str, error: bool) {
        // El conductor de las pruebas de punta a punta deja los avisos en su registro.
        #[cfg(feature = "conductor")]
        eprintln!("aviso{}: {texto}", if error { " (error)" } else { "" });
        self.aviso = Some(Aviso { texto: texto.to_string(), error, desde: Instant::now() });
    }

    /// Copia al portapapeles y lo avisa.
    pub(crate) fn copiar(&mut self, ctx: &egui::Context, texto: String, listo: &str) {
        ctx.copy_text(texto);
        self.avisar(listo, false);
    }

    pub(crate) fn proximo_turno_imagen(&mut self) -> u64 {
        self.turno_imagen += 1;
        self.turno_imagen
    }

    /// Lo que llegó del motor.
    fn recibir(&mut self, ctx: &egui::Context) {
        for e in self.motor.recibir() {
            match e {
                Evento::Foto(f) => self.foto = f,
                Evento::Aviso { texto, error } => self.avisar(&texto, error),
                Evento::Respuesta { pedido, r } => {
                    if let Some(espera) = self.esperas.remove(&pedido) {
                        self.responder(ctx, pedido, espera, r);
                    }
                }
                Evento::Imagenes { sala, fotos } => self.galeria.recordar(ctx, sala, fotos),
                Evento::Audios { sala, notas } => self.notas.recordar(sala, notas),
                Evento::Salio { sala, local, tx, marca, clase: Clase::Audio } => self.notas.salio(sala, local, &tx, &marca),
                Evento::Salio { sala, local, tx, marca, .. } => self.galeria.salio(sala, local, &tx, &marca),
                Evento::Traida { sala, entrada, r } => self.galeria.traida(ctx, sala, &entrada, r),
                Evento::NotaTraida { sala, entrada, r } => self.notas.traida(ctx, sala, &entrada, r),
                Evento::Zumbido(z) => self.zumbar(ctx, z),
                Evento::Notificar(n) => self.aparatos.notificador.avisar(&n),
            }
        }
    }

    /// Un zumbido de ahora: la ventana se sacude, suena (si el sonido está prendido), un aviso dice quién
    /// y, sin el foco, también el aviso del sistema.
    fn zumbar(&mut self, ctx: &egui::Context, z: AlZumbido) {
        self.sacudidas += 1;
        #[cfg(target_os = "android")]
        crate::android::vibrar();
        self.sacudida = Some((Instant::now(), (self.aparatos.quieto)()));
        ctx.request_repaint();
        if z.sonar {
            // Si no hay parlante, no suena y no pasa nada.
            self.zumbando = self.aparatos.parlante.tocar(zumbido::sonido()).ok();
        }
        self.avisar(&z.texto, false);
        if let Some(n) = &z.aviso {
            self.aparatos.notificador.avisar(n);
        }
    }

    /// La sacudida, sobre todo lo dibujado: la de siempre; con
    /// "reducir movimiento", un borde que se apaga.
    fn pintar_sacudida(&mut self, ctx: &egui::Context) {
        let Some((desde, quieta)) = self.sacudida else { return };
        let t = desde.elapsed().as_secs_f32() / zumbido::DURACION as f32;
        if t >= 1.0 {
            self.sacudida = None;
            return;
        }
        ctx.request_repaint();
        if quieta {
            let color = crate::tema::con_opacidad(self.tema.paleta.aviso, 1.0 - t);
            let capa = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("sacudida"));
            ctx.layer_painter(capa).rect_stroke(ctx.content_rect(), 0.0, egui::Stroke::new(4.0, color), egui::StrokeKind::Inside);
            return;
        }
        let mover = egui::emath::TSTransform::from_translation(desplazamiento(t));
        let mut capas: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
        if !capas.contains(&egui::LayerId::background()) {
            capas.push(egui::LayerId::background());
        }
        for c in capas {
            ctx.transform_layer_shapes(c, mover);
        }
    }

    fn responder(&mut self, ctx: &egui::Context, pedido: Pedido, espera: Espera, r: Result<Valor, String>) {
        match espera {
            Espera::Entrar => {
                self.inicio.esperando = None;
                match r {
                    Ok(_) => {
                        self.inicio = Inicio::default();
                        self.aviso = None;
                    }
                    Err(e) => self.avisar(&e, true),
                }
            }
            Espera::Restaurar => ventanas::respuesta(self, ctx, pedido, ventanas::Espera::Importar { primera: true }, r),
            Espera::EmpezarDeCero => {
                if let Err(e) = r {
                    self.avisar(&e, true);
                }
                self.inicio = Inicio::default();
            }
            Espera::Texto { sala, texto } => {
                self.caja.enviando = None;
                match r {
                    Ok(_) => {
                        if self.foto.sel == Some(sala) && self.caja.texto == texto {
                            self.caja.texto.clear();
                        }
                        self.chat.bajar = true;
                    }
                    Err(e) => self.avisar(&e, true),
                }
            }
            Espera::Imagen { formato, ancho, alto, datos } => match r {
                Ok(Valor::Id(local)) => {
                    self.galeria.propia(ctx, local, formato, ancho, alto, datos);
                    self.elegida = None;
                    self.chat.bajar = true;
                }
                Ok(_) => {}
                Err(e) => self.avisar(&e, true),
            },
            Espera::Avisar => {
                if let Err(e) = r {
                    self.avisar(&e, true);
                }
            }
            Espera::Reintentar => match r {
                Ok(Valor::Reenvio(Reenvio::EnCola)) => self.chat.bajar = true,
                Ok(Valor::Reenvio(Reenvio::Pendiente)) => self.avisar("still pending", false),
                Ok(Valor::Reenvio(Reenvio::SinRespuesta(e))) => self.avisar(&e, true),
                Ok(Valor::Reenvio(Reenvio::SinAudio)) => self.avisar("record again", true),
                Ok(Valor::Reenvio(Reenvio::SinImagen)) => self.avisar("pick it again", true),
                Ok(_) => {}
                Err(e) => self.avisar(&e, true),
            },
            Espera::CostoTexto { sala } => {
                if let Ok(Valor::Costo(Some(wei))) = r {
                    self.caja.costo = Some((sala, wei));
                }
            }
            Espera::CostoImagen { turno, nivel, gris } => {
                if let (Ok(Valor::Costo(Some(wei))), Some(e)) = (r, self.elegida.as_mut())
                    && turno == self.turno_imagen
                {
                    e.poner_costo(nivel, gris, wei);
                }
            }
            Espera::Audio { turno } => {
                self.caja.nota_saliendo = None;
                match r {
                    Ok(Valor::Id(local)) => {
                        if turno == self.grabador.turno() {
                            self.grabador.descartar();
                            self.notas.mandada(local);
                        }
                        self.chat.bajar = true;
                    }
                    Ok(_) => {}
                    Err(e) => self.avisar(&e, true),
                }
            }
            Espera::CostoAudio { turno } => {
                if let Ok(Valor::Costo(Some(wei))) = r {
                    self.grabador.poner_costo(turno, wei);
                }
            }
            Espera::Ventana(e) => ventanas::respuesta(self, ctx, pedido, e, r),
        }
    }

    /// Lo que mira la pantalla, para el motor: el foco, si hay una ventana encima y qué sala muestra la
    /// ventana "ⓘ". Solo se manda cuando cambia.
    fn atender(&mut self, ctx: &egui::Context) {
        let foco = ctx.input(|i| i.focused);
        let ventana = self.modal.is_some() || self.contacto.is_some();
        if self.atencion != Some((foco, ventana)) {
            self.atencion = Some((foco, ventana));
            self.motor.pedir(Orden::Atencion { foco, ventana });
        }
        let mirada = self.modal.as_ref().and_then(Modal::sala_mirada);
        if self.mirada != Some(mirada) {
            self.mirada = Some(mirada);
            self.motor.pedir(Orden::Mirar(mirada));
        }
        let n = self.foto.total_no_leidos;
        let titulo = if n > 0 { format!("({n}) Phunes") } else { "Phunes".to_string() };
        if titulo != self.titulo {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(titulo.clone()));
            self.titulo = titulo;
        }
    }

    /// Escape cierra lo que esté encima: el visor, la de agendar, la ventana; sin nada abierto, deja de
    /// responder. Con el visor, las flechas pasan de imagen.
    fn teclas(&mut self, ctx: &egui::Context) {
        if self.visor.is_some() {
            let (esc, izq, der) = ctx.input_mut(|i| {
                (i.consume_key(egui::Modifiers::NONE, egui::Key::Escape), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
            });
            if esc {
                self.cerrar_visor();
            } else if izq {
                visor::mover(self, -1);
            } else if der {
                visor::mover(self, 1);
            }
            return;
        }
        if self.modal.is_none() && self.contacto.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.dejar_de_responder();
        }
    }

    pub(crate) fn dejar_de_responder(&mut self) {
        if let Some(e) = self.foto.elegida.as_ref().filter(|e| e.respondiendo.is_some()) {
            let sala = e.id;
            self.mandar(Orden::NoResponder { sala });
        }
    }

    pub(crate) fn cerrar_visor(&mut self) {
        self.visor = None;
        self.galeria.soltar_completa();
    }

    /// Los archivos de invitación abiertos con la app, de a uno: "join" con cada uno cuando se puede.
    fn abrir_pendientes(&mut self, ctx: &egui::Context) {
        if self.de_afuera {
            self.por_abrir.extend(crate::abrir::tomar(ctx));
        }
        let libre = match &self.modal {
            None => true,
            Some(m @ Modal::Unirse(_)) => m.esperando().is_none(),
            Some(_) => false,
        };
        if self.por_abrir.is_empty() || !self.foto.abierto || !libre || self.contacto.is_some() || self.visor.is_some() {
            return;
        }
        let Some(ruta) = self.por_abrir.pop_front() else { return };
        if self.modal.is_none() {
            ventanas::abrir_unirse(self, String::new(), None);
        }
        ventanas::cargar_invitacion(self, Some(&ruta), None);
    }

    /// Archivos soltados sobre la ventana: en "join", una invitación; con una sala abierta, una imagen.
    fn soltados(&mut self, ctx: &egui::Context) {
        let soltados = ctx.input(|i| i.raw.dropped_files.clone());
        let Some(archivo) = soltados.into_iter().next() else { return };
        if matches!(self.modal, Some(Modal::Unirse(_))) {
            ventanas::cargar_invitacion(self, archivo.path.as_deref(), archivo.bytes.as_deref());
            return;
        }
        if self.modal.is_some() || self.contacto.is_some() || self.visor.is_some() {
            return;
        }
        caja::soltar_imagen(self, ctx, archivo.path.as_deref(), archivo.bytes.as_deref());
    }

    fn dibujar_aviso(&mut self, ctx: &egui::Context) {
        let Some(a) = &self.aviso else { return };
        let falta = AVISO.saturating_sub(a.desde.elapsed());
        if falta.is_zero() {
            self.aviso = None;
            return;
        }
        ctx.request_repaint_after(falta);
        let p = self.tema.paleta;
        let (fondo, color) = if a.error { (p.peligro, p.sobre_acento) } else { (p.texto, p.superficie) };
        let arriba = if self.foto.abierto { 52.0 * 2.0 + 8.0 } else { 24.0 };
        egui::Area::new(egui::Id::new("aviso"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, arriba))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(fondo)
                    .corner_radius(p.pildora())
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: crate::tema::con_opacidad(p.velo, 0.5) })
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.label(RichText::new(&a.texto).color(color).size(tam::S));
                    });
            });
    }

    /// Le cuenta a la memoria de egui la paleta del tema (la usan las piezas de `comun`).
    fn dejar_paleta(&self, ctx: &egui::Context) {
        let p: Paleta = self.tema.paleta;
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("paleta"), p));
    }

    /// Resultado de unirse (para las pruebas y `ventanas`).
    pub(crate) fn texto_de_union(u: &Unido) -> Option<&'static str> {
        match u {
            Unido::Sala(phunes_cliente::modelo::Union::Nueva(_)) => Some("joined"),
            Unido::Sala(phunes_cliente::modelo::Union::Actualizada(_)) => Some("room updated"),
            Unido::Sala(phunes_cliente::modelo::Union::YaEstaba(_)) => Some("already in this room"),
            Unido::FaltaNodo(_) => None,
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tema.aplicar(ctx);
        self.dejar_paleta(ctx);
        self.recibir(ctx);
        self.galeria.recibir(ctx);
        caja::trabajar_imagen(self, ctx);
        caja::trabajar_nota(self, ctx);
        if self.zumbando.as_ref().is_some_and(|z| z.termino()) {
            self.zumbando = None;
        }
        self.atender(ctx);
        self.teclas(ctx);
        self.soltados(ctx);
        self.abrir_pendientes(ctx);
        let p = self.tema.paleta;
        if self.foto.numero == 0 {
            // Todavía no llegó la primera foto (un instante): solo el fondo.
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.fondo)).show(ctx, |_| {});
        } else if !self.foto.abierto {
            inicio::dibujar(self, ctx);
        } else {
            principal::dibujar(self, ctx);
        }
        ventanas::dibujar(self, ctx);
        visor::dibujar(self, ctx);
        self.dibujar_aviso(ctx);
        self.pintar_sacudida(ctx);
        #[cfg(target_os = "android")]
        crate::android::despues(self, ctx);
    }

    /// Android: el teclado, los bordes de la pantalla y "atrás" (`android::entrada`).
    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::android::entrada(self, ctx, raw_input);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.tema.paleta.fondo.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.grabador.descartar();
        self.notas.callar();
        self.motor.cerrar();
    }
}

#[cfg(test)]
pub(crate) mod banco {
    //! La app con el motor sobre el banco (pruebas de la pantalla).
    use super::*;

    impl App {
        pub(crate) fn de_banco(cc: &eframe::CreationContext<'_>, elector: Box<dyn Elector>, carpeta: Option<PathBuf>, aparatos: Aparatos) -> App {
            let motor = Motor::banco(cc.egui_ctx.clone());
            App::con_motor(motor, carpeta, elector, TemaActual::nuevo(None), aparatos)
        }

        /// Corre algo en el hilo del motor (fondear, que otro escriba…).
        pub(crate) fn probar(&mut self, f: impl FnOnce() + Send + 'static) {
            self.motor.pedir(Orden::Probar(Box::new(f)));
        }
    }
}
