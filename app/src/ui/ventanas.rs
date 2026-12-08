//! Las ventanas: sala nueva, invitación, entrar a una sala, la de la sala ("ⓘ"),
//! los ajustes, importar un tema, importar o restaurar un respaldo, tus wallets y, encima de lo que
//! haya, la de agendar a alguien. Lo que no tiene vuelta pide dos toques.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use phunes_cliente::cadena;
use phunes_cliente::invitacion::{MAX_ARCHIVO, leer_archivo, nombre_de_archivo, texto_de_archivo};
use phunes_cliente::modelo::{self, Eleccion, MEDIOS, MAX_RESPALDO, NO_ES_RESPALDO, SINCRONIZANDO, nombre_medio};
use phunes_cliente::motor::{Importe, Unido};
use phunes_cliente::nodo;
use phunes_cliente::tema::{self as formato_tema, MAX_TEMA, Tema};
use zeroize::{Zeroize, Zeroizing};

use super::comun::{self, Clase};
use super::{App, Espera as EsperaApp};
use crate::archivos::{self, Filtro};
use crate::foto::{DatosInvitacion, DetalleSala, Tono};
use crate::hilo::{Ajuste, Orden, Pedido, Valor};
use crate::horas;
use crate::tema::{self, tam};
use crate::vista::{self, OTRA};

/// El valor de "new wallet" en la lista de wallets.
const NUEVA_WALLET: &str = "new";

/// La frase semilla de una wallet, oculta hasta que se pide.
#[derive(Default)]
pub struct Frase {
    ver: bool,
    texto: Option<Zeroizing<String>>,
}

/// Qué se crea en "new room".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    /// Escriben todos los que tienen la invitación.
    Sala,
    /// Solo vos escribís (después se suman autores).
    Canal,
    /// Una charla de a dos con una dirección, sin invitación.
    Directo,
}

pub struct Nueva {
    nombre: String,
    tipo: Tipo,
    /// En una charla de a dos: la dirección de la otra wallet.
    con: String,
    /// La cadena elegida (una con su botón, o una de "more chains").
    cadena: u64,
    /// En "more chains", "custom…": una cadena escrita a mano (`otra_id`) con su nodo (`otra_url`).
    propia: bool,
    otra_id: String,
    otra_url: String,
    wallet: String,
    nombre_wallet: String,
    error: Option<String>,
    esperando: Option<Pedido>,
    enfocar: bool,
}

pub struct Invitacion {
    id: u64,
    datos: Option<DatosInvitacion>,
    /// Lo último que se hizo: 1 = invitación copiada, 2 = link, 3 = wallet, 4 = nodo, 6 = archivo guardado.
    hecho: u8,
    frase: Frase,
}

pub struct Unirse {
    invitacion: Zeroizing<String>,
    nombre: String,
    wallet: String,
    nombre_wallet: String,
    nodo: String,
    pide_nodo: bool,
    error: Option<String>,
    esperando: Option<Pedido>,
    enfocar: bool,
}

/// Los botones de dos toques de la ventana de la sala (uno armado a la vez).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Armado {
    Nada,
    Clave,
    Quitar([u8; 20]),
    Mudar,
    MudarIgual,
    /// Canal: sacar a ese autor.
    QuitarAutor([u8; 20]),
}

/// Lo de quien creó la sala: lo armado, el formulario de mudanza y su error.
pub struct Mando {
    armado: Armado,
    /// El chain id elegido, o `OTRA`.
    cadena: String,
    otra_id: String,
    otra_url: String,
    direccion: String,
    /// La dirección la escribió el admin: cambiar de cadena no la pisa.
    editada: bool,
    /// Canal: la dirección del autor que se suma.
    autor: String,
    ocupado: Option<Pedido>,
    error: Option<String>,
}

pub struct Sala {
    id: u64,
    nombre: String,
    desde: String,
    destino: String,
    retiro: u64,
    retirar_armado: bool,
    error: Option<String>,
    /// 0 nada, 1 armado, 2 saliendo, 3 el aviso no salió ("delete anyway").
    borrar: u8,
    esperando: Option<Pedido>,
    mando: Mando,
    frase: Frase,
    /// Ya se llenó con lo de la sala (llega en la foto).
    lista: bool,
}

pub struct Ajustes {
    cadena: String,
    url: String,
    /// 1 = respaldo guardado, 2 = copiado.
    respaldo: u8,
    /// 1 = tema exportado, 2 = copiado.
    tema_hecho: u8,
    error: Option<String>,
    esperando: Option<Pedido>,
    enfocar: bool,
}

pub struct ImportarTema {
    texto: String,
    error: Option<String>,
}

pub struct Importar {
    texto: Zeroizing<String>,
    contrasena: Zeroizing<String>,
    pide: bool,
    primera: bool,
    error: Option<String>,
    esperando: Option<Pedido>,
}

/// Lo que una fila de la ventana de wallets puede tener abierto, o armado para el segundo toque.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Frase,
    Retiro,
    Borrar,
}

pub struct Wallets {
    panel: Option<([u8; 20], Panel)>,
    armado: Option<([u8; 20], Panel)>,
    cadena: u64,
    destino: String,
    importando: bool,
    secreto: Zeroizing<String>,
    nombre: String,
    error: Option<String>,
    esperando: Option<Pedido>,
    /// Lo escrito en el nombre de cada wallet (se guarda al soltar el campo).
    nombres: HashMap<[u8; 20], String>,
    frases: HashMap<[u8; 20], Zeroizing<String>>,
}

/// La ventana abierta.
pub enum Modal {
    Nueva(Nueva),
    Invitacion(Invitacion),
    Unirse(Unirse),
    Sala(Box<Sala>),
    Ajustes(Ajustes),
    Tema(ImportarTema),
    Importar(Importar),
    Wallets(Wallets),
    /// El manual (`help` en los ajustes, `?` en la pantalla de la contraseña).
    Manual(super::manual::Manual),
}

impl Modal {
    /// La sala cuya ventana "ⓘ" está abierta (su detalle va en la foto).
    pub fn sala_mirada(&self) -> Option<u64> {
        match self {
            Modal::Sala(s) => Some(s.id),
            _ => None,
        }
    }

    pub(crate) fn esperando(&self) -> Option<Pedido> {
        match self {
            Modal::Nueva(x) => x.esperando,
            Modal::Unirse(x) => x.esperando,
            Modal::Sala(x) => x.esperando,
            Modal::Ajustes(x) => x.esperando,
            Modal::Importar(x) => x.esperando,
            Modal::Wallets(x) => x.esperando,
            Modal::Invitacion(_) | Modal::Tema(_) | Modal::Manual(_) => None,
        }
    }
}

/// La ventanita para agendar a alguien (encima de lo que haya).
pub struct Contacto {
    wallet: [u8; 20],
    nombre: String,
    error: Option<String>,
    enfocar: bool,
}

/// Qué hacer con la respuesta de algo que pidió una ventana.
pub enum Espera {
    Crear,
    /// Una charla de a dos: no tiene invitación que mostrar.
    CrearDirecto,
    Unir,
    Renombrar,
    Releer,
    Salir { sala: u64 },
    Borrar { sala: u64 },
    Retirar,
    Mudar,
    Cambio,
    /// Canal: los autores cambian (bien: se vacía la dirección escrita).
    Autores,
    MudarIgual { sala: u64 },
    Invitacion { sala: u64 },
    DirSiguiente { sala: u64 },
    Frase { wallet: [u8; 20] },
    PonerNodo,
    Nodo,
    NuevaWallet,
    ImportarWallet,
    NombrarWallet { wallet: [u8; 20] },
    QuitarWallet,
    RetirarDe,
    Agendar,
    ImportarTema,
    QuitarTema,
    Exportar { que: u8 },
    Importar { primera: bool },
}

// ───────────── abrir ─────────────

fn abrir(app: &mut App, m: Modal) {
    limpiar(app);
    app.contacto = None;
    app.modal = Some(m);
}

/// Cierra la ventana (y la de agendar), borrando lo secreto que tuviera escrito.
pub(crate) fn cerrar(app: &mut App) {
    limpiar(app);
    app.contacto = None;
    app.modal = None;
    app.caja.enfocar = true;
    // En la pantalla de la contraseña (el manual, "restore backup"), el cursor vuelve a la contraseña.
    if !app.foto.abierto {
        app.inicio.enfocado = false;
    }
}

fn limpiar(app: &mut App) {
    match app.modal.as_mut() {
        Some(Modal::Unirse(u)) => u.invitacion.zeroize(),
        Some(Modal::Wallets(w)) => {
            w.secreto.zeroize();
            w.frases.clear();
        }
        Some(Modal::Importar(i)) => i.contrasena.zeroize(),
        _ => {}
    }
}

/// La wallet que viene elegida en "new room" y en "join": la que se usó último; sin ninguna, una nueva.
fn wallet_de_fabrica(app: &App) -> String {
    app.foto.wallet_reciente.map_or_else(|| NUEVA_WALLET.to_string(), |w| cadena::hex_dir(&w))
}

pub(crate) fn abrir_nueva(app: &mut App) {
    let wallet = wallet_de_fabrica(app);
    abrir(
        app,
        Modal::Nueva(Nueva {
            nombre: String::new(),
            tipo: Tipo::Sala,
            con: String::new(),
            cadena: MEDIOS[0].1,
            propia: false,
            otra_id: String::new(),
            otra_url: String::new(),
            wallet,
            nombre_wallet: String::new(),
            error: None,
            esperando: None,
            enfocar: true,
        }),
    );
}

pub(crate) fn abrir_invitacion(app: &mut App, id: u64) {
    abrir(app, Modal::Invitacion(Invitacion { id, datos: None, hecho: 0, frase: Frase::default() }));
    app.pedir(Orden::Invitacion { sala: id }, EsperaApp::Ventana(Espera::Invitacion { sala: id }));
}

/// El nodo que vino con una invitación, si hay que ofrecerlo: solo cuando acá no hay ningún nodo para
/// su cadena (uno que ya está no se reemplaza).
fn nodo_ofrecido(app: &App, invitacion: &str, nodo: Option<String>) -> Option<String> {
    let cadena = modelo::leer_invitacion(invitacion).ok()?.tramos.last()?.lugar.chain_id;
    nodo.filter(|u| nodo::url_valida(u) && !app.foto.con_nodo.contains(&cadena))
}

