//! Mandar (§7.4): una cola y un trabajador por wallet. Lo de una wallet sale en orden (sus nonces van
//! en orden); una sala que espera estar al día no frena a las que usan otra wallet.
//!
//! Cada envío: esperar a que se pueda sellar (S1, hasta 30 s), sellar a último momento, mandar, y
//! esperar el recibo aparte. Qué queda anotado en cada caso lo decide el `Modelo`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::poll_fn;
use std::rc::Rc;
use std::task::{Poll, Waker};

use crate::cadena::{self, R};
use crate::modelo::{AudioLeido, Carga, Clase, Despacho, Envio, ImagenLeida, Lista, Reintento, SIN_SINCRONIZAR, ahora, marca_de};
use crate::motor::{self, con, con_aviso};
use crate::red::{self, Lector};

/// Cada cuánto se mira si la sala ya está al día (ms).
const CADA_ESPERA: u32 = 500;
/// Lo que se espera a que la sala esté al día antes de dar el envío por fallido (ms).
const ESPERA_S1: f64 = 30_000.0;

const SIN_SALA: &str = "room is gone";
const YA_EN_COLA: &str = "already queued";

/// Dónde deja el trabajador el resultado de un envío que alguien espera (el hash, o por qué no salió).
#[derive(Default)]
struct Fin {
    resultado: Option<R<String>>,
    despertar: Option<Waker>,
}

type Aviso = Rc<RefCell<Fin>>;

struct Encargo {
    envio: Envio,
    aviso: Option<Aviso>,
}

fn terminar(aviso: &Option<Aviso>, r: R<String>) {
    let Some(aviso) = aviso else { return };
    let despertar = {
        let mut fin = aviso.borrow_mut();
        fin.resultado = Some(r);
        fin.despertar.take()
    };
    if let Some(w) = despertar {
        w.wake();
    }
}

thread_local! {
    static COLAS: RefCell<HashMap<[u8; 20], VecDeque<Encargo>>> = RefCell::new(HashMap::new());
    /// Las wallets con algo saliendo: su trabajador, o un retiro.
    static OCUPADAS: RefCell<HashSet<[u8; 20]>> = RefCell::new(HashSet::new());
}

// ───────────── notas de voz e imágenes pendientes ─────────────

// Los bytes los guarda `adjunto` (§8.2), por `local`.
pub use crate::adjunto::{audio_pendiente, imagen_pendiente};
pub(crate) use crate::adjunto::{guardar_audio, guardar_imagen, soltar_audio, soltar_imagen};

/// Suelta los bytes que hubiera en memoria para ese `local` (una nota de voz o una imagen).
pub(crate) fn soltar_adjunto(local: u64) {
    soltar_audio(local);
    soltar_imagen(local);
}

// ───────────── las colas ─────────────

fn ocupar(wallet: [u8; 20]) -> bool {
    OCUPADAS.with(|o| o.borrow_mut().insert(wallet))
}

/// ¿Está saliendo algo de esa wallet (un envío, o un retiro)?
pub(crate) fn ocupada(wallet: &[u8; 20]) -> bool {
    OCUPADAS.with(|o| o.borrow().contains(wallet))
}

fn hay_cola(wallet: &[u8; 20]) -> bool {
    COLAS.with(|c| c.borrow().get(wallet).is_some_and(|q| !q.is_empty()))
}

fn poner(envio: Envio, aviso: Option<Aviso>) {
    let Some(wallet) = con(|m| m.ver(envio.id).map(|s| s.mi_wallet)) else {
        terminar(&aviso, Err(SIN_SALA.into()));
        return;
    };
    // El mismo envío dos veces en la cola saldría dos veces: el que ya está alcanza. (Los marcos de un
    // adjunto en varias transacciones son envíos distintos de la misma entrada.)
    let trozo = |c: &Carga| if let Carga::Trozo(k) = c { Some(*k) } else { None };
    let mismo = |e: &Encargo| (e.envio.id, e.envio.local, trozo(&e.envio.carga)) == (envio.id, envio.local, trozo(&envio.carga));
    if COLAS.with(|c| c.borrow().get(&wallet).is_some_and(|cola| cola.iter().any(mismo))) {
        terminar(&aviso, Err(YA_EN_COLA.into()));
        return;
    }
    COLAS.with(|c| c.borrow_mut().entry(wallet).or_default().push_back(Encargo { envio, aviso }));
    if ocupar(wallet) {
        motor::lanzar(trabajar(wallet));
    }
}

/// Pone un envío en la cola de su wallet.
pub(crate) fn encolar(envio: Envio) {
    poner(envio, None);
}

