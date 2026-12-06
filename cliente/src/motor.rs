//! El motor: el modelo de toda la app y lo que anda solo (leer las cadenas, mandar). No conoce la
//! pantalla: le avisa por el `Oyente` que la pantalla instala. Corre en un
//! solo hilo, con la plataforma de ese hilo (`plataforma::instalar`).
//!
//! La pantalla lee el estado con `con` y cambia cosas con las funciones de acá. Ninguna de las dos
//! cosas se hace dentro de otro `con` (el modelo es uno solo y se presta de a uno).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use phunes_nucleo::sala5::{Adjunto, Lugar, limpiar_texto};

use crate::cadena::{self, R};
use crate::modelo::{
    self, AudioLeido, Carga, Clase, Eleccion, Entrada, Estado, ImagenLeida, Importado, Modelo, Nuevo, SalaLocal, Union, Zumbido, ahora,
};
use crate::red::Lector;
use crate::{envio, nodo, vigia};

pub use crate::envio::{Reenvio, audio_pendiente, imagen_pendiente, reintentar};
pub use crate::vigia::despertar;

/// La versión de la app (la del paquete para macOS la toma de acá: `app/instalar.sh`).
pub const VERSION_APP: &str = "6.5.0";

const SIN_SALA: &str = "room is gone";
const SIN_WALLET: &str = "wallet is gone";

/// Lo que la pantalla quiere saber del motor. Nunca se llama desde adentro de un `con`.
pub trait Oyente {
    /// Cambió el contenido (salas, mensajes, tramos): redibujar.
    fn tocar(&self);
    /// Cambió el estado de la red o un saldo.
    fn latir(&self);
    /// Un aviso corto para mostrar.
    fn avisar(&self, texto: &str, error: bool);
    /// Mensajes nuevos de otras personas en esa sala (para los no leídos y el aviso del sistema).
    fn nuevos(&self, sala: u64, mensajes: &[Nuevo]);
    /// Notas de voz que pasaron por la lectura o que acaban de salir, con su tx (para la caché de audio).
    fn audios(&self, _sala: u64, _notas: Vec<AudioLeido>) {}
    /// Imágenes que pasaron por la lectura o que acaban de salir, con su tx (para la caché de imágenes).
    fn imagenes(&self, _sala: u64, _fotos: Vec<ImagenLeida>) {}
    /// Zumbidos de ahora en esa sala: las wallets que los mandaron, sin repetir (para sacudir la
    /// ventana, sonar y avisar). No son mensajes: no cuentan como no leídos.
    fn zumbidos(&self, _sala: u64, _de: &[[u8; 20]]) {}
    /// La nota de voz (`Clase::Audio`) o la imagen (`Clase::Imagen`) propia `local` de esa sala salió en
    /// esa tx, en el marco de esa marca: lo que se tenga de ella bajo su `local` pasa a su tx. Llega
    /// antes que `audios` o `imagenes` con ella.
    fn salio(&self, _sala: u64, _local: u64, _tx: &str, _marca: &str, _clase: Clase) {}
}

thread_local! {
    static M: RefCell<Modelo> = RefCell::new(Modelo::default());
    static OYENTE: RefCell<Option<Rc<dyn Oyente>>> = const { RefCell::new(None) };
    static ANDANDO: Cell<bool> = const { Cell::new(false) };
    /// Sala → la tx del mensaje al que responde lo próximo que se mande en ella (`responder`). Como lo
    /// escrito sin mandar: vive lo que la app abierta.
    static RESPUESTAS: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
}

/// El modelo de la app. No anidar: `f` no puede llamar a `con` ni a nada del motor.
pub fn con<T>(f: impl FnOnce(&mut Modelo) -> T) -> T {
    M.with(|m| f(&mut m.borrow_mut()))
}

/// Como `con`, para lo que guarda por dentro: si un guardado falló, lo avisa (una vez por racha).
pub fn con_aviso<T>(f: impl FnOnce(&mut Modelo) -> T) -> T {
    let (t, falla) = con(|m| {
        let t = f(m);
        (t, m.falla_de_guardado())
    });
    if let Some(e) = falla {
        avisar(&e, true);
    }
    t
}

/// La pantalla se anota para recibir los avisos del motor.
pub fn escuchar(oyente: Rc<dyn Oyente>) {
    OYENTE.with(|o| *o.borrow_mut() = Some(oyente));
}

fn oyente() -> Option<Rc<dyn Oyente>> {
    OYENTE.with(|o| o.borrow().clone())
}

pub(crate) fn tocar() {
    if let Some(o) = oyente() {
        o.tocar();
    }
}

pub(crate) fn latir() {
    if let Some(o) = oyente() {
        o.latir();
    }
}

pub(crate) fn avisar(texto: &str, error: bool) {
    if let Some(o) = oyente() {
        o.avisar(texto, error);
    }
}

pub(crate) fn nuevos(sala: u64, mensajes: &[Nuevo]) {
    if let Some(o) = oyente() {
        o.nuevos(sala, mensajes);
    }
}

pub(crate) fn zumbidos(sala: u64, leidos: &[Zumbido]) {
    let mut de: Vec<[u8; 20]> = vec![];
    for z in leidos {
        if !de.contains(&z.de) {
            de.push(z.de);
        }
    }
    if let Some(o) = oyente() {
        o.zumbidos(sala, &de);
    }
}

pub(crate) fn audios(sala: u64, notas: Vec<AudioLeido>) {
    if let Some(o) = oyente() {
        o.audios(sala, notas);
    }
}

pub(crate) fn imagenes(sala: u64, fotos: Vec<ImagenLeida>) {
    if let Some(o) = oyente() {
        o.imagenes(sala, fotos);
    }
}

pub(crate) fn salio(sala: u64, local: u64, tx: &str, marca: &str, clase: Clase) {
    if let Some(o) = oyente() {
        o.salio(sala, local, tx, marca, clase);
    }
}

/// Deja corriendo una tarea en este hilo (la plataforma la lleva). Nunca desde adentro de un `con`.
pub fn lanzar(f: impl Future<Output = ()> + 'static) {
    crate::plataforma::actual().lanzar(Box::pin(f));
}

pub(crate) fn sin_nodo(cadena: u64) -> String {
    format!("no node for chain {cadena}")
}

/// El texto para mostrar de un `Entrada::error`: los códigos (`modelo::CAMBIO` y demás) en inglés;
/// cualquier otro valor ya es un texto (del nodo, o un rechazo) y vuelve igual.
pub fn texto_de_error(error: &str) -> &str {
    match error {
        modelo::CAMBIO => "room changed: send again",
        modelo::REVIRTIO => "transaction failed",
        modelo::SIN_CONFIRMAR => "not confirmed",
        modelo::SIN_SINCRONIZAR => "room is not synced",
        modelo::CERRADA => "app closed before sending",
        otro => otro,
    }
}

// ───────────── arranque ─────────────

/// Abre lo guardado con la contraseña (o lo crea, si es la primera vez) y arranca el motor.
pub fn entrar(contrasena: &str, primera_vez: bool) -> R<()> {
    let abierto = if primera_vez { modelo::crear(contrasena)? } else { modelo::abrir(contrasena)? };
    con(|m| {
        // Al abrir se limpia lo que ya no va (`Modelo::al_abrir`): si cambió algo, queda guardado.
        let cambio = m.instalar(abierto);
        if primera_vez {
            return m.guardar();
        }
        if cambio {
            m.guardar_anotando();
        }
        Ok(())
    })?;
    arrancar();
    Ok(())
}

// ───────────── respaldo ─────────────

/// "export chats": el texto del respaldo (las claves de todo, cerradas con tu contraseña).
pub fn exportar_respaldo() -> R<String> {
    con(|m| m.exportar_respaldo(ahora()))
}

/// Lo que pasó al importar un respaldo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Importe {
    Hecho(Importado),
    /// No lo cerró la clave de este dispositivo: pedir la contraseña del respaldo y llamar de nuevo.
    FaltaContrasena,
}

/// "import chats": suma un respaldo a lo que hay acá. Si lo cerró la clave de este dispositivo (la misma
/// sal y los mismos parámetros), se abre con la que está en memoria y `contrasena` no se usa; si no,
/// hace falta la contraseña con que se hizo.
pub fn importar_respaldo(texto: &str, contrasena: Option<&str>) -> R<Importe> {
    let sobre = modelo::leer_sobre(texto)?;
    let propia = con(|m| if sobre.de_esta_clave(m) { m.clave_local.clone() } else { None });
    let respaldo = match (propia, contrasena) {
        // Con la clave de acá no puede ser otra contraseña: si no abre, al texto le falta o le sobra algo.
        (Some(clave), _) => sobre.abrir(&clave).map_err(|e| if e == modelo::CONTRASENA { modelo::NO_ES_RESPALDO.to_string() } else { e })?,
        (None, Some(contrasena)) if !contrasena.is_empty() => sobre.abrir(&*sobre.derivar(contrasena)?)?,
        (None, _) => return Ok(Importe::FaltaContrasena),
    };
    let hecho = con(|m| m.importar_respaldo(respaldo, ahora()))?;
    vigia::despertar();
    tocar();
    latir();
    Ok(Importe::Hecho(hecho))
}

/// "restore backup", en un dispositivo sin nada guardado: abre el respaldo con su contraseña, crea lo
/// guardado de acá con esa misma contraseña y lo que trae el respaldo, y arranca el motor. Si algo
/// falla no queda nada (ni en memoria ni guardado).
pub fn restaurar(texto: &str, contrasena: &str) -> R<Importado> {
    let sobre = modelo::leer_sobre(texto)?;
    let clave = sobre.derivar(contrasena)?;
    let respaldo = sobre.abrir(&clave)?;
    let abierto = modelo::crear_de_respaldo(&sobre, clave, contrasena)?;
    let hecho = con(|m| {
        m.instalar(abierto);
        let r = m.importar_respaldo(respaldo, ahora()).and_then(|hecho| m.guardar().map(|_| hecho));
        if r.is_err() {
            *m = Modelo::default();
        }
        r
    })?;
    arrancar();
    Ok(hecho)
}

/// Con el modelo ya instalado: a leer las cadenas y a esperar los recibos que quedaron pendientes. Una
/// sola vez.
pub fn arrancar() {
    if ANDANDO.replace(true) {
        return;
    }
    lanzar(vigia::vigilar());
    envio::retomar_recibos();
}

// ───────────── salas ─────────────

/// El nodo de esa cadena, después de comprobar que es de esa cadena.
async fn nodo_de(chain_id: u64) -> R<Lector> {
    let l = con(|m| m.lector(chain_id)).ok_or_else(|| sin_nodo(chain_id))?;
    let real = cadena::chain_id(&l).await?;
    if real != chain_id {
        return Err(format!("node is on chain {real}"));
    }
    Ok(l)
}

/// Agrega (o cambia) tu nodo para una cadena, después de comprobar que es de esa cadena.
pub async fn poner_nodo(chain_id: u64, url: &str) -> R<()> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("node URL must start with https://".into());
    }
    let real = cadena::chain_id(&Lector(url.to_string())).await?;
    if real != chain_id {
        return Err(format!("that node is on chain {real}, not {chain_id}"));
    }
    con(|m| {
        let antes = m.almacen.nodos.insert(chain_id, url.to_string());
        if let Err(e) = m.guardar() {
            match antes {
                Some(antes) => m.almacen.nodos.insert(chain_id, antes),
                None => m.almacen.nodos.remove(&chain_id),
            };
            return Err(e);
        }
        m.verificadas.insert(chain_id);
        Ok(())
    })?;
    vigia::despertar();
    latir();
    Ok(())
}