pub(crate) fn abrir_unirse(app: &mut App, invitacion: String, nodo: Option<String>) {
    let wallet = wallet_de_fabrica(app);
    let nodo = nodo_ofrecido(app, &invitacion, nodo);
    abrir(
        app,
        Modal::Unirse(Unirse {
            invitacion: Zeroizing::new(invitacion),
            nombre: String::new(),
            wallet,
            nombre_wallet: String::new(),
            pide_nodo: nodo.is_some(),
            nodo: nodo.unwrap_or_default(),
            error: None,
            esperando: None,
            enfocar: true,
        }),
    );
}

pub(crate) fn abrir_sala(app: &mut App, id: u64) {
    let saliendo = app.saliendo.contains(&id);
    abrir(
        app,
        Modal::Sala(Box::new(Sala {
            id,
            nombre: app.foto.nombre_de(id).unwrap_or_default().to_string(),
            desde: String::new(),
            destino: String::new(),
            retiro: 0,
            retirar_armado: false,
            error: None,
            borrar: if saliendo { 2 } else { 0 },
            esperando: None,
            mando: Mando {
                armado: Armado::Nada,
                cadena: String::new(),
                otra_id: String::new(),
                otra_url: String::new(),
                direccion: String::new(),
                editada: false,
                autor: String::new(),
                ocupado: None,
                error: None,
            },
            frase: Frase::default(),
            lista: false,
        })),
    );
}

pub(crate) fn abrir_ajustes(app: &mut App, cadena: Option<u64>) {
    abrir(
        app,
        Modal::Ajustes(Ajustes {
            cadena: cadena.map(|c| c.to_string()).unwrap_or_default(),
            url: String::new(),
            respaldo: 0,
            tema_hecho: 0,
            error: None,
            esperando: None,
            // El campo del nodo toma el foco; en una pantalla táctil (abriría el teclado), solo si se vino a
            // agregar un nodo ("add node").
            enfocar: !comun::TACTIL || cadena.is_some(),
        }),
    );
}

fn abrir_tema(app: &mut App) {
    abrir(app, Modal::Tema(ImportarTema { texto: String::new(), error: None }));
}

/// "import chats"; con `primera`, "restore backup" (ahí la contraseña del respaldo se pide siempre).
pub(crate) fn abrir_importar(app: &mut App, primera: bool) {
    abrir(app, Modal::Importar(Importar { texto: Zeroizing::new(String::new()), contrasena: Zeroizing::new(String::new()), pide: primera, primera, error: None, esperando: None }));
}

/// El manual (desde los ajustes o desde la pantalla de la contraseña).
pub(crate) fn abrir_manual(app: &mut App) {
    abrir(app, Modal::Manual(super::manual::Manual::nuevo()));
}

fn abrir_wallets(app: &mut App) {
    let cadena = app.foto.elegida.as_ref().map_or(MEDIOS[0].1, |s| s.cadena);
    abrir(
        app,
        Modal::Wallets(Wallets {
            panel: None,
            armado: None,
            cadena,
            destino: String::new(),
            importando: false,
            secreto: Zeroizing::new(String::new()),
            nombre: String::new(),
            error: None,
            esperando: None,
            nombres: HashMap::new(),
            frases: HashMap::new(),
        }),
    );
}

pub(crate) fn abrir_contacto(app: &mut App, wallet: [u8; 20]) {
    let actual = app.foto.agenda.get(&cadena::hex_dir(&wallet)).cloned().unwrap_or_default();
    app.contacto = Some(Contacto { wallet, nombre: actual, error: None, enfocar: true });
}

/// Un archivo de invitación elegido o soltado en "join": llena la invitación y, si acá no hay nodo para
/// su cadena, el campo del nodo con el que trae.
pub(crate) fn cargar_invitacion(app: &mut App, ruta: Option<&Path>, bytes: Option<&[u8]>) {
    let leido = match (ruta, bytes) {
        (_, Some(b)) if b.len() > MAX_ARCHIVO => Err("invite has an error".to_string()),
        (_, Some(b)) => String::from_utf8(b.to_vec()).map_err(|_| "could not read that file".to_string()),
        (Some(r), None) => archivos::leer_texto(r, MAX_ARCHIVO).map_err(|e| if e == "file too large" { "invite has an error".into() } else { e }),
        (None, None) => return,
    };
    let leida = leido.and_then(|t| leer_archivo(&t));
    let nodo = leida.as_ref().ok().and_then(|l| nodo_ofrecido(app, &l.invitacion, l.nodo.clone()));
    let Some(Modal::Unirse(u)) = app.modal.as_mut() else { return };
    u.error = None;
    match leida {
        Ok(l) => {
            u.invitacion = Zeroizing::new(l.invitacion);
            u.pide_nodo = nodo.is_some();
            u.nodo = nodo.unwrap_or_default();
        }
        Err(e) => u.error = Some(e),
    }
}

// ───────────── dibujar ─────────────

fn titulo(ui: &mut Ui, t: &str) {
    let p = comun::paleta(ui);
    comun::negrita(ui, t, tam::XL, p.texto);
    ui.add_space(6.0);
}

fn subtitulo(ui: &mut Ui, t: &str, extra: Option<&str>) {
    let p = comun::paleta(ui);
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new(t.to_uppercase()).color(p.apagado).size(tam::S).extra_letter_spacing(0.5));
        if let Some(e) = extra {
            ui.label(RichText::new(e).color(p.tenue).size(tam::S));
        }
    });
    ui.add_space(4.0);
}

pub(crate) fn dibujar(app: &mut App, ctx: &egui::Context) {
    let p = app.tema.paleta;
    if app.modal.is_some() {
        let es_manual = matches!(app.modal, Some(Modal::Manual(_)));
        let ancho = (ctx.content_rect().width() - comun::COSTADOS).min(if es_manual { 720.0 } else { 560.0 });
        let alto = ctx.content_rect().height() * 0.92 - 40.0;
        let marco = egui::Frame::new()
            .fill(p.superficie)
            .stroke(egui::Stroke::new(1.0, p.borde))
            .corner_radius(p.radio_grande())
            .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
            .shadow(egui::Shadow { offset: [0, 18], blur: 60, spread: 0, color: tema::con_opacidad(p.velo, 0.7) });
        let r = egui::Modal::new(egui::Id::new("ventana")).frame(marco).backdrop_color(p.velo).show(ctx, |ui| {
            ui.set_width(ancho);
            // El manual lleva su propia barra arriba y lo que se corre debajo (`manual::dibujar`).
            if es_manual {
                if let Some(Modal::Manual(m)) = app.modal.as_mut()
                    && super::manual::dibujar(ui, m, alto)
                {
                    cerrar(app);
                }
                return;
            }
            // El área de la ventana nace del tamaño del cuadro anterior: sin un mínimo, lo que crece adentro
            // (un campo que aparece) quedaría cortado. El mínimo es lo que medía el contenido.
            let minimo = app.alto_ventana.min(alto);
            let salida = egui::ScrollArea::vertical().max_height(alto).min_scrolled_height(minimo).auto_shrink([false, true]).show(ui, |ui| {
                // Nada más ancho que la ventana (una fila de la derecha a la izquierda tomaría lo que haya).
                ui.set_max_width(ancho);
                ui.spacing_mut().item_spacing.y = 6.0;
                let mut m = app.modal.take();
                match m.as_mut() {
                    Some(Modal::Nueva(v)) => ventana_nueva(app, ui, v),
                    Some(Modal::Invitacion(v)) => ventana_invitacion(app, ui, v),
                    Some(Modal::Unirse(v)) => ventana_unirse(app, ui, v),
                    Some(Modal::Sala(v)) => ventana_sala(app, ui, v),
                    Some(Modal::Ajustes(v)) => ventana_ajustes(app, ui, v),
                    Some(Modal::Tema(v)) => ventana_tema(app, ui, v),
                    Some(Modal::Importar(v)) => ventana_importar(app, ui, v),
                    Some(Modal::Wallets(v)) => ventana_wallets(app, ui, v),
                    // Se dibuja aparte (arriba): acá no llega.
                    Some(Modal::Manual(_)) | None => {}
                }
                // Lo que se hizo adentro pudo cerrar la ventana o abrir otra.
                match app.modal.take() {
                    Some(otra) => {
                        drop(m);
                        app.modal = Some(otra);
                    }
                    None if app.cerrada => {}
                    None => app.modal = m,
                }
                app.cerrada = false;
            });
            if (salida.content_size.y - app.alto_ventana).abs() > 0.5 {
                app.alto_ventana = salida.content_size.y;
                ui.ctx().request_repaint();
            }
        });
        if app.contacto.is_none() && r.should_close() {
            cerrar(app);
        }
    }
    if app.contacto.is_some() {
        ventana_contacto(app, ctx);
    }
}

/// Pide cerrar la ventana desde adentro de su dibujo.
fn cerrar_desde_adentro(app: &mut App) {
    app.modal = None;
    app.cerrada = true;
    app.contacto = None;
    app.caja.enfocar = true;
}

/// "Base · 8453" para cada cadena que se puede elegir.
fn opciones_de_cadena(app: &App, elegida: Option<u64>) -> Vec<(String, u64)> {
    let propias: Vec<u64> = app.foto.nodos.iter().map(|n| n.0).collect();
    vista::medios(&propias, elegida)
}

/// Con qué wallet se entra a una sala: una de tu lista, o una nueva (ahí, cómo llamarla).
fn campo_wallet(app: &App, ui: &mut Ui, wallet: &mut String, nombre_wallet: &mut String) {
    let mut opciones: Vec<(String, String)> = app.foto.wallets.iter().map(|w| (vista::rotulo_de_opcion(&w.nombre, &w.direccion), cadena::hex_dir(&w.direccion))).collect();
    opciones.push(("new wallet".into(), NUEVA_WALLET.into()));
    comun::elegir(ui, "wallet", Some("wallet"), &opciones, wallet);
    if wallet == NUEVA_WALLET {
        comun::campo(ui, "wallet name", None, nombre_wallet, "");
    }
    let usada = app.foto.wallets.iter().any(|w| cadena::hex_dir(&w.direccion) == *wallet && w.salas > 0);
    if usada {
        comun::texto(ui, vista::MISMA_WALLET, Tono::Tenue, tam::S);
    }
}

/// La wallet elegida en una ventana: una de la lista o una nueva con ese nombre.
pub fn eleccion_de(wallet: &str, nombre_wallet: &str) -> Result<Eleccion, String> {
    if wallet == NUEVA_WALLET {
        return Ok(Eleccion::Nueva(nombre_wallet.to_string()));
    }
    cadena::parsear_dir(wallet).map(Eleccion::Lista).map_err(|_| "pick a wallet".to_string())
}

fn solo_vos() -> Option<&'static str> {
    Some(" · only you see it")
}

