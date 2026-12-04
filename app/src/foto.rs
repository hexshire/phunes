//! La foto del estado que el hilo del motor le manda a la pantalla: lo que se dibuja, ya armado (las
//! salas, el chat de la elegida, los ajustes, la ventana de la sala que se está mirando). La pantalla no
//! toca el modelo: lo lee de la última foto y pide cambios con órdenes (`hilo::Orden`).
//!
//! `armar_en` es una función pura sobre el modelo (se prueba con un `Modelo` armado a mano o con el banco
//! del motor); `armar` junta lo que el motor da afuera de un `con` y la llama.

use std::sync::Arc;

use phunes_cliente::cadena;
use phunes_cliente::formato::{self, Bloque};
use phunes_cliente::modelo::{self, Clase, De, Entrada, Estado, Modelo, Red, ahora, nombre_medio};
use phunes_cliente::motor::{self, Cambio, con};
use phunes_cliente::tema::Tema;
use phunes_nucleo::sala5::Lugar;

use crate::horas;
use crate::vista::{self, Barra, Cita, Tramos};

/// El tono de un texto.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tono {
    Normal,
    Tenue,
    Ambar,
    Rojo,
    Verde,
}

/// Una sala en la lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilaSala {
    pub id: u64,
    pub nombre: String,
    /// La hora de lo último, o "●3" con no leídos.
    pub derecha: String,
    pub no_leidos: bool,
    /// Lo último, en una línea (o el problema, "! …").
    pub vista: String,
    pub problema: bool,
    pub elegida: bool,
    /// Es un canal (solo sus autores escriben).
    pub canal: bool,
    /// Es una charla de a dos.
    pub directo: bool,
}

/// El encabezado de la sala elegida.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cabecera {
    pub nombre: String,
    /// Cuántas personas.
    pub personas: usize,
    pub bloqueada: bool,
    /// Lo que va en una ventana ancha (la cadena, el bloque) y lo que va siempre (lo que anda mal).
    pub ancho: String,
    pub siempre: String,
    pub tono: Tono,
    /// Sin nodo para la cadena donde está la sala: "add node".
    pub sin_nodo: Option<u64>,
    /// No leídos de las demás salas.
    pub otras: u32,
    pub invita: bool,
    /// Un canal: cuántos autores tiene.
    pub autores: Option<usize>,
    /// Una charla de a dos.
    pub directo: bool,
}

/// Una charla de a dos que espera la clave de la otra wallet: lo que dice su barra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Espera {
    /// Cómo se llama la otra wallet (o su dirección corta).
    pub quien: String,
    /// Tu dirección entera: la que la otra persona necesita.
    pub mi_direccion: String,
    /// En qué va el saludo.
    pub paso: modelo::PasoSaludo,
}

/// La cita de un mensaje que responde a otro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CitaFila {
    /// El original está acá: su renglón y su referencia (clic = ir a él).
    Original { renglon: String, referencia: String },
    SinOriginal,
}

/// La marca de estado de un mensaje.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Marca {
    Normal { marca: &'static str, tono: Tono, titulo: String },
    /// Falló: el error y, si todavía es de esta sesión, su `local` (para `retry`).
    Fallo { error: String, local: Option<u64> },
}

/// Lo de adentro de un globo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cuerpo {
    Texto(Vec<Bloque>),
    Nota { ds: u16 },
    NotaSin,
    Imagen(modelo::Foto),
    ImagenSin,
}

/// Un mensaje en su globo.
#[derive(Clone)]
pub struct Burbuja {
    /// La entrada como está en el historial (para las imágenes, el visor y `retry`).
    pub entrada: Entrada,
    pub propia: bool,
    /// Sigue al anterior de la misma persona: sin repetir quién.
    pub sigue: bool,
    pub quien: String,
    /// A quién se agenda tocando su nombre (los demás).
    pub nombrable: Option<[u8; 20]>,
    /// Su dirección entera.
    pub wallet: String,
    pub hora: String,
    pub cita: Option<CitaFila>,
    pub marca: Marca,
    /// La tx a la que se responde con `↩` (solo lo que ya está en la cadena, donde se puede escribir).
    pub responder: Option<String>,
    /// La tx que se marca como leída con `✓`: lo ajeno que ya está en la cadena, donde se puede escribir,
    /// y que va después de lo que ya marcaste.
    pub acusar: Option<String>,
    /// Su referencia: a dónde lleva una cita que le responde.
    pub ancla: Option<String>,
    /// "3/7", mientras llegan los marcos de un adjunto en varias transacciones.
    pub progreso: Option<String>,
    pub cuerpo: Cuerpo,
}

