//! El hilo del motor. El motor es de un solo hilo (su estado vive en `thread_local`, con `Rc` y
//! `RefCell`, y deja sus tareas corriendo en ese mismo hilo): acá corre aparte, con tokio de un hilo y un
//! `LocalSet` (la plataforma nativa del motor), y la pantalla nunca lo espera.
//!
//! - La pantalla manda órdenes (`Orden`) por un canal: cada una con su número (`Pedido`), y cada una
//!   tiene su respuesta (`Evento::Respuesta`), aunque la pantalla no siempre la mire.
//! - El motor le manda eventos (`Evento`): la foto de todo lo que se dibuja (`foto::Foto`, entera cada
//!   vez que algo cambia, juntando los cambios seguidos), los avisos, las imágenes que pasaron por la
//!   lectura y las respuestas. Con cada uno le pide a egui que redibuje.
//! - Lo que tarda (Argon2 al abrir, la red) tarda acá: la pantalla sigue dibujando.
//!
//! En las pruebas, el mismo hilo corre con el banco del motor (cadenas de mentira que minan solas) en
//! lugar de tokio y la red: `Motor::banco`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;

use phunes_cliente::adjunto;
use phunes_cliente::cadena;
use phunes_cliente::costo;
use phunes_cliente::modelo::{self, AudioLeido, Clase, Eleccion, Entrada, ImagenLeida, Importado, Nuevo};
use phunes_cliente::motor::{self, Importe, Oyente, Reenvio, Unido, con};
use phunes_cliente::partes;
use phunes_cliente::red;
use phunes_cliente::tema::Tema;
use phunes_nucleo::sala5::Adjunto;
use zeroize::Zeroizing;

use crate::aparatos::Notificacion;
use crate::avisos::{self, AlZumbido};
use crate::foto::{self, Afuera, DatosInvitacion, Foto};
use crate::vista;

/// El número de una orden: con él llega su respuesta.
pub type Pedido = u64;

/// Lo que la pantalla le pide al motor.
pub enum Orden {
    // ── arranque ──
    /// Abrir lo guardado con la contraseña (o crearlo, la primera vez).
    Entrar { contrasena: Zeroizing<String>, primera_vez: bool },
    /// "restore backup", sin nada guardado: crea lo guardado con el respaldo y su contraseña.
    Restaurar { texto: Zeroizing<String>, contrasena: Zeroizing<String> },
    /// "forgot it: start over": borra lo guardado.
    EmpezarDeCero,

    // ── lo que mira la pantalla ──
    /// La ventana tiene el foco; hay una ventana (diálogo) abierta encima del chat.
    Atencion { foco: bool, ventana: bool },
    /// La sala de la ventana "ⓘ" abierta (su detalle va en la foto).
    Mirar(Option<u64>),
    Elegir(u64),

    // ── mandar ──
    Texto { sala: u64, texto: String },
    Imagen { sala: u64, formato: u8, ancho: u16, alto: u16, datos: Vec<u8> },
    /// Una nota de voz grabada (en una transacción o en varias).
    Audio { sala: u64, codec: u8, ds: u16, bytes: Vec<u8> },
    Zumbido { sala: u64 },
    /// Saludar en una charla de a dos que espera la clave de la otra wallet (una transacción).
    Saludar { sala: u64 },
    Reintentar { sala: u64, local: u64 },
    Responder { sala: u64, tx: String },
    NoResponder { sala: u64 },
    /// Marcar como leído hasta el mensaje de esa tx (un acuse: una transacción, nada en el chat).
    Acuse { sala: u64, tx: String },
    /// Lo que cuesta un texto de tantos bytes en esa sala.
    EstimarTexto { sala: u64, texto: String },
    /// Lo que cuesta una imagen así (en todas sus transacciones).
    EstimarImagen { sala: u64, formato: u8, ancho: u16, alto: u16, bytes: usize },
    /// Lo que cuesta una nota de voz así (en todas sus transacciones).
    EstimarAudio { sala: u64, codec: u8, ds: u16, bytes: usize },

    // ── salas ──
    /// `canal`: solo esa wallet escribe (después se suman autores).
    /// `nodo`: el de una cadena escrita a mano, que se guarda antes.
    Crear { nombre: String, cadena: u64, wallet: Eleccion, canal: bool, nodo: Option<String> },
    /// Una charla de a dos con la wallet `con` (una dirección); `nombre` vacío = su nombre o su dirección.
    CrearDirecto { nombre: String, cadena: u64, wallet: Eleccion, con: String, nodo: Option<String> },
    Unir { invitacion: Zeroizing<String>, nombre: String, wallet: Eleccion, nodo: String },
    Renombrar { sala: u64, nombre: String },
    Releer { sala: u64, desde: Option<u64> },
    /// Borrar avisando antes en la sala.
    Salir { sala: u64 },
    /// Borrar sin avisar.
    Borrar { sala: u64 },
    Retirar { sala: u64, cadena: u64, destino: String },
    /// Mudar la sala; con `nodo` (una cadena escrita a mano), su nodo se guarda antes.
    Mudar { sala: u64, cadena: u64, direccion: String, nodo: Option<String> },
    Clave { sala: u64, sin: Option<[u8; 20]> },
    /// Canal: los autores pasan a ser estos.
    Autores { sala: u64, autores: Vec<[u8; 20]> },
    ReintentarCambio { sala: u64 },
    CancelarCambio { sala: u64 },
    MudarIgual { sala: u64 },
    Invitacion { sala: u64 },
    DirSiguiente { sala: u64, cadena: u64 },
    Frase { wallet: [u8; 20] },