/// Saca tu nodo de una cadena (queda el de fábrica, si hay).
pub fn quitar_nodo(chain_id: u64) -> R<()> {
    let r = con(|m| {
        m.almacen.nodos.remove(&chain_id);
        m.verificadas.remove(&chain_id);
        m.guardar()
    });
    latir();
    r
}

/// Sala nueva en esa cadena, con una wallet de la lista o con una nueva. Se lee desde la cabeza.
pub async fn crear_sala(nombre: &str, chain_id: u64, wallet: &Eleccion) -> R<u64> {
    crear(nombre, chain_id, wallet, false).await
}

/// Como `crear_sala`; `canal` = solo esa wallet escribe (un canal: los demás leen).
pub async fn crear(nombre: &str, chain_id: u64, wallet: &Eleccion, canal: bool) -> R<u64> {
    con(|m| m.nombre_libre(nombre, None))?;
    // Una wallet nueva se hace acá y entra a la lista recién con la sala: si algo falla, no queda.
    let wallet = con(|m| m.elegir(wallet))?;
    let l = nodo_de(chain_id).await?;
    let cabeza = cadena::cabeza(&l).await?;
    let id = con(|m| if canal { m.crear_canal(nombre, chain_id, cabeza, wallet) } else { m.crear_sala(nombre, chain_id, cabeza, wallet) })?;
    vigia::despertar();
    tocar();
    Ok(id)
}

/// Charla de a dos nueva en esa cadena (desde 6.3): entre una wallet de la lista (o una nueva) y `otro`,
/// una dirección (0x y 40 hex). Solo esas dos wallets la leen y escriben, y no tiene invitación: la otra
/// persona crea la suya con tu dirección. `nombre` vacío = como agendaste a `otro`, o su dirección corta.
/// Empieza esperando (`SalaLocal::esperando`) hasta que estén en la cadena el saludo de una de las dos y
/// la respuesta de la otra (`saludar`): de ahí sale su secreto (ECDH y FrodoKEM).
pub async fn crear_directo(nombre: &str, chain_id: u64, wallet: &Eleccion, otro: &str) -> R<u64> {
    let otro = cadena::parsear_dir(otro)?;
    // Sin nombre, el de `otro` (lo pone `Modelo::crear_directo`); con uno, que esté libre antes de pedir nada.
    if !nombre.trim().is_empty() {
        con(|m| m.nombre_libre(nombre, None))?;
    }
    let wallet = con(|m| m.elegir(wallet))?;
    // El nodo tiene que andar (y ser de esa cadena) antes de que la charla entre.
    let l = nodo_de(chain_id).await?;
    cadena::cabeza(&l).await?;
    let id = con(|m| m.crear_directo(nombre, chain_id, wallet, &otro))?;
    vigia::despertar();
    tocar();
    Ok(id)
}

/// El paso que te toca del saludo de una charla de a dos que espera (`Modelo::paso_de_saludo`): una tx
/// a la dirección de la charla con tu saludo (tu clave pública de FrodoKEM, unos 16 kB) o, si la otra
/// wallet saludó primero, con tu respuesta (lo encapsulado para su clave, otros 16 kB). Con las dos en la
/// cadena, la charla queda armada de los dos lados. Sale por la cola de tu wallet; cómo terminó se dice
/// con un aviso (`hi sent`, o por qué no salió).
pub fn saludar(id: u64) -> R<()> {
    let envio = con_aviso(|m| m.preparar_saludo(id))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// Lo que pasó al pegar una invitación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unido {
    Sala(Union),
    /// No hay nodo para esa cadena: pedir la URL de uno y llamar de nuevo con `nodo`.
    FaltaNodo(u64),
}

/// Lo escrito donde va el nodo de una cadena: una URL, o un código `PHUNES-NODE:` (que tiene que ser de
/// esa cadena). Devuelve la URL.
fn url_de_nodo(texto: &str, chain_id: u64) -> R<String> {
    match nodo::leer_codigo(texto) {
        Some((c, url)) if c == chain_id => Ok(url),
        Some((c, _)) => Err(format!("that node is for chain {c}, not {chain_id}")),
        None if nodo::parece_codigo(texto) => Err("node code has an error".into()),
        None => Ok(texto.trim().to_string()),
    }
}

/// Pegar una invitación (`PHUNES:`). Si la sala ya está, se actualiza y lo
/// demás no se usa. Si es nueva: `nombre` vacío = su dirección, `wallet` = con cuál se entra, `nodo`
/// = la URL de un nodo (o su código `PHUNES-NODE:`), solo si falta el de esa cadena: uno que ya está no
/// se reemplaza.
pub async fn unir(invitacion: &str, nombre: &str, wallet: &Eleccion, nodo: &str) -> R<Unido> {
    let otra = modelo::leer_invitacion(invitacion)?;
    let ya_esta = con(|m| m.sala_de(&otra.id_sala)).is_some();
    let mut nombre = nombre.trim().to_string();
    if !ya_esta {
        let lugar = otra.tramos.last().map(|t| t.lugar).ok_or("invite has an error")?;
        if nombre.is_empty() {
            nombre = format!("room {}", cadena::checksum(&lugar.direccion).chars().take(8).collect::<String>());
        }
        con(|m| m.nombre_libre(&nombre, None))?;
        // La wallet se revisa antes de pedir nada.
        con(|m| m.revisar(wallet))?;
        if con(|m| m.lector(lugar.chain_id)).is_none() {
            if nodo.trim().is_empty() {
                return Ok(Unido::FaltaNodo(lugar.chain_id));
            }
            poner_nodo(lugar.chain_id, &url_de_nodo(nodo, lugar.chain_id)?).await?;
        }
    }
    let union = con_aviso(|m| m.unir(invitacion, &nombre, wallet))?;
    vigia::despertar();
    tocar();
    Ok(Unido::Sala(union))
}

/// Leer de nuevo: `Some(b)` = el contenido del tramo actual desde el bloque `b`; `None` = todo.
pub fn releer(id: u64, desde: Option<u64>) -> R<()> {
    let r = con(|m| m.releer(id, desde));
    vigia::despertar();
    tocar();
    r
}

/// Borra la sala de este dispositivo, sin avisar en ella.
pub fn borrar(id: u64) -> R<()> {
    no_responder(id);
    let locales: Vec<u64> = con(|m| m.ver(id).map(|s| s.historial.iter().filter_map(|e| e.local).collect())).unwrap_or_default();
    envio::olvidar_sala(id, &locales);
    let r = con(|m| m.borrar(id));
    tocar();
    r
}

/// Borrar la sala avisando antes en ella que te fuiste. Si el aviso no sale, la sala queda y el
/// error dice por qué, en un texto para mostrar (la pantalla ofrece `borrar`, sin avisar). Un canal no
/// lleva avisos de salida, ni una charla de a dos que todavía no puede escribir: se borra y listo.
pub async fn salir(id: u64) -> R<()> {
    if con(|m| m.ver(id).is_some_and(|s| s.es_canal() || s.esperando().is_some())) {
        return borrar(id);
    }
    let envio = con_aviso(|m| m.preparar_envio(id, Carga::Salida, None))?;
    envio::encolar_y_esperar(envio).await.map_err(|e| texto_de_error(&e).to_string())?;
    borrar(id)
}

/// Saca lo que tiene tu wallet de esa sala en esa cadena hacia `destino`: (hash, valor).
pub async fn retirar(id: u64, chain_id: u64, destino: &str) -> R<(String, u128)> {
    let de = con(|m| m.ver(id).map(|s| s.mi_wallet)).ok_or(SIN_SALA)?;
    retirar_de(&de, chain_id, destino).await
}

/// Saca lo que tiene esa wallet tuya en esa cadena hacia `destino`: (hash, valor). Mientras tanto no
/// sale nada más de ella (las salas que la usan esperan).
pub async fn retirar_de(wallet: &[u8; 20], chain_id: u64, destino: &str) -> R<(String, u128)> {
    let a = cadena::parsear_dir(destino)?;
    let (clave, de) = con(|m| m.almacen.wallet(wallet).map(|w| (w.clave.clone(), w.direccion))).ok_or(SIN_WALLET)?;
    let l = nodo_de(chain_id).await?;
    envio::a_solas(de, cadena::retirar(&l, &clave, &de, chain_id, a)).await
}

// ───────────── tus wallets y tu agenda ─────────────

/// Una wallet nueva en tu lista (`texto` vacío) o una tuya (su frase semilla o su clave privada), con
/// ese nombre (vacío = "wallet N"). Devuelve su dirección.
pub fn sumar_wallet(texto: &str, nombre: &str) -> R<[u8; 20]> {
    let r = con(|m| m.sumar_wallet(texto, nombre));
    tocar();
    r
}

/// Cambia el nombre de una wallet tuya (solo se ve acá).
pub fn nombrar_wallet(wallet: &[u8; 20], nombre: &str) -> R<()> {
    let r = con(|m| m.nombrar_wallet(wallet, nombre));
    tocar();
    r
}

/// Saca una wallet de tu lista. No si la usa alguna sala, ni mientras sale algo de ella.
pub fn quitar_wallet(wallet: &[u8; 20]) -> R<()> {
    if envio::ocupada(wallet) {
        return Err("wait: something is still going out".into());
    }
    let r = con(|m| m.quitar_wallet(wallet));
    tocar();
    r
}

/// Agenda a esa wallet con ese nombre (vacío = la saca de la agenda): así se la ve en todas las salas.
pub fn agendar(wallet: &[u8; 20], nombre: &str) -> R<()> {
    let r = con(|m| m.agendar(wallet, nombre));
    tocar();
    r
}

// ───────────── temas ─────────────

/// Los temas importados (los de fábrica están en `tema::de_fabrica`).
pub fn temas() -> Vec<crate::tema::Tema> {
    con(|m| m.almacen.temas())
}

/// "import" de un tema: lo lee (estricto: `tema::leer`) y lo guarda con los importados (uno con el mismo
/// nombre se reemplaza). Si no se puede guardar, todo queda como estaba. Devuelve el tema, para elegirlo.
pub fn importar_tema(texto: &str) -> R<crate::tema::Tema> {
    let t = crate::tema::leer(texto)?;
    con(|m| {
        let antes = m.almacen.temas.clone();
        m.almacen.sumar_tema(&t)?;
        m.guardar().inspect_err(|_| m.almacen.temas = antes)
    })?;
    Ok(t)
}

/// "delete" de un tema importado.
pub fn quitar_tema(nombre: &str) -> R<()> {
    con(|m| {
        let antes = m.almacen.temas.clone();
        if !m.almacen.quitar_tema(nombre) {
            return Ok(());
        }
        m.guardar().inspect_err(|_| m.almacen.temas = antes)
    })
}

// ───────────── responder ─────────────

/// Lo próximo que se mande en esa sala (un texto, una nota de voz o una imagen) responde al mensaje
/// cuya tx es `tx`. Solo a uno que ya está en la cadena, y no en una sala de la que quedaste afuera.
pub fn responder(id: u64, tx: &str) -> R<()> {
    con(|m| {
        let s = m.ver(id).ok_or(SIN_SALA)?;
        let esta = modelo::referencia_de(tx).and_then(|r| s.respondido(r)).is_some_and(Entrada::respondible);
        if esta && s.recorrido.bloqueo.is_none() { Ok(()) } else { Err(modelo::SIN_ORIGINAL.to_string()) }
    })?;
    RESPUESTAS.with(|r| r.borrow_mut().insert(id, tx.to_string()));
    Ok(())
}