fn enter(r: &egui::Response, ui: &Ui) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn ventana_nueva(app: &mut App, ui: &mut Ui, v: &mut Nueva) {
    titulo(ui, "new room");
    let directo = v.tipo == Tipo::Directo;
    let r = comun::campo(ui, "room name", solo_vos(), &mut v.nombre, if directo { "empty = their name" } else { "" });
    if std::mem::take(&mut v.enfocar) {
        r.request_focus();
    }
    let mut crear = enter(&r, ui);
    comun::rotulo(ui, "kind");
    comun::segmentos(ui, &[("room", Tipo::Sala), ("channel", Tipo::Canal), (vista::DIRECTO, Tipo::Directo)], &mut v.tipo);
    let ayuda = match v.tipo {
        Tipo::Sala => vista::AYUDA_SALA,
        Tipo::Canal => vista::AYUDA_CANAL,
        Tipo::Directo => vista::AYUDA_DIRECTO,
    };
    ui.add(egui::Label::new(egui::RichText::new(ayuda).color(comun::paleta(ui).tenue).size(tam::S)).wrap());
    if v.tipo == Tipo::Directo {
        let r = comun::campo(ui, "their address", Some(" · the wallet you write to"), &mut v.con, "0x…");
        crear |= enter(&r, ui);
    }
    crear |= elegir_cadena_nueva(app, ui, v);
    campo_wallet(app, ui, &mut v.wallet, &mut v.nombre_wallet);
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        let t = if v.esperando.is_some() { "creating…" } else { "create" };
        crear |= comun::principal(ui, t, v.esperando.is_none()).clicked();
        if comun::boton(ui, "cancel").clicked() {
            cerrar_desde_adentro(app);
        }
    });
    if crear && v.esperando.is_none() {
        v.error = None;
        // La cadena: la elegida o, escrita a mano, con su nodo (si esta app no tiene uno para ella).
        let cadena = match v.propia {
            true => vista::cadena_propia(&v.otra_id, &v.otra_url, |c| app.foto.con_nodo.contains(&c)),
            false => Ok((v.cadena, None)),
        };
        match cadena.and_then(|c| eleccion_de(&v.wallet, &v.nombre_wallet).map(|w| (c, w))) {
            Ok(((cadena, nodo), wallet)) if v.tipo == Tipo::Directo => {
                let orden = Orden::CrearDirecto { nombre: v.nombre.clone(), cadena, wallet, con: v.con.trim().to_string(), nodo };
                v.esperando = Some(app.pedir(orden, EsperaApp::Ventana(Espera::CrearDirecto)));
            }
            Ok(((cadena, nodo), wallet)) => {
                let orden = Orden::Crear { nombre: v.nombre.clone(), cadena, wallet, canal: v.tipo == Tipo::Canal, nodo };
                v.esperando = Some(app.pedir(orden, EsperaApp::Ventana(Espera::Crear)));
            }
            Err(e) => v.error = Some(e),
        }
    }
}

impl Nueva {
    /// La cadena elegida: (chain id, si es una escrita a mano; ahí, el chain id escrito o 0).
    #[cfg(test)]
    pub fn cadena_elegida(&self) -> (u64, bool) {
        if self.propia { (self.otra_id.trim().parse().unwrap_or(0), true) } else { (self.cadena, false) }
    }
}

/// La cadena de "new room": un botón para Base, uno para Ethereum y "more chains", que abre la lista de
/// las demás (las de fábrica, las de tus nodos y "custom…": un chain id y su nodo). Devuelve si se apretó
/// Enter en un campo.
fn elegir_cadena_nueva(app: &App, ui: &mut Ui, v: &mut Nueva) -> bool {
    ui.add_space(4.0);
    comun::rotulo(ui, "chain");
    let otra = v.propia || !vista::destacada(v.cadena);
    let demas: Vec<(String, u64)> = opciones_de_cadena(app, Some(v.cadena)).into_iter().filter(|(_, c)| !vista::destacada(*c)).collect();
    let separacion = 6.0;
    let ancho = ((ui.available_width() - 2.0 * separacion) / 3.0).max(60.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = separacion;
        for (nombre, id) in vista::CADENAS_DESTACADAS {
            let logo = if id == 1 { comun::LogoCadena::Ethereum } else { comun::LogoCadena::Base };
            if comun::boton_cadena(ui, nombre, nombre, logo, !otra && v.cadena == id, ancho).clicked() {
                (v.cadena, v.propia) = (id, false);
            }
        }
        let texto = vista::rotulo_mas_cadenas(v.cadena, v.propia);
        if comun::boton_cadena(ui, vista::MAS_CADENAS, &texto, comun::LogoCadena::Mas, otra, ancho).clicked() && !otra {
            // Se abre con la primera de las demás elegida (o "custom…", si no hay otra).
            match demas.first() {
                Some((_, c)) => v.cadena = *c,
                None => v.propia = true,
            }
        }
    });
    if !otra && !v.propia {
        return false;
    }
    let mut opciones: Vec<(String, Option<u64>)> = demas.into_iter().map(|(t, c)| (t, Some(c))).collect();
    opciones.push(("custom…".into(), None));
    let mut valor = (!v.propia).then_some(v.cadena);
    ui.add_space(4.0);
    comun::elegir(ui, "otra-cadena", Some(vista::OTRA_CADENA), &opciones, &mut valor);
    match valor {
        Some(c) => (v.cadena, v.propia) = (c, false),
        None => v.propia = true,
    }
    if !v.propia {
        return false;
    }
    let r1 = comun::campo(ui, "chain id", None, &mut v.otra_id, "e.g. 10");
    let r2 = comun::campo(ui, "node", Some(" · its RPC URL, if this app has none for it"), &mut v.otra_url, "https://…");
    enter(&r1, ui) || enter(&r2, ui)
}

fn ventana_invitacion(app: &mut App, ui: &mut Ui, v: &mut Invitacion) {
    let Some(d) = v.datos.clone() else {
        titulo(ui, "invite");
        comun::texto(ui, "…", Tono::Tenue, tam::S);
        return;
    };
    let Some(texto) = d.invitacion.clone() else {
        comun::texto(ui, "Key changed. Ask for a new invite.", Tono::Ambar, tam::BASE);
        comun::botones(ui, |ui| {
            if comun::principal(ui, "close", true).clicked() {
                cerrar_desde_adentro(app);
            }
        });
        return;
    };
    titulo(ui, &format!("invite to {}", d.nombre));
    comun::caja_codigo(ui, &texto);
    comun::texto(ui, vista::aviso_de_invitacion(d.cambio), Tono::Ambar, tam::S);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        comun::rotulo(ui, "your wallet");
        comun::texto(ui, " · fund it with a little gas", Tono::Tenue, tam::S);
    });
    let wallet = cadena::checksum(&d.mi_wallet);
    comun::caja_codigo(ui, &wallet);
    vista_frase(app, ui, &mut v.frase, d.mi_wallet, d.tiene_frase);
    let codigo = d.nodo.as_ref().map(|(c, url)| nodo::codigo(*c, url));
    let archivo = (nombre_de_archivo(&d.nombre), texto_de_archivo(&texto, d.nodo.as_ref().map(|n| (n.0, n.1.as_str()))));
    let hecho = v.hecho;
    let rotulo = |que: u8, t: &'static str| if hecho == que { "✓ copied" } else { t };
    ui.add_space(4.0);
    ui.with_layout(Layout::right_to_left(Align::Min).with_main_wrap(true), |ui| {
        if comun::principal(ui, "done", true).clicked() {
            cerrar_desde_adentro(app);
        }
        if let Some(c) = &codigo
            && comun::boton(ui, rotulo(4, "copy node")).clicked()
        {
            ui.ctx().copy_text(c.clone());
            v.hecho = 4;
        }
        if comun::boton(ui, rotulo(3, "copy wallet")).clicked() {
            ui.ctx().copy_text(wallet.clone());
            v.hecho = 3;
        }
        if comun::boton(ui, rotulo(1, "copy invite")).clicked() {
            ui.ctx().copy_text(texto.clone());
            v.hecho = 1;
        }
        if comun::HAY_ARCHIVOS
            && comun::boton(ui, if hecho == 6 { "✓ saved" } else { "save file" }).clicked()
            && let Some(ruta) = app.elector.guardar(&archivo.0, Filtro::Invitacion)
        {
            match archivos::guardar_secreto(&ruta, &archivo.1) {
                Ok(()) => v.hecho = 6,
                Err(e) => app.avisar(&e, true),
            }
        }
    });
}

/// Lo que dice la invitación pegada: la sala que ya tenés, o la cadena de una nueva.
fn estado_de_invitacion(app: &App, t: &str) -> String {
    if t.trim().is_empty() {
        return String::new();
    }
    match modelo::leer_invitacion(t) {
        Ok(r) => {
            let mia = app.foto.conocidas.iter().find(|c| c.0 == r.id_sala).map(|c| c.1.clone());
            let cadena = r.tramos.last().map(|t| nombre_medio(t.lugar.chain_id)).unwrap_or_default();
            format!("✓ {}", mia.unwrap_or(cadena))
        }
        Err(e) => e,
    }
}

fn ventana_unirse(app: &mut App, ui: &mut Ui, v: &mut Unirse) {
    titulo(ui, "join a room");
    let l = comun::rotulo(ui, "invite or link");
    let r = comun::entrada(ui, &mut v.invitacion, "PHUNES:…", true).labelled_by(l.id);
    // En el teléfono, oculta pero con el portapapeles del teclado (una invitación se pega).
    #[cfg(target_os = "android")]
    crate::android::se_pega(ui.ctx(), r.id);
    if std::mem::take(&mut v.enfocar) {
        r.request_focus();
    }
    if r.changed() {
        v.error = None;
    }
    let mut ir = enter(&r, ui);
    let mut elegir = false;
    ui.horizontal(|ui| {
        elegir = comun::HAY_ARCHIVOS && comun::chico(ui, "choose file").on_hover_text("a .phunes file (or drop it here)").clicked();
        let estado = estado_de_invitacion(app, &v.invitacion);
        match estado.strip_prefix("✓ ") {
            Some(resto) => {
                ui.spacing_mut().item_spacing.x = 4.0;
                let p = comun::paleta(ui);
                comun::icono(ui, comun::Icono::Visto, tam::S, p.tenue);
                let r = comun::texto(ui, resto, Tono::Tenue, tam::S);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &estado));
            }
            None => {
                comun::texto(ui, estado, Tono::Tenue, tam::S);
            }
        }
    });
    let r = comun::campo(ui, "room name", solo_vos(), &mut v.nombre, "empty = its address");
    ir |= enter(&r, ui);
    campo_wallet(app, ui, &mut v.wallet, &mut v.nombre_wallet);
    if v.pide_nodo {
        let r = comun::campo(ui, "node", None, &mut v.nodo, "https://… or PHUNES-NODE:…");
        ir |= enter(&r, ui);
    }
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        let t = if v.esperando.is_some() { "joining…" } else { "join" };
        ir |= comun::principal(ui, t, v.esperando.is_none()).clicked();
        if comun::boton(ui, "cancel").clicked() {
            cerrar_desde_adentro(app);
        }
    });
    if elegir && let Some(ruta) = app.elector.abrir(Filtro::Invitacion) {
        // `cargar_invitacion` trabaja sobre la ventana abierta: se la devuelve un momento.
        let actual = std::mem::replace(v, vacia_unirse());
        app.modal = Some(Modal::Unirse(actual));
        cargar_invitacion(app, Some(&ruta), None);
        if let Some(Modal::Unirse(x)) = app.modal.take() {
            *v = x;
        }
    }
    if ir && v.esperando.is_none() {
        v.error = None;
        match eleccion_de(&v.wallet, &v.nombre_wallet) {
            Ok(wallet) => {
                let orden = Orden::Unir { invitacion: v.invitacion.clone(), nombre: v.nombre.clone(), wallet, nodo: v.nodo.clone() };
                v.esperando = Some(app.pedir(orden, EsperaApp::Ventana(Espera::Unir)));
            }
            Err(e) => v.error = Some(e),
        }
    }
}