/// Lo mismo, y espera a que salga: el hash, o por qué no salió.
pub async fn encolar_y_esperar(envio: Envio) -> R<String> {
    let aviso = Aviso::default();
    poner(envio, Some(aviso.clone()));
    poll_fn(|cx| {
        let mut fin = aviso.borrow_mut();
        match fin.resultado.take() {
            Some(r) => Poll::Ready(r),
            None => {
                fin.despertar = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    })
    .await
}

/// El trabajador de una wallet: despacha su cola de a uno y termina cuando queda vacía.
async fn trabajar(wallet: [u8; 20]) {
    while let Some(e) = COLAS.with(|c| c.borrow_mut().get_mut(&wallet).and_then(VecDeque::pop_front)) {
        let r = despachar(&e.envio).await;
        terminar(&e.aviso, r);
    }
    COLAS.with(|c| c.borrow_mut().remove(&wallet));
    OCUPADAS.with(|o| o.borrow_mut().remove(&wallet));
}

/// Corre `f` sin que salga nada más de esa wallet mientras tanto (un retiro usa su nonce).
pub(crate) async fn a_solas<T>(wallet: [u8; 20], f: impl Future<Output = R<T>>) -> R<T> {
    if !ocupar(wallet) {
        return Err("wait: messages are still going out".into());
    }
    let r = f.await;
    // Lo que se encoló mientras tanto sale ahora.
    if hay_cola(&wallet) {
        motor::lanzar(trabajar(wallet));
    } else {
        OCUPADAS.with(|o| o.borrow_mut().remove(&wallet));
    }
    r
}

/// Saca de las colas lo que cumple `fuera`, avisando a quien lo esperaba.
fn quitar(fuera: impl Fn(&Envio) -> bool) {
    let sacados: Vec<Encargo> = COLAS.with(|c| {
        let mut sacados = vec![];
        for cola in c.borrow_mut().values_mut() {
            let (se_van, quedan): (VecDeque<Encargo>, VecDeque<Encargo>) = std::mem::take(cola).into_iter().partition(|e| fuera(&e.envio));
            *cola = quedan;
            sacados.extend(se_van);
        }
        sacados
    });
    for e in sacados {
        terminar(&e.aviso, Err(SIN_SALA.into()));
    }
}

/// El cambio de sala o de clave de esa sala ya no va (se canceló o se adoptó): fuera de la cola.
pub(crate) fn quitar_cambios(id: u64) {
    quitar(|e| e.id == id && matches!(e.carga, Carga::Mudanza | Carga::Clave | Carga::Autores));
}

/// La sala se borra: fuera de la cola lo suyo, y de la memoria sus notas de voz e imágenes pendientes.
pub(crate) fn olvidar_sala(id: u64, locales: &[u64]) {
    quitar(|e| e.id == id);
    for local in locales {
        soltar_adjunto(*local);
    }
}

// ───────────── un envío ─────────────

/// Qué hacer con un envío que espera a que su sala esté al día.
#[derive(Debug, PartialEq, Eq)]
enum Espera {
    Sellar,
    Seguir,
    Fallar(String),
}

/// Paso 1: si la sala está lista, a sellar; si no va a salir nunca, falla con el motivo; si no está al
/// día, se espera hasta 30 s y después falla con `sin_sincronizar`.
fn decidir_espera(lista: &Lista, pasado_ms: f64) -> Espera {
    match lista {
        Lista::Si => Espera::Sellar,
        Lista::No(motivo) => Espera::Fallar(motivo.clone()),
        Lista::Espera if pasado_ms < ESPERA_S1 => Espera::Seguir,
        Lista::Espera => Espera::Fallar(SIN_SINCRONIZAR.into()),
    }
}

/// Paso 2: sella el envío para el tramo vivo. Devuelve también el nodo por el que sale.
fn sellar(envio: &Envio, ahora: u64) -> R<(Lector, Despacho)> {
    let adjunto = match envio.carga {
        Carga::Audio { .. } => audio_pendiente(envio.local),
        Carga::Imagen { .. } => imagen_pendiente(envio.local),
        // Un marco de un adjunto en varias transacciones: el adjunto entero (está en uno de los dos).
        Carga::Trozo(_) => audio_pendiente(envio.local).or_else(|| imagen_pendiente(envio.local)),
        _ => None,
    };
    con_aviso(|m| {
        let d = m.sellar_envio(envio, adjunto.as_deref(), ahora)?;
        let l = m.lector(d.chain_id).ok_or_else(|| motor::sin_nodo(d.chain_id))?;
        Ok((l, d))
    })
}

/// Pasos 1 y 2: espera a que la sala esté al día y sella en ese mismo momento (con la misma hora).
async fn sellar_cuando_se_pueda(envio: &Envio) -> R<(Lector, Despacho)> {
    let empezo = red::ahora_ms();
    loop {
        let t = ahora();
        let lista = con(|m| m.lista_para_enviar(envio.id, t));
        match decidir_espera(&lista, red::ahora_ms() - empezo) {
            Espera::Sellar => return sellar(envio, t),
            Espera::Seguir => {}
            Espera::Fallar(motivo) => return Err(motivo),
        }
        red::dormir(CADA_ESPERA).await;
    }
}

/// Un envío, de punta a punta: el hash, o por qué no salió. Lo que pasó queda anotado en su entrada
/// (y en el cambio pendiente, si es una mudanza o un cambio de clave).
async fn despachar(envio: &Envio) -> R<String> {
    let (l, despacho) = match sellar_cuando_se_pueda(envio).await {
        Ok(listo) => listo,
        Err(error) => {
            con_aviso(|m| m.fallar(envio, &error));
            motor::tocar();
            // Un zumbido, un acuse o un saludo no tienen entrada donde mostrar el error: va como aviso.
            match envio.carga {
                Carga::Zumbido => motor::avisar(&zumbido_no_salio(&error), true),
                Carga::Acuse(_) => motor::avisar(&acuse_no_salio(&error), true),
                Carga::Saludo => motor::avisar(&saludo_no_salio(&error), true),
                _ => {}
            }
            return Err(error);
        }
    };
    let Despacho { chain_id, para, datos, de, clave } = despacho;
    let marca = marca_de(&datos);
    match cadena::mandar(&l, &clave, &de, chain_id, &para, datos).await {
        Ok(tx) => {
            con_aviso(|m| m.enviado(envio, &tx, ahora()));
            // La nota de voz que acaba de salir ya se puede escuchar por su tx.
            if let (Carga::Audio { codec, .. }, Some(bytes)) = (&envio.carga, audio_pendiente(envio.local)) {
                motor::salio(envio.id, envio.local, &tx, &marca, Clase::Audio);
                motor::audios(envio.id, vec![AudioLeido { tx: tx.clone(), marca, codec: *codec, bytes }]);
            }
            // La imagen, igual: lo que se veía por su `local` se ve por su tx.
            else if let (Carga::Imagen { formato, ancho, alto }, Some(datos)) = (&envio.carga, imagen_pendiente(envio.local)) {
                motor::salio(envio.id, envio.local, &tx, &marca, Clase::Imagen);
                let foto = ImagenLeida { tx: tx.clone(), marca, formato: *formato, ancho: *ancho, alto: *alto, datos };
                motor::imagenes(envio.id, vec![foto]);
            }
            // En varias transacciones, el adjunto entero queda bajo la tx de su índice.
            else if envio.carga == Carga::Trozo(0) {
                salio_adjunto(envio, &tx, marca);
            }
            motor::tocar();
            match &envio.carga {
                // El aviso de salida no deja entrada: no hay recibo que anotar.
                Carga::Salida => {}
                // El zumbido tampoco: cuando la cadena lo confirma (o no), se dice con un aviso.
                Carga::Zumbido => motor::lanzar(recibo_de_zumbido(l, tx.clone())),
                // El acuse, solo si no entra (si entra, la lectura lo deja anotado).
                Carga::Acuse(referencia) => motor::lanzar(recibo_de_acuse(envio.id, referencia.clone(), l, tx.clone())),
                // El saludo, como el zumbido: con un aviso.
                Carga::Saludo => motor::lanzar(recibo_de_saludo(envio.id, l, tx.clone())),
                _ => motor::lanzar(recibo(envio.id, envio.local, l, tx.clone())),
            }
            Ok(tx)
        }
        Err(no_salio) => {
            // Si el mensaje ya volvió a la cola o su tramo ya cerró, este fallo no es su estado: no se avisa.
            let anotado = con_aviso(|m| m.no_salio(envio, &no_salio));
            motor::tocar();
            match envio.carga {
                Carga::Salida => {}
                Carga::Zumbido => motor::avisar(&zumbido_no_salio(&no_salio.error), true),
                Carga::Acuse(_) => motor::avisar(&acuse_no_salio(&no_salio.error), true),
                Carga::Saludo => motor::avisar(&saludo_no_salio(&no_salio.error), true),
                _ if anotado => motor::avisar(&format!("not sent: {}", no_salio.error), true),
                _ => {}
            }
            Err(no_salio.error)
        }
    }
}

/// El índice de un adjunto en varias transacciones salió: el adjunto entero (lo de su `local`) queda
/// para ver o escuchar bajo esa tx y esa marca, como uno de un solo marco.
fn salio_adjunto(envio: &Envio, tx: &str, marca: String) {
    use phunes_nucleo::sala5::Adjunto;
    let que = con(|m| m.ver(envio.id).and_then(|s| s.historial.iter().rev().find(|e| e.local == Some(envio.local))?.adjunto()));
    match que {
        Some(Adjunto::Audio { codec, .. }) => {
            if let Some(bytes) = audio_pendiente(envio.local) {
                motor::salio(envio.id, envio.local, tx, &marca, Clase::Audio);
                motor::audios(envio.id, vec![AudioLeido { tx: tx.to_string(), marca, codec, bytes }]);
            }
        }
        Some(Adjunto::Imagen { formato, ancho, alto }) => {
            if let Some(datos) = imagen_pendiente(envio.local) {
                motor::salio(envio.id, envio.local, tx, &marca, Clase::Imagen);
                motor::imagenes(envio.id, vec![ImagenLeida { tx: tx.to_string(), marca, formato, ancho, alto, datos }]);
            }
        }
        None => {}
    }
}

/// El aviso de un zumbido que no salió, con el motivo en un texto para mostrar.
fn zumbido_no_salio(error: &str) -> String {
    format!("nudge not sent: {}", motor::texto_de_error(error))
}

/// Espera el recibo de la tx de un zumbido y dice cómo terminó (no hay entrada donde anotarlo).
async fn recibo_de_zumbido(l: Lector, tx: String) {
    match cadena::esperar_recibo(&l, &tx).await {
        Some((_, true)) => motor::avisar("nudge sent", false),
        Some((_, false)) => motor::avisar(&zumbido_no_salio(crate::modelo::REVIRTIO), true),
        None => motor::avisar(&zumbido_no_salio(crate::modelo::SIN_CONFIRMAR), true),
    }
}

/// El aviso de un saludo que no salió, con el motivo en un texto para mostrar.
fn saludo_no_salio(error: &str) -> String {
    format!("hi not sent: {}", motor::texto_de_error(error))
}

/// Espera el recibo de la tx de un saludo. Si entró, se dice; si no, se puede saludar de nuevo.
async fn recibo_de_saludo(id: u64, l: Lector, tx: String) {
    let error = match cadena::esperar_recibo(&l, &tx).await {
        Some((_, true)) => return motor::avisar("hi sent", false),
        Some((_, false)) => crate::modelo::REVIRTIO,
        None => crate::modelo::SIN_CONFIRMAR,
    };
    con_aviso(|m| m.soltar_saludo(id, Some(&tx)));
    motor::tocar();
    motor::avisar(&saludo_no_salio(error), true);
}

/// El aviso de un acuse de lectura que no salió, con el motivo en un texto para mostrar.
fn acuse_no_salio(error: &str) -> String {
    format!("read mark not sent: {}", motor::texto_de_error(error))
}

/// Espera el recibo de la tx de un acuse de lectura. Si entró no se dice nada (la lectura lo anota); si
/// no, deja de contar como saliendo (el botón vuelve) y se avisa.
async fn recibo_de_acuse(id: u64, referencia: String, l: Lector, tx: String) {
    let error = match cadena::esperar_recibo(&l, &tx).await {
        Some((_, true)) => return,
        Some((_, false)) => crate::modelo::REVIRTIO,
        None => crate::modelo::SIN_CONFIRMAR,
    };
    con(|m| m.soltar_acuse(id, &referencia));
    motor::tocar();
    motor::avisar(&acuse_no_salio(error), true);
}

/// Paso 4 (S3): espera el recibo de una tx y lo anota.
async fn recibo(id: u64, local: u64, l: Lector, tx: String) {
    let r = cadena::esperar_recibo(&l, &tx).await;
    con_aviso(|m| m.recibo(id, local, &tx, r));
    motor::tocar();
}

/// Al abrir: lo propio que había salido y no se confirmó vuelve a esperar su recibo. Sin nodo para
/// su cadena no hay a quién preguntarle: queda sin confirmar.
pub(crate) fn retomar_recibos() {
    for (id, local, cadena, tx) in con(|m| m.sin_recibo()) {
        match con(|m| m.lector(cadena)) {
            Some(l) => motor::lanzar(recibo(id, local, l, tx)),
            None => con_aviso(|m| m.recibo(id, local, &tx, None)),
        }
    }
}

// ───────────── reenviar (paso 5) ─────────────

/// Lo que hizo el botón de reenviar de un mensaje propio que falló.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reenvio {
    /// Volvió a la cola.
    EnCola,
    /// El nodo todavía conoce su tx: no se manda nada (saldría dos veces). "still pending".
    Pendiente,
    /// No se pudo preguntar por su tx: no se manda nada. Lleva el error.
    SinRespuesta(String),
    /// Es una nota de voz y sus bytes ya no están (se cerró la app): hay que grabarla de nuevo.
    SinAudio,
    /// Es una imagen y sus datos ya no están (se cerró la app): hay que elegirla de nuevo.
    SinImagen,
    /// No había nada que reenviar.
    Nada,
}

/// El botón de reenviar de un mensaje propio que falló. Si su tx puede seguir pendiente, primero le
/// pregunta al nodo de la cadena en que salió.
pub async fn reintentar(id: u64, local: u64) -> Reenvio {
    match con(|m| m.ver(id).and_then(|s| s.historial.iter().find(|e| e.local == Some(local)).map(|e| e.clase))) {
        Some(Clase::Audio) if audio_pendiente(local).is_none() => return Reenvio::SinAudio,
        Some(Clase::Imagen) if imagen_pendiente(local).is_none() => return Reenvio::SinImagen,
        _ => {}
    }
    let envio = match con_aviso(|m| m.reintentar(id, local)) {
        Reintento::Nada => return Reenvio::Nada,
        Reintento::Partes { encolar, cadena: c, consultar } => return reintentar_partes(id, local, encolar, c, consultar).await,
        Reintento::Encolar(envio) => envio,
        Reintento::Consultar { cadena: c, tx } => {
            let conoce = match con(|m| m.lector(c)) {
                Some(l) => cadena::conoce_tx(&l, &tx).await,
                None => Err(motor::sin_nodo(c)),
            };
            let sin_envio = match &conoce {
                Ok(true) => Reenvio::Pendiente,
                Ok(false) => Reenvio::Nada,
                Err(e) => Reenvio::SinRespuesta(e.clone()),
            };
            match con_aviso(|m| m.reintentar_consultado(id, local, &tx, conoce)) {
                Some(envio) => envio,
                None => return sin_envio,
            }
        }
    };
    encolar(envio);
    motor::tocar();
    Reenvio::EnCola
}

/// Reenviar en varias transacciones: a la cola lo que ya se sabe que falta, y de los marcos cuya tx
/// puede seguir pendiente, los que el nodo ya no conoce. Lo que sigue pendiente queda así.
async fn reintentar_partes(id: u64, local: u64, mut envios: Vec<Envio>, c: u64, consultar: Vec<(u8, String)>) -> Reenvio {
    let (mut faltan, mut pendiente, mut error) = (vec![], false, None);
    for (k, tx) in consultar {
        let conoce = match con(|m| m.lector(c)) {
            Some(l) => cadena::conoce_tx(&l, &tx).await,
            None => Err(motor::sin_nodo(c)),
        };
        match conoce {
            Ok(true) => pendiente = true,
            Ok(false) => faltan.push(k),
            Err(e) => error = Some(e),
        }
    }
    if !faltan.is_empty() {
        envios.extend(con_aviso(|m| m.encolar_piezas(id, local, &faltan)));
    }
    if envios.is_empty() {
        return match (pendiente, error) {
            (true, _) => Reenvio::Pendiente,
            (false, Some(e)) => Reenvio::SinRespuesta(e),
            (false, None) => Reenvio::Nada,
        };
    }
    for envio in envios {
        encolar(envio);
    }
    motor::tocar();
    Reenvio::EnCola
}

#[cfg(any(test, feature = "banco"))]
pub(crate) fn reiniciar() {
    COLAS.with(|c| c.borrow_mut().clear());
    OCUPADAS.with(|o| o.borrow_mut().clear());
    crate::adjunto::reiniciar();
}

/// Cuántos envíos esperan en las colas (para las pruebas).
#[cfg(any(test, feature = "banco"))]
pub fn en_cola() -> usize {
    COLAS.with(|c| c.borrow().values().map(VecDeque::len).sum())
}

/// Cuántas wallets tienen algo saliendo (para las pruebas).
#[cfg(any(test, feature = "banco"))]
pub fn ocupadas() -> usize {
    OCUPADAS.with(|o| o.borrow().len())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL, MUCHO, OTRA, billetera, cadena as nodo};
    use crate::cadena::{Carta, Revision};
    use crate::remitente::Prueba;
    use crate::modelo::{CAMBIO, Entrada, Estado, REVIRTIO, SIN_CONFIRMAR};
    use crate::motor::{self, enviar_audio, enviar_imagen, enviar_texto};
    use crate::banco::simulacro::{self, esperar};
    use crate::vigia::pasada;

    /// La entrada propia con ese texto.
    fn entrada(id: u64, texto: &str) -> Entrada {
        con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.texto == texto).cloned()).unwrap()
    }

    fn dir_sala(id: u64) -> [u8; 20] {
        con(|m| m.ver(id).unwrap().vivo().unwrap().lugar.direccion)
    }

    fn mandados(c: u64) -> usize {
        nodo(c).pedidos.iter().filter(|p| p.0 == "eth_sendRawTransaction").count()
    }

    #[test]
    fn espera_de_s1() {
        // La decisión, sola.
        assert_eq!(decidir_espera(&Lista::Si, 0.0), Espera::Sellar);
        assert_eq!(decidir_espera(&Lista::Si, 99_000.0), Espera::Sellar);
        assert_eq!(decidir_espera(&Lista::No("no gas in your wallet".into()), 0.0), Espera::Fallar("no gas in your wallet".into()));
        assert_eq!(decidir_espera(&Lista::Espera, 0.0), Espera::Seguir);
        assert_eq!(decidir_espera(&Lista::Espera, 29_999.0), Espera::Seguir);
        assert_eq!(decidir_espera(&Lista::Espera, 30_000.0), Espera::Fallar(SIN_SINCRONIZAR.into()));

        // La sala nunca llega a estar al día: a los 30 s el mensaje falla, sin haberle pedido nada al nodo.
        let (registro, id) = banco::con_sala(ANVIL);
        enviar_texto(id, "uno").unwrap();
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (1, 1, 1));
        banco::rondas(60);
        assert_eq!(entrada(id, "uno").estado, Estado::Enviando);
        banco::ronda();
        let e = entrada(id, "uno");
        assert_eq!((e.estado, e.error.as_deref(), e.tx, e.marca), (Estado::Fallo, Some(SIN_SINCRONIZAR), None, None));
        assert_eq!(simulacro::reloj().unwrap() - banco::T0, 30_000.0);
        assert!(nodo(ANVIL).pedidos.is_empty());
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (0, 0, 0));
        assert!(registro.avisos.borrow().is_empty() && registro.toques.get() == 2);

        // Queda al día mientras espera: se sella en ese momento y sale.
        enviar_texto(id, "dos").unwrap();
        banco::rondas(5);
        assert_eq!(entrada(id, "dos").estado, Estado::Enviando);
        esperar(pasada(ANVIL));
        banco::ronda();
        let e = entrada(id, "dos");
        assert_eq!((e.estado, e.tx.is_some(), e.marca.is_some()), (Estado::Enviado, true, true));
        assert_eq!(mandados(ANVIL), 1);

        // Lo que no va a salir por más que se espere falla en el acto, con su motivo.
        enviar_texto(id, "tres").unwrap();
        let saldo = con(|m| m.saldos.insert(id, 0)).unwrap();
        let antes = simulacro::reloj().unwrap();
        banco::soltar_tareas();
        ocupadas_fuera();
        esperar(trabajar(con(|m| m.ver(id).unwrap().mi_wallet)));
        let e = entrada(id, "tres");
        assert_eq!((e.estado, e.error.as_deref()), (Estado::Fallo, Some("no gas in your wallet")));
        assert_eq!(simulacro::reloj().unwrap(), antes);
        con(|m| m.saldos.insert(id, saldo));
        // Vacío, sin gas o sin sala: el mensaje ni entra en la cola.
        assert_eq!(enviar_texto(id, "  \n").err().as_deref(), Some("empty message"));
        con(|m| m.saldos.insert(id, 0));
        assert_eq!(enviar_texto(id, "cuatro").err().as_deref(), Some("no gas in your wallet"));
        assert_eq!(enviar_texto(99, "hola").err().as_deref(), Some(SIN_SALA));
        assert_eq!(en_cola(), 0);
        banco::cerrar();
    }

    /// Como si el trabajador que corría se hubiera perdido al cerrar la app.
    fn ocupadas_fuera() {
        OCUPADAS.with(|o| o.borrow_mut().clear());
    }

    /// El zumbido sale por la cola como cualquier envío, sin dejar nada en el chat: cómo terminó se dice
    /// con un aviso. Y el de otro se le avisa a la pantalla aparte de los mensajes.
    #[test]
    fn zumbido_por_la_cola() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        esperar(pasada(ANVIL));
        let quieta = |id: u64| con(|m| (m.ver(id).unwrap().historial.len(), m.ver(id).unwrap().no_leidos)) == (0, 0);
        let toques = registro.toques.get();
        motor::enviar_zumbido(id).unwrap();
        assert!(quieta(id) && en_cola() == 1);
        banco::ronda();
        // Una tx a la dirección de la sala, con un marco del tamaño más chico. Ninguna entrada.
        let tx = nodo(ANVIL).txs[0].clone();
        assert_eq!((tx.de, tx.para, tx.bloque, tx.datos.len(), mandados(ANVIL)), (wallet, dir_sala(id), None, 112, 1));
        assert!(quieta(id) && registro.avisos.borrow().is_empty());
        // El trabajador terminó; queda la tarea que espera el recibo. Al confirmarse, el aviso.
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (0, 0, 1));
        banco::minar(ANVIL);
        banco::rondas(2);
        assert_eq!((registro.avisos.borrow().clone(), banco::tareas()), (vec![("nudge sent".to_string(), false)], 0));
        // La lectura lo ve pasar: es propio, no suena, y sigue sin haber nada en el chat.
        esperar(pasada(ANVIL));
        assert!(quieta(id) && registro.zumbidos.borrow().is_empty() && registro.nuevos.borrow().is_empty());
        assert!(registro.toques.get() > toques);

        // El de otro: se avisa aparte (quién), y no es un mensaje nuevo ni una entrada.
        ana.manda(Carga::Zumbido, None);
        ana.manda(Carga::Zumbido, None);
        esperar(pasada(ANVIL));
        assert_eq!(*registro.zumbidos.borrow(), [(id, vec![billetera(9).0.direccion])]);
        assert!(quieta(id) && registro.nuevos.borrow().is_empty());
        // Otra pasada no lo repite.
        esperar(pasada(ANVIL));
        assert_eq!(registro.zumbidos.borrow().len(), 1);
        // Uno viejo (la hora de su bloque quedó dos minutos atrás) no se avisa.
        ana.manda(Carga::Zumbido, None);
        simulacro::adelantar(300_000.0);
        esperar(pasada(ANVIL));
        assert_eq!(registro.zumbidos.borrow().len(), 1);
        assert!(quieta(id));

        // El nodo no lo acepta: un aviso de error, y nada más.
        registro.avisos.borrow_mut().clear();
        nodo(ANVIL).fallas.insert("eth_sendRawTransaction".into(), "nonce too low".into());
        motor::enviar_zumbido(id).unwrap();
        banco::ronda();
        assert_eq!(*registro.avisos.borrow(), [("nudge not sent: nonce too low".to_string(), true)]);
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (0, 0, 0));
        nodo(ANVIL).fallas.clear();
        // Revierte: se dice cuando llega el recibo.
        registro.avisos.borrow_mut().clear();
        nodo(ANVIL).revierte = true;
        motor::enviar_zumbido(id).unwrap();
        banco::ronda();
        banco::minar(ANVIL);
        banco::rondas(2);
        assert_eq!(*registro.avisos.borrow(), [("nudge not sent: transaction failed".to_string(), true)]);
        nodo(ANVIL).revierte = false;
        // La sala no llega a estar al día: a los 30 s, el aviso (sin haber mandado nada).
        registro.avisos.borrow_mut().clear();
        let mandadas = mandados(ANVIL);
        simulacro::adelantar(60_000.0);
        motor::enviar_zumbido(id).unwrap();
        banco::hasta(|| !registro.avisos.borrow().is_empty());
        assert_eq!((registro.avisos.borrow().clone(), mandados(ANVIL)), (vec![("nudge not sent: room is not synced".to_string(), true)], mandadas));
        // Sin gas, sin sala o con una versión nueva: ni entra en la cola (el error es para mostrar).
        con(|m| m.saldos.insert(id, 0));
        assert_eq!(motor::enviar_zumbido(id).err().as_deref(), Some("no gas in your wallet"));
        assert_eq!(motor::enviar_zumbido(99).err().as_deref(), Some(SIN_SALA));
        assert!(quieta(id) && en_cola() == 0);
        banco::cerrar();
    }

    #[test]
    fn envio_de_punta_a_punta() {
        let (registro, id, _ana) = banco::con_sala_de_otro(ANVIL);
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        esperar(pasada(ANVIL));
        // Sale: sellado a último momento, a la dirección de la sala, desde su wallet.
        enviar_texto(id, "  hola\n").unwrap();
        let e = entrada(id, "hola");
        assert_eq!((e.estado, e.marca, e.local.is_some()), (Estado::Enviando, None, true));
        banco::ronda();
        let e = entrada(id, "hola");
        let tx = nodo(ANVIL).txs[0].clone();
        assert_eq!((tx.de, tx.para, tx.bloque), (wallet, dir_sala(id), None));
        assert_eq!((e.estado, e.tx.as_deref(), e.marca.as_deref()), (Estado::Enviado, Some(tx.hash.as_str()), Some(hex::encode(&tx.datos[..8]).as_str())));
        let metodos: Vec<String> = nodo(ANVIL).pedidos.iter().map(|p| p.0.clone()).filter(|m| m.starts_with("eth_send") || m.starts_with("eth_estimate")).collect();
        assert_eq!(metodos, ["eth_estimateGas", "eth_sendRawTransaction"]);
        // El trabajador terminó; queda la tarea que espera el recibo.
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (0, 0, 1));
        // S3: el recibo solo anota el bloque. Confirmar, confirma la lectura.
        banco::minar(ANVIL);
        banco::rondas(2);
        let e = entrada(id, "hola");
        assert_eq!((e.estado, e.bloque, banco::tareas()), (Estado::Enviado, Some(101), 0));
        esperar(pasada(ANVIL));
        let e = entrada(id, "hola");
        assert_eq!((e.estado, e.marca, e.local, e.error), (Estado::Confirmado, None, None, None));
        assert!(registro.nuevos.borrow().is_empty() && registro.avisos.borrow().is_empty());

        // Sin recibo en 3 minutos: sin confirmar. Antes de reenviar se le pregunta al nodo por su tx.
        enviar_texto(id, "tres").unwrap();
        banco::ronda();
        let empezo = simulacro::reloj().unwrap();
        banco::hasta(|| entrada(id, "tres").estado == Estado::Fallo);
        let e = entrada(id, "tres");
        assert_eq!((e.error.as_deref(), simulacro::reloj().unwrap() - empezo), (Some(SIN_CONFIRMAR), 180_000.0));
        let local = e.local.unwrap();
        // El nodo todavía la conoce: no se manda nada (saldría dos veces).
        assert_eq!(esperar(reintentar(id, local)), Reenvio::Pendiente);
        // El nodo no contesta: tampoco.
        nodo(ANVIL).fallas.insert("eth_getTransactionByHash".into(), "bad gateway".into());
        assert_eq!(esperar(reintentar(id, local)), Reenvio::SinRespuesta("bad gateway".into()));
        nodo(ANVIL).fallas.clear();
        assert_eq!((entrada(id, "tres").estado, mandados(ANVIL), en_cola()), (Estado::Fallo, 2, 0));
        // El nodo ya no la conoce: a la cola de nuevo.
        nodo(ANVIL).txs.retain(|t| t.bloque.is_some());
        simulacro::adelantar(1_000.0);
        esperar(pasada(ANVIL));
        assert_eq!(esperar(reintentar(id, local)), Reenvio::EnCola);
        banco::ronda();
        assert_eq!((entrada(id, "tres").estado, mandados(ANVIL)), (Estado::Enviado, 3));
        banco::minar(ANVIL);
        banco::rondas(2);
        esperar(pasada(ANVIL));
        assert_eq!(entrada(id, "tres").estado, Estado::Confirmado);

        // El nodo rechaza la tx ya firmada: falla con su texto, queda el hash y se avisa.
        nodo(ANVIL).fallas.insert("eth_sendRawTransaction".into(), "nonce too low".into());
        enviar_texto(id, "cuatro").unwrap();
        banco::ronda();
        let e = entrada(id, "cuatro");
        assert_eq!((e.estado, e.error.as_deref(), e.tx.is_some(), banco::tareas()), (Estado::Fallo, Some("nonce too low"), true, 0));
        assert_eq!(*registro.avisos.borrow(), [("not sent: nonce too low".to_string(), true)]);
        // Como puede haber quedado pendiente, también se pregunta: el nodo no la conoce.
        nodo(ANVIL).fallas.clear();
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::EnCola);
        banco::ronda();
        assert_eq!(entrada(id, "cuatro").estado, Estado::Enviado);
        // Falla antes de firmar (no hay hash): directo a la cola, sin preguntar.
        nodo(ANVIL).fallas.insert("eth_estimateGas".into(), "execution reverted".into());
        enviar_texto(id, "cinco").unwrap();
        banco::ronda();
        let e = entrada(id, "cinco");
        assert_eq!((e.estado, e.error.as_deref(), e.tx.clone()), (Estado::Fallo, Some("execution reverted"), None));
        nodo(ANVIL).fallas.clear();
        let antes = nodo(ANVIL).pedidos.len();
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::EnCola);
        assert_eq!(nodo(ANVIL).pedidos.len(), antes);
        banco::ronda();
        assert_eq!(entrada(id, "cinco").estado, Estado::Enviado);
        // Mientras está saliendo, o si no existe, el botón no hace nada.
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::Nada);
        assert_eq!(esperar(reintentar(id, 9_999)), Reenvio::Nada);

        // Revirtió: falla, y el botón lo manda de nuevo sin preguntar, sellado de nuevo.
        nodo(ANVIL).revierte = true;
        enviar_texto(id, "seis").unwrap();
        banco::ronda();
        let primera = entrada(id, "seis");
        let bloque = banco::minar(ANVIL);
        banco::rondas(2);
        let e = entrada(id, "seis");
        assert_eq!((e.estado, e.error.as_deref(), e.bloque), (Estado::Fallo, Some(REVIRTIO), Some(bloque)));
        nodo(ANVIL).revierte = false;
        let antes = mandados(ANVIL);
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::EnCola);
        banco::ronda();
        let e = entrada(id, "seis");
        assert_eq!((e.estado, e.error.clone(), mandados(ANVIL) - antes), (Estado::Enviado, None, 1));
        assert!(e.marca != primera.marca && e.tx != primera.tx && e.local == primera.local);
        banco::cerrar();
    }

    #[test]
    fn una_cola_por_wallet() {
        // Tres salas: A y C con la misma wallet, B con otra. A está en una cadena que no contesta.
        let (_registro, b) = banco::con_sala(ANVIL);
        banco::nodo(OTRA);
        nodo(OTRA).cabeza = 500;
        let a = con(|m| m.crear_sala("a", OTRA, 500, billetera(8))).unwrap();
        let c = con(|m| m.crear_sala("c", ANVIL, 100, billetera(8))).unwrap();
        nodo(ANVIL).saldos.insert(billetera(8).0.direccion, MUCHO);
        nodo(OTRA).caida = Some("no connection".into());
        esperar(pasada(ANVIL));
        esperar(pasada(OTRA));
        assert!(con(|m| m.esta_al_dia(b, ahora()) && m.esta_al_dia(c, ahora()) && !m.esta_al_dia(a, ahora())));

        enviar_texto(a, "a1").unwrap();
        enviar_texto(c, "c1").unwrap();
        for texto in ["b1", "b2", "b3"] {
            enviar_texto(b, texto).unwrap();
        }
        // Un trabajador por wallet, no por sala ni por mensaje.
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (5, 2, 2));
        banco::ronda();
        // Lo de la wallet de B salió entero y en orden, sin esperar a la sala que no está al día.
        let txs = nodo(ANVIL).txs.clone();
        assert_eq!(txs.len(), 3);
        for (tx, texto) in txs.iter().zip(["b1", "b2", "b3"]) {
            let e = entrada(b, texto);
            assert_eq!((e.estado, e.tx.as_deref()), (Estado::Enviado, Some(tx.hash.as_str())), "{texto}");
            assert_eq!(tx.para, dir_sala(b));
        }
        let nonces: Vec<String> = nodo(ANVIL).pedidos.iter().filter(|p| p.0 == "eth_getTransactionCount").map(|p| p.1[1].as_str().unwrap().to_string()).collect();
        assert_eq!(nonces, ["pending", "pending", "pending"]);
        // Lo de la otra wallet va en orden: C espera detrás de A, aunque C esté al día.
        assert_eq!((entrada(a, "a1").estado, entrada(c, "c1").estado), (Estado::Enviando, Estado::Enviando));
        assert_eq!((en_cola(), ocupadas()), (1, 1));
        // A los 30 s A falla y C sale (para entonces hay que haber seguido leyendo su cadena).
        banco::hasta(|| entrada(a, "a1").estado == Estado::Fallo);
        assert_eq!(entrada(c, "c1").estado, Estado::Enviando);
        esperar(pasada(ANVIL));
        banco::ronda();
        assert_eq!(entrada(a, "a1").error.as_deref(), Some(SIN_SINCRONIZAR));
        let e = entrada(c, "c1");
        assert_eq!(e.error, None);
        assert_eq!((e.estado, nodo(ANVIL).txs.last().map(|t| t.para)), (Estado::Enviado, Some(dir_sala(c))));
        assert_eq!((en_cola(), ocupadas()), (0, 0));
        assert!(nodo(OTRA).txs.is_empty());
        banco::cerrar();
    }

    /// El nonce de una tx EIP-1559 firmada (`0x02 || rlp([chain_id, nonce, …])`), como la mandó el motor.
    fn nonce_de(cruda: &str) -> u64 {
        let b = hex::decode(cruda.trim_start_matches("0x")).unwrap();
        assert_eq!(b[0], 2);
        // La lista: 0xf8 + un byte de largo, o 0xf9 + dos.
        let mut i = match b[1] {
            0xf8 => 3,
            0xf9 => 4,
            otro => panic!("lista rlp {otro:#x}"),
        };
        // Un número: un byte suelto (< 0x80), o 0x80 + n y n bytes.
        let mut numero = || match b[i] {
            x if x < 0x80 => {
                i += 1;
                u64::from(x)
            }
            x => {
                let n = usize::from(x - 0x80);
                let v = b[i + 1..i + 1 + n].iter().fold(0u64, |a, d| a << 8 | u64::from(*d));
                i += 1 + n;
                v
            }
        };
        assert_eq!(numero(), ANVIL);
        numero()
    }

    /// Dos salas en la misma cadena con la misma wallet: lo que se manda en una y en otra, intercalado,
    /// sale de a uno y en orden, con nonces seguidos, cada cosa a su sala, y las dos lo confirman.
    #[test]
    fn dos_salas_con_la_misma_wallet() {
        let (_registro, a) = banco::con_sala(ANVIL);
        let b = con(|m| m.crear_sala("b", ANVIL, 100, billetera(7))).unwrap();
        let wallet = billetera(7).0.direccion;
        assert_eq!(con(|m| (m.ver(a).unwrap().mi_wallet, m.ver(b).unwrap().mi_wallet, m.almacen.wallets.len())), (wallet, wallet, 1));
        assert_ne!(dir_sala(a), dir_sala(b));
        esperar(pasada(ANVIL));
        let orden = [a, b, a, b, b, a];
        for (i, sala) in orden.iter().enumerate() {
            enviar_texto(*sala, &format!("m{i}")).unwrap();
        }
        // Una sola cola y un solo trabajador para las dos salas.
        assert_eq!((en_cola(), ocupadas(), banco::tareas()), (6, 1, 1));
        banco::hasta(|| en_cola() == 0 && ocupadas() == 0);
        // Salieron los seis, en el orden en que se mandaron, cada uno a su sala.
        let txs = nodo(ANVIL).txs.clone();
        assert_eq!(txs.iter().map(|t| (t.de, t.para)).collect::<Vec<_>>(), orden.map(|sala| (wallet, dir_sala(sala))));
        for (i, (sala, tx)) in orden.iter().zip(&txs).enumerate() {
            let e = entrada(*sala, &format!("m{i}"));
            assert_eq!((e.estado, e.tx.as_deref(), e.error), (Estado::Enviado, Some(tx.hash.as_str()), None), "m{i}");
        }
        // Con nonces seguidos: ninguno pisa a otro.
        let nonces: Vec<u64> = nodo(ANVIL).pedidos.iter().filter(|p| p.0 == "eth_sendRawTransaction").map(|p| nonce_de(p.1[0].as_str().unwrap())).collect();
        assert_eq!(nonces, [0, 1, 2, 3, 4, 5]);
        // Lo que se le pide al nodo por un envío no se mezcla con lo del siguiente: nonce, estimar y mandar, seis veces.
        let pasos: Vec<String> =
            nodo(ANVIL).pedidos.iter().map(|p| p.0.clone()).filter(|m| ["eth_getTransactionCount", "eth_estimateGas", "eth_sendRawTransaction"].contains(&m.as_str())).collect();
        assert_eq!(pasos, ["eth_getTransactionCount", "eth_estimateGas", "eth_sendRawTransaction"].repeat(6));
        // Se minan y la lectura confirma los de cada sala en la suya.
        banco::rondas(2);
        banco::minar(ANVIL);
        banco::rondas(2);
        esperar(pasada(ANVIL));
        for (i, sala) in orden.iter().enumerate() {
            assert_eq!(entrada(*sala, &format!("m{i}")).estado, Estado::Confirmado, "m{i}");
        }
        let textos = |id: u64| con(|m| m.ver(id).unwrap().historial.iter().map(|e| e.texto.clone()).collect::<Vec<_>>());
        assert_eq!((textos(a), textos(b)), (vec!["m0".to_string(), "m2".into(), "m5".into()], vec!["m1".to_string(), "m3".into(), "m4".into()]));
        // Una nota de voz en una y un texto en la otra, a la vez: igual.
        let local = enviar_audio(a, 1, 30, vec![0x5a; 900]).unwrap();
        enviar_texto(b, "mientras").unwrap();
        banco::hasta(|| en_cola() == 0 && ocupadas() == 0);
        banco::rondas(2);
        banco::minar(ANVIL);
        banco::rondas(2);
        esperar(pasada(ANVIL));
        assert_eq!(entrada(b, "mientras").estado, Estado::Confirmado);
        let nota = con(|m| m.ver(a).unwrap().historial.last().cloned()).unwrap();
        assert_eq!((nota.clase, nota.estado), (Clase::Audio, Estado::Confirmado));
        assert!(motor::audio_pendiente(local).is_none(), "confirmada: sus bytes ya no hacen falta");
        assert_eq!(nodo(ANVIL).pedidos.iter().filter(|p| p.0 == "eth_sendRawTransaction").map(|p| nonce_de(p.1[0].as_str().unwrap())).collect::<Vec<_>>(), (0..8).collect::<Vec<u64>>());
        banco::cerrar();
    }

    #[test]
    fn nota_de_voz() {
        let (registro, id, _ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let nota = vec![0x5a; 3_000];
        assert!(enviar_audio(id, 1, 42, vec![]).is_err());
        let local = enviar_audio(id, 1, 42, nota.clone()).unwrap();
        assert_eq!(audio_pendiente(local), Some(nota.clone()));
        banco::ronda();
        // Salió en una sola tx; ya se puede escuchar por su hash.
        let tx = nodo(ANVIL).txs[0].clone();
        assert!(tx.datos.len() > 3_000 && tx.para == dir_sala(id));
        assert_eq!(*registro.audios.borrow(), [(id, vec![AudioLeido { tx: tx.hash.clone(), marca: hex::encode(&tx.datos[..8]), codec: 1, bytes: nota.clone() }])]);
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.clase, e.estado, e.audio.map(|v| (v.codec, v.ds, v.bytes))), (Clase::Audio, Estado::Enviado, Some((1, 42, 3_000))));
        // Mientras no se confirme, los bytes siguen en memoria.
        assert!(audio_pendiente(local).is_some());
        banco::minar(ANVIL);
        banco::rondas(2);
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| m.ver(id).unwrap().historial[0].estado), Estado::Confirmado);
        assert_eq!(audio_pendiente(local), None);
        assert_eq!(registro.audios.borrow().len(), 2);

        // Una nota que falló se reenvía mientras la app siga abierta; después, hay que grabarla de nuevo.
        nodo(ANVIL).fallas.insert("eth_estimateGas".into(), "execution reverted".into());
        let local = enviar_audio(id, 2, 10, nota.clone()).unwrap();
        banco::ronda();
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Fallo);
        nodo(ANVIL).fallas.clear();
        assert_eq!(esperar(reintentar(id, local)), Reenvio::EnCola);
        banco::ronda();
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Enviado);
        con(|m| m.recibo(id, local, &nodo(ANVIL).txs[1].hash.clone(), Some((None, false))));
        soltar_audio(local);
        assert_eq!(esperar(reintentar(id, local)), Reenvio::SinAudio);
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Fallo);
        // Borrar la sala suelta lo que quedaba en memoria.
        let otra = enviar_audio(id, 1, 5, vec![1; 10]).unwrap();
        motor::borrar(id).unwrap();
        assert_eq!((audio_pendiente(otra), en_cola()), (None, 0));
        banco::rondas(2);
        assert_eq!((en_cola(), ocupadas()), (0, 0));
        assert_eq!(nodo(ANVIL).txs.len(), 2);
        banco::cerrar();
    }

    #[test]
    fn imagen() {
        let (registro, id, _ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let datos = vec![0x5a; 3_000];
        assert!(enviar_imagen(id, 1, 512, 384, vec![]).is_err());
        let local = enviar_imagen(id, 1, 512, 384, datos.clone()).unwrap();
        assert_eq!((imagen_pendiente(local), audio_pendiente(local)), (Some(datos.clone()), None));
        banco::ronda();
        // Salió en una sola tx, a la sala; ya se la encuentra por su hash.
        assert_eq!(nodo(ANVIL).txs.len(), 1);
        let tx = nodo(ANVIL).txs[0].clone();
        assert!(tx.datos.len() > 3_000 && tx.para == dir_sala(id));
        let leida = ImagenLeida { tx: tx.hash.clone(), marca: hex::encode(&tx.datos[..8]), formato: 1, ancho: 512, alto: 384, datos: datos.clone() };
        assert_eq!(*registro.imagenes.borrow(), [(id, vec![leida])]);
        assert!(registro.audios.borrow().is_empty());
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.clase, e.estado, e.imagen.map(|f| (f.formato, f.ancho, f.alto, f.bytes))), (Clase::Imagen, Estado::Enviado, Some((1, 512, 384, 3_000))));
        // Mientras no se confirme, los datos siguen en memoria.
        assert!(imagen_pendiente(local).is_some());
        banco::minar(ANVIL);
        banco::rondas(2);
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| m.ver(id).unwrap().historial[0].estado), Estado::Confirmado);
        assert_eq!(imagen_pendiente(local), None);
        assert_eq!(registro.imagenes.borrow().len(), 2);

        // Una imagen que falló se reenvía mientras la app siga abierta; después, hay que elegirla de nuevo.
        nodo(ANVIL).fallas.insert("eth_estimateGas".into(), "execution reverted".into());
        let local = enviar_imagen(id, 1, 40, 30, datos.clone()).unwrap();
        banco::ronda();
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Fallo);
        nodo(ANVIL).fallas.clear();
        assert_eq!(esperar(reintentar(id, local)), Reenvio::EnCola);
        banco::ronda();
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Enviado);
        con(|m| m.recibo(id, local, &nodo(ANVIL).txs[1].hash.clone(), Some((None, false))));
        soltar_adjunto(local);
        assert_eq!(esperar(reintentar(id, local)), Reenvio::SinImagen);
        assert_eq!(con(|m| m.ver(id).unwrap().historial[1].estado), Estado::Fallo);
        // Borrar la sala suelta lo que quedaba en memoria.
        let otra = enviar_imagen(id, 1, 40, 30, vec![1; 10]).unwrap();
        motor::borrar(id).unwrap();
        assert_eq!((imagen_pendiente(otra), en_cola()), (None, 0));
        banco::rondas(2);
        assert_eq!((en_cola(), ocupadas()), (0, 0));
        assert_eq!(nodo(ANVIL).txs.len(), 2);
        banco::cerrar();
    }

    #[test]
    fn salir_y_retirar() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        esperar(pasada(ANVIL));
        // El aviso no sale (el nodo no contesta): la sala queda, y el error dice por qué.
        nodo(ANVIL).fallas.insert("eth_estimateGas".into(), "no connection".into());
        assert_eq!(banco::correr(motor::salir(id)).err().as_deref(), Some("no connection"));
        assert!(con(|m| m.ver(id).is_some()));
        assert!(registro.avisos.borrow().is_empty());
        nodo(ANVIL).fallas.clear();

        // Retirar: no mientras hay mensajes saliendo de esa wallet.
        let destino = cadena::hex_dir(&[0x77; 20]);
        enviar_texto(id, "hola").unwrap();
        assert_eq!(esperar(motor::retirar(id, ANVIL, &destino)).err().as_deref(), Some("wait: messages are still going out"));
        banco::ronda();
        assert_eq!(esperar(motor::retirar(id, ANVIL, "0x12")).err().as_deref(), Some("not an address (0x and 40 hex)"));
        assert_eq!(esperar(motor::retirar(id, OTRA, &destino)).err().as_deref(), Some("no node for chain 777"));
        // Un retiro que falla, o que sale, deja libre la wallet.
        nodo(ANVIL).fallas.insert("eth_estimateGas".into(), "no connection".into());
        assert_eq!(esperar(motor::retirar(id, ANVIL, &destino)).err().as_deref(), Some("no connection"));
        nodo(ANVIL).fallas.clear();
        assert_eq!((en_cola(), ocupadas()), (0, 0));
        // Lo que se manda mientras el retiro está saliendo espera, y sale después.
        let hecho = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hecho.clone();
        banco::antes(move |_, metodo, _| {
            if metodo == "eth_estimateGas" && !h.replace(true) {
                enviar_texto(id, "durante").unwrap();
            }
        });
        let (hash, valor) = esperar(motor::retirar(id, ANVIL, &destino)).unwrap();
        banco::sin_gancho();
        assert!(hecho.get() && valor > 0 && valor < MUCHO);
        let tx = nodo(ANVIL).txs.last().cloned().unwrap();
        assert_eq!((tx.hash, tx.para, tx.datos.len(), tx.de), (hash, [0x77; 20], 0, wallet));
        assert_eq!((entrada(id, "durante").estado, en_cola(), ocupadas()), (Estado::Enviando, 1, 1));
        banco::ronda();
        assert_eq!((entrada(id, "durante").estado, en_cola(), ocupadas()), (Estado::Enviado, 0, 0));
        assert_eq!(nodo(ANVIL).txs.len(), 3);

        // Salir: avisa en la sala y recién entonces la borra. Los demás ven que se fue.
        banco::minar(ANVIL);
        esperar(pasada(ANVIL));
        banco::soltar_tareas();
        banco::correr(motor::salir(id)).unwrap();
        assert!(con(|m| m.almacen.salas.is_empty()));
        assert_eq!(banco::tareas(), 0);
        let aviso = nodo(ANVIL).txs.last().cloned().unwrap();
        let s = ana.m.ver(ana.id).unwrap();
        let hecho = s.recorrido.leer(0, &aviso.de, &aviso.datos, (200, 0));
        assert!(matches!(hecho, phunes_nucleo::sala5::Hecho::Mensaje { cuerpo: phunes_nucleo::sala5::Cuerpo::Salida, .. }));
        assert_eq!(aviso.para, s.lugar().unwrap().direccion);
        // Sobre una sala que ya no está: no queda nadie esperando para siempre.
        assert!(banco::correr(motor::salir(id)).is_err());
        let perdido = Envio { id, local: 1, carga: Carga::Salida };
        assert_eq!(esperar(encolar_y_esperar(perdido)).err().as_deref(), Some(SIN_SALA));
        assert_eq!((en_cola(), ocupadas()), (0, 0));
        let _ = &mut ana;
        banco::cerrar();
    }

    /// Un `mandar` que falla tarde no pisa el mensaje que ya volvió a la cola: sale una sola vez.
    #[test]
    fn fallo_tardio_no_duplica() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        esperar(pasada(ANVIL));
        // Bea escribe una vez, para que el admin conozca su llave y pueda dejarla adentro.
        enviar_texto(id, "hola").unwrap();
        banco::ronda();
        banco::minar(ANVIL);
        esperar(pasada(ANVIL));
        ana.lee();
        let cambio = ana.m.preparar_clave(ana.id, None, ahora()).unwrap();
        ana.lee();
        let clave = ana.m.sellar_envio(&cambio, None, ahora()).unwrap();
        // El `mandar` de "tarde" es lento. Mientras está en el nodo entra el cambio de clave, la lectura
        // termina el tramo, el mensaje se reenvía (queda en la cola, detrás) y recién ahí el nodo
        // rechaza la tx ya firmada.
        enviar_texto(id, "tarde").unwrap();
        let local = entrada(id, "tarde").local.unwrap();
        let hecho = Rc::new(std::cell::Cell::new(false));
        let h = hecho.clone();
        banco::antes(move |_, metodo, _| {
            if metodo == "eth_sendRawTransaction" && !h.replace(true) {
                // La lectura, con sus pasos a mano (el nodo de mentira está ocupado contestando este pedido).
                banco::llega(ANVIL, &clave);
                let cabeza = nodo(ANVIL).cabeza;
                con(|m| {
                    m.red_arriba(ANVIL, cabeza, ahora());
                    let p = m.pedido_control(id, cabeza).unwrap();
                    let carta = Carta { de: clave.de, datos: clave.datos.clone(), bloque: cabeza, indice: 0, tx: "0xc1".into(), hora: 0, prueba: Prueba::Falta };
                    m.aplicar_control(id, &p, Ok(Revision { hasta: cabeza, firme: cabeza, huella: None, cartas: vec![carta], falsas: vec![] }), cabeza, ahora());
                    let p = m.pedido_contenido(id, cabeza).unwrap();
                    m.aplicar_contenido(id, &p, Ok(Revision { hasta: p.hasta, firme: p.hasta, huella: None, cartas: vec![], falsas: vec![] }), cabeza, ahora());
                });
                assert_eq!(con(|m| m.ver(id).unwrap().en), 1);
                assert_eq!(entrada(id, "tarde").error.as_deref(), Some(CAMBIO));
                assert_eq!(esperar(reintentar(id, local)), Reenvio::EnCola);
                nodo(ANVIL).fallas.insert("eth_sendRawTransaction".into(), "rate limited".into());
            }
        });
        banco::ronda();
        banco::sin_gancho();
        nodo(ANVIL).fallas.clear();
        assert!(hecho.get());
        // El fallo era del sellado anterior: el mensaje sigue en la cola, sin rastro de él, y no se avisa.
        let e = entrada(id, "tarde");
        assert_eq!((e.estado, e.error, e.tx, e.marca), (Estado::Enviando, None, None, None));
        assert!(registro.avisos.borrow().is_empty());
        // Otro toque mientras espera: nada (antes preguntaba por la tx rechazada y lo encolaba otra vez).
        assert_eq!(esperar(reintentar(id, local)), Reenvio::Nada);
        assert_eq!(en_cola() + ocupadas(), 1);
        // Sale una vez, en el tramo nuevo, y la lectura lo confirma.
        esperar(pasada(ANVIL));
        banco::rondas(2);
        banco::minar(ANVIL);
        esperar(pasada(ANVIL));
        assert_eq!(nodo(ANVIL).txs.iter().filter(|t| t.de == wallet).count(), 2);
        let tardes: Vec<(Estado, u32)> = con(|m| m.ver(id).unwrap().historial.iter().filter(|e| e.texto == "tarde").map(|e| (e.estado, e.tramo)).collect());
        assert_eq!(tardes, [(Estado::Confirmado, 1)]);

        // El mismo envío dos veces en la cola es uno solo, y a quien espera el segundo se le dice.
        let repetido = con(|m| m.preparar_envio(id, Carga::Texto("una vez".into()), None)).unwrap();
        encolar(repetido.clone());
        encolar(repetido.clone());
        assert_eq!(en_cola(), 1);
        assert_eq!(esperar(encolar_y_esperar(repetido)).err().as_deref(), Some(YA_EN_COLA));
        banco::rondas(2);
        assert_eq!((nodo(ANVIL).txs.iter().filter(|t| t.de == wallet).count(), en_cola(), ocupadas()), (3, 0, 0));
        assert_eq!(entrada(id, "una vez").estado, Estado::Enviado);
        banco::cerrar();
    }

    #[test]
    fn mensaje_que_cruza_un_cambio() {
        // El admin cambia la clave; un mensaje de bea sellado antes se mina después: no cuenta.
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        // Bea escribe una vez, para que el admin conozca su llave.
        enviar_texto(id, "hola").unwrap();
        banco::ronda();
        banco::minar(ANVIL);
        esperar(pasada(ANVIL));
        ana.lee();
        assert_eq!(ana.m.ver(ana.id).unwrap().llaves.len(), 1);
        // Bea manda otro (queda pendiente) y el cambio de clave entra antes.
        enviar_texto(id, "tarde").unwrap();
        banco::ronda();
        assert_eq!(ana.m.ver(ana.id).unwrap().plantel(None).len(), 1);
        let envio = ana.m.preparar_clave(ana.id, None, ahora()).unwrap();
        ana.lee();
        let d = ana.m.sellar_envio(&envio, None, ahora()).unwrap();
        banco::llega(ANVIL, &d);
        banco::minar(ANVIL);
        banco::rondas(2);
        assert_eq!(entrada(id, "tarde").estado, Estado::Enviado);
        // La lectura aplica el cambio, termina el tramo viejo y el mensaje queda para reenviar.
        esperar(pasada(ANVIL));
        let s = con(|m| (m.ver(id).unwrap().en, m.ver(id).unwrap().recorrido.tramos.len(), m.ver(id).unwrap().recorrido.bloqueo.is_some()));
        assert_eq!(s, (1, 2, false));
        let e = entrada(id, "tarde");
        assert_eq!((e.estado, e.error.as_deref(), e.tramo), (Estado::Fallo, Some(CAMBIO), 0));
        // Un toque lo reenvía, sin preguntarle al nodo, sellado para el tramo nuevo.
        esperar(pasada(ANVIL));
        let antes = nodo(ANVIL).pedidos.len();
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::EnCola);
        assert!(nodo(ANVIL).pedidos[antes..].iter().all(|p| p.0 != "eth_getTransactionByHash"));
        banco::ronda();
        let e = entrada(id, "tarde");
        assert_eq!((e.estado, e.tramo), (Estado::Enviado, 1));
        banco::cerrar();
    }
}