/// Una fila de la lista de mensajes.
#[derive(Clone)]
pub enum Fila {
    /// El día, un evento (se fue, se mudó, clave nueva) o lo anterior que no está.
    Linea(String),
    NoSoportado,
    Mensaje(Box<Burbuja>),
}

/// La sala elegida, como se dibuja.
#[derive(Clone)]
pub struct SalaVista {
    pub id: u64,
    /// La cadena donde está ahora.
    pub cadena: u64,
    pub cabecera: Cabecera,
    pub filas: Vec<Fila>,
    /// Lo que va debajo de los mensajes.
    pub barra: Barra,
    /// Con `Barra::Espera`: lo que dice.
    pub espera: Option<Espera>,
    /// A qué responde lo próximo que se mande.
    pub respondiendo: Option<Cita>,
    pub saldo: Option<u128>,
    /// Las imágenes de la sala en el orden del chat (para pasar de una a otra en el visor).
    pub imagenes: Vec<Entrada>,
}

/// Tu wallet de la sala elegida, para el encabezado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletCabecera {
    pub rotulo: String,
    pub completa: String,
    pub sin_gas: bool,
}

/// Una wallet de tu lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilaWallet {
    pub direccion: [u8; 20],
    pub nombre: String,
    pub con_frase: bool,
    /// En cuántas salas está.
    pub salas: usize,
}

/// Una persona de la sala, en su ventana.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaVista {
    pub quien: String,
    pub wallet: [u8; 20],
    pub con_llave: bool,
    /// "sure? keeps N of M" si se la saca.
    pub quedan: String,
}

/// Lo de la ventana de una sala ("ⓘ").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetalleSala {
    pub id: u64,
    pub nombre: String,
    pub lugar: Option<Lugar>,
    pub escaneado_hasta: u64,
    pub mi_wallet: [u8; 20],
    pub mi_nombre: String,
    pub tiene_frase: bool,
    pub saldo: Option<u128>,
    pub personas: Vec<PersonaVista>,
    pub admin: bool,
    pub cambio: Option<Cambio>,
    pub restaurando: bool,
    pub cadenas: Vec<u64>,
    /// "sure? keeps N of M" de una clave nueva para todos.
    pub quedan_todos: String,
    /// La dirección de fábrica del tramo siguiente en cada cadena que se puede elegir.
    pub dirs: Vec<(u64, String)>,
    /// Es un canal: solo sus autores escriben.
    pub canal: bool,
    /// Los autores de un canal: cómo se llama cada uno y su wallet.
    pub autores: Vec<(String, [u8; 20])>,
    /// Una charla de a dos: cómo se llama la otra wallet, su dirección y cómo está su clave.
    pub directo: Option<(String, [u8; 20], vista::LlaveDirecto)>,
}

/// Todo lo que la pantalla dibuja.
#[derive(Clone, Default)]
pub struct Foto {
    /// Sube con cada foto.
    pub numero: u64,
    pub hay_guardado: bool,
    /// El motor ya arrancó (se abrió lo guardado): la pantalla de las salas.
    pub abierto: bool,
    pub salas: Vec<FilaSala>,
    pub total_no_leidos: u32,
    pub sel: Option<u64>,
    pub elegida: Option<Arc<SalaVista>>,
    pub wallet: Option<WalletCabecera>,
    pub wallets: Vec<FilaWallet>,
    pub wallet_reciente: Option<[u8; 20]>,
    /// Tus nodos (cadena, URL).
    pub nodos: Vec<(u64, String)>,
    /// Las cadenas que tienen nodo (tuyo o de fábrica).
    pub con_nodo: Vec<u64>,
    /// Las salas que ya están (su id de sala y su nombre), para "join".
    pub conocidas: Vec<([u8; 16], String)>,
    pub temas: Vec<Tema>,
    pub hay_para_respaldar: bool,
    pub detalle: Option<DetalleSala>,
    /// Cómo agendaste a cada wallet (dirección en minúscula → nombre).
    pub agenda: std::collections::BTreeMap<String, String>,
    /// Los avisos prendidos ("settings").
    pub avisos: modelo::Avisos,
}