fn vacia_unirse() -> Unirse {
    Unirse {
        invitacion: Zeroizing::new(String::new()),
        nombre: String::new(),
        wallet: String::new(),
        nombre_wallet: String::new(),
        nodo: String::new(),
        pide_nodo: false,
        error: None,
        esperando: None,
        enfocar: false,
    }
}

/// La frase semilla de una wallet tuya: oculta hasta que la pedís.
fn vista_frase(app: &mut App, ui: &mut Ui, f: &mut Frase, wallet: [u8; 20], tiene: bool) {
    ui.add_space(4.0);
    if !tiene {
        comun::texto(ui, vista::SIN_FRASE, Tono::Tenue, tam::S);
        return;
    }
    match (&f.texto, f.ver) {
        (Some(t), true) => {
            let t = t.clone();
            if palabras(app, ui, &t) {
                f.ver = false;
                f.texto = None;
            }
        }
        _ => {
            if comun::boton(ui, "show seed phrase").on_hover_text("imports this wallet into Rabby or MetaMask").clicked() {
                f.ver = true;
                app.pedir(Orden::Frase { wallet }, EsperaApp::Ventana(Espera::Frase { wallet }));
            }
        }
    }
}

/// Las palabras de una frase semilla, con su advertencia. Devuelve si se tocó `hide`.
fn palabras(app: &mut App, ui: &mut Ui, frase: &str) -> bool {
    let p = comun::paleta(ui);
    comun::texto(ui, "⚠ These words give full control of this wallet.", Tono::Ambar, tam::S);
    egui::Frame::new().fill(p.elevado).stroke(egui::Stroke::new(1.0, p.aviso)).corner_radius(p.radio_chico()).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("palabras").num_columns(3).spacing([24.0, 4.0]).show(ui, |ui| {
            for (i, palabra) in frase.split(' ').enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(format!("{:>2}.", i + 1)).color(p.tenue).size(tam::S));
                    ui.label(RichText::new(palabra).size(tam::BASE));
                });
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
    });
    let mut ocultar = false;
    comun::botones(ui, |ui| {
        ocultar = comun::boton(ui, "hide").clicked();
        if comun::boton(ui, "copy").clicked() {
            app.copiar(ui.ctx(), frase.to_string(), "seed phrase copied");
        }
    });
    ocultar
}

fn pedir_releer(app: &mut App, v: &mut Sala) {
    match vista::bloque_opcional(&v.desde) {
        Ok(desde) => {
            app.pedir(Orden::Releer { sala: v.id, desde }, EsperaApp::Ventana(Espera::Releer));
        }
        Err(e) => v.error = Some(e),
    }
}

/// Un botón de dos toques: el primero lo arma (y desarma al que estuviera), el segundo devuelve `true`.
fn dos_toques(m: &mut Mando, cual: Armado) -> bool {
    if m.armado == cual {
        m.armado = Armado::Nada;
        return true;
    }
    m.armado = cual;
    m.error = None;
    false
}

fn ventana_sala(app: &mut App, ui: &mut Ui, v: &mut Sala) {
    let Some(d) = app.foto.detalle.clone().filter(|d| d.id == v.id) else {
        if app.foto.salas.iter().any(|s| s.id == v.id) {
            titulo(ui, "room");
            comun::texto(ui, "…", Tono::Tenue, tam::S);
        } else {
            comun::texto(ui, "room is gone", Tono::Tenue, tam::BASE);
            comun::botones(ui, |ui| {
                if comun::principal(ui, "close", true).clicked() {
                    cerrar_desde_adentro(app);
                }
            });
        }
        return;
    };
    if !std::mem::replace(&mut v.lista, true) {
        let cadena = d.lugar.map(|l| l.chain_id).unwrap_or_default();
        v.retiro = cadena;
        v.mando.cadena = cadena.to_string();
        v.mando.direccion = d.dirs.iter().find(|x| x.0 == cadena).map(|x| x.1.clone()).unwrap_or_default();
    }
    let p = comun::paleta(ui);
    titulo(ui, "room");
    let mia = cadena::checksum(&d.mi_wallet);
    egui::Grid::new("dl-sala").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
        let fila = |ui: &mut Ui, t: &str, v: String| {
            ui.label(RichText::new(t).color(p.apagado).size(tam::S));
            ui.add(egui::Label::new(RichText::new(v).size(tam::S)).wrap());
            ui.end_row();
        };
        fila(ui, "chain", d.lugar.map(|l| vista::rotulo_cadena(l.chain_id)).unwrap_or_default());
        fila(ui, "room", d.lugar.map(|l| cadena::checksum(&l.direccion)).unwrap_or_default());
        if let Some((quien, otro, llave)) = &d.directo {
            fila(ui, "1:1 with", format!("{quien} · {}", cadena::checksum(otro)));
            fila(ui, "key", vista::rotulo_de_llave(*llave).into());
        }
        ui.label(RichText::new("wallet").color(p.apagado).size(tam::S));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            comun::negrita(ui, &d.mi_nombre, tam::S, p.texto);
            ui.label(RichText::new(format!("· {mia}")).size(tam::S));
            if comun::chico(ui, "copy").clicked() {
                app.copiar(ui.ctx(), mia.clone(), "wallet copied");
            }
        });
        ui.end_row();
        fila(ui, "balance", d.saldo.map(cadena::eth).unwrap_or_else(|| "…".into()));
        fila(ui, "synced to", format!("block {}", d.escaneado_hasta));
    });
    vista_frase(app, ui, &mut v.frase, d.mi_wallet, d.tiene_frase);
    subtitulo(ui, "people", None);
    let libre = d.cambio.is_none();
    for persona in &d.personas {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("•").color(p.tenue).size(tam::S));
            comun::negrita(ui, &persona.quien, tam::S, p.texto);
            ui.label(RichText::new(cadena::checksum(&persona.wallet)).color(p.apagado).size(tam::S));
            // En un canal no hay clave nueva: ni "sin llave" ni "remove".
            if d.admin && !d.canal && !persona.con_llave {
                comun::texto(ui, vista::SIN_LLAVE, Tono::Tenue, tam::S);
            }
            if persona.wallet != d.mi_wallet && comun::chico(ui, "name").clicked() {
                abrir_contacto(app, persona.wallet);
            }
            if d.admin && !d.canal && libre && persona.wallet != d.mi_wallet {
                let t = if v.mando.armado == Armado::Quitar(persona.wallet) { persona.quedan.clone() } else { "remove".into() };
                let r = boton_de_fila(ui, &t, !d.restaurando);
                let r = if d.restaurando { r.on_disabled_hover_text(SINCRONIZANDO) } else { r };
                if r.clicked() && dos_toques(&mut v.mando, Armado::Quitar(persona.wallet)) {
                    app.pedir(Orden::Clave { sala: v.id, sin: Some(persona.wallet) }, EsperaApp::Ventana(Espera::Cambio));
                }
            }
        });
    }
    if d.canal {
        vista_autores(app, ui, v, &d);
    }
    if d.admin {
        match &d.cambio {
            Some(c) => vista_cambio(app, ui, v, c),
            None => vista_mando(app, ui, v, &d),
        }
        comun::error(ui, &v.mando.error);
    } else {
        ui.add_space(6.0);
        let t = match (&d.directo, d.canal) {
            (Some(_), _) => vista::DIRECTO_FIJO,
            (None, true) => SOLO_QUIEN_CREO_CANAL,
            (None, false) => "Only the creator can move it or change the key.",
        };
        comun::texto(ui, t, Tono::Tenue, tam::S);
    }
    if d.cadenas.len() > 1 {
        let opciones: Vec<(String, u64)> = d.cadenas.iter().map(|c| (vista::rotulo_cadena(*c), *c)).collect();
        ui.add_space(6.0);
        comun::elegir(ui, "retiro", Some("withdraw from"), &opciones, &mut v.retiro);
    }
    ui.add_space(6.0);
    if comun::campo(ui, "withdraw to", Some(" · a little stays for the fee"), &mut v.destino, "0x…").changed() {
        v.retirar_armado = false;
    }
    comun::botones(ui, |ui| {
        let t = match (v.esperando.is_some(), v.retirar_armado) {
            (true, _) => "withdrawing…",
            (false, true) => "sure? sends the whole balance",
            (false, false) => "withdraw all",
        };
        if comun::boton_de(ui, t, Clase::Comun, false, v.esperando.is_none()).clicked() {
            if !v.retirar_armado {
                v.retirar_armado = true;
            } else {
                v.retirar_armado = false;
                v.error = None;
                v.esperando = Some(app.pedir(Orden::Retirar { sala: v.id, cadena: v.retiro, destino: v.destino.clone() }, EsperaApp::Ventana(Espera::Retirar)));
            }
        }
    });
    let r = comun::campo(ui, "room name", solo_vos(), &mut v.nombre, "");
    let mut guardar = enter(&r, ui);
    comun::botones(ui, |ui| guardar |= comun::boton(ui, "save").clicked());
    if guardar {
        app.pedir(Orden::Renombrar { sala: v.id, nombre: v.nombre.clone() }, EsperaApp::Ventana(Espera::Renombrar));
    }
    let r = comun::campo(ui, "rescan from block", None, &mut v.desde, "empty = everything");
    let mut releer = enter(&r, ui);
    comun::botones(ui, |ui| releer |= comun::boton(ui, "rescan").clicked());
    if releer {
        pedir_releer(app, v);
    }
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        if comun::principal(ui, "close", true).clicked() {
            cerrar_desde_adentro(app);
        }
        let t = match v.borrar {
            0 => "delete room",
            1 if d.admin && d.canal => "sure? nobody else can move it or change its authors",
            1 if d.admin => "sure? nobody else can move it or change its key",
            // Un canal no lleva aviso de salida, ni una charla de a dos que todavía no puede escribir.
            1 if d.canal || d.directo.as_ref().is_some_and(|x| x.2 == vista::LlaveDirecto::Espera) => "sure? deletes it here",
            1 if d.directo.is_some() => "sure? this tells them and deletes it here",
            1 => "sure? this tells the room and deletes it here",
            2 => "leaving…",
            _ => "delete anyway",
        };
        if comun::boton_de(ui, t, Clase::Peligro, false, v.borrar != 2).clicked() {
            match v.borrar {
                0 => v.borrar = 1,
                1 => {
                    v.borrar = 2;
                    v.error = None;
                    app.saliendo.push(v.id);
                    app.pedir(Orden::Salir { sala: v.id }, EsperaApp::Ventana(Espera::Salir { sala: v.id }));
                }
                3 => {
                    app.pedir(Orden::Borrar { sala: v.id }, EsperaApp::Ventana(Espera::Borrar { sala: v.id }));
                }
                _ => {}
            }
        }
    });
}