    // ── ajustes ──
    PonerNodo { cadena: u64, url: String },
    QuitarNodo { cadena: u64 },
    SumarWallet { texto: Zeroizing<String>, nombre: String },
    NombrarWallet { wallet: [u8; 20], nombre: String },
    QuitarWallet { wallet: [u8; 20] },
    RetirarDe { wallet: [u8; 20], cadena: u64, destino: String },
    Agendar { wallet: [u8; 20], nombre: String },
    ImportarTema { texto: String },
    QuitarTema { nombre: String },
    ExportarRespaldo,
    ImportarRespaldo { texto: Zeroizing<String>, contrasena: Option<Zeroizing<String>> },
    /// Prender o apagar uno de los avisos.
    Aviso(Ajuste),

    // ── imágenes ──
    /// Pedirle a la cadena la imagen de una entrada (comprobada): llega en `Evento::Traida`.
    TraerImagen { sala: u64, entrada: Box<Entrada> },
    /// Pedirle a la cadena la nota de voz de una entrada (comprobada): llega en `Evento::NotaTraida`.
    TraerNota { sala: u64, entrada: Box<Entrada> },

    /// Solo en las pruebas: correr algo en el hilo del motor (fondear, que otro escriba…).
    #[cfg(test)]
    Probar(Box<dyn FnOnce() + Send>),
}

/// Los avisos que se prenden y apagan en "settings".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ajuste {
    /// "notifications": los avisos del sistema.
    Sistema,
    /// "message text in notifications".
    Texto,
    /// "notification sound" (también el del zumbido).
    Sonido,
}

/// Lo que vuelve de una orden.
pub enum Valor {
    Nada,
    Id(u64),
    Unido(Unido),
    Importe(Importe),
    Importado(Importado),
    Secreto(Zeroizing<String>),
    Texto(String),
    Retiro(String, u128),
    Costo(Option<u128>),
    Invitacion(DatosInvitacion),
    Wallet([u8; 20]),
    Tema(Tema),
    Reenvio(Reenvio),
}

/// Lo que el motor le cuenta a la pantalla.
pub enum Evento {
    Foto(Arc<Foto>),
    Aviso { texto: String, error: bool },
    Respuesta { pedido: Pedido, r: Result<Valor, String> },
    /// Imágenes que pasaron por la lectura o que acaban de salir.
    Imagenes { sala: u64, fotos: Vec<ImagenLeida> },
    /// Notas de voz que pasaron por la lectura o que acaban de salir.
    Audios { sala: u64, notas: Vec<AudioLeido> },
    /// La imagen o la nota propia `local` salió en esa tx, en el marco de esa marca.
    Salio { sala: u64, local: u64, tx: String, marca: String, clase: Clase },
    /// Lo que dio la cadena por la imagen de una entrada (`Orden::TraerImagen`).
    Traida { sala: u64, entrada: Box<Entrada>, r: Result<Vec<u8>, String> },
    /// Lo que dio la cadena por la nota de una entrada (`Orden::TraerNota`).
    NotaTraida { sala: u64, entrada: Box<Entrada>, r: Result<Vec<u8>, String> },
    /// Un zumbido de alguien: el aviso, la sacudida, el sonido y el aviso del sistema.
    Zumbido(AlZumbido),
    /// Un aviso del sistema (mensajes nuevos donde no se mira).
    Notificar(Notificacion),
}

/// Por dónde el motor le habla a la pantalla: el canal y, con cada evento, "redibujá".
#[derive(Clone)]
struct Salida {
    eventos: mpsc::Sender<Evento>,
    ctx: eframe::egui::Context,
}