impl Foto {
    /// El nombre de una sala por su id.
    pub fn nombre_de(&self, id: u64) -> Option<&str> {
        self.salas.iter().find(|s| s.id == id).map(|s| s.nombre.as_str())
    }
}

/// Lo de afuera del modelo que entra en la foto: lo que la pantalla está mirando y lo que el motor
/// sabe fuera de un `con`.
#[derive(Clone, Debug, Default)]
pub struct Afuera {
    pub numero: u64,
    pub abierto: bool,
    pub hay_guardado: bool,
    /// La sala de la ventana abierta ("ⓘ"), si hay.
    pub mirada: Option<u64>,
    /// La tx a la que responde lo próximo en la sala elegida.
    pub respondiendo: Option<String>,
    pub cambio: Option<Cambio>,
}

/// Arma la foto (en el hilo del motor, fuera de todo `con`).
pub fn armar(mut afuera: Afuera) -> Foto {
    if afuera.abierto {
        let (sel, mirada) = con(|m| (m.sel, afuera.mirada.filter(|id| m.ver(*id).is_some())));
        afuera.respondiendo = sel.and_then(motor::respondiendo);
        afuera.cambio = mirada.and_then(motor::cambio);
    }
    con(|m| armar_en(m, &afuera))
}

/// La foto de ese modelo.
pub fn armar_en(m: &Modelo, afuera: &Afuera) -> Foto {
    let mut f = Foto { numero: afuera.numero, hay_guardado: afuera.hay_guardado, abierto: afuera.abierto, ..Default::default() };
    if !afuera.abierto {
        return f;
    }
    let a = &m.almacen;
    f.salas = filas_de_salas(m);
    f.total_no_leidos = m.total_no_leidos();
    f.sel = m.sel.filter(|id| m.ver(*id).is_some());
    f.elegida = m.elegida().map(|s| Arc::new(sala_vista(m, s, afuera.respondiendo.as_deref())));
    f.wallet = m.elegida().map(|s| {
        let nombre = a.wallet(&s.mi_wallet).map(|w| w.nombre.clone()).unwrap_or_default();
        let saldo = m.saldos.get(&s.id).copied();
        WalletCabecera { rotulo: vista::rotulo_de_wallet(&nombre, &s.mi_wallet, saldo), completa: cadena::checksum(&s.mi_wallet), sin_gas: saldo == Some(0) }
    });
    f.wallets = a.wallets.iter().map(|w| FilaWallet { direccion: w.direccion, nombre: w.nombre.clone(), con_frase: w.frase.is_some(), salas: a.salas_de(&w.direccion) }).collect();
    f.wallet_reciente = a.wallet_reciente();
    f.nodos = a.nodos.iter().map(|(k, v)| (*k, v.clone())).collect();
    f.con_nodo = vista::medios(&a.nodos.keys().copied().collect::<Vec<_>>(), None).into_iter().map(|(_, c)| c).filter(|c| m.lector(*c).is_some()).collect();
    f.conocidas = a.salas.iter().map(|s| (s.recorrido.id_sala, s.nombre.clone())).collect();
    f.temas = a.temas();
    f.hay_para_respaldar = m.hay_para_respaldar();
    f.detalle = afuera.mirada.and_then(|id| detalle(m, id, afuera.cambio.clone()));
    f.agenda = a.agenda.clone();
    f.avisos = a.avisos.clone();
    f
}

/// La lista de salas.
pub fn filas_de_salas(m: &Modelo) -> Vec<FilaSala> {
    m.almacen
        .salas
        .iter()
        .map(|s| {
            let problema = m.error_de(s.id).map(str::to_string).or_else(|| match m.redes.get(&s.lugar()?.chain_id) {
                Some(Red::Caida(e)) => Some(e.clone()),
                _ => None,
            });
            let vista = match (&problema, s.historial.last()) {
                (Some(e), _) => format!("! {e}"),
                (None, Some(e)) => vista::resumen(&m.almacen, e, &Tramos::de(s)),
                (None, None) if m.saldos.get(&s.id) == Some(&0) => "no gas".into(),
                (None, None) if s.esperando().is_some() => modelo::ESPERANDO_CLAVE.into(),
                (None, None) => "no messages".into(),
            };
            let derecha = match (s.no_leidos, s.ultima_actividad()) {
                (0, 0) => String::new(),
                (0, t) => horas::hora(t),
                (n, _) => format!("●{n}"),
            };
            FilaSala {
                id: s.id,
                nombre: s.nombre.clone(),
                derecha,
                no_leidos: s.no_leidos > 0,
                vista,
                problema: problema.is_some(),
                elegida: m.sel == Some(s.id),
                canal: s.es_canal(),
                directo: s.es_directo(),
            }
        })
        .collect()
}