/// Lo que dice la ventana de un canal a quien no lo creó.
const SOLO_QUIEN_CREO_CANAL: &str = "Only the creator can move it or change its authors.";

/// Un botón chico de una fila de la lista (`remove`, "sure? keeps 2 of 3"): en un renglón; si no entra
/// al lado de lo demás, pasa entero al renglón siguiente.
fn boton_de_fila(ui: &mut Ui, t: &str, habilitado: bool) -> egui::Response {
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        comun::boton_de(ui, t, Clase::Comun, true, habilitado)
    })
    .inner
}

/// Canal: quiénes escriben. Quien lo creó saca (dos toques) y suma (por dirección) autores.
fn vista_autores(app: &mut App, ui: &mut Ui, v: &mut Sala, d: &DetalleSala) {
    let p = comun::paleta(ui);
    subtitulo(ui, "authors", Some(" · only they can write"));
    let libre = d.admin && d.cambio.is_none() && !d.restaurando;
    for (quien, wallet) in &d.autores {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("•").color(p.tenue).size(tam::S));
            comun::negrita(ui, quien, tam::S, p.texto);
            ui.label(RichText::new(cadena::checksum(wallet)).color(p.apagado).size(tam::S));
            // El último autor no se saca: un canal tiene al menos uno.
            if libre && d.autores.len() > 1 {
                let armado = v.mando.armado == Armado::QuitarAutor(*wallet);
                let t = if armado { "sure? they can't write" } else { "remove" };
                if boton_de_fila(ui, t, true).clicked() && dos_toques(&mut v.mando, Armado::QuitarAutor(*wallet)) {
                    let quedan: Vec<[u8; 20]> = d.autores.iter().map(|a| a.1).filter(|a| a != wallet).collect();
                    app.pedir(Orden::Autores { sala: v.id, autores: quedan }, EsperaApp::Ventana(Espera::Autores));
                }
            }
        });
    }
    if !libre {
        return;
    }
    let r = comun::campo(ui, "add author", Some(" · their wallet address"), &mut v.mando.autor, "0x…");
    let mut sumar = enter(&r, ui);
    comun::botones(ui, |ui| sumar |= comun::boton(ui, "add").clicked());
    if sumar {
        match cadena::parsear_dir(v.mando.autor.trim()) {
            Ok(nuevo) => {
                v.mando.error = None;
                let autores: Vec<[u8; 20]> = d.autores.iter().map(|a| a.1).chain(std::iter::once(nuevo)).collect();
                app.pedir(Orden::Autores { sala: v.id, autores }, EsperaApp::Ventana(Espera::Autores));
            }
            Err(_) => v.mando.error = Some("invalid address".into()),
        }
    }
}

/// Con un cambio pendiente: su línea, `retry`, para una mudanza `move anyway`, y `cancel`.
fn vista_cambio(app: &mut App, ui: &mut Ui, v: &mut Sala, c: &phunes_cliente::motor::Cambio) {
    if !matches!(v.mando.armado, Armado::Nada | Armado::MudarIgual) {
        v.mando.armado = Armado::Nada;
    }
    let (texto, fallo) = vista::linea_de_cambio(c);
    ui.add_space(8.0);
    comun::texto(ui, texto, if fallo { Tono::Rojo } else { Tono::Ambar }, tam::BASE);
    comun::botones(ui, |ui| {
        if c.puede_reintentar && comun::principal(ui, "retry", true).clicked() {
            app.pedir(Orden::ReintentarCambio { sala: v.id }, EsperaApp::Ventana(Espera::Cambio));
        }
        if c.puede_mudar_igual {
            let t = if v.mando.armado == Armado::MudarIgual { "sure? everyone needs the new invite" } else { "move anyway" };
            if comun::boton(ui, t).clicked() && dos_toques(&mut v.mando, Armado::MudarIgual) {
                app.pedir(Orden::MudarIgual { sala: v.id }, EsperaApp::Ventana(Espera::MudarIgual { sala: v.id }));
            }
        }
        if c.puede_cancelar && comun::boton(ui, "cancel").clicked() {
            app.pedir(Orden::CancelarCambio { sala: v.id }, EsperaApp::Ventana(Espera::Cambio));
        }
    });
}

/// Lo que puede hacer quien creó la sala sin un cambio pendiente: clave nueva (no en un canal) y mudarla.
fn vista_mando(app: &mut App, ui: &mut Ui, v: &mut Sala, d: &DetalleSala) {
    let m = &mut v.mando;
    if matches!(m.armado, Armado::Clave | Armado::Quitar(_)) {
        ui.add_space(4.0);
        comun::texto(ui, "Whoever never wrote here is left out and needs a new invite.", Tono::Tenue, tam::S);
    }
    if d.canal {
        // Los lectores nunca mandaron su llave: una clave nueva no les llegaría a ninguno.
        ui.add_space(4.0);
        comun::texto(ui, "A channel has no new key: to cut readers off, make a new channel.", Tono::Tenue, tam::S);
    } else {
        comun::botones(ui, |ui| {
            let t = match (d.restaurando, m.armado) {
                (true, _) => SINCRONIZANDO.to_string(),
                (false, Armado::Clave) => d.quedan_todos.clone(),
                _ => "new key".into(),
            };
            if comun::boton_de(ui, &t, Clase::Comun, false, !d.restaurando).clicked() && dos_toques(m, Armado::Clave) {
                app.pedir(Orden::Clave { sala: v.id, sin: None }, EsperaApp::Ventana(Espera::Cambio));
            }
        });
    }
    subtitulo(ui, "move", None);
    let antes = (m.cadena.clone(), m.otra_id.clone());
    let mut opciones: Vec<(String, String)> = opciones_de_cadena(app, m.cadena.parse().ok()).into_iter().map(|(t, c)| (t, c.to_string())).collect();
    opciones.push(("other…".into(), OTRA.into()));
    comun::elegir(ui, "mudanza", Some("chain"), &opciones, &mut m.cadena);
    if m.cadena == OTRA {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut m.otra_id).hint_text("chain id").desired_width(110.0).margin(comun::margen_campo()));
            ui.add(egui::TextEdit::singleline(&mut m.otra_url).hint_text("node https://…").desired_width(f32::INFINITY).margin(comun::margen_campo()));
        });
    }
    if (m.cadena.clone(), m.otra_id.clone()) != antes {
        m.armado = Armado::Nada;
        if !m.editada {
            let c = vista::cadena_de_mudanza(&m.cadena, &m.otra_id);
            m.direccion = c.and_then(|c| d.dirs.iter().find(|x| x.0 == c).map(|x| x.1.clone())).unwrap_or_default();
            if let (Some(c), true) = (c, m.direccion.is_empty()) {
                app.pedir(Orden::DirSiguiente { sala: v.id, cadena: c }, EsperaApp::Ventana(Espera::DirSiguiente { sala: v.id }));
            }
        }
    }
    let extra = (!m.editada).then_some(" · new, made for this room");
    let r = comun::campo(ui, "address", extra, &mut m.direccion, "0x…");
    if r.changed() {
        m.editada = !m.direccion.trim().is_empty();
        m.armado = Armado::Nada;
    }
    comun::botones(ui, |ui| {
        let t = match (m.ocupado.is_some(), m.armado) {
            (true, _) => "checking…".to_string(),
            (false, Armado::Mudar) => format!("sure? move to {}", vista::cadena_de_mudanza(&m.cadena, &m.otra_id).map(nombre_medio).unwrap_or_default()),
            _ => "move".into(),
        };
        if comun::boton_de(ui, &t, Clase::Comun, false, m.ocupado.is_none()).clicked() {
            match vista::cadena_de_mudanza(&m.cadena, &m.otra_id) {
                None => m.error = Some(if m.cadena == OTRA { "chain id must be a number" } else { "pick a chain" }.into()),
                Some(c) if dos_toques(m, Armado::Mudar) => {
                    let nodo = (m.cadena == OTRA).then(|| m.otra_url.clone());
                    m.ocupado = Some(app.pedir(Orden::Mudar { sala: v.id, cadena: c, direccion: m.direccion.clone(), nodo }, EsperaApp::Ventana(Espera::Mudar)));
                }
                Some(_) => {}
            }
        }
    });
}

/// Una fila de los ajustes (`.fila-ajuste`): el rótulo a la izquierda (`izquierda`) y lo que se hace
/// con ella a la derecha (`f`, de derecha a izquierda).
fn fila_ajuste<R>(ui: &mut Ui, izquierda: &str, f: impl FnOnce(&mut Ui) -> R) -> (egui::Response, R) {
    let p = comun::paleta(ui);
    egui::Frame::new()
        .fill(p.elevado)
        .corner_radius(p.radio_medio())
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            comun::fila(ui, 26.0, |ui| {
                let r = f(ui);
                let l = ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(izquierda).sense(egui::Sense::click()))).inner;
                (l, r)
            })
        })
        .inner
}