/// Lo próximo que se mande en esa sala ya no responde a nada. Devuelve si respondía a algo.
pub fn no_responder(id: u64) -> bool {
    RESPUESTAS.with(|r| r.borrow_mut().remove(&id)).is_some()
}

/// La tx del mensaje al que responde lo próximo que se mande en esa sala. Si ese mensaje ya no está
/// en el historial (o la sala no está), no se responde a nada.
pub fn respondiendo(id: u64) -> Option<String> {
    let tx = RESPUESTAS.with(|r| r.borrow().get(&id).cloned())?;
    let esta = con(|m| m.ver(id).is_some_and(|s| modelo::referencia_de(&tx).and_then(|r| s.respondido(r)).is_some_and(Entrada::respondible)));
    if !esta {
        no_responder(id);
        return None;
    }
    Some(tx)
}

/// Pone un envío en el historial como respuesta a lo que se esté respondiendo en esa sala (`responder`),
/// que con eso queda contestado: lo que siga no responde a nada. Si no sale, lo que se respondía queda.
fn preparar(id: u64, carga: Carga, adjunto: Option<&[u8]>) -> R<modelo::Envio> {
    let a = respondiendo(id);
    let envio = con_aviso(|m| m.preparar_respuesta(id, carga, adjunto, a.as_deref()))?;
    no_responder(id);
    Ok(envio)
}

// ───────────── mandar ─────────────

/// Lo escrito en la caja, como va a salir (y como lo van a leer): sin blancos a los lados, con sus saltos
/// de línea y limpio (`limpiar_texto`). Su largo en bytes es el que cuenta para el tope.
pub fn texto_listo(texto: &str) -> String {
    limpiar_texto(texto.trim())
}