/// Lo que va debajo de los mensajes de esa sala.
pub fn barra_de_sala(s: &modelo::SalaLocal) -> Barra {
    vista::barra_de(s.recorrido.bloqueo.is_some(), s.puedo_escribir(), s.esperando().is_some())
}

fn cabecera(m: &Modelo, s: &modelo::SalaLocal) -> Cabecera {
    let cadena = s.lugar().map(|l| l.chain_id).unwrap_or_default();
    let bloqueada = s.recorrido.bloqueo.is_some();
    let (ancho, siempre, tono) = match m.redes.get(&cadena) {
        Some(Red::Caida(e)) => (String::new(), format!(" {e}"), Tono::Rojo),
        None => (String::new(), " connecting".to_string(), Tono::Ambar),
        Some(Red::Bloque(_)) if bloqueada => (format!(" {} ·", nombre_medio(cadena)), " locked".into(), Tono::Ambar),
        Some(Red::Bloque(_)) if !m.esta_al_dia(s.id, ahora()) => (format!(" {} ·", nombre_medio(cadena)), " syncing".into(), Tono::Ambar),
        Some(Red::Bloque(n)) => (format!(" {} · #{n}", nombre_medio(cadena)), String::new(), Tono::Verde),
    };
    let personas = s.personas().len();
    Cabecera {
        nombre: s.nombre.clone(),
        personas,
        bloqueada,
        ancho,
        siempre,
        tono,
        sin_nodo: m.lector(cadena).is_none().then_some(cadena),
        otras: m.total_no_leidos().saturating_sub(s.no_leidos),
        // Una charla de a dos no tiene invitación.
        invita: !bloqueada && !s.es_directo(),
        autores: s.es_canal().then(|| s.recorrido.autores().len()),
        directo: s.es_directo(),
    }
}