/// El tema con ese nombre: uno de fábrica, uno importado o el que quedó elegido (`None` = `system`).
fn tema_por_nombre(app: &App, nombre: &str) -> Option<Tema> {
    if nombre == formato_tema::SISTEMA {
        return None;
    }
    tema::de_fabrica().into_iter().chain(app.foto.temas.iter().cloned()).chain(app.tema.elegido.clone()).find(|t| t.nombre == nombre)
}

fn ventana_ajustes(app: &mut App, ui: &mut Ui, v: &mut Ajustes) {
    let p = comun::paleta(ui);
    titulo(ui, "settings");
    let wallets = app.foto.wallets.len();
    let (l, numero) = fila_ajuste(ui, "wallets", |ui| ui.add(egui::Label::new(RichText::new(wallets.to_string()).color(p.apagado)).sense(egui::Sense::click())));
    if l.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || numero.clicked() {
        abrir_wallets(app);
        return;
    }
    // Los avisos: un toque prende o apaga (van en lo guardado: un respaldo los lleva).
    let a = app.foto.avisos.clone();
    let si = |b: bool| if b { "[on]" } else { "[off]" };
    // Sin avisos del sistema (Android, por ahora) queda solo el sonido (el del zumbido).
    let avisos = [("notifications", a.sistema, Ajuste::Sistema), ("message text in notifications", a.texto, Ajuste::Texto), ("notification sound", a.sonido, Ajuste::Sonido)];
    for (rotulo, prendido, ajuste) in avisos.into_iter().filter(|(_, _, ajuste)| comun::HAY_AVISOS || matches!(ajuste, Ajuste::Sonido)) {
        let (l, v) = fila_ajuste(ui, rotulo, |ui| ui.add(egui::Label::new(RichText::new(si(prendido)).color(p.apagado)).sense(egui::Sense::click())));
        if l.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || v.clicked() {
            app.mandar(Orden::Aviso(ajuste));
        }
    }
    let (l, manual) = fila_ajuste(ui, "help", |ui| ui.add(egui::Label::new(RichText::new("manual").color(p.apagado)).sense(egui::Sense::click())));
    if l.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || manual.clicked() {
        abrir_manual(app);
        return;
    }
    // El tema.
    let elegido = app.tema.nombre();
    let mut nombres: Vec<String> = std::iter::once(formato_tema::SISTEMA.to_string()).chain(tema::de_fabrica().into_iter().chain(app.foto.temas.iter().cloned()).map(|t| t.nombre)).collect();
    if !nombres.contains(&elegido) {
        nombres.push(elegido.clone());
    }
    let importado = !formato_tema::es_de_fabrica(&elegido);
    let mut nuevo = elegido.clone();
    let mut accion = 0u8;
    fila_ajuste(ui, "theme", |ui| {
        {
            if importado && comun::boton_de(ui, "delete", Clase::Peligro, true, true).clicked() {
                accion = 4;
            }
            if comun::chico(ui, if v.tema_hecho == 2 { "✓ copied" } else { "copy" }).clicked() {
                accion = 3;
            }
            if comun::HAY_ARCHIVOS && comun::chico(ui, if v.tema_hecho == 1 { "✓ saved" } else { "export" }).clicked() {
                accion = 2;
            }
            if comun::chico(ui, "import").clicked() {
                accion = 1;
            }
            let opciones: Vec<(String, String)> = nombres.iter().map(|n| (n.clone(), n.clone())).collect();
            ui.scope(|ui| {
                ui.set_max_width(140.0);
                comun::elegir(ui, "theme", None, &opciones, &mut nuevo);
            });
        }
    });
    if nuevo != elegido {
        let t = tema_por_nombre(app, &nuevo);
        let carpeta = app.carpeta().map(Path::to_path_buf);
        match app.tema.elegir(t, carpeta.as_deref()) {
            Ok(()) => v.tema_hecho = 0,
            Err(e) => v.error = Some(e),
        }
    }
    match accion {
        1 => return abrir_tema(app),
        2 | 3 => {
            v.tema_hecho = 0;
            let t = tema_por_nombre(app, &app.tema.nombre()).unwrap_or_else(|| app.tema.visto.clone());
            if accion == 3 {
                ui.ctx().copy_text(t.json());
                v.tema_hecho = 2;
            } else if let Some(ruta) = app.elector.guardar(&vista::nombre_de_tema(&t.nombre), Filtro::Tema) {
                match archivos::guardar(&ruta, t.json().as_bytes()) {
                    Ok(()) => v.tema_hecho = 1,
                    Err(e) => v.error = Some(e),
                }
            }
        }
        4 => {
            app.pedir(Orden::QuitarTema { nombre: elegido.clone() }, EsperaApp::Ventana(Espera::QuitarTema));
        }
        _ => {}
    }
    // El respaldo.
    let nada = !app.foto.hay_para_respaldar;
    let mut que = 0u8;
    fila_ajuste(ui, "backup", |ui| {
        {
            if comun::chico(ui, "import chats").clicked() {
                que = 3;
            }
            if comun::boton_de(ui, if v.respaldo == 2 { "✓ copied" } else { "copy" }, Clase::Comun, true, !nada).clicked() {
                que = 2;
            }
            if comun::HAY_ARCHIVOS && comun::boton_de(ui, if v.respaldo == 1 { "✓ saved" } else { "export chats" }, Clase::Comun, true, !nada).clicked() {
                que = 1;
            }
        }
    });
    comun::texto(ui, "keys only · opens with your password", Tono::Tenue, tam::S);
    match que {
        1 | 2 => {
            v.respaldo = 0;
            app.pedir(Orden::ExportarRespaldo, EsperaApp::Ventana(Espera::Exportar { que }));
        }
        3 => return abrir_importar(app, false),
        _ => {}
    }
    // Tus nodos.
    let de_fabrica = format!("built in: {}", MEDIOS.iter().map(|m| format!("{} {}", m.0, m.1)).collect::<Vec<_>>().join(", "));
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new("NODES").color(p.apagado).size(tam::S).extra_letter_spacing(0.5)).on_hover_text(&de_fabrica);
        ui.label(RichText::new(" · yours replace the built-in ones").color(p.tenue).size(tam::S));
    });
    for (id, url) in app.foto.nodos.clone() {
        fila_ajuste(ui, &format!("{id}  {url}"), |ui| {
            if comun::chico(ui, "remove").clicked() {
                app.pedir(Orden::QuitarNodo { cadena: id }, EsperaApp::Ventana(Espera::Nodo));
            }
            if comun::chico(ui, "copy").clicked() {
                app.copiar(ui.ctx(), nodo::codigo(id, &url), "node copied");
            }
        });
    }
    let mut agregar = false;
    ui.horizontal(|ui| {
        let r1 = ui.add(egui::TextEdit::singleline(&mut v.cadena).hint_text("chain id").desired_width(110.0).margin(comun::margen_campo()));
        if std::mem::take(&mut v.enfocar) {
            r1.request_focus();
        }
        let disponible = ui.available_width() - 64.0;
        let r2 = ui.add(egui::TextEdit::singleline(&mut v.url).hint_text("https://…").desired_width(disponible).margin(comun::margen_campo()));
        // Un código `PHUNES-NODE:` pegado en cualquiera de los dos campos llena los dos.
        for t in [v.cadena.clone(), v.url.clone()] {
            if let Some((c, u)) = nodo::leer_codigo(&t) {
                v.cadena = c.to_string();
                v.url = u;
            }
        }
        agregar = enter(&r1, ui) || enter(&r2, ui);
        agregar |= comun::boton_de(ui, "add", Clase::Comun, false, v.esperando.is_none()).clicked();
    });
    if agregar && v.esperando.is_none() {
        v.error = None;
        match v.cadena.trim().parse::<u64>() {
            Ok(c) => v.esperando = Some(app.pedir(Orden::PonerNodo { cadena: c, url: v.url.clone() }, EsperaApp::Ventana(Espera::PonerNodo))),
            Err(_) => v.error = Some("chain id must be a number".into()),
        }
    }
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        if comun::principal(ui, "close", true).clicked() {
            cerrar_desde_adentro(app);
        }
    });
}

fn ventana_tema(app: &mut App, ui: &mut Ui, v: &mut ImportarTema) {
    titulo(ui, "import theme");
    if comun::HAY_ARCHIVOS
        && comun::chico(ui, "choose file").clicked()
        && let Some(ruta) = app.elector.abrir(Filtro::Tema)
    {
        v.error = None;
        match archivos::leer_texto(&ruta, MAX_TEMA) {
            Ok(t) => v.texto = t,
            Err(e) => v.error = Some(if e == "file too large" { "theme too large".into() } else { e }),
        }
    }
    if comun::area(ui, None, &mut v.texto, if comun::HAY_ARCHIVOS { "or paste it" } else { "paste it" }, 6).changed() {
        v.error = None;
    }
    comun::error(ui, &v.error);
    let mut importar = false;
    comun::botones(ui, |ui| {
        importar = comun::principal(ui, "import", true).clicked();
        if comun::boton(ui, "cancel").clicked() {
            abrir_ajustes(app, None);
        }
    });
    if importar {
        app.pedir(Orden::ImportarTema { texto: v.texto.clone() }, EsperaApp::Ventana(Espera::ImportarTema));
    }
}

fn ventana_importar(app: &mut App, ui: &mut Ui, v: &mut Importar) {
    titulo(ui, if v.primera { "restore backup" } else { "import chats" });
    if comun::HAY_ARCHIVOS
        && comun::chico(ui, "choose file").clicked()
        && let Some(ruta) = app.elector.abrir(Filtro::Respaldo)
    {
        v.error = None;
        match archivos::leer_texto(&ruta, MAX_RESPALDO) {
            Ok(t) => v.texto = Zeroizing::new(t),
            Err(e) => {
                let e = if e == "file too large" { NO_ES_RESPALDO.to_string() } else { e };
                app.avisar(&e, true);
                v.error = Some(e);
            }
        }
    }
    if comun::area(ui, None, &mut v.texto, if comun::HAY_ARCHIVOS { "or paste it" } else { "paste it" }, 3).changed() {
        v.error = None;
    }
    let mut importar = false;
    if v.pide {
        let l = comun::rotulo(ui, "backup password");
        let r = comun::entrada(ui, &mut v.contrasena, "", true).labelled_by(l.id);
        if r.changed() {
            v.error = None;
        }
        importar |= enter(&r, ui);
    }
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        let t = if v.esperando.is_some() { "importing…" } else { "import" };
        importar |= comun::principal(ui, t, v.esperando.is_none()).clicked();
        if comun::boton(ui, "cancel").clicked() {
            cerrar_desde_adentro(app);
        }
    });
    if importar && v.esperando.is_none() {
        v.error = None;
        let texto = v.texto.clone();
        let orden = if v.primera {
            Orden::Restaurar { texto, contrasena: v.contrasena.clone() }
        } else {
            Orden::ImportarRespaldo { texto, contrasena: v.pide.then(|| v.contrasena.clone()) }
        };
        let espera = if v.primera { EsperaApp::Restaurar } else { EsperaApp::Ventana(Espera::Importar { primera: false }) };
        v.esperando = Some(app.pedir(orden, espera));
    }
}