impl Salida {
    fn enviar(&self, e: Evento) {
        // Si la pantalla ya no está, no hay a quién contarle.
        if self.eventos.send(e).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

/// Las órdenes, del lado de la pantalla.
type Ordenes = tokio::sync::mpsc::UnboundedSender<(Pedido, Orden)>;

/// El motor, del lado de la pantalla: por dónde mandar órdenes y recibir eventos.
pub struct Motor {
    ordenes: Option<Ordenes>,
    eventos: mpsc::Receiver<Evento>,
    proximo: Pedido,
    hilo: Option<std::thread::JoinHandle<()>>,
}

/// Cómo arranca el motor nativo.
#[derive(Clone, Debug)]
pub struct Arranque {
    /// Dónde va lo guardado (un archivo por llave, solo para su dueño).
    pub carpeta: PathBuf,
}

impl Motor {
    /// El motor de verdad: su hilo con tokio, la red y lo guardado en `carpeta`.
    pub fn nativo(arranque: Arranque, ctx: eframe::egui::Context) -> Motor {
        let (ordenes, recibe) = tokio::sync::mpsc::unbounded_channel();
        let (eventos, de_eventos) = mpsc::channel();
        let salida = Salida { eventos, ctx };
        let hilo = std::thread::Builder::new().name("phunes-motor".into()).spawn(move || hilo_nativo(arranque, recibe, salida)).ok();
        Motor { ordenes: Some(ordenes), eventos: de_eventos, proximo: 0, hilo }
    }

    /// Manda una orden; devuelve su número (con él llega la respuesta).
    pub fn pedir(&mut self, orden: Orden) -> Pedido {
        self.proximo += 1;
        if let Some(o) = &self.ordenes {
            let _ = o.send((self.proximo, orden));
        }
        self.proximo
    }

    /// Lo que llegó del motor desde la última vez.
    pub fn recibir(&self) -> Vec<Evento> {
        self.eventos.try_iter().collect()
    }

    /// Cierra el canal de órdenes y espera (un momento) a que el hilo termine.
    pub fn cerrar(&mut self) {
        self.ordenes = None;
        if let Some(h) = self.hilo.take() {
            let hasta = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !h.is_finished() && std::time::Instant::now() < hasta {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

impl Drop for Motor {
    fn drop(&mut self) {
        self.cerrar();
    }
}

fn hilo_nativo(arranque: Arranque, mut recibe: tokio::sync::mpsc::UnboundedReceiver<(Pedido, Orden)>, salida: Salida) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => return salida.enviar(Evento::Aviso { texto: format!("cannot start: {e}"), error: true }),
    };
    let local = tokio::task::LocalSet::new();
    local.block_on(&rt, async move {
        if let Err(e) = phunes_cliente::nativo::instalar(Some(arranque.carpeta)) {
            return salida.enviar(Evento::Aviso { texto: e, error: true });
        }
        preparar(salida);
        while let Some((pedido, orden)) = recibe.recv().await {
            atender(pedido, orden);
        }
    });
}

// ───────────── el estado del hilo ─────────────

/// Lo que el hilo del motor sabe de la pantalla.
struct Estado {
    salida: Salida,
    numero: u64,
    abierto: bool,
    hay_guardado: bool,
    foco: bool,
    ventana: bool,
    mirada: Option<u64>,
    /// Hay una foto programada (se juntan los cambios seguidos).
    programada: bool,
    /// El lazo de las pruebas manda las fotos pendientes él mismo (el reloj del banco no espera).
    lazo_propio: bool,
    /// Cuándo salió la última foto (ms).
    ultima: f64,
    /// Lo último que se estimó de un texto en cada sala: (largo del marco, wei, cuándo).
    textos: HashMap<u64, (usize, u128, f64)>,
}

thread_local! {
    static ESTADO: RefCell<Option<Estado>> = const { RefCell::new(None) };
}

fn estado<T>(f: impl FnOnce(&mut Estado) -> T) -> Option<T> {
    ESTADO.with(|e| e.borrow_mut().as_mut().map(f))
}

fn enviar(e: Evento) {
    if let Some(s) = estado(|x| x.salida.clone()) {
        s.enviar(e);
    }
}

fn aviso(texto: &str, error: bool) {
    enviar(Evento::Aviso { texto: texto.to_string(), error });
}

/// Arranca el estado del hilo (con la plataforma ya puesta) y manda la primera foto.
fn preparar(salida: Salida) {
    let hay_guardado = modelo::hay_guardado();
    ESTADO.with(|e| {
        *e.borrow_mut() = Some(Estado {
            salida,
            numero: 0,
            abierto: false,
            hay_guardado,
            foco: true,
            ventana: false,
            mirada: None,
            programada: false,
            lazo_propio: false,
            ultima: 0.0,
            textos: HashMap::new(),
        })
    });
    motor::escuchar(Rc::new(OyenteApp));
    enviar_foto();
}

/// Arma y manda la foto ahora.
fn enviar_foto() {
    let Some(afuera) = estado(|e| {
        e.numero += 1;
        e.programada = false;
        e.ultima = red::ahora_ms();
        Afuera { numero: e.numero, abierto: e.abierto, hay_guardado: e.hay_guardado, mirada: e.mirada, ..Default::default() }
    }) else {
        return;
    };
    let f = foto::armar(afuera);
    enviar(Evento::Foto(Arc::new(f)));
}

/// Algo cambió: una foto dentro de un momento (los cambios seguidos van en una sola).
fn ensuciar() {
    if estado(|e| std::mem::replace(&mut e.programada, true) || e.lazo_propio) == Some(false) {
        motor::lanzar(async {
            red::dormir(16).await;
            enviar_foto();
        });
    }
}

/// La respuesta de una orden, después de la foto con lo que cambió.
fn responder(pedido: Pedido, r: Result<Valor, String>) {
    enviar_foto();
    enviar(Evento::Respuesta { pedido, r });
}

fn nada(r: Result<(), String>) -> Result<Valor, String> {
    r.map(|()| Valor::Nada)
}

/// Lo que el motor avisa, hacia la pantalla.
struct OyenteApp;

impl Oyente for OyenteApp {
    fn tocar(&self) {
        ensuciar();
    }

    fn latir(&self) {
        ensuciar();
    }

    fn avisar(&self, texto: &str, error: bool) {
        aviso(texto, error);
    }

    fn nuevos(&self, sala: u64, mensajes: &[Nuevo]) {
        notificar(sala, mensajes);
    }

    fn audios(&self, sala: u64, notas: Vec<AudioLeido>) {
        enviar(Evento::Audios { sala, notas });
    }

    fn imagenes(&self, sala: u64, fotos: Vec<ImagenLeida>) {
        enviar(Evento::Imagenes { sala, fotos });
    }

    fn zumbidos(&self, sala: u64, de: &[[u8; 20]]) {
        let datos = con(|m| {
            let s = m.ver(sala)?;
            Some((s.nombre.clone(), m.almacen.quien(de.last()?), m.sel == Some(sala), m.almacen.avisos.clone()))
        });
        let foco = estado(|e| e.foco).unwrap_or(false);
        if let Some((nombre, quien, elegida, ajustes)) = datos {
            enviar(Evento::Zumbido(avisos::al_zumbido(&quien, &nombre, elegida, foco, &ajustes)));
        }
    }

    fn salio(&self, sala: u64, local: u64, tx: &str, marca: &str, clase: Clase) {
        if matches!(clase, Clase::Imagen | Clase::Audio) {
            enviar(Evento::Salio { sala, local, tx: tx.to_string(), marca: marca.to_string(), clase });
        }
    }
}

/// ¿La pantalla está mirando esa sala? (elegida, sin una ventana encima y con el foco)
fn mirando(sala: u64) -> bool {
    let (foco, ventana) = estado(|e| (e.foco, e.ventana)).unwrap_or((false, false));
    foco && !ventana && con(|m| m.sel == Some(sala))
}

/// Mensajes de otros en esa sala: si no se la está mirando, cuentan como no leídos, el sistema avisa
/// (`avisos::de_mensajes`) y, con el foco, un aviso de la app dice dónde.
fn notificar(sala: u64, mensajes: &[Nuevo]) {
    if mensajes.is_empty() || mirando(sala) {
        return;
    }
    let datos = motor::con_aviso(|m| {
        // De quién es el último: como lo agendaste, o su dirección.
        let ultimo = mensajes.last().map(|n| avisos::cuerpo_de_aviso(&m.almacen.quien(&n.de), n)).unwrap_or_default();
        let ajustes = m.almacen.avisos.clone();
        let s = m.sala(sala)?;
        s.no_leidos += mensajes.len() as u32;
        let nombre = s.nombre.clone();
        m.guardar_anotando();
        Some((nombre, ajustes, ultimo))
    });
    if let Some((nombre, ajustes, ultimo)) = datos {
        if let Some(n) = avisos::de_mensajes(&nombre, false, &ajustes, &ultimo, mensajes.len()) {
            enviar(Evento::Notificar(n));
        }
        if estado(|e| e.foco).unwrap_or(false) {
            aviso(&format!("new message in {nombre}"), false);
        }
        ensuciar();
    }
}

/// La sala elegida queda leída, si se la está mirando.
fn marcar_leido() {
    let (foco, ventana) = estado(|e| (e.foco, e.ventana)).unwrap_or((false, false));
    if !foco || ventana {
        return;
    }
    let cambio = motor::con_aviso(|m| {
        let s = m.sala(m.sel?)?;
        if s.no_leidos == 0 {
            return None;
        }
        s.no_leidos = 0;
        m.guardar_anotando();
        Some(())
    });
    if cambio.is_some() {
        ensuciar();
    }
}

/// Deja corriendo una orden que espera (la red) y responde cuando termina.
fn esperar(pedido: Pedido, f: impl Future<Output = Result<Valor, String>> + 'static) {
    motor::lanzar(async move {
        let r = f.await;
        responder(pedido, r);
    });
}

/// Lo que cuesta ese texto en esa sala, como sale (comprimido si así es más chico): se le pregunta al
/// nodo cuando cambia el largo del marco (el relleno va de a escalones).
fn estimar_texto(pedido: Pedido, sala: u64, texto: &str) {
    let responde = motor::respondiendo(sala).is_some();
    let Some(largo) = con(|m| m.ver(sala).map(|s| costo::largo_de_este_texto(s, texto, responde))) else {
        return responder(pedido, Ok(Valor::Costo(None)));
    };
    let ahora = red::ahora_ms();
    if let Some((l, wei, t)) = estado(|e| e.textos.get(&sala).copied()).flatten()
        && l == largo
        && ahora - t < 60_000.0
    {
        return responder(pedido, Ok(Valor::Costo(Some(wei))));
    }
    esperar(pedido, async move {
        let wei = costo::estimar(sala, &[largo]).await.and_then(|c| c.wei);
        if let Some(wei) = wei {
            estado(|e| e.textos.insert(sala, (largo, wei, red::ahora_ms())));
        }
        Ok(Valor::Costo(wei))
    });
}

/// Atiende una orden de la pantalla (en el hilo del motor, fuera de todo `con`).
fn atender(pedido: Pedido, orden: Orden) {
    match orden {
        Orden::Entrar { contrasena, primera_vez } => {
            let r = if primera_vez && modelo::hay_guardado() { Err("already set up here".to_string()) } else { motor::entrar(&contrasena, primera_vez) };
            if r.is_ok() {
                estado(|e| {
                    e.abierto = true;
                    e.hay_guardado = true;
                });
            }
            responder(pedido, nada(r));
        }
        Orden::Restaurar { texto, contrasena } => {
            let r = if modelo::hay_guardado() { Err("already set up here".to_string()) } else { motor::restaurar(&texto, &contrasena) };
            if r.is_ok() {
                estado(|e| {
                    e.abierto = true;
                    e.hay_guardado = true;
                });
            }
            responder(pedido, r.map(Valor::Importado));
        }
        Orden::EmpezarDeCero => {
            let r = modelo::borrar_guardado();
            estado(|e| e.hay_guardado = modelo::hay_guardado());
            responder(pedido, nada(r));
        }
        Orden::Atencion { foco, ventana } => {
            let antes = estado(|e| (std::mem::replace(&mut e.foco, foco), std::mem::replace(&mut e.ventana, ventana)));
            // Volver a la ventana es mirar lo que esté elegido.
            if antes.is_some_and(|(f, _)| !f && foco) {
                marcar_leido();
            }
            responder(pedido, Ok(Valor::Nada));
        }
        Orden::Mirar(sala) => {
            estado(|e| e.mirada = sala);
            responder(pedido, Ok(Valor::Nada));
        }
        Orden::Elegir(sala) => {
            con(|m| m.sel = m.ver(sala).map(|s| s.id).or(m.sel));
            marcar_leido();
            responder(pedido, Ok(Valor::Nada));
        }
        Orden::Texto { sala, texto } => responder(pedido, nada(motor::enviar_texto(sala, &texto))),
        Orden::Imagen { sala, formato, ancho, alto, datos } => {
            let que = Adjunto::Imagen { formato, ancho, alto };
            let r = if partes::va_en_partes(&que, datos.len()) { motor::enviar_largo(sala, que, datos) } else { motor::enviar_imagen(sala, formato, ancho, alto, datos) };
            responder(pedido, r.map(Valor::Id));
        }
        Orden::Audio { sala, codec, ds, bytes } => {
            let que = Adjunto::Audio { codec, ds };
            let r = if partes::va_en_partes(&que, bytes.len()) { motor::enviar_largo(sala, que, bytes) } else { motor::enviar_audio(sala, codec, ds, bytes) };
            responder(pedido, r.map(Valor::Id));
        }
        Orden::Zumbido { sala } => responder(pedido, nada(motor::enviar_zumbido(sala))),
        Orden::Saludar { sala } => responder(pedido, nada(motor::saludar(sala))),
        Orden::Reintentar { sala, local } => esperar(pedido, async move { Ok(Valor::Reenvio(motor::reintentar(sala, local).await)) }),
        Orden::Responder { sala, tx } => responder(pedido, nada(motor::responder(sala, &tx))),
        Orden::Acuse { sala, tx } => responder(pedido, nada(motor::enviar_acuse(sala, &tx))),
        Orden::NoResponder { sala } => {
            motor::no_responder(sala);
            responder(pedido, Ok(Valor::Nada));
        }
        Orden::EstimarTexto { sala, texto } => estimar_texto(pedido, sala, &texto),
        Orden::EstimarImagen { sala, formato, ancho, alto, bytes } => {
            let que = Adjunto::Imagen { formato, ancho, alto };
            let responde = motor::respondiendo(sala).is_some();
            let largos = con(|m| m.ver(sala).map(|s| partes::largos(s, &que, bytes, responde))).unwrap_or_default();
            esperar(pedido, async move { Ok(Valor::Costo(costo::estimar(sala, &largos).await.and_then(|c| c.wei))) });
        }
        Orden::EstimarAudio { sala, codec, ds, bytes } => {
            let que = Adjunto::Audio { codec, ds };
            let responde = motor::respondiendo(sala).is_some();
            let largos = con(|m| m.ver(sala).map(|s| partes::largos(s, &que, bytes, responde))).unwrap_or_default();
            esperar(pedido, async move { Ok(Valor::Costo(costo::estimar(sala, &largos).await.and_then(|c| c.wei))) });
        }
        Orden::Crear { nombre, cadena, wallet, canal, nodo } => esperar(pedido, async move {
            if let Some(url) = nodo {
                motor::poner_nodo(cadena, &url).await?;
            }
            motor::crear(&nombre, cadena, &wallet, canal).await.map(Valor::Id)
        }),
        Orden::CrearDirecto { nombre, cadena, wallet, con, nodo } => esperar(pedido, async move {
            if let Some(url) = nodo {
                motor::poner_nodo(cadena, &url).await?;
            }
            motor::crear_directo(&nombre, cadena, &wallet, &con).await.map(Valor::Id)
        }),
        Orden::Unir { invitacion, nombre, wallet, nodo } => esperar(pedido, async move {
            let r = motor::unir(&invitacion, &nombre, &wallet, &nodo).await;
            if let Ok(Unido::Sala(u)) = &r {
                let id = match u {
                    modelo::Union::Nueva(id) | modelo::Union::Actualizada(id) | modelo::Union::YaEstaba(id) => *id,
                };
                con(|m| m.sel = Some(id));
            }
            r.map(Valor::Unido)
        }),
        Orden::Renombrar { sala, nombre } => {
            let r = con(|m| {
                m.nombre_libre(&nombre, Some(sala))?;
                if let Some(s) = m.sala(sala) {
                    s.nombre = nombre.trim().to_string();
                }
                m.guardar()
            });
            responder(pedido, nada(r));
        }
        Orden::Releer { sala, desde } => responder(pedido, nada(motor::releer(sala, desde))),
        Orden::Salir { sala } => esperar(pedido, async move { nada(motor::salir(sala).await) }),
        Orden::Borrar { sala } => responder(pedido, nada(motor::borrar(sala))),
        Orden::Retirar { sala, cadena, destino } => {
            esperar(pedido, async move { motor::retirar(sala, cadena, &destino).await.map(|(h, v)| Valor::Retiro(h, v)) })
        }
        Orden::Mudar { sala, cadena, direccion, nodo } => esperar(pedido, async move {
            if let Some(url) = nodo.filter(|u| !u.trim().is_empty()) {
                motor::poner_nodo(cadena, &url).await?;
            }
            nada(motor::mudar(sala, cadena, &direccion).await)
        }),
        Orden::Clave { sala, sin } => responder(pedido, nada(motor::cambiar_clave(sala, sin))),
        Orden::Autores { sala, autores } => responder(pedido, nada(motor::cambiar_autores(sala, &autores))),
        Orden::ReintentarCambio { sala } => responder(pedido, nada(motor::reintentar_cambio(sala))),
        Orden::CancelarCambio { sala } => responder(pedido, nada(motor::cancelar_cambio(sala))),
        Orden::MudarIgual { sala } => responder(pedido, nada(motor::mudar_igual(sala))),
        Orden::Invitacion { sala } => {
            let r = con(|m| foto::datos_invitacion(m, sala)).map(Valor::Invitacion).ok_or_else(|| "room is gone".to_string());
            responder(pedido, r);
        }
        Orden::DirSiguiente { sala, cadena } => {
            let dir = con(|m| m.ver(sala).and_then(|s| s.recorrido.dir_siguiente(cadena))).map(|d| cadena::checksum(&d)).unwrap_or_default();
            responder(pedido, Ok(Valor::Texto(dir)));
        }
        Orden::Frase { wallet } => {
            let frase = con(|m| m.almacen.wallet(&wallet).and_then(|w| w.frase.clone()));
            responder(pedido, frase.map(Valor::Secreto).ok_or_else(|| vista::SIN_FRASE.to_string()));
        }
        Orden::PonerNodo { cadena, url } => esperar(pedido, async move { nada(motor::poner_nodo(cadena, &url).await) }),
        Orden::QuitarNodo { cadena } => responder(pedido, nada(motor::quitar_nodo(cadena))),
        Orden::SumarWallet { texto, nombre } => responder(pedido, motor::sumar_wallet(&texto, &nombre).map(Valor::Wallet)),
        Orden::NombrarWallet { wallet, nombre } => responder(pedido, nada(motor::nombrar_wallet(&wallet, &nombre))),
        Orden::QuitarWallet { wallet } => responder(pedido, nada(motor::quitar_wallet(&wallet))),
        Orden::RetirarDe { wallet, cadena, destino } => {
            esperar(pedido, async move { motor::retirar_de(&wallet, cadena, &destino).await.map(|(h, v)| Valor::Retiro(h, v)) })
        }
        Orden::Agendar { wallet, nombre } => responder(pedido, nada(motor::agendar(&wallet, &nombre))),
        Orden::ImportarTema { texto } => responder(pedido, motor::importar_tema(&texto).map(Valor::Tema)),
        Orden::QuitarTema { nombre } => responder(pedido, nada(motor::quitar_tema(&nombre))),
        Orden::ExportarRespaldo => responder(pedido, motor::exportar_respaldo().map(Valor::Texto)),
        Orden::ImportarRespaldo { texto, contrasena } => {
            responder(pedido, motor::importar_respaldo(&texto, contrasena.as_deref().map(|c| c.as_str())).map(Valor::Importe))
        }
        Orden::Aviso(ajuste) => {
            motor::con_aviso(|m| {
                let a = &mut m.almacen.avisos;
                let v = match ajuste {
                    Ajuste::Sistema => &mut a.sistema,
                    Ajuste::Texto => &mut a.texto,
                    Ajuste::Sonido => &mut a.sonido,
                };
                *v = !*v;
                m.guardar_anotando();
            });
            responder(pedido, Ok(Valor::Nada));
        }
        Orden::TraerNota { sala, entrada } => {
            motor::lanzar(async move {
                let r = adjunto::traer_nota(sala, &entrada).await;
                enviar(Evento::NotaTraida { sala, entrada, r });
            });
        }
        Orden::TraerImagen { sala, entrada } => {
            motor::lanzar(async move {
                let r = adjunto::traer_imagen(sala, &entrada).await;
                enviar(Evento::Traida { sala, entrada, r });
            });
        }
        #[cfg(test)]
        Orden::Probar(f) => {
            f();
            responder(pedido, Ok(Valor::Nada));
        }
    }
}

// ───────────── el banco (pruebas) ─────────────

#[cfg(test)]
pub mod banco {
    //! El hilo del motor sobre el banco del motor: cadenas de mentira (la de fábrica "Anvil (local)"),
    //! lo guardado en memoria y la hora de verdad. Las cadenas minan solas lo que les llega y todas tus
    //! wallets tienen saldo: así las pruebas de la pantalla mandan y ven confirmado sin un anvil.

    use super::*;
    use phunes_cliente::banco::{self, ANVIL, MUCHO};

    impl Motor {
        pub fn banco(ctx: eframe::egui::Context) -> Motor {
            let (ordenes, recibe) = tokio::sync::mpsc::unbounded_channel();
            let (eventos, de_eventos) = mpsc::channel();
            let salida = Salida { eventos, ctx };
            let hilo = std::thread::Builder::new().name("phunes-banco".into()).spawn(move || hilo_banco(recibe, salida)).ok();
            Motor { ordenes: Some(ordenes), eventos: de_eventos, proximo: 0, hilo }
        }
    }

    /// Las horas de los bloques de mentira son `1_700_000_000 + número`: con la cabeza ahí, son de hoy.
    pub fn cabeza_de_hoy() -> u64 {
        (red::ahora_ms() / 1000.0) as u64 - 1_700_000_000
    }

    fn hilo_banco(mut recibe: tokio::sync::mpsc::UnboundedReceiver<(Pedido, Orden)>, salida: Salida) {
        banco::limpiar();
        banco::simulacro::poner_reloj(None);
        banco::cadena(ANVIL).cabeza = cabeza_de_hoy();
        preparar(salida);
        estado(|e| e.lazo_propio = true);
        loop {
            loop {
                match recibe.try_recv() {
                    Ok((pedido, orden)) => atender(pedido, orden),
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return banco::cerrar(),
                }
            }
            // Todas tus wallets con saldo, y lo que llegó a la cadena, minado.
            let wallets: Vec<[u8; 20]> = con(|m| m.almacen.wallets.iter().map(|w| w.direccion).collect());
            for w in wallets {
                banco::cadena(ANVIL).saldos.entry(w).or_insert(MUCHO);
            }
            banco::ronda();
            if banco::cadena(ANVIL).txs.iter().any(|t| t.bloque.is_none()) {
                banco::minar(ANVIL);
            }
            // Las fotos pendientes, a lo sumo una cada 20 ms.
            if estado(|e| e.programada && red::ahora_ms() - e.ultima >= 20.0) == Some(true) {
                enviar_foto();
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
}

#[cfg(test)]
mod pruebas {
    //! Las órdenes de punta a punta en el hilo del motor (sobre el banco): cada una con su respuesta, y la
    //! foto que llega con lo que cambió.
    use std::time::{Duration, Instant};

    use super::*;
    use phunes_cliente::banco::ANVIL;

    /// Espera la respuesta de esa orden (y deja la última foto en `foto`).
    fn respuesta(m: &Motor, p: Pedido, foto: &mut Option<Arc<Foto>>) -> Result<Valor, String> {
        let hasta = Instant::now() + Duration::from_secs(60);
        loop {
            for e in m.recibir() {
                match e {
                    Evento::Foto(f) => *foto = Some(f),
                    Evento::Respuesta { pedido, r } if pedido == p => return r,
                    _ => {}
                }
            }
            assert!(Instant::now() < hasta, "sin respuesta");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Espera una foto que cumpla.
    fn foto_que(m: &Motor, foto: &mut Option<Arc<Foto>>, listo: impl Fn(&Foto) -> bool) -> Arc<Foto> {
        let hasta = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(f) = foto.as_ref().filter(|f| listo(f)) {
                return f.clone();
            }
            for e in m.recibir() {
                if let Evento::Foto(f) = e {
                    *foto = Some(f);
                }
            }
            assert!(Instant::now() < hasta, "la foto no llegó");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn ordenes_respuestas_y_fotos() {
        let mut m = Motor::banco(eframe::egui::Context::default());
        let mut foto = None;
        // La primera foto: nada guardado, sin abrir.
        let f = foto_que(&m, &mut foto, |f| f.numero > 0);
        assert!(!f.abierto && !f.hay_guardado && f.salas.is_empty());
        let p = m.pedir(Orden::Entrar { contrasena: Zeroizing::new("una contraseña larga".into()), primera_vez: true });
        assert!(matches!(respuesta(&m, p, &mut foto), Ok(Valor::Nada)));
        let f = foto.clone().unwrap();
        assert!(f.abierto && f.hay_guardado);
        // Ya hay algo guardado: otra vez "primera vez" no lo pisa.
        let p = m.pedir(Orden::Entrar { contrasena: Zeroizing::new("otra contraseña".into()), primera_vez: true });
        assert_eq!(respuesta(&m, p, &mut foto).err().as_deref(), Some("already set up here"));
        // Una sala nueva (y su wallet nueva, con nombre).
        let p = m.pedir(Orden::Crear { nombre: "uno".into(), cadena: ANVIL, wallet: Eleccion::Nueva("mía".into()), canal: false, nodo: None });
        let Ok(Valor::Id(id)) = respuesta(&m, p, &mut foto) else { panic!("sin sala") };
        let f = foto.clone().unwrap();
        assert_eq!((f.sel, f.salas.len(), f.wallets.len(), f.wallets[0].nombre.as_str()), (Some(id), 1, 1, "mía"));
        // Un texto: sale, y la foto lo trae confirmado (el banco mina solo).
        let p = m.pedir(Orden::Texto { sala: id, texto: "hola".into() });
        assert!(respuesta(&m, p, &mut foto).is_ok());
        let f = foto_que(&m, &mut foto, |f| {
            f.elegida.as_ref().is_some_and(|s| s.filas.iter().any(|x| matches!(x, crate::foto::Fila::Mensaje(b) if b.entrada.texto == "hola" && b.entrada.estado == phunes_cliente::modelo::Estado::Confirmado)))
        });
        assert_eq!(f.salas[0].vista, "you: hola");
        // Lo que cuesta un texto largo: la comisión del nodo.
        let p = m.pedir(Orden::EstimarTexto { sala: id, texto: "x".repeat(5000) });
        assert!(matches!(respuesta(&m, p, &mut foto), Ok(Valor::Costo(Some(w))) if w > 0));
        // La invitación se pide aparte (lleva la clave de la sala).
        let p = m.pedir(Orden::Invitacion { sala: id });
        let Ok(Valor::Invitacion(d)) = respuesta(&m, p, &mut foto) else { panic!("sin invitación") };
        assert!(d.invitacion.is_some_and(|i| i.starts_with("PHUNES:")) && d.tiene_frase && !d.cambio);
        // La ventana de la sala: su detalle va en la foto mientras se la mira.
        assert!(foto.as_ref().unwrap().detalle.is_none());
        let p = m.pedir(Orden::Mirar(Some(id)));
        let _ = respuesta(&m, p, &mut foto);
        let d = foto.clone().unwrap().detalle.clone().expect("sin detalle");
        assert!(d.admin && d.personas.len() == 1 && d.personas[0].quien == "you" && d.cambio.is_none());
        assert!(d.dirs.iter().any(|x| x.0 == ANVIL));
        // La frase de la wallet, aparte también.
        let w = f.wallets[0].direccion;
        let p = m.pedir(Orden::Frase { wallet: w });
        assert!(matches!(respuesta(&m, p, &mut foto), Ok(Valor::Secreto(f)) if f.split(' ').count() == 12));
        // Un nombre que ya está no entra; uno libre, sí.
        let p = m.pedir(Orden::Agendar { wallet: [0x11; 20], nombre: "bea".into() });
        assert!(respuesta(&m, p, &mut foto).is_ok());
        assert_eq!(foto.as_ref().unwrap().agenda.values().next().map(String::as_str), Some("bea"));
        // El respaldo, y algo que no es uno.
        let p = m.pedir(Orden::ExportarRespaldo);
        assert!(matches!(respuesta(&m, p, &mut foto), Ok(Valor::Texto(t)) if t.starts_with("PHUNES-BACKUP:")));
        let p = m.pedir(Orden::ImportarRespaldo { texto: Zeroizing::new("hola".into()), contrasena: None });
        assert!(respuesta(&m, p, &mut foto).is_err());
        // Una orden de algo que no está, con su error.
        let p = m.pedir(Orden::Texto { sala: 999, texto: "x".into() });
        assert!(respuesta(&m, p, &mut foto).is_err());
        m.cerrar();
    }
}