/// La sala elegida: el encabezado y las filas de mensajes.
pub fn sala_vista(m: &Modelo, s: &modelo::SalaLocal, respondiendo: Option<&str>) -> SalaVista {
    let a = &m.almacen;
    let barra = barra_de_sala(s);
    let se_escribe = barra == Barra::Escribir;
    // En un canal no hay acuses de lectura (ni para sus autores).
    let se_acusa = se_escribe && !s.es_canal();
    let tramos = Tramos::de(s);
    let citas = s.respondidos();
    // Hasta dónde marcaste como leído, y quiénes leyeron cada mensaje propio.
    let hasta = m.leido_hasta(s.id);
    let leida_por = s.leida_por();
    let mut filas = vec![];
    if tramos.empieza_tarde() {
        filas.push(Fila::Linea(vista::SIN_LO_ANTERIOR.into()));
    }
    let mut dia_antes = None;
    let mut antes: Option<(De, Option<[u8; 20]>, u64, u32)> = None;
    for (i, e) in s.historial.iter().enumerate() {
        let (hoy, rotulo) = horas::dia(e.hora);
        if dia_antes != Some(hoy) {
            dia_antes = Some(hoy);
            filas.push(Fila::Linea(rotulo));
        }
        if let Some(texto) = vista::evento(a, e, &tramos) {
            antes = None;
            filas.push(Fila::Linea(texto));
            continue;
        }
        if e.clase == Clase::Otro {
            antes = None;
            filas.push(Fila::NoSoportado);
            continue;
        }
        let sigue = vista::sigue_a(antes.as_ref(), e, hoy);
        antes = Some((e.de, e.wallet, e.hora, hoy));
        let cita = e.responde.as_ref().map(|r| match citas.get(r.as_str()) {
            Some(o) => CitaFila::Original { renglon: vista::renglon_de_cita(&vista::cita_de(a, o)), referencia: r.clone() },
            None => CitaFila::SinOriginal,
        });
        let wallet = e.wallet.map(|w| cadena::checksum(&w)).unwrap_or_default();
        let error = e.error.as_deref().map(|c| motor::texto_de_error(c).to_string()).unwrap_or_default();
        let marca = match e.estado {
            Estado::Enviando => Marca::Normal { marca: "…", tono: Tono::Ambar, titulo: "sending".into() },
            Estado::Enviado => Marca::Normal { marca: "○", tono: Tono::Ambar, titulo: format!("sent · {}", e.tx.clone().unwrap_or_default()) },
            // Lo que alguien ya leyó: `✓✓`, y en el título quiénes.
            Estado::Confirmado if !leida_por[i].is_empty() => {
                let por: Vec<String> = leida_por[i].iter().map(|w| a.quien(w)).collect();
                Marca::Normal { marca: "✓✓", tono: Tono::Tenue, titulo: format!("block {} · {wallet}{}", e.bloque.unwrap_or(0), vista::leido_por(&por)) }
            }
            Estado::Confirmado => Marca::Normal { marca: "✓", tono: Tono::Tenue, titulo: format!("block {} · {wallet}", e.bloque.unwrap_or(0)) },
            Estado::Recibido => Marca::Normal { marca: "", tono: Tono::Tenue, titulo: format!("block {} · {wallet}", e.bloque.unwrap_or(0)) },
            Estado::Fallo => Marca::Fallo { error, local: e.local },
        };
        let cuerpo = match (e.clase, e.audio, e.imagen) {
            (Clase::Audio, Some(nota), _) => Cuerpo::Nota { ds: nota.ds },
            (Clase::Audio, None, _) => Cuerpo::NotaSin,
            (Clase::Imagen, _, Some(foto)) => Cuerpo::Imagen(foto),
            (Clase::Imagen, _, None) => Cuerpo::ImagenSin,
            _ => Cuerpo::Texto(formato::analizar(&e.texto)),
        };
        filas.push(Fila::Mensaje(Box::new(Burbuja {
            entrada: e.clone(),
            propia: e.de == De::Yo,
            sigue,
            quien: a.quien_de(e),
            nombrable: e.wallet.filter(|_| e.de == De::Otro),
            wallet,
            hora: horas::hora_exacta(e.hora),
            cita,
            marca,
            responder: (se_escribe && e.respondible()).then(|| e.tx.clone().unwrap_or_default()),
            acusar: (se_acusa && e.acusable() && hasta.is_none_or(|h| i > h)).then(|| e.tx.clone().unwrap_or_default()),
            ancla: e.referencia().map(str::to_string),
            progreso: vista::progreso_de(e),
            cuerpo,
        })));
    }
    let respondiendo = respondiendo.and_then(modelo::referencia_de).and_then(|r| s.respondido(r)).map(|e| vista::cita_de(a, e));
    let espera = s.esperando().filter(|_| barra == Barra::Espera).zip(m.paso_de_saludo(s.id)).map(|(otro, paso)| Espera {
        quien: a.quien(&otro),
        mi_direccion: cadena::checksum(&s.mi_wallet),
        paso,
    });
    SalaVista {
        id: s.id,
        cadena: s.lugar().map(|l| l.chain_id).unwrap_or_default(),
        cabecera: cabecera(m, s),
        filas,
        barra,
        espera,
        respondiendo,
        saldo: m.saldos.get(&s.id).copied(),
        imagenes: s.historial.iter().filter(|e| e.clase == Clase::Imagen && e.imagen.is_some()).cloned().collect(),
    }
}

/// Lo de la ventana de la sala `id`.
pub fn detalle(m: &Modelo, id: u64, cambio: Option<Cambio>) -> Option<DetalleSala> {
    let s = m.ver(id)?;
    let a = &m.almacen;
    let admin = s.recorrido.soy_admin();
    let gente = s.personas();
    let total = gente.len();
    let personas = gente
        .iter()
        .map(|p| PersonaVista { quien: a.quien(&p.wallet), wallet: p.wallet, con_llave: p.con_llave, quedan: vista::rotulo_quedan(s.plantel(Some(p.wallet)).len() + 1, total) })
        .collect();
    let lugar = s.lugar();
    let elegida = lugar.map(|l| l.chain_id);
    let dirs = vista::medios(&a.nodos.keys().copied().collect::<Vec<_>>(), elegida)
        .into_iter()
        .filter_map(|(_, c)| s.recorrido.dir_siguiente(c).map(|d| (c, cadena::checksum(&d))))
        .collect();
    Some(DetalleSala {
        id,
        nombre: s.nombre.clone(),
        lugar,
        escaneado_hasta: s.escaneado_hasta,
        mi_wallet: s.mi_wallet,
        mi_nombre: a.wallet(&s.mi_wallet).map(|w| w.nombre.clone()).unwrap_or_default(),
        tiene_frase: a.wallet(&s.mi_wallet).is_some_and(|w| w.frase.is_some()),
        saldo: m.saldos.get(&id).copied(),
        personas,
        admin,
        cambio,
        restaurando: s.restaurando,
        cadenas: s.cadenas(),
        quedan_todos: vista::rotulo_quedan(s.plantel(None).len() + 1, total),
        dirs,
        canal: s.es_canal(),
        autores: s.recorrido.autores().iter().map(|w| (a.quien(w), *w)).collect(),
        directo: s.con_quien().map(|otro| {
            let llave = match s.directo.as_ref() {
                _ if s.esperando().is_some() => vista::LlaveDirecto::Espera,
                Some(d) if d.clasica() => vista::LlaveDirecto::Clasica,
                _ => vista::LlaveDirecto::Hibrida,
            };
            (a.quien(&otro), otro, llave)
        }),
    })
}