fn ventana_wallets(app: &mut App, ui: &mut Ui, v: &mut Wallets) {
    let p = comun::paleta(ui);
    titulo(ui, "wallets");
    for w in app.foto.wallets.clone() {
        let direccion = w.direccion;
        egui::Frame::new().fill(p.elevado).stroke(egui::Stroke::new(1.0, p.borde)).corner_radius(p.radio_medio()).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let escrito = v.nombres.entry(direccion).or_insert_with(|| w.nombre.clone());
            let r = ui.add(
                egui::TextEdit::singleline(escrito)
                    .desired_width(f32::INFINITY)
                    .background_color(p.superficie)
                    .margin(egui::Margin::symmetric(8, 4))
                    .font(egui::FontId::proportional(tam::BASE)),
            );
            let r = r.on_hover_text("wallet name");
            if r.lost_focus() && *escrito != w.nombre {
                let nombre = escrito.clone();
                app.pedir(Orden::NombrarWallet { wallet: direccion, nombre }, EsperaApp::Ventana(Espera::NombrarWallet { wallet: direccion }));
            }
            let completa = cadena::checksum(&direccion);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&completa).color(p.apagado).size(tam::S));
                if comun::chico(ui, "copy").clicked() {
                    app.copiar(ui.ctx(), completa.clone(), "wallet copied");
                }
            });
            ui.horizontal_wrapped(|ui| {
                if w.con_frase {
                    if comun::chico(ui, "seed").clicked() {
                        alternar(v, direccion, Panel::Frase);
                        if v.panel == Some((direccion, Panel::Frase)) && !v.frases.contains_key(&direccion) {
                            app.pedir(Orden::Frase { wallet: direccion }, EsperaApp::Ventana(Espera::Frase { wallet: direccion }));
                        }
                    }
                } else {
                    comun::texto(ui, vista::SIN_FRASE, Tono::Tenue, tam::S);
                }
                if comun::chico(ui, "withdraw").clicked() {
                    alternar(v, direccion, Panel::Retiro);
                }
                match w.salas {
                    0 => {
                        let t = if v.armado == Some((direccion, Panel::Borrar)) { "sure? keep the seed" } else { "delete" };
                        if comun::boton_de(ui, t, Clase::Peligro, true, true).clicked() && dos_toques_wallet(v, direccion, Panel::Borrar) {
                            app.pedir(Orden::QuitarWallet { wallet: direccion }, EsperaApp::Ventana(Espera::QuitarWallet));
                        }
                    }
                    n => {
                        comun::texto(ui, vista::tantas(n, "room", "rooms"), Tono::Tenue, tam::S);
                    }
                }
            });
            if v.panel == Some((direccion, Panel::Frase))
                && let Some(f) = v.frases.get(&direccion).cloned()
                && palabras(app, ui, &f)
            {
                v.panel = None;
            }
            if v.panel == Some((direccion, Panel::Retiro)) {
                let opciones = opciones_de_cadena(app, Some(v.cadena));
                let antes = v.cadena;
                comun::elegir(ui, "retiro-wallet", Some("withdraw from"), &opciones, &mut v.cadena);
                if v.cadena != antes {
                    v.armado = None;
                }
                if comun::campo(ui, "withdraw to", None, &mut v.destino, "0x…").changed() {
                    v.armado = None;
                }
                comun::botones(ui, |ui| {
                    let t = match (v.esperando.is_some(), v.armado == Some((direccion, Panel::Retiro))) {
                        (true, _) => "withdrawing…",
                        (false, true) => "sure? sends the whole balance",
                        (false, false) => "withdraw all",
                    };
                    if comun::boton_de(ui, t, Clase::Comun, false, v.esperando.is_none()).clicked() && dos_toques_wallet(v, direccion, Panel::Retiro) {
                        v.esperando = Some(app.pedir(Orden::RetirarDe { wallet: direccion, cadena: v.cadena, destino: v.destino.clone() }, EsperaApp::Ventana(Espera::RetirarDe)));
                    }
                });
            }
        });
        ui.add_space(4.0);
    }
    if v.importando {
        let l = comun::rotulo(ui, "seed phrase or private key");
        comun::entrada(ui, &mut v.secreto, "twelve words… or 0x… (64 hex)", true).labelled_by(l.id);
        comun::texto(ui, "Kept on this device: don't use a wallet with funds.", Tono::Ambar, tam::S);
        comun::campo(ui, "wallet name", None, &mut v.nombre, "");
        comun::botones(ui, |ui| {
            if comun::principal(ui, "add", true).clicked() {
                if v.secreto.trim().is_empty() {
                    v.error = Some("paste a seed phrase or a private key (64 hex)".into());
                } else {
                    app.pedir(Orden::SumarWallet { texto: v.secreto.clone(), nombre: v.nombre.clone() }, EsperaApp::Ventana(Espera::ImportarWallet));
                }
            }
            if comun::boton(ui, "cancel").clicked() {
                v.secreto.zeroize();
                v.importando = false;
                v.error = None;
            }
        });
    } else {
        comun::botones(ui, |ui| {
            if comun::boton(ui, "new").clicked() {
                app.pedir(Orden::SumarWallet { texto: Zeroizing::new(String::new()), nombre: String::new() }, EsperaApp::Ventana(Espera::NuevaWallet));
            }
            if comun::boton(ui, "import").clicked() {
                v.importando = true;
                v.error = None;
            }
        });
    }
    comun::error(ui, &v.error);
    comun::botones(ui, |ui| {
        if comun::principal(ui, "close", true).clicked() {
            cerrar_desde_adentro(app);
        }
    });
}

/// Abre (o cierra) lo de una fila; lo de las demás se cierra, y nada queda armado.
fn alternar(v: &mut Wallets, w: [u8; 20], que: Panel) {
    v.panel = if v.panel == Some((w, que)) { None } else { Some((w, que)) };
    v.armado = None;
    v.error = None;
}

fn dos_toques_wallet(v: &mut Wallets, w: [u8; 20], que: Panel) -> bool {
    if v.armado == Some((w, que)) {
        v.armado = None;
        return true;
    }
    v.armado = Some((w, que));
    v.error = None;
    false
}

fn ventana_contacto(app: &mut App, ctx: &egui::Context) {
    let p = app.tema.paleta;
    let Some(mut c) = app.contacto.take() else { return };
    let marco = egui::Frame::new()
        .fill(p.superficie)
        .stroke(egui::Stroke::new(1.0, p.borde))
        .corner_radius(p.radio_grande())
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 });
    let mut guardar = false;
    let mut cancelar = false;
    let r = egui::Modal::new(egui::Id::new("contacto")).frame(marco).backdrop_color(tema::con_opacidad(p.velo, 0.5)).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - comun::COSTADOS).min(440.0));
        let completa = cadena::checksum(&c.wallet);
        if comun::caja_codigo(ui, &completa).on_hover_text("copy").clicked() {
            app.copiar(ctx, completa.clone(), "address copied");
        }
        ui.add_space(8.0);
        let l = ui.label(RichText::new("name").color(p.apagado).size(tam::S));
        let r = comun::entrada(ui, &mut c.nombre, "name", false).labelled_by(l.id);
        if std::mem::take(&mut c.enfocar) {
            r.request_focus();
        }
        if r.changed() {
            c.error = None;
        }
        guardar = enter(&r, ui);
        comun::error(ui, &c.error);
        comun::botones(ui, |ui| {
            guardar |= comun::principal(ui, "save", true).clicked();
            cancelar = comun::boton(ui, "cancel").clicked();
        });
    });
    if cancelar || r.should_close() {
        return;
    }
    if guardar {
        app.pedir(Orden::Agendar { wallet: c.wallet, nombre: c.nombre.clone() }, EsperaApp::Ventana(Espera::Agendar));
    }
    app.contacto = Some(c);
}

// ───────────── respuestas ─────────────

/// El error de algo que pidió una ventana: en ella si sigue abierta; si no, como aviso.
fn decir(app: &mut App, sigue: bool, e: String, f: impl FnOnce(&mut Modal, String)) {
    match app.modal.as_mut() {
        Some(m) if sigue => f(m, e),
        _ => app.avisar(&e, true),
    }
}

fn poner_error(m: &mut Modal, e: String) {
    match m {
        Modal::Nueva(x) => x.error = Some(e),
        Modal::Unirse(x) => x.error = Some(e),
        Modal::Sala(x) => x.error = Some(e),
        Modal::Ajustes(x) => x.error = Some(e),
        Modal::Importar(x) => x.error = Some(e),
        Modal::Wallets(x) => x.error = Some(e),
        Modal::Tema(x) => x.error = Some(e),
        Modal::Invitacion(_) | Modal::Manual(_) => {}
    }
}