/// Un mensaje de texto (hasta `MAX_TEXTO5` bytes, con sus saltos de línea): queda en el historial y
/// sale por la cola de su wallet, en una transacción.
pub fn enviar_texto(id: u64, texto: &str) -> R<()> {
    let envio = preparar(id, Carga::Texto(texto_listo(texto)), None)?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// Un mensaje de texto como `enviar_texto`, que responde al mensaje cuya tx es `a` (si hay), y espera a
/// que salga: el hash de su transacción, o por qué no salió (en un texto para mostrar). Lo que pase
/// después (el recibo, la confirmación de la lectura) queda en su entrada, como siempre.
pub async fn mandar_texto(id: u64, texto: &str, a: Option<&str>) -> R<String> {
    let envio = con_aviso(|m| m.preparar_respuesta(id, Carga::Texto(texto_listo(texto)), None, a))?;
    tocar();
    envio::encolar_y_esperar(envio).await.map_err(|e| texto_de_error(&e).to_string())
}

/// Una nota de voz (`ds` = duración en décimas de segundo). Los bytes quedan en memoria hasta que la
/// lectura la confirme, para poder reenviarla. Devuelve su `local`.
pub fn enviar_audio(id: u64, codec: u8, ds: u16, bytes: Vec<u8>) -> R<u64> {
    let envio = preparar(id, Carga::Audio { codec, ds }, Some(&bytes))?;
    let local = envio.local;
    envio::guardar_audio(local, bytes);
    envio::encolar(envio);
    tocar();
    Ok(local)
}

/// Una imagen ya reducida, en 1 bit y comprimida (`imagen::comprimir`). Los datos quedan en memoria
/// hasta que la lectura la confirme, para poder reenviarla. Devuelve su `local`.
pub fn enviar_imagen(id: u64, formato: u8, ancho: u16, alto: u16, datos: Vec<u8>) -> R<u64> {
    let envio = preparar(id, Carga::Imagen { formato, ancho, alto }, Some(&datos))?;
    let local = envio.local;
    envio::guardar_imagen(local, datos);
    envio::encolar(envio);
    tocar();
    Ok(local)
}

/// Una nota de voz o una imagen en varias transacciones (`partes::va_en_partes`): una entrada y un
/// envío por marco, todos a la cola de su wallet de una vez (salen seguidos). El adjunto queda en memoria
/// hasta que la lectura confirme todos sus marcos (para reenviar lo que falte). Devuelve su `local`.
pub fn enviar_largo(id: u64, adjunto: Adjunto, datos: Vec<u8>) -> R<u64> {
    let a = respondiendo(id);
    let envios = con_aviso(|m| m.preparar_largo(id, adjunto, &datos, a.as_deref()))?;
    no_responder(id);
    let local = envios.first().map(|e| e.local).ok_or("nothing to send")?;
    match adjunto {
        Adjunto::Audio { .. } => envio::guardar_audio(local, datos),
        Adjunto::Imagen { .. } => envio::guardar_imagen(local, datos),
    }
    for envio in envios {
        envio::encolar(envio);
    }
    tocar();
    Ok(local)
}

/// Un zumbido: llama la atención de los demás sin dejar nada en el chat. Sale por la cola de su wallet,
/// como cualquier envío (cada uno es una transacción: no tiene tope ni espera). Cómo terminó se dice
/// con un aviso: `nudge sent` cuando la cadena lo confirma, o por qué no salió.
pub fn enviar_zumbido(id: u64) -> R<()> {
    let envio = con_aviso(|m| m.preparar_envio(id, Carga::Zumbido, None))?;
    envio::encolar(envio);
    Ok(())
}

/// Un acuse de lectura: les dice a los demás que leíste hasta el mensaje cuya tx es `tx` (ese y todo lo
/// anterior) sin dejar nada en el chat. Sale por la cola de su wallet, en el marco más chico. Hasta que
/// la lectura lo vea cuenta como saliendo (`Modelo::leido_hasta`); si no sale, se avisa.
pub fn enviar_acuse(id: u64, tx: &str) -> R<()> {
    let envio = con_aviso(|m| m.preparar_acuse(id, tx))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// S7: mudar la sala a `direccion` en `chain_id` (`direccion` vacía = la de fábrica). Antes de firmar
/// comprueba el nodo de esa cadena, que la dirección no tenga código, que tu wallet pueda mandar ahí y
/// toma la cabeza de esa cadena como bloque de inicio. Queda como el cambio pendiente de la sala.
pub async fn mudar(id: u64, chain_id: u64, direccion: &str) -> R<()> {
    let (lugar, de_fabrica, wallet) = con(|m| -> R<(Lugar, bool, [u8; 20])> {
        let s = m.puede_cambiar(id)?;
        let fabrica = s.recorrido.dir_siguiente(chain_id).ok_or("only the room creator can do that")?;
        let texto = if direccion.trim().is_empty() { cadena::hex_dir(&fabrica) } else { direccion.to_string() };
        let (lugar, de_fabrica) = s.destino(chain_id, &texto)?;
        Ok((lugar, de_fabrica, s.mi_wallet))
    })?;
    let l = nodo_de(chain_id).await?;
    if !de_fabrica && cadena::codigo(&l, &lugar.direccion).await? {
        return Err("that address is a contract".into());
    }
    cadena::probar_envio(&l, &wallet, chain_id, &lugar.direccion).await.map_err(|e| match e.as_str() {
        cadena::SIN_GAS => format!("no gas on {}: fund your wallet there", modelo::nombre_medio(chain_id)),
        _ => e,
    })?;
    let desde = cadena::cabeza(&l).await?;
    let envio = con_aviso(|m| m.preparar_mudanza(id, lugar, desde, ahora()))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// S6: clave nueva para los que se quedan. `sin` = la wallet que se saca ("remove"); `None` = "new key".
pub fn cambiar_clave(id: u64, sin: Option<[u8; 20]>) -> R<()> {
    let envio = con_aviso(|m| m.preparar_clave(id, sin, ahora()))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// Canal: los autores pasan a ser estos (direcciones; el creador decide, en un tramo nuevo).
pub fn cambiar_autores(id: u64, autores: &[[u8; 20]]) -> R<()> {
    let envio = con_aviso(|m| m.preparar_autores(id, autores, ahora()))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// S8, "retry": manda de nuevo el cambio pendiente (los mismos bytes, si ya se selló).
pub fn reintentar_cambio(id: u64) -> R<()> {
    let envio = con_aviso(|m| m.reintentar_intento(id, ahora()))?;
    envio::encolar(envio);
    tocar();
    Ok(())
}

/// S8, "cancel": solo mientras el cambio no se selló.
pub fn cancelar_cambio(id: u64) -> R<()> {
    con(|m| m.cancelar_intento(id))?;
    envio::quitar_cambios(id);
    tocar();
    Ok(())
}

/// S9, "move anyway": la sala pasa al tramo firmado sin esperarlo de la cadena. Después hay que
/// mostrar la invitación nueva.
pub fn mudar_igual(id: u64) -> R<()> {
    con(|m| m.mudar_igual(id, ahora()))?;
    envio::quitar_cambios(id);
    vigia::despertar();
    tocar();
    Ok(())
}

/// El cambio de sala o de clave pendiente de una sala, para su línea de estado y sus botones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cambio {
    /// 1 mudanza, 2 clave, 3 autores.
    pub clase: u8,
    /// A dónde, si es una mudanza.
    pub a: Option<Lugar>,
    /// Su tx salió hace menos de 3 minutos y no falló.
    pub en_vuelo: bool,
    /// Su envío está en la cola o saliendo.
    pub saliendo: bool,
    /// El marco ya se selló: cuenta como público.
    pub sellado: bool,
    /// Por qué falló el último intento de mandarlo, en un texto para mostrar.
    pub error: Option<String>,
    pub puede_reintentar: bool,
    pub puede_mudar_igual: bool,
    pub puede_cancelar: bool,
}

fn cambio_de(s: &SalaLocal, ahora: u64) -> Option<Cambio> {
    let i = s.intento.as_ref()?;
    let clase = modelo::clase_de_intento(i.clase);
    let entrada = s.historial.iter().rfind(|e| e.pendiente() && e.clase == clase);
    let saliendo = entrada.is_some_and(|e| e.estado == Estado::Enviando && e.local.is_some());
    let en_vuelo = i.en_vuelo(ahora);
    Some(Cambio {
        clase: i.clase,
        a: i.sucesor.as_ref().map(|t| t.lugar),
        en_vuelo,
        saliendo,
        sellado: i.datos.is_some(),
        error: i.error.as_deref().map(|e| texto_de_error(e).to_string()),
        puede_reintentar: !en_vuelo && !saliendo,
        puede_mudar_igual: i.clase == 1 && i.sucesor.is_some() && !en_vuelo,
        puede_cancelar: i.datos.is_none(),
    })
}

/// El cambio pendiente de esa sala, si hay.
pub fn cambio(id: u64) -> Option<Cambio> {
    con(|m| m.ver(id).and_then(|s| cambio_de(s, ahora())))
}

#[cfg(any(test, feature = "banco"))]
pub(crate) fn reiniciar() {
    M.with(|m| *m.borrow_mut() = Modelo::default());
    OYENTE.with(|o| *o.borrow_mut() = None);
    ANDANDO.set(false);
    RESPUESTAS.with(|r| r.borrow_mut().clear());
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL, OTRA};
    use crate::modelo::SIN_CONFIRMAR;
    use crate::banco::simulacro::esperar;

    #[test]
    fn version_de_la_app() {
        assert_eq!(VERSION_APP, "6.5.0");
    }

    #[test]
    fn responder_es_por_sala_y_se_gasta_al_mandar() {
        use crate::modelo::SIN_ORIGINAL;
        let (_registro, id) = banco::con_sala(ANVIL);
        esperar(vigia::pasada(ANVIL));
        let entrada = |id: u64, texto: &str| con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.texto == texto).cloned()).unwrap();
        // Lo propio, hasta que la lectura lo confirme, no se puede responder.
        let confirmar = |id: u64, texto: &str| {
            banco::rondas(2);
            banco::minar(ANVIL);
            banco::rondas(2);
            esperar(vigia::pasada(ANVIL));
            let e = entrada(id, texto);
            assert_eq!(e.estado, Estado::Confirmado);
            e
        };
        enviar_texto(id, "uno").unwrap();
        banco::rondas(2);
        let pendiente = entrada(id, "uno");
        assert_eq!((pendiente.estado, pendiente.tx.is_some()), (Estado::Enviado, true));
        assert_eq!(responder(id, pendiente.tx.as_deref().unwrap()).err().as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(respondiendo(id), None);
        let uno = confirmar(id, "uno");
        let tx_uno = uno.tx.clone().unwrap();
        assert_eq!(uno.responde, None);
        // A lo que no existe, tampoco; ni en una sala que no está.
        assert_eq!(responder(id, "0xabc").err().as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(responder(id, &format!("0x{}", "9".repeat(64))).err().as_deref(), Some(SIN_ORIGINAL));
        assert_eq!(responder(99, &tx_uno).err().as_deref(), Some(SIN_SALA));
        assert_eq!(respondiendo(id), None);

        // Se elige a qué responder: lo próximo que se mande lo lleva, y con eso se gasta.
        responder(id, &tx_uno).unwrap();
        assert_eq!(respondiendo(id), Some(tx_uno.clone()));
        enviar_texto(id, "dos").unwrap();
        assert_eq!(respondiendo(id), None);
        let dos = confirmar(id, "dos");
        assert_eq!(dos.responde.as_deref(), modelo::referencia_de(&tx_uno));
        enviar_texto(id, "tres").unwrap();
        assert_eq!(confirmar(id, "tres").responde, None);
        // Cancelar: lo que sigue no responde a nada.
        responder(id, &tx_uno).unwrap();
        assert!(no_responder(id) && !no_responder(id));
        enviar_texto(id, "cuatro").unwrap();
        assert_eq!(confirmar(id, "cuatro").responde, None);
        // Elegir otro reemplaza al anterior.
        responder(id, &tx_uno).unwrap();
        responder(id, dos.tx.as_deref().unwrap()).unwrap();
        assert_eq!(respondiendo(id), dos.tx.clone());
        // Un envío que no entra (vacío) no lo gasta.
        assert_eq!(enviar_texto(id, "  ").err().as_deref(), Some("empty message"));
        assert_eq!(respondiendo(id), dos.tx.clone());
        // Con una nota de voz y con una imagen, igual.
        let local = enviar_audio(id, 1, 42, vec![0x5a; 300]).unwrap();
        assert_eq!(respondiendo(id), None);
        let nota = con(|m| m.ver(id).unwrap().historial.iter().find(|e| e.local == Some(local)).cloned()).unwrap();
        assert_eq!((nota.clase, nota.responde.as_deref()), (Clase::Audio, modelo::referencia_de(dos.tx.as_deref().unwrap())));
        responder(id, &tx_uno).unwrap();
        let local = enviar_imagen(id, 1, 40, 30, vec![7; 200]).unwrap();
        assert_eq!(respondiendo(id), None);
        let foto = con(|m| m.ver(id).unwrap().historial.iter().find(|e| e.local == Some(local)).cloned()).unwrap();
        assert_eq!((foto.clase, foto.responde.as_deref()), (Clase::Imagen, modelo::referencia_de(&tx_uno)));

        // Es por sala: en otra sala no se está respondiendo a nada, y lo que se mande ahí no lo gasta.
        let wallet = banco::billetera(8);
        banco::cadena(ANVIL).saldos.insert(wallet.0.direccion, banco::MUCHO);
        let otra = con(|m| m.crear_sala("otra", ANVIL, 100, wallet)).unwrap();
        esperar(vigia::pasada(ANVIL));
        responder(id, &tx_uno).unwrap();
        assert_eq!((respondiendo(id), respondiendo(otra)), (Some(tx_uno.clone()), None));
        // Un mensaje de una sala no se responde en otra.
        assert_eq!(responder(otra, &tx_uno).err().as_deref(), Some(SIN_ORIGINAL));
        enviar_texto(otra, "en la otra").unwrap();
        assert_eq!(confirmar(otra, "en la otra").responde, None);
        assert_eq!(respondiendo(id), Some(tx_uno.clone()));
        // Si la sala queda con la clave cambiada (afuera), ya no se elige a qué responder.
        con(|m| m.sala(otra).unwrap().recorrido.bloqueo = Some(phunes_nucleo::sala5::Bloqueo { n: 1, huella: [0; 16] }));
        let tx_otra = entrada(otra, "en la otra").tx.unwrap();
        assert_eq!(responder(otra, &tx_otra).err().as_deref(), Some(SIN_ORIGINAL));
        // Si el mensaje desaparece del historial, se deja de responder (y lo que se mande sale suelto).
        con(|m| m.sala(id).unwrap().historial.retain(|e| e.tx.as_deref() != Some(tx_uno.as_str())));
        assert_eq!(respondiendo(id), None);
        enviar_texto(id, "cinco").unwrap();
        assert_eq!(confirmar(id, "cinco").responde, None);
        // Borrar la sala olvida lo que se respondía en ella.
        responder(id, dos.tx.as_deref().unwrap()).unwrap();
        borrar(id).unwrap();
        assert!(!no_responder(id));
        banco::cerrar();
    }

    #[test]
    fn arranca_una_sola_vez() {
        let (_registro, id) = banco::con_sala(ANVIL);
        // Un mensaje que había salido y quedó sin confirmar al cerrar: al abrir se espera su recibo.
        esperar(vigia::pasada(ANVIL));
        enviar_texto(id, "hola").unwrap();
        banco::rondas(2);
        let tx = con(|m| m.ver(id).unwrap().historial[0].tx.clone()).unwrap();
        banco::soltar_tareas();
        assert_eq!(con(|m| m.sin_recibo().len()), 1);
        arrancar();
        // Vigilar y el recibo pendiente.
        assert_eq!(banco::tareas(), 2);
        arrancar();
        assert_eq!(banco::tareas(), 2);
        banco::rondas(1);
        assert_eq!(vigia::corriendo(), [ANVIL]);
        // Sin recibo: a los 3 minutos queda sin confirmar.
        banco::hasta(|| con(|m| m.ver(id).unwrap().historial[0].estado) == Estado::Fallo);
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.error.as_deref(), e.tx), (Some(SIN_CONFIRMAR), Some(tx)));
        banco::cerrar();

        // Lo mismo en una cadena para la que ya no hay nodo: no hay a quién preguntarle.
        let (registro, id) = banco::con_sala(OTRA);
        esperar(vigia::pasada(OTRA));
        enviar_texto(id, "hola").unwrap();
        banco::rondas(2);
        banco::soltar_tareas();
        assert_eq!(con(|m| m.ver(id).unwrap().historial[0].estado), Estado::Enviado);
        quitar_nodo(OTRA).unwrap();
        let toques = registro.toques.get();
        arrancar();
        assert_eq!(banco::tareas(), 1);
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.estado, e.error.as_deref()), (Estado::Fallo, Some(SIN_CONFIRMAR)));
        assert_eq!(esperar(reintentar(id, e.local.unwrap())), Reenvio::SinRespuesta("no node for chain 777".into()));
        assert!(registro.toques.get() >= toques);
        banco::cerrar();
    }

    #[test]
    fn entrar_crea_y_abre() {
        banco::limpiar();
        // Parámetros de verdad (64 MiB): una sola vez.
        assert!(!modelo::hay_guardado());
        entrar("contraseña", true).unwrap();
        assert!(modelo::hay_guardado() && con(|m| m.clave_local.is_some()));
        assert_eq!(banco::tareas(), 1);
        assert_eq!(entrar("otra cosa", false).err().as_deref(), Some("wrong password"));

        // Lo guardado se abre como quedó: cada sala sigue leyendo desde donde iba.
        banco::cadena(ANVIL).cabeza = 100;
        let huella = Some(cadena::Huella { saldo: 4, nonce: 0 });
        let id = con(|m| {
            let id = m.crear_sala("sala", ANVIL, 100, banco::billetera(7)).unwrap();
            let s = m.sala(id).unwrap();
            (s.escaneado_hasta, s.control_hasta, s.huella_vista) = (180, 180, huella);
            m.guardar().unwrap();
            id
        });
        reiniciar();
        entrar("contraseña", false).unwrap();
        let s = con(|m| m.ver(id).map(|s| (s.escaneado_hasta, s.huella_vista, s.control_hasta))).unwrap();
        assert_eq!(s, (180, huella, 180));
        con(|m| *m = Modelo::default());
        assert!(con(|m| m.almacen.salas.is_empty()));
        modelo::borrar_guardado().unwrap();
        banco::cerrar();
    }

    #[test]
    fn temas_importados() {
        let (_registro, _id) = banco::con_sala(ANVIL);
        let mut v: serde_json::Value = serde_json::from_str(&crate::tema::de_fabrica()[0].json()).unwrap();
        v["name"] = "ocean".into();
        let ocean = importar_tema(&v.to_string()).unwrap();
        assert_eq!((ocean.nombre.as_str(), temas()), ("ocean", vec![ocean.clone()]));
        // Queda con lo guardado (cifrado), en su JSON reescrito.
        assert_eq!(con(|m| m.almacen.temas.clone()), [ocean.json()]);
        // Lo que no es un tema no entra, ni uno con el nombre de uno de fábrica.
        assert_eq!(importar_tema("{}").err().as_deref(), Some("missing key: name"));
        v["name"] = "classic".into();
        assert_eq!(importar_tema(&v.to_string()).err().as_deref(), Some("name is built in"));
        assert_eq!(temas().len(), 1);
        quitar_tema("ocean").unwrap();
        quitar_tema("nadie").unwrap();
        assert!(temas().is_empty());
        banco::cerrar();
    }

    #[test]
    fn respaldo_de_punta_a_punta() {
        use zeroize::Zeroizing;
        let chicos = modelo::Parametros { m_kib: 19_456, t: 2, p: 1 };
        let (_registro, id) = banco::con_sala(ANVIL);
        assert_eq!(exportar_respaldo().err().as_deref(), Some("locked"));
        // Como abierto con "contraseña": la clave sale de ella con la sal y los parámetros de acá.
        con(|m| (m.clave_local, m.sal, m.parametros) = (Some(Zeroizing::new([1; 32])), [6; 16], chicos));
        let clave = modelo::leer_sobre(&exportar_respaldo().unwrap()).unwrap().derivar("contraseña").unwrap();
        con(|m| m.clave_local = Some(clave));
        esperar(vigia::pasada(ANVIL));
        let texto = exportar_respaldo().unwrap();
        let id_sala = con(|m| m.ver(id).unwrap().recorrido.id_sala);

        // En el mismo dispositivo: abre con la clave que está en memoria, sin preguntar. Nada nuevo.
        assert_eq!(importar_respaldo(&texto, None), Ok(Importe::Hecho(Importado::default())));
        assert_eq!(importar_respaldo(&texto, Some("no hace falta")), Ok(Importe::Hecho(Importado::default())));
        // Lo que no es un respaldo, o uno cortado (con la clave de acá no puede ser "otra contraseña").
        for mal in ["", "hola", "PHUNES-BACKUP:AAAA", &texto[..texto.len() - 4], &texto[..texto.len() - 8], &texto[..texto.len() / 2]] {
            assert_eq!(importar_respaldo(mal, None).err().as_deref(), Some("not a Phunes backup"), "{}", mal.len());
        }

        // Otro dispositivo (otra sal): hace falta la contraseña del respaldo.
        let registro = banco::limpiar();
        banco::cadena(ANVIL).cabeza = 100;
        con(|m| (m.clave_local, m.sal, m.parametros) = (Some(Zeroizing::new([2; 32])), [7; 16], chicos));
        assert_eq!(importar_respaldo(&texto, None), Ok(Importe::FaltaContrasena));
        assert_eq!(importar_respaldo(&texto, Some("")), Ok(Importe::FaltaContrasena));
        assert_eq!(importar_respaldo(&texto, Some("otra cosa")).err().as_deref(), Some("wrong password"));
        assert!(con(|m| m.almacen.salas.is_empty() && m.almacen.wallets.is_empty()));
        assert_eq!((registro.toques.get(), banco::tareas()), (0, 0));
        let Ok(Importe::Hecho(hecho)) = importar_respaldo(&texto, Some("contraseña")) else { panic!("no importó") };
        assert_eq!(hecho, Importado { nuevas: 1, wallets: 1, ..Default::default() });
        assert!(registro.toques.get() > 0);
        // La sala entró a leerse de nuevo: su cadena ya tiene tarea, y la primera pasada la deja al día.
        assert_eq!(vigia::corriendo(), [ANVIL]);
        let nueva = con(|m| m.almacen.salas[0].id);
        assert!(con(|m| m.ver(nueva).is_some_and(|s| s.restaurando && s.recorrido.soy_admin() && s.recorrido.id_sala == id_sala)));
        assert_eq!(cambiar_clave(nueva, None).err().as_deref(), Some("syncing"));
        esperar(vigia::pasada(ANVIL));
        assert!(con(|m| m.ver(nueva).is_some_and(|s| !s.restaurando)));
        assert!(registro.nuevos.borrow().is_empty() && registro.avisos.borrow().is_empty());
        // Otra vez: nada nuevo.
        assert_eq!(importar_respaldo(&texto, Some("contraseña")), Ok(Importe::Hecho(Importado::default())));

        // "restore backup", en un dispositivo sin nada guardado: con otra contraseña no queda nada.
        banco::limpiar();
        banco::cadena(ANVIL).cabeza = 100;
        assert_eq!(restaurar(&texto, "otra cosa").err().as_deref(), Some("wrong password"));
        assert_eq!(restaurar("basura", "contraseña").err().as_deref(), Some("not a Phunes backup"));
        assert!(!modelo::hay_guardado() && con(|m| m.clave_local.is_none() && m.almacen.salas.is_empty()));
        assert_eq!(banco::tareas(), 0);
        // Con la suya: lo guardado de acá queda hecho con esa contraseña, con lo que traía el respaldo.
        let hecho = restaurar(&texto, "contraseña").unwrap();
        assert_eq!(hecho, Importado { nuevas: 1, wallets: 1, ..Default::default() });
        assert!(modelo::hay_guardado());
        assert_eq!(banco::tareas(), 1, "el motor arrancó");
        let foto = |m: &mut Modelo| (m.almacen.salas.len(), m.almacen.salas[0].restaurando, m.almacen.salas[0].recorrido.soy_admin());
        assert_eq!(con(foto), (1, true, true));
        // Los parámetros del respaldo eran más flojos que los de ahora: lo guardado usa los de ahora.
        assert_eq!(con(|m| m.parametros), modelo::PARAMETROS);
        // Y se abre de nuevo con esa contraseña (y no con otra).
        reiniciar();
        assert_eq!(entrar("otra cosa", false).err().as_deref(), Some("wrong password"));
        entrar("contraseña", false).unwrap();
        assert_eq!(con(foto), (1, true, true));
        modelo::borrar_guardado().unwrap();
        banco::cerrar();
    }

    #[test]
    fn nodo_en_un_codigo() {
        // Donde va el nodo de una cadena se acepta su URL o su código, si es de esa cadena.
        assert_eq!(url_de_nodo(" https://nodo/777 ", 777).as_deref(), Ok("https://nodo/777"));
        assert_eq!(url_de_nodo("PHUNES-NODE:777:https://nodo/777", 777).as_deref(), Ok("https://nodo/777"));
        assert_eq!(url_de_nodo(" phunes-node:777: https://nodo/777\n", 777).as_deref(), Ok("https://nodo/777"));
        assert_eq!(url_de_nodo("PHUNES-NODE:5:https://nodo/5", 777).err().as_deref(), Some("that node is for chain 5, not 777"));
        assert_eq!(url_de_nodo("PHUNES-NODE:777:javascript:alert(1)", 777).err().as_deref(), Some("node code has an error"));
        assert_eq!(url_de_nodo("PHUNES-NODE:777", 777).err().as_deref(), Some("node code has an error"));

        // Al entrar con una invitación a una cadena sin nodo, el código sirve como la URL...
        let (_registro, _) = banco::con_sala(ANVIL);
        banco::cadena(OTRA).cabeza = 500;
        let mut ana = banco::Otro::creador(OTRA);
        let invitacion = ana.invitacion();
        let nueva = Eleccion::Nueva(String::new());
        assert_eq!(esperar(unir(&invitacion, "lejos", &nueva, "")), Ok(Unido::FaltaNodo(OTRA)));
        assert_eq!(esperar(unir(&invitacion, "lejos", &nueva, "PHUNES-NODE:5:https://nodo/5")).err().as_deref(), Some("that node is for chain 5, not 777"));
        assert!(con(|m| m.almacen.nodos.is_empty() && m.almacen.salas.len() == 1));
        let Ok(Unido::Sala(Union::Nueva(id))) = esperar(unir(&invitacion, "lejos", &nueva, "PHUNES-NODE:777:https://nodo/777")) else { panic!("no entró") };
        assert_eq!(con(|m| m.almacen.nodos.get(&OTRA).cloned()).as_deref(), Some("https://nodo/777"));
        // ...y lo que se da después no reemplaza al nodo que ya está (ni se mira).
        con(|m| m.borrar(id)).unwrap();
        ana.dice("hola");
        assert!(matches!(esperar(unir(&invitacion, "lejos", &nueva, "PHUNES-NODE:777:https://otro/777")), Ok(Unido::Sala(Union::Nueva(_)))));
        assert_eq!(con(|m| m.almacen.nodos.get(&OTRA).cloned()).as_deref(), Some("https://nodo/777"));
        // El nodo propio de una cadena sin nodo de fábrica es el que se le pasa a quien se invita.
        assert_eq!(con(|m| m.nodo_para_compartir(OTRA).map(str::to_string)).as_deref(), Some("https://nodo/777"));
        con(|m| m.almacen.nodos.insert(ANVIL, "http://privado:8545".into()));
        assert_eq!(con(|m| m.nodo_para_compartir(ANVIL).map(str::to_string)), None);
        assert_eq!(con(|m| m.nodo_para_compartir(5).map(str::to_string)), None);
        banco::cerrar();
    }

    #[test]
    fn nodos_y_salas() {
        let registro = banco::limpiar();
        banco::cadena(OTRA).cabeza = 500;
        // Sin nodo para esa cadena no se crea nada: tampoco queda la wallet nueva que se pidió.
        let nueva = Eleccion::Nueva(" Hex ".into());
        let crear = |cadena: u64| esperar(crear_sala("sala", cadena, &nueva));
        assert_eq!(crear(OTRA).err().as_deref(), Some("no node for chain 777"));
        assert!(con(|m| m.almacen.wallets.is_empty()));
        // Un nodo que es de otra cadena, o una URL rara, no entra.
        banco::cadena(OTRA).dice_ser = Some(5);
        assert_eq!(esperar(poner_nodo(OTRA, "nodo://777")).err().as_deref(), Some("node URL must start with https://"));
        assert_eq!(esperar(poner_nodo(OTRA, " https://nodo/777 ")).err().as_deref(), Some("that node is on chain 5, not 777"));
        assert!(con(|m| m.lector(OTRA).is_none()));
        banco::cadena(OTRA).dice_ser = None;
        esperar(poner_nodo(OTRA, " https://nodo/777 ")).unwrap();
        assert_eq!(con(|m| m.lector(OTRA).map(|l| l.0)), Some("https://nodo/777".into()));
        assert!(con(|m| m.verificadas.contains(&OTRA)));
        // La sala nueva se lee desde la cabeza, y su cadena pasa a vigilarse.
        assert!(vigia::corriendo().is_empty());
        let id = crear(OTRA).unwrap();
        assert_eq!(con(|m| m.ver(id).unwrap().recorrido.tramos[0].desde_bloque), 500);
        assert_eq!(vigia::corriendo(), [OTRA]);
        // La wallet nueva entró a la lista con la sala, con su nombre y su frase.
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        let lista = con(|m| m.almacen.wallets.iter().map(|w| (w.nombre.clone(), w.direccion, w.frase.is_some())).collect::<Vec<_>>());
        assert_eq!(lista, [("Hex".to_string(), wallet, true)]);
        assert_eq!(crear(OTRA).err().as_deref(), Some("room name already used: sala"));
        // Si el nodo cambia de cadena por debajo, tampoco.
        banco::cadena(OTRA).dice_ser = Some(1);
        assert_eq!(esperar(crear_sala("otra", OTRA, &Eleccion::Nueva(String::new()))).err().as_deref(), Some("node is on chain 1"));
        banco::cadena(OTRA).dice_ser = None;
        // Una wallet que no está en la lista, o un nombre que no sirve, no llegan a pedirle nada al nodo.
        let pedidos = banco::cadena(OTRA).pedidos.len();
        assert_eq!(esperar(crear_sala("otra", OTRA, &Eleccion::Lista([9; 20]))).err().as_deref(), Some("wallet is gone"));
        assert_eq!(esperar(crear_sala("otra", OTRA, &Eleccion::Nueva("x".repeat(33)))).err().as_deref(), Some("name: 1 to 32 characters"));
        assert_eq!(banco::cadena(OTRA).pedidos.len(), pedidos);
        // Otra sala con la misma wallet, elegida de la lista: la lista no crece.
        let otra = esperar(crear_sala("otra", OTRA, &Eleccion::Lista(wallet))).unwrap();
        assert_eq!(con(|m| (m.ver(otra).unwrap().mi_wallet, m.almacen.wallets.len(), m.almacen.salas_de(&wallet))), (wallet, 1, 2));

        // Otro dispositivo entra con la invitación.
        let invitacion = con(|m| m.ver(id).unwrap().recorrido.invitacion().unwrap());
        assert_eq!(esperar(unir(&invitacion, "", &nueva, "")), Ok(Unido::Sala(Union::YaEstaba(id))));
        assert_eq!(con(|m| m.almacen.wallets.len()), 1, "una sala que ya está no hace una wallet");
        assert!(registro.toques.get() >= 2);
        let registro = banco::limpiar();
        banco::cadena(OTRA).cabeza = 500;
        let bea = Eleccion::Nueva("Bea".into());
        assert_eq!(esperar(unir("PHUNES:00", "", &bea, "")).err().as_deref(), Some("invite has an error"));
        // Falta el nodo: lo pide. Con uno de otra cadena, no entra.
        assert_eq!(esperar(unir(&invitacion, "", &bea, "")), Ok(Unido::FaltaNodo(OTRA)));
        banco::cadena(OTRA).dice_ser = Some(5);
        assert!(esperar(unir(&invitacion, "", &bea, "https://nodo/777")).is_err());
        assert!(con(|m| m.almacen.salas.is_empty() && m.almacen.nodos.is_empty() && m.almacen.wallets.is_empty()));
        banco::cadena(OTRA).dice_ser = None;
        // La wallet se revisa antes de pedir nada.
        assert_eq!(esperar(unir(&invitacion, "", &Eleccion::Lista([9; 20]), "https://nodo/777")).err().as_deref(), Some("wallet is gone"));
        assert!(esperar(unir(&invitacion, "", &Eleccion::Nueva("x".repeat(33)), "https://nodo/777")).is_err());
        assert!(con(|m| m.almacen.nodos.is_empty()));
        let Ok(Unido::Sala(Union::Nueva(b))) = esperar(unir(&invitacion, "", &bea, "https://nodo/777")) else { panic!() };
        let s = con(|m| (m.ver(b).unwrap().nombre.clone(), m.ver(b).unwrap().frase.is_some(), m.sel));
        assert!(s.0.starts_with("room 0x") && s.0.len() == 13 && s.1 && s.2 == Some(b), "{s:?}");
        assert_eq!(con(|m| m.almacen.wallets.iter().map(|w| w.nombre.clone()).collect::<Vec<_>>()), ["Bea"]);
        assert_eq!(vigia::corriendo(), [OTRA]);
        // Sacar el nodo propio obliga a verificar de nuevo el que quede.
        quitar_nodo(OTRA).unwrap();
        assert!(con(|m| m.lector(OTRA).is_none() && !m.verificadas.contains(&OTRA)));
        // Leer de nuevo y borrar.
        esperar(poner_nodo(OTRA, "https://nodo/777")).unwrap();
        esperar(vigia::pasada(OTRA));
        assert!(con(|m| m.esta_al_dia(b, ahora())));
        releer(b, None).unwrap();
        assert!(!con(|m| m.esta_al_dia(b, ahora())));
        assert!(releer(99, None).is_err());
        borrar(b).unwrap();
        assert!(con(|m| m.almacen.salas.is_empty()));
        // Borrar la sala no se lleva la wallet.
        assert_eq!(con(|m| m.almacen.wallets.len()), 1);
        assert!(registro.toques.get() >= 3);
        assert!(registro.avisos.borrow().is_empty());
        banco::cerrar();
    }

    #[test]
    fn wallets_y_agenda() {
        let (registro, id) = banco::con_sala(ANVIL);
        let mia = con(|m| m.ver(id).unwrap().mi_wallet);
        esperar(vigia::pasada(ANVIL));
        // La de la sala ya está en la lista. Se suman una nueva y una importada; cada cambio redibuja.
        assert_eq!(con(|m| m.almacen.wallets.iter().map(|w| w.nombre.clone()).collect::<Vec<_>>()), ["wallet 1"]);
        let toques = registro.toques.get();
        let hex = sumar_wallet("", "Hex").unwrap();
        let erik = sumar_wallet(&hex::encode([3u8; 32]), "").unwrap();
        nombrar_wallet(&erik, "Erik").unwrap();
        assert_eq!(registro.toques.get(), toques + 3);
        assert_eq!(con(|m| m.almacen.wallets.iter().map(|w| w.nombre.clone()).collect::<Vec<_>>()), ["wallet 1", "Hex", "Erik"]);
        assert!(sumar_wallet(&hex::encode([3u8; 32]), "").is_err() && nombrar_wallet(&erik, "").is_err());
        // Retirar de una wallet de la lista, esté o no en una sala: sale de ella, y se lleva casi todo.
        banco::cadena(ANVIL).saldos.insert(erik, banco::MUCHO);
        let destino = cadena::hex_dir(&[0x77; 20]);
        let (hash, valor) = esperar(retirar_de(&erik, ANVIL, &destino)).unwrap();
        let tx = banco::cadena(ANVIL).txs.last().map(|t| (t.hash.clone(), t.de, t.para)).unwrap();
        assert_eq!(tx, (hash, erik, [0x77; 20]));
        assert!(valor > banco::MUCHO / 100 * 98 && valor < banco::MUCHO);
        assert_eq!(esperar(retirar_de(&[9; 20], ANVIL, &destino)).err().as_deref(), Some(SIN_WALLET));
        assert_eq!(esperar(retirar_de(&erik, ANVIL, "0x12")).err().as_deref(), Some("not an address (0x and 40 hex)"));
        // La de la sala es la misma por los dos caminos.
        let de_sala = esperar(retirar(id, ANVIL, &destino)).unwrap();
        assert_eq!(banco::cadena(ANVIL).txs.last().map(|t| (t.hash.clone(), t.de)), Some((de_sala.0, mia)));
        assert_eq!(esperar(retirar(99, ANVIL, &destino)).err().as_deref(), Some(SIN_SALA));
        // Mientras sale algo de una wallet no se retira ni se borra.
        enviar_texto(id, "hola").unwrap();
        assert_eq!(esperar(retirar_de(&mia, ANVIL, &destino)).err().as_deref(), Some("wait: messages are still going out"));
        assert_eq!(quitar_wallet(&mia).err().as_deref(), Some("wait: something is still going out"));
        banco::rondas(2);
        // La que usa una sala no se borra; una suelta, sí.
        assert_eq!(quitar_wallet(&mia).err().as_deref(), Some("a room uses this wallet"));
        quitar_wallet(&hex).unwrap();
        assert_eq!(con(|m| m.almacen.wallets.iter().map(|w| w.nombre.clone()).collect::<Vec<_>>()), ["wallet 1", "Erik"]);

        // La agenda: agendar redibuja, y el nombre vale para lo que ya estaba en el historial.
        banco::cerrar();
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        ana.dice("hola");
        esperar(vigia::pasada(ANVIL));
        let de_ana = banco::billetera(9).0.direccion;
        let quien = || con(|m| m.almacen.quien_de(&m.ver(id).unwrap().historial[0]));
        assert_eq!(quien(), modelo::corto(&de_ana));
        let toques = registro.toques.get();
        agendar(&de_ana, " Ana ").unwrap();
        assert_eq!((quien(), registro.toques.get()), ("Ana".to_string(), toques + 1));
        assert!(agendar(&de_ana, &"x".repeat(40)).is_err());
        agendar(&de_ana, "").unwrap();
        assert_eq!(quien(), modelo::corto(&de_ana));
        banco::cerrar();
    }

    #[test]
    fn cambio_y_sus_botones() {
        let (_registro, id) = banco::con_sala(ANVIL);
        banco::cadena(OTRA).cabeza = 9_000;
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        assert_eq!(cambio(id), None);

        // S7: lo que se comprueba antes de firmar una mudanza.
        let mudar_a = |cadena: u64, dir: &str| esperar(mudar(id, cadena, dir));
        assert_eq!(mudar_a(OTRA, "").err().as_deref(), Some("no node for chain 777"));
        banco::nodo(OTRA);
        banco::cadena(OTRA).dice_ser = Some(1);
        assert_eq!(mudar_a(OTRA, "").err().as_deref(), Some("node is on chain 1"));
        banco::cadena(OTRA).dice_ser = None;
        assert_eq!(mudar_a(OTRA, "0x1234").err().as_deref(), Some("not an address (0x and 40 hex)"));
        assert_eq!(mudar_a(OTRA, &cadena::hex_dir(&wallet)).err().as_deref(), Some("that address is a wallet of this room"));
        let actual = con(|m| m.ver(id).unwrap().lugar().unwrap());
        assert_eq!(mudar_a(ANVIL, &cadena::hex_dir(&actual.direccion)).err().as_deref(), Some("the room is already there"));
        // Una dirección elegida a mano no puede tener código.
        let elegida = [0x44; 20];
        banco::cadena(OTRA).con_codigo.insert(elegida);
        assert_eq!(mudar_a(OTRA, &cadena::hex_dir(&elegida)).err().as_deref(), Some("that address is a contract"));
        banco::cadena(OTRA).con_codigo.clear();
        // La wallet tiene que poder pagar allá.
        banco::cadena(OTRA).saldos.insert(wallet, 1_000);
        assert_eq!(mudar_a(OTRA, "").err().as_deref(), Some("no gas on chain 777: fund your wallet there"));
        assert_eq!(cambio(id), None);
        assert!(con(|m| m.ver(id).unwrap().historial.is_empty()));
        banco::cadena(OTRA).saldos.insert(wallet, banco::MUCHO);

        // Sale bien: la de fábrica no pide el código; el tramo nuevo empieza en la cabeza de allá.
        let antes = banco::cadena(OTRA).pedidos.len();
        mudar_a(OTRA, "").unwrap();
        let pedidos: Vec<String> = banco::cadena(OTRA).pedidos[antes..].iter().map(|p| p.0.clone()).collect();
        assert!(!pedidos.contains(&"eth_getCode".to_string()) && !pedidos.contains(&"eth_sendRawTransaction".to_string()), "{pedidos:?}");
        assert_eq!(pedidos.first().map(String::as_str), Some("eth_chainId"));
        let fabrica = con(|m| m.ver(id).unwrap().recorrido.dir_siguiente(OTRA).unwrap());
        let c = cambio(id).unwrap();
        assert_eq!((c.clase, c.a), (1, Some(Lugar { chain_id: OTRA, direccion: fabrica })));
        assert_eq!(con(|m| m.ver(id).unwrap().intento.as_ref().unwrap().sucesor.as_ref().unwrap().desde_bloque), 9_000);
        // En la cola, esperando que la sala esté al día: se puede cancelar y nada más.
        assert_eq!((c.saliendo, c.sellado, c.en_vuelo, c.error.clone()), (true, false, false, None));
        assert_eq!((c.puede_reintentar, c.puede_mudar_igual, c.puede_cancelar), (false, true, true));
        assert_eq!(reintentar_cambio(id).err().as_deref(), Some("still pending"));
        assert_eq!(cambiar_clave(id, None).err().as_deref(), Some("a change is already pending"));
        assert_eq!(mudar_a(OTRA, "").err().as_deref(), Some("a change is already pending"));
        banco::rondas(1);
        cancelar_cambio(id).unwrap();
        assert_eq!(cambio(id), None);
        // El envío que estaba esperando no deja nada ni manda nada.
        banco::rondas(70);
        assert_eq!(banco::tareas(), 0);
        assert!(con(|m| m.ver(id).unwrap().historial.is_empty()));
        assert!(banco::cadena(ANVIL).txs.is_empty());
        // Y el que todavía estaba en la cola (detrás de un mensaje) sale de ella en el acto.
        enviar_texto(id, "antes").unwrap();
        mudar_a(OTRA, "").unwrap();
        assert_eq!(envio::en_cola(), 2);
        cancelar_cambio(id).unwrap();
        assert_eq!(envio::en_cola(), 1);
        banco::rondas(70);
        assert_eq!((banco::tareas(), envio::en_cola()), (0, 0));
        con(|m| m.sala(id).unwrap().historial.clear());

        // Con la sala al día, sale: a la dirección de control de la cadena en que está la sala.
        esperar(vigia::pasada(ANVIL));
        mudar_a(OTRA, &cadena::hex_dir(&elegida)).unwrap();
        assert!(banco::cadena(OTRA).pedidos.iter().any(|p| p.0 == "eth_getCode"));
        banco::cadena(ANVIL).fallas.insert("eth_sendRawTransaction".into(), "nonce too low".into());
        banco::rondas(2);
        let control = con(|m| m.ver(id).unwrap().recorrido.dir_control(0).unwrap());
        let c = cambio(id).unwrap();
        // El nodo lo rechazó: queda sellado, con el error, y ya no se cancela.
        assert_eq!((c.saliendo, c.sellado, c.en_vuelo, c.error.as_deref()), (false, true, false, Some("nonce too low")));
        assert_eq!((c.puede_reintentar, c.puede_mudar_igual, c.puede_cancelar), (true, true, false));
        assert!(cancelar_cambio(id).is_err());
        let sellado = con(|m| m.ver(id).unwrap().intento.as_ref().unwrap().datos.clone()).unwrap();
        // "Retry" manda los mismos bytes.
        banco::cadena(ANVIL).fallas.clear();
        reintentar_cambio(id).unwrap();
        banco::rondas(2);
        let tx = banco::cadena(ANVIL).txs.last().map(|t| (t.para, t.datos.clone())).unwrap();
        assert_eq!(tx, (control, sellado));
        let c = cambio(id).unwrap();
        assert_eq!((c.saliendo, c.en_vuelo, c.error.clone()), (false, true, None));
        assert_eq!((c.puede_reintentar, c.puede_mudar_igual, c.puede_cancelar), (false, false, false));
        assert!(reintentar_cambio(id).is_err() && mudar_igual(id).is_err());
        // Mientras está en vuelo no sale nada más en la sala.
        enviar_texto(id, "hola").unwrap();
        banco::rondas(3);
        assert_eq!(con(|m| m.ver(id).unwrap().historial.last().unwrap().estado), Estado::Enviando);

        // Se mina: la lectura lo aplica, el cambio termina y la sala pasa a leer la otra cadena.
        banco::minar(ANVIL);
        esperar(vigia::pasada(ANVIL));
        assert_eq!(cambio(id), None);
        let s = con(|m| (m.ver(id).unwrap().en, m.ver(id).unwrap().lugar().unwrap(), m.cadenas().into_iter().collect::<Vec<_>>()));
        assert_eq!(s, (1, Lugar { chain_id: OTRA, direccion: elegida }, vec![OTRA]));
        // El saldo que se muestra ya no es el de la cadena vieja.
        assert_eq!(con(|m| m.saldos.get(&id).copied()), None);
        // El mensaje que esperaba sale recién cuando la sala está al día en su lugar nuevo, y va ahí.
        banco::rondas(3);
        let hola = || con(|m| m.ver(id).unwrap().historial.iter().find(|e| e.texto == "hola").cloned()).unwrap();
        assert_eq!(hola().estado, Estado::Enviando);
        esperar(vigia::pasada(OTRA));
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(banco::MUCHO));
        banco::hasta(|| con(|m| m.ver(id).unwrap().historial.iter().all(|e| e.estado != Estado::Enviando)));
        let e = hola();
        assert_eq!((e.tramo, e.estado, e.error), (1, Estado::Enviado, None));
        assert!(banco::cadena(ANVIL).txs.iter().all(|t| t.para == control));
        assert_eq!(banco::cadena(OTRA).txs.iter().map(|t| t.para).collect::<Vec<_>>(), [elegida]);
        banco::cerrar();
    }

    #[test]
    fn errores_para_mostrar() {
        // Ningún código de `Entrada::error` llega a la pantalla como está.
        let codigos = [modelo::CAMBIO, modelo::REVIRTIO, modelo::SIN_CONFIRMAR, modelo::SIN_SINCRONIZAR, modelo::CERRADA];
        let textos = ["room changed: send again", "transaction failed", "not confirmed", "room is not synced", "app closed before sending"];
        assert_eq!(codigos.map(texto_de_error), textos);
        // Lo demás ya es un texto: el del nodo, o un rechazo.
        assert_eq!(texto_de_error("nonce too low"), "nonce too low");
        assert_eq!(texto_de_error("no gas in your wallet"), "no gas in your wallet");
        assert_eq!(texto_de_error(""), "");
    }

    #[test]
    fn mudar_igual_y_clave() {
        let (_registro, id) = banco::con_sala(ANVIL);
        banco::nodo(OTRA);
        banco::cadena(OTRA).cabeza = 9_000;
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        banco::cadena(OTRA).saldos.insert(wallet, banco::MUCHO);
        // La cadena de la sala no contesta: la mudanza no llega a sellarse, y "mudar igual" la instala.
        banco::cadena(ANVIL).caida = Some("no connection".into());
        esperar(vigia::pasada(ANVIL));
        // Salir de una sala que no llega a estar al día: el aviso no sale, la sala queda, y el motivo
        // viene en un texto para mostrar (no el código que queda guardado).
        assert_eq!(banco::correr(salir(id)).err().as_deref(), Some("room is not synced"));
        assert!(con(|m| m.ver(id).is_some()));
        esperar(mudar(id, OTRA, "")).unwrap();
        banco::hasta(|| cambio(id).is_some_and(|c| !c.saliendo));
        let c = cambio(id).unwrap();
        assert_eq!((c.sellado, c.error.as_deref()), (false, Some("room is not synced")));
        assert_eq!(con(|m| m.ver(id).unwrap().intento.as_ref().unwrap().error.clone()).as_deref(), Some(modelo::SIN_SINCRONIZAR));
        assert_eq!((c.puede_reintentar, c.puede_mudar_igual, c.puede_cancelar), (true, true, true));
        mudar_igual(id).unwrap();
        assert_eq!(cambio(id), None);
        let s = con(|m| (m.ver(id).unwrap().en, m.ver(id).unwrap().lugar().unwrap().chain_id));
        assert_eq!(s, (1, OTRA));
        assert_eq!(vigia::corriendo(), [OTRA]);
        assert!(con(|m| m.ver(id).unwrap().recorrido.invitacion().is_some()));
        assert!(banco::cadena(ANVIL).txs.is_empty() && banco::cadena(OTRA).txs.is_empty());

        // Cambio de clave: no tiene "mudar igual". Sale a la dirección de control del tramo vivo.
        esperar(vigia::pasada(OTRA));
        assert_eq!(cambiar_clave(id, Some(wallet)).err().as_deref(), Some("you cannot remove yourself"));
        cambiar_clave(id, None).unwrap();
        let c = cambio(id).unwrap();
        assert_eq!((c.clase, c.a, c.puede_mudar_igual, c.puede_cancelar), (2, None, false, true));
        banco::rondas(2);
        let control = con(|m| m.ver(id).unwrap().recorrido.dir_control(1).unwrap());
        assert_eq!(banco::cadena(OTRA).txs.last().map(|t| t.para), Some(control));
        assert!(cambio(id).is_some_and(|c| c.en_vuelo && c.sellado));
        assert!(mudar_igual(id).is_err());
        banco::minar(OTRA);
        esperar(vigia::pasada(OTRA));
        assert_eq!(cambio(id), None);
        assert_eq!(con(|m| m.ver(id).unwrap().recorrido.tramos.len()), 3);
        // Quien no creó la sala no puede.
        banco::limpiar();
        let (_registro, b) = banco::con_sala_ajena(ANVIL);
        assert_eq!(cambiar_clave(b, None).err().as_deref(), Some("only the room creator can do that"));
        assert_eq!(esperar(mudar(b, ANVIL, "")).err().as_deref(), Some("only the room creator can do that"));
        assert!(mudar_igual(b).is_err() && reintentar_cambio(b).is_err() && cancelar_cambio(b).is_err());
        banco::cerrar();
    }

    #[test]
    fn guardado_que_falla_se_avisa() {
        use crate::modelo::deposito;
        let (registro, id) = banco::con_sala(ANVIL);
        con(|m| m.clave_local = Some(zeroize::Zeroizing::new([1; 32])));
        esperar(vigia::pasada(ANVIL));
        assert!(registro.avisos.borrow().is_empty());
        // No entra más nada: cada pasada que cambia algo intenta guardar, y se avisa una sola vez.
        deposito::TOPE.set(10);
        for _ in 0..3 {
            banco::avanzar(ANVIL, 1);
            esperar(vigia::pasada(ANVIL));
        }
        let avisos = registro.avisos.borrow().clone();
        assert_eq!(avisos.len(), 1, "{avisos:?}");
        assert!(avisos[0].0.contains("storage full") && avisos[0].1);
        // Un mensaje sale igual, sin otro aviso; una nota de voz también.
        enviar_texto(id, "hola").unwrap();
        banco::rondas(2);
        assert_eq!(banco::cadena(ANVIL).txs.len(), 1);
        assert_eq!(registro.avisos.borrow().len(), 1);
        // Vuelve a entrar y vuelve a fallar: otra racha, otro aviso.
        deposito::TOPE.set(usize::MAX);
        banco::avanzar(ANVIL, 1);
        esperar(vigia::pasada(ANVIL));
        deposito::TOPE.set(10);
        banco::avanzar(ANVIL, 1);
        esperar(vigia::pasada(ANVIL));
        assert_eq!(registro.avisos.borrow().len(), 2);
        // Un cambio de clave no empieza si no queda guardado; un nodo propio tampoco queda.
        assert!(cambiar_clave(id, None).is_err_and(|e| e.contains("storage full")));
        assert_eq!(cambio(id), None);
        assert!(esperar(poner_nodo(OTRA, "https://nodo/777")).is_err_and(|e| e.contains("storage full")));
        assert!(con(|m| m.lector(OTRA).is_none() && !m.verificadas.contains(&OTRA)));
        con(|m| m.almacen.nodos.insert(ANVIL, "https://nodo/31337".into()));
        assert!(esperar(poner_nodo(ANVIL, "https://nodo/31337/otro")).is_err());
        assert_eq!(con(|m| m.lector(ANVIL).map(|l| l.0)), Some("https://nodo/31337".into()));
        deposito::TOPE.set(usize::MAX);
        banco::cerrar();
    }

    /// Una charla de a dos de punta a punta: acá la wallet 7 (con la app y su motor), del otro lado la 9
    /// (otro modelo). Bea saluda (su clave de FrodoKEM), acá se responde (lo encapsulado para ella), y
    /// recién ahí las dos tienen el secreto. Una tercera wallet que manda a la misma dirección no cuenta.
    #[test]
    fn charla_de_a_dos() {
        use crate::modelo::{Despacho, ESPERANDO_CLAVE, Filtro, PasoSaludo};
        use phunes_nucleo::sala5::{LARGO_RESPUESTA_PQ, LARGO_SALUDO, lugar_directo};
        let registro = banco::limpiar();
        let (yo, ella, intrusa) = (banco::billetera(7), banco::billetera(9), banco::billetera(5));
        let (dir_yo, dir_ella) = (yo.0.direccion, ella.0.direccion);
        banco::cadena(ANVIL).cabeza = 100;
        for w in [&yo, &ella, &intrusa] {
            banco::cadena(ANVIL).saldos.insert(w.0.direccion, banco::MUCHO);
        }
        // Acá: con su dirección, sin nada de ella. Una wallet propia, o la misma dos veces, no.
        con(|m| m.almacen.wallets.push(crate::modelo::WalletLocal::from(banco::billetera(3))));
        assert!(con(|m| m.crear_directo("yo", ANVIL, banco::billetera(7), &banco::billetera(3).0.direccion)).is_err());
        let id = con(|m| m.crear_directo("bea", ANVIL, yo, &dir_ella)).unwrap();
        assert!(con(|m| m.crear_directo("bea2", ANVIL, banco::billetera(7), &dir_ella)).unwrap_err().contains("already"));
        let lugar = lugar_directo(ANVIL, &dir_yo, &dir_ella).unwrap();
        con(|m| {
            let s = m.ver(id).unwrap();
            assert!(s.es_directo() && !s.es_canal() && !s.puedo_escribir());
            assert_eq!((s.esperando(), s.con_quien(), s.vivo().unwrap().lugar), (Some(dir_ella), Some(dir_ella), lugar));
            assert_eq!(s.vivo().unwrap().desde_bloque, 1);
            assert!(s.recorrido.invitacion().is_none());
            // La semilla de FrodoKEM es al azar: no sale de la wallet.
            assert_ne!(*s.directo.as_ref().unwrap().semilla, [0u8; 32]);
            assert_eq!(m.paso_de_saludo(id), Some(PasoSaludo::Saludar));
        });
        // Sin armar no se escribe nada (ni zumbidos ni acuses); saludar sí.
        assert_eq!(enviar_texto(id, "hola").err().as_deref(), Some(ESPERANDO_CLAVE));
        assert_eq!(enviar_zumbido(id).err().as_deref(), Some(ESPERANDO_CLAVE));
        // Del otro lado, lo mismo con la dirección de acá. La dirección es la misma; la semilla, otra.
        let mut bea = banco::Otro::directo(ANVIL, &dir_yo);
        assert_eq!(bea.m.ver(bea.id).unwrap().vivo().unwrap().lugar, lugar);
        assert_ne!(bea.m.ver(bea.id).unwrap().directo.as_ref().unwrap().semilla, con(|m| m.ver(id).unwrap().directo.as_ref().unwrap().semilla.clone()));
        // Lee la dirección desde el bloque 1: el filtro de la espera deja pasar las tx de las dos wallets
        // (cualesquiera), no las de otras.
        let control = con(|m| m.pedido_control(id, 100)).unwrap();
        assert_eq!(control.escaneado, 0);
        assert!(matches!(con(|m| m.filtro(id, &control)), Filtro::Detector(_)), "el control, con su detector");
        let p = modelo::Pedido { dir: lugar.direccion, ..control };
        let filtro = con(|m| m.filtro(id, &p));
        assert!(matches!(filtro, Filtro::Par(par) if par == [dir_yo, dir_ella]));
        assert!(filtro.deja(&dir_ella, &[]) && filtro.deja(&dir_yo, &[1; 200]) && !filtro.deja(&intrusa.0.direccion, &[1; 200]));
        // Una pasada acá: la dirección está vacía, una consulta y nada.
        let antes = banco::cadena(ANVIL).pedidos.len();
        esperar(vigia::pasada(ANVIL));
        assert!(con(|m| m.ver(id).unwrap().esperando().is_some()));
        let pedidos: Vec<String> = banco::cadena(ANVIL).pedidos[antes..].iter().map(|p| p.0.clone()).collect();
        assert!(!pedidos.iter().any(|m| m == "eth_getBlockByNumber"), "{pedidos:?}");

        // Una tercera wallet manda a la dirección un saludo bien formado: no es de ninguna de las dos.
        let ajeno = phunes_nucleo::sala5::saludo(&[0x55; 32]);
        let basura = Despacho { chain_id: ANVIL, para: lugar.direccion, datos: ajeno, de: intrusa.0.direccion, clave: intrusa.0.clave.clone() };
        banco::llega(ANVIL, &basura);
        esperar(vigia::pasada(ANVIL));
        assert_eq!(con(|m| m.paso_de_saludo(id)), Some(PasoSaludo::Saludar));

        // Bea saluda: una tx a la dirección con su clave pública de FrodoKEM.
        let saludo = bea.saluda();
        let llego = banco::cadena(ANVIL).txs.iter().find(|t| t.hash == saludo).map(|t| (t.para, t.datos.len()));
        assert_eq!(llego, Some((lugar.direccion, LARGO_SALUDO)));
        assert_eq!(bea.m.ver(bea.id).unwrap().directo.as_ref().unwrap().saludo.as_deref(), Some(saludo.as_str()));
        assert_eq!(bea.m.paso_de_saludo(bea.id), Some(PasoSaludo::Saludaste { en_cadena: false }));
        // Acá se ve: ya está la clave de su wallet (de la firma) y su saludo; falta responder.
        esperar(vigia::pasada(ANVIL));
        con(|m| {
            let d = m.ver(id).unwrap().directo.clone().unwrap();
            assert!(d.llave().is_some() && !d.armada());
            assert_eq!(d.inicio.as_ref().map(|i| i.de), Some(dir_ella));
            assert_eq!(m.paso_de_saludo(id), Some(PasoSaludo::Responder));
        });
        assert_eq!(enviar_texto(id, "hola").err().as_deref(), Some(ESPERANDO_CLAVE));
        // La respuesta: lo encapsulado para su clave. Cuando la lectura la ve en la cadena, la charla
        // queda armada y se lee de nuevo desde ese bloque.
        saludar(id).unwrap();
        assert!(saludar(id).is_err(), "uno a la vez");
        banco::rondas(2);
        assert_eq!(con(|m| m.paso_de_saludo(id)), Some(PasoSaludo::Respondiste));
        let bloque_respuesta = banco::minar(ANVIL);
        banco::rondas(2);
        let respuesta = banco::cadena(ANVIL).txs.iter().find(|t| t.de == dir_yo).map(|t| (t.para, t.datos.len()));
        assert_eq!(respuesta, Some((lugar.direccion, LARGO_RESPUESTA_PQ)));
        esperar(vigia::pasada(ANVIL));
        con(|m| {
            let s = m.ver(id).unwrap();
            assert_eq!(s.esperando(), None);
            assert!(s.puedo_escribir() && m.paso_de_saludo(id).is_none());
            assert_eq!(s.vivo().unwrap().desde_bloque, bloque_respuesta);
            assert_eq!(s.vivo().unwrap().lugar, lugar);
            let d = s.directo.as_ref().unwrap();
            assert!(d.armada() && d.inicio.is_none() && d.pq.is_some());
            let e = s.historial.last().unwrap();
            assert_eq!((e.clase, e.wallet, e.bloque, e.tx.as_ref()), (Clase::Directo, Some(dir_ella), Some(bloque_respuesta), None));
        });
        // Del otro lado: con esa respuesta abre el secreto con su semilla. El mismo de acá.
        bea.lee();
        assert_eq!(bea.m.ver(bea.id).unwrap().esperando(), None);
        assert_eq!(bea.m.ver(bea.id).unwrap().vivo().unwrap().secreto, con(|m| m.ver(id).unwrap().vivo().unwrap().secreto.clone()));
        // Escribir, ahora sí (con la charla al día otra vez): sale a su dirección y la lectura lo confirma.
        esperar(vigia::pasada(ANVIL));
        let tx_hola = banco::confirmar_texto(id, "hola, bea");
        bea.lee();
        bea.lee();
        let s = bea.m.ver(bea.id).unwrap();
        let textos: Vec<(Clase, String)> = s.historial.iter().map(|e| (e.clase, e.texto.clone())).collect();
        assert_eq!(textos, [(Clase::Directo, String::new()), (Clase::Texto, "hola, bea".into())]);
        assert_eq!(s.historial[1].tx.as_deref(), Some(tx_hola.as_str()));
        // Bea contesta; acá llega. Y en una charla de a dos hay acuses y zumbidos, como en una sala.
        let tx_chau = bea.dice("chau");
        bea.lee_hasta(&tx_hola);
        esperar(vigia::pasada(ANVIL));
        con(|m| {
            let s = m.ver(id).unwrap();
            let e = s.historial.iter().find(|e| e.tx.as_deref() == Some(tx_chau.as_str())).unwrap();
            assert_eq!((e.texto.as_str(), e.wallet, e.estado), ("chau", Some(dir_ella), Estado::Recibido));
            assert_eq!(s.leida_por().iter().flatten().collect::<Vec<_>>(), [&dir_ella]);
        });
        assert!(registro.nuevos.borrow().iter().any(|(sala, n)| *sala == id && n.iter().any(|x| x.texto.as_deref() == Some("chau"))));
        enviar_zumbido(id).unwrap();
        banco::cerrar();
    }

    /// Las dos saludan casi a la vez: vale el primer saludo que quedó en la cadena, y responde la otra.
    /// Y la misma wallet en otro dispositivo, sin el respaldo: ve que la charla se armó en otro lado y no
    /// la abre; con el respaldo, sí.
    #[test]
    fn charla_de_a_dos_dos_saludos_y_otro_dispositivo() {
        use crate::modelo::PasoSaludo;
        banco::limpiar();
        let (yo, ella) = (banco::billetera(7), banco::billetera(9));
        let (dir_yo, dir_ella) = (yo.0.direccion, ella.0.direccion);
        banco::cadena(ANVIL).cabeza = 100;
        for w in [&yo, &ella] {
            banco::cadena(ANVIL).saldos.insert(w.0.direccion, banco::MUCHO);
        }
        let id = con(|m| m.crear_directo("bea", ANVIL, yo, &dir_ella)).unwrap();
        let mut bea = banco::Otro::directo(ANVIL, &dir_yo);
        esperar(vigia::pasada(ANVIL));
        // Bea arma su saludo sin haber visto ninguno; acá se saluda y queda minado primero; el de Bea, después.
        bea.lee();
        let envio = bea.m.preparar_saludo(bea.id).unwrap();
        let suyo = bea.sella(&envio);
        assert_eq!(suyo.datos.len(), phunes_nucleo::sala5::LARGO_SALUDO);
        saludar(id).unwrap();
        banco::rondas(2);
        banco::minar(ANVIL);
        banco::rondas(2);
        let tx = banco::llega(ANVIL, &suyo);
        bea.m.enviado(&envio, &tx, ahora());
        // Las dos ven los dos saludos: vale el de acá (el primero de la cadena). A Bea le toca responder.
        esperar(vigia::pasada(ANVIL));
        assert_eq!(con(|m| m.paso_de_saludo(id)), Some(PasoSaludo::Saludaste { en_cadena: true }));
        bea.lee();
        assert_eq!(bea.m.paso_de_saludo(bea.id), Some(PasoSaludo::Responder));
        bea.saluda();
        assert_eq!(bea.m.paso_de_saludo(bea.id), Some(PasoSaludo::Respondiste));
        bea.lee();
        esperar(vigia::pasada(ANVIL));
        assert!(bea.m.ver(bea.id).unwrap().puedo_escribir() && con(|m| m.ver(id).unwrap().puedo_escribir()));
        assert_eq!(bea.m.ver(bea.id).unwrap().vivo().unwrap().secreto, con(|m| m.ver(id).unwrap().vivo().unwrap().secreto.clone()));
        esperar(vigia::pasada(ANVIL));
        banco::confirmar_texto(id, "listo");

        // Otro dispositivo con la wallet de Bea y sin su respaldo: otra semilla. Lee el saludo de acá y
        // "su" respuesta, que no puede volver a armar: la charla es de otro dispositivo, y no saluda.
        let respaldo = {
            bea.m.clave_local = Some(zeroize::Zeroizing::new([7; 32]));
            bea.m.exportar_respaldo(ahora()).unwrap()
        };
        let mut nuevo = banco::Otro::directo(ANVIL, &dir_yo);
        nuevo.lee();
        let s = nuevo.m.ver(nuevo.id).unwrap();
        assert!(s.esperando().is_some() && s.directo.as_ref().unwrap().de_otro_dispositivo);
        assert_eq!(nuevo.m.paso_de_saludo(nuevo.id), Some(PasoSaludo::OtroDispositivo));
        assert!(nuevo.m.preparar_saludo(nuevo.id).is_err());
        // Con el respaldo del primero (trae su semilla y el secreto), se arma y lee lo que se dijo.
        nuevo.m.clave_local = Some(zeroize::Zeroizing::new([7; 32]));
        let abierto = modelo::leer_sobre(&respaldo).unwrap().abrir(&[7; 32]).unwrap();
        assert_eq!(nuevo.m.importar_respaldo(abierto, ahora()).unwrap().actualizadas, 1);
        nuevo.lee();
        nuevo.lee();
        let s = nuevo.m.ver(nuevo.id).unwrap();
        assert!(s.puedo_escribir() && s.historial.iter().any(|e| e.texto == "listo"));
        banco::cerrar();
    }
}