/// Lo de la ventana de invitación de una sala (se pide al abrirla: lleva la clave de la sala).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatosInvitacion {
    pub nombre: String,
    /// `None`: la clave cambió y no hay invitación que dar.
    pub invitacion: Option<String>,
    pub mi_wallet: [u8; 20],
    pub tiene_frase: bool,
    /// Después de una mudanza o de un cambio de clave.
    pub cambio: bool,
    /// Una cadena que solo se lee con un nodo propio: (cadena, URL).
    pub nodo: Option<(u64, String)>,
}

pub fn datos_invitacion(m: &Modelo, id: u64) -> Option<DatosInvitacion> {
    let s = m.ver(id)?;
    Some(DatosInvitacion {
        nombre: s.nombre.clone(),
        invitacion: s.recorrido.invitacion().map(|i| i.to_string()),
        mi_wallet: s.mi_wallet,
        tiene_frase: m.almacen.wallet(&s.mi_wallet).is_some_and(|w| w.frase.is_some()),
        cambio: s.vivo().is_some_and(|t| t.n > 0),
        nodo: s.vivo().and_then(|t| m.nodo_para_compartir(t.lugar.chain_id).map(|url| (t.lugar.chain_id, url.to_string()))),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use phunes_cliente::banco::{self, ANVIL, esperar};
    use phunes_cliente::vigia;

    #[test]
    fn la_foto_de_una_sala_con_mensajes() {
        let (_registro, id, mut otro) = banco::con_sala_de_otro(ANVIL);
        esperar(vigia::pasada(ANVIL));
        let tx = otro.dice("hola **che**");
        esperar(vigia::pasada(ANVIL));
        let afuera = Afuera { abierto: true, hay_guardado: true, numero: 7, ..Default::default() };
        let f = con(|m| armar_en(m, &afuera));
        assert_eq!((f.numero, f.sel, f.salas.len()), (7, Some(id), 1));
        assert!(f.salas[0].vista.ends_with(": hola che"));
        let s = f.elegida.clone().unwrap();
        // El día, y el mensaje de la otra persona (con su formato ya leído, a quién se agenda, a qué se responde).
        assert!(matches!(&s.filas[0], Fila::Linea(_)));
        let Fila::Mensaje(b) = &s.filas[1] else { panic!("sin mensaje") };
        assert!(!b.propia && b.nombrable.is_some() && b.responder.as_deref() == Some(tx.as_str()));
        assert!(matches!(&b.cuerpo, Cuerpo::Texto(bl) if bl.len() == 1));
        assert_eq!(s.barra, Barra::Escribir);
        assert_eq!(s.cabecera.personas, 2);
        // Lo que se está respondiendo, en la barra.
        let afuera = Afuera { respondiendo: Some(tx.clone()), ..afuera };
        let f = con(|m| armar_en(m, &afuera));
        assert_eq!(f.elegida.unwrap().respondiendo.clone().map(|c| c.texto), Some("hola che".into()));
        // Sin abrir, nada de las salas.
        let f = con(|m| armar_en(m, &Afuera::default()));
        assert!(f.salas.is_empty() && f.elegida.is_none());
        // La ventana de la sala de otro: no es admin.
        let d = con(|m| detalle(m, id, None)).unwrap();
        assert!(!d.admin && d.personas.len() == 2);
        banco::cerrar();
    }
}