pub(crate) fn respuesta(app: &mut App, ctx: &egui::Context, pedido: Pedido, espera: Espera, r: Result<Valor, String>) {
    // ¿Sigue abierta la ventana que lo pidió? Lo que termina tarde no cierra ni pisa otra ventana.
    let sigue = app.modal.as_ref().and_then(Modal::esperando) == Some(pedido);
    if sigue
        && let Some(m) = app.modal.as_mut()
    {
        match m {
            Modal::Nueva(x) => x.esperando = None,
            Modal::Unirse(x) => x.esperando = None,
            Modal::Sala(x) => x.esperando = None,
            Modal::Ajustes(x) => x.esperando = None,
            Modal::Importar(x) => x.esperando = None,
            Modal::Wallets(x) => x.esperando = None,
            _ => {}
        }
    }
    match espera {
        Espera::Crear => match r {
            Ok(Valor::Id(id)) if sigue => abrir_invitacion(app, id),
            Ok(_) => app.avisar("room created", false),
            Err(e) => decir(app, sigue, e, poner_error),
        },
        Espera::CrearDirecto => match r {
            Ok(_) => {
                if sigue {
                    cerrar(app);
                }
                app.avisar("1:1 chat created", false);
            }
            Err(e) => decir(app, sigue, e, poner_error),
        },
        Espera::Unir => match r {
            Ok(Valor::Unido(Unido::FaltaNodo(c))) => {
                if let Some(Modal::Unirse(u)) = app.modal.as_mut().filter(|_| sigue) {
                    u.pide_nodo = true;
                }
                decir(app, sigue, format!("no node for chain {c}: paste its URL"), poner_error);
            }
            Ok(Valor::Unido(u)) => {
                if sigue {
                    cerrar(app);
                }
                if let Some(t) = App::texto_de_union(&u) {
                    app.avisar(t, false);
                }
            }
            Ok(_) => {}
            Err(e) => decir(app, sigue, e, poner_error),
        },
        Espera::Renombrar => match r {
            Ok(_) => {
                if matches!(app.modal, Some(Modal::Sala(_))) {
                    cerrar(app);
                }
            }
            Err(e) => decir(app, matches!(app.modal, Some(Modal::Sala(_))), e, poner_error),
        },
        Espera::Releer => match r {
            Ok(_) => {
                if matches!(app.modal, Some(Modal::Sala(_))) {
                    cerrar(app);
                }
            }
            Err(e) => decir(app, matches!(app.modal, Some(Modal::Sala(_))), e, poner_error),
        },
        Espera::Salir { sala } => {
            app.saliendo.retain(|s| *s != sala);
            match r {
                // El aviso no salió y la sala sigue: "delete anyway".
                Err(e) if app.foto.salas.iter().any(|s| s.id == sala) => {
                    let texto = format!("leave notice not sent: {e}");
                    match app.modal.as_mut() {
                        Some(Modal::Sala(s)) if s.id == sala => {
                            s.error = Some(texto);
                            s.borrar = 3;
                        }
                        _ => app.avisar(&texto, true),
                    }
                }
                r => borrada(app, sala, r),
            }
        }
        Espera::Borrar { sala } => borrada(app, sala, r),
        Espera::Retirar | Espera::RetirarDe => match r {
            Ok(Valor::Retiro(hash, valor)) => {
                app.avisar(&vista::texto_de_retiro(&hash, valor), false);
                match app.modal.as_mut() {
                    Some(Modal::Sala(_)) if sigue => cerrar(app),
                    Some(Modal::Wallets(w)) if sigue => {
                        w.panel = None;
                        w.destino.clear();
                    }
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(e) => decir(app, sigue, e, poner_error),
        },
        Espera::Mudar => {
            if let Some(Modal::Sala(s)) = app.modal.as_mut()
                && s.mando.ocupado == Some(pedido)
            {
                s.mando.ocupado = None;
                match r {
                    Ok(_) => s.mando.editada = false,
                    Err(e) => s.mando.error = Some(e),
                }
            } else if let Err(e) = r {
                app.avisar(&e, true);
            }
        }
        Espera::Cambio => {
            if let Err(e) = r {
                match app.modal.as_mut() {
                    Some(Modal::Sala(s)) => s.mando.error = Some(e),
                    _ => app.avisar(&e, true),
                }
            }
        }
        Espera::Autores => match (r, app.modal.as_mut()) {
            (Ok(_), Some(Modal::Sala(s))) => s.mando.autor.clear(),
            (Ok(_), _) => {}
            (Err(e), Some(Modal::Sala(s))) => s.mando.error = Some(e),
            (Err(e), _) => app.avisar(&e, true),
        },
        Espera::MudarIgual { sala } => match r {
            // La sala ya está en el tramo nuevo: lo que sigue es dar la invitación nueva.
            Ok(_) => abrir_invitacion(app, sala),
            Err(e) => match app.modal.as_mut() {
                Some(Modal::Sala(s)) => s.mando.error = Some(e),
                _ => app.avisar(&e, true),
            },
        },
        Espera::Invitacion { sala } => match (r, app.modal.as_mut()) {
            (Ok(Valor::Invitacion(d)), Some(Modal::Invitacion(i))) if i.id == sala => i.datos = Some(d),
            (Err(e), Some(Modal::Invitacion(i))) if i.id == sala => {
                cerrar(app);
                app.avisar(&e, true);
            }
            _ => {}
        },
        Espera::DirSiguiente { sala } => {
            if let (Ok(Valor::Texto(dir)), Some(Modal::Sala(s))) = (r, app.modal.as_mut())
                && s.id == sala
                && !s.mando.editada
            {
                s.mando.direccion = dir;
            }
        }
        Espera::Frase { wallet } => match (r, app.modal.as_mut()) {
            (Ok(Valor::Secreto(f)), Some(Modal::Wallets(w))) => {
                w.frases.insert(wallet, f);
            }
            (Ok(Valor::Secreto(f)), Some(Modal::Sala(s))) => s.frase.texto = Some(f),
            (Ok(Valor::Secreto(f)), Some(Modal::Invitacion(i))) => i.frase.texto = Some(f),
            (Err(e), _) => app.avisar(&e, true),
            _ => {}
        },
        Espera::PonerNodo => match r {
            Ok(_) => {
                if let Some(Modal::Ajustes(a)) = app.modal.as_mut() {
                    a.cadena.clear();
                    a.url.clear();
                }
            }
            Err(e) => decir(app, sigue, e, poner_error),
        },
        Espera::Nodo | Espera::QuitarWallet | Espera::NuevaWallet => {
            if let Err(e) = r {
                decir(app, app.modal.is_some(), e, poner_error);
            }
        }
        Espera::ImportarWallet => match r {
            Ok(_) => {
                if let Some(Modal::Wallets(w)) = app.modal.as_mut() {
                    w.secreto.zeroize();
                    w.nombre.clear();
                    w.importando = false;
                    w.error = None;
                }
            }
            Err(e) => decir(app, matches!(app.modal, Some(Modal::Wallets(_))), e, poner_error),
        },
        Espera::NombrarWallet { wallet } => {
            if let Some(Modal::Wallets(w)) = app.modal.as_mut() {
                match r {
                    Ok(_) => w.error = None,
                    Err(e) => {
                        // Un nombre que no sirve no queda escrito: vuelve el que tenía.
                        w.nombres.remove(&wallet);
                        w.error = Some(e);
                    }
                }
            }
        }
        Espera::Agendar => match r {
            Ok(_) => app.contacto = None,
            Err(e) => match app.contacto.as_mut() {
                Some(c) => c.error = Some(e),
                None => app.avisar(&e, true),
            },
        },
        Espera::ImportarTema => match r {
            Ok(Valor::Tema(t)) => {
                let nombre = t.nombre.clone();
                let carpeta = app.carpeta().map(Path::to_path_buf);
                match app.tema.elegir(Some(t), carpeta.as_deref()) {
                    Ok(()) => {
                        abrir_ajustes(app, None);
                        app.avisar(&format!("theme {nombre}"), false);
                    }
                    Err(e) => decir(app, true, e, poner_error),
                }
            }
            Ok(_) => {}
            Err(e) => decir(app, matches!(app.modal, Some(Modal::Tema(_))), e, poner_error),
        },
        Espera::QuitarTema => match r {
            Ok(_) => {
                let carpeta = app.carpeta().map(Path::to_path_buf);
                if let Err(e) = app.tema.elegir(None, carpeta.as_deref()) {
                    app.avisar(&e, true);
                }
            }
            Err(e) => decir(app, app.modal.is_some(), e, poner_error),
        },
        Espera::Exportar { que } => match r {
            Ok(Valor::Texto(texto)) => {
                if que == 2 {
                    ctx.copy_text(texto);
                    if let Some(Modal::Ajustes(a)) = app.modal.as_mut() {
                        a.respaldo = 2;
                    }
                    app.avisar("backup copied", false);
                } else if let Some(ruta) = app.elector.guardar(&horas::nombre_de_respaldo(), Filtro::Respaldo) {
                    match archivos::guardar_secreto(&ruta, &texto) {
                        Ok(()) => {
                            if let Some(Modal::Ajustes(a)) = app.modal.as_mut() {
                                a.respaldo = 1;
                            }
                            app.avisar("backup saved", false);
                        }
                        Err(e) => app.avisar(&e, true),
                    }
                }
            }
            Ok(_) => {}
            Err(e) => app.avisar(&e, true),
        },
        Espera::Importar { primera } => match r {
            Ok(Valor::Importe(Importe::FaltaContrasena)) => match app.modal.as_mut() {
                Some(Modal::Importar(i)) if sigue => {
                    // Ya se había pedido y vino vacía: se dice (si no, parecería que no pasó nada).
                    if i.pide {
                        i.error = Some("backup password needed".into());
                    }
                    i.pide = true;
                }
                _ => app.avisar("backup password needed", true),
            },
            Ok(Valor::Importe(Importe::Hecho(h)) | Valor::Importado(h)) => {
                if let Some(Modal::Importar(i)) = app.modal.as_mut() {
                    i.contrasena.zeroize();
                }
                if sigue {
                    cerrar(app);
                }
                app.avisar(&vista::texto_de_importe(&h), false);
                let _ = primera;
            }
            Ok(_) => {}
            Err(e) => {
                app.avisar(&e, true);
                if sigue && let Some(m) = app.modal.as_mut() {
                    poner_error(m, e);
                }
            }
        },
    }
}

/// La sala ya no está en memoria (se haya podido guardar o no): se cierra su ventana.
fn borrada(app: &mut App, sala: u64, r: Result<Valor, String>) {
    if matches!(&app.modal, Some(Modal::Sala(s)) if s.id == sala) || matches!(&app.modal, Some(Modal::Invitacion(i)) if i.id == sala) {
        cerrar(app);
    }
    match r {
        Ok(_) => app.avisar("room deleted", false),
        Err(e) => app.avisar(&e, true),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_wallet_elegida() {
        assert_eq!(eleccion_de("new", "mía"), Ok(Eleccion::Nueva("mía".into())));
        let w = [0x42; 20];
        assert_eq!(eleccion_de(&cadena::hex_dir(&w), ""), Ok(Eleccion::Lista(w)));
        assert_eq!(eleccion_de("", "").unwrap_err(), "pick a wallet");
    }

    #[test]
    fn dos_toques_arma_y_dispara() {
        let mut m = Mando { armado: Armado::Nada, cadena: String::new(), otra_id: String::new(), otra_url: String::new(), direccion: String::new(), editada: false, autor: String::new(), ocupado: None, error: Some("x".into()) };
        assert!(!dos_toques(&mut m, Armado::Clave));
        assert_eq!((m.armado, m.error.is_none()), (Armado::Clave, true));
        // Otro botón lo desarma y se arma él.
        assert!(!dos_toques(&mut m, Armado::Mudar));
        assert!(dos_toques(&mut m, Armado::Mudar));
        assert_eq!(m.armado, Armado::Nada);
    }
}
