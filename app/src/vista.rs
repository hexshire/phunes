//! Lo que la pantalla dice, sin dibujar nada: los textos y las reglas. Todo acá es puro (se prueba sin
//! pantalla).

use phunes_cliente::cadena;
use phunes_cliente::formato;
use phunes_cliente::modelo::{Almacen, Clase, De, Entrada, Estado, Importado, MEDIOS, PasoSaludo, SalaLocal, corto, nombre_medio};
use phunes_cliente::motor::Cambio;
use phunes_nucleo::sala5::{FORMATO_1BIT, FORMATO_JPEG};

/// Lo que hay antes de lo que esta app puede leer de la sala.
pub const SIN_LO_ANTERIOR: &str = "earlier messages not included";
/// La cita de un mensaje cuyo original esta app no tiene.
pub const CITA_SIN_ORIGINAL: &str = "↩ earlier message";
/// Cuántos caracteres del mensaje original entran en una cita.
const LARGO_CITA: usize = 120;
/// Cuánto puede pasar entre dos mensajes seguidos de la misma persona para que el segundo no repita su
/// nombre (segundos).
pub const SEGUIDOS: u64 = 300;
/// La única línea de "new room" y de "join" sobre la wallet: va cuando la elegida ya está en otra sala.
pub const MISMA_WALLET: &str = "same wallet links your rooms on chain";
/// Lo que va en lugar de la frase semilla de una wallet que entró por su clave privada.
pub const SIN_FRASE: &str = "imported key: no seed phrase";
/// Al lado de quien todavía no anunció su llave: un cambio de clave no le llega.
pub const SIN_LLAVE: &str = "a new key leaves them out";
/// Los tramos que esta app tiene de una sala (número y cadena): lo que las líneas de evento necesitan.
#[derive(Clone, Default, Debug)]
pub struct Tramos(pub Vec<(u32, u64)>);

impl Tramos {
    pub fn de(s: &SalaLocal) -> Self {
        Tramos(s.recorrido.tramos.iter().map(|t| (t.n, t.lugar.chain_id)).collect())
    }

    fn cadena(&self, n: u32) -> Option<u64> {
        self.0.iter().find(|t| t.0 == n).map(|t| t.1)
    }

    /// La sala se empezó a leer en un tramo que no es el primero: lo anterior no está.
    pub fn empieza_tarde(&self) -> bool {
        self.0.first().is_some_and(|t| t.0 > 0)
    }
}

/// La línea de una entrada que no es un mensaje: alguien se fue, la sala se mudó, cambió la clave.
pub fn evento(agenda: &Almacen, e: &Entrada, tramos: &Tramos) -> Option<String> {
    if e.salida {
        return Some(format!("{} left", agenda.quien_de(e)));
    }
    let a = match e.lugar {
        Some(l) if tramos.cadena(e.tramo) == Some(l.chain_id) => "a new address".into(),
        Some(l) => nombre_medio(l.chain_id),
        None => "another place".into(),
    };
    let propio = (e.de == De::Yo && e.es_control()).then_some(e.estado);
    Some(match (e.clase, propio) {
        (Clase::Mudanza, Some(Estado::Enviando | Estado::Enviado)) => format!("moving the room to {a} …"),
        (Clase::Mudanza, Some(Estado::Fallo)) => format!("move to {a} failed"),
        (Clase::Mudanza, Some(_)) => format!("you moved the room to {a}"),
        (Clase::Mudanza, None) => format!("room moved to {a}"),
        (Clase::Clave, Some(Estado::Enviando | Estado::Enviado)) => "new key …".into(),
        (Clase::Clave, Some(Estado::Fallo)) => "new key failed".into(),
        (Clase::Clave, _) => "new key".into(),
        (Clase::Autores, Some(Estado::Enviando | Estado::Enviado)) => "changing authors …".into(),
        (Clase::Autores, Some(Estado::Fallo)) => "authors change failed".into(),
        (Clase::Autores, _) => format!("authors: {}", autores_de(agenda, e)),
        (Clase::Enlace, _) if e.tramo > 0 && tramos.cadena(e.tramo - 1).is_none() => format!("new invite · {SIN_LO_ANTERIOR}"),
        (Clase::Enlace, _) => "new invite".into(),
        (Clase::Hueco, _) => "older messages unavailable".into(),
        (Clase::Directo, _) => format!("{} is here · only you two can read this chat", agenda.quien_de(e)),
        (Clase::Texto | Clase::Audio | Clase::Imagen | Clase::Otro, _) => return None,
    })
}

/// "ana, 0x1234…ABCD": los autores de una línea de cambio de autores, como los nombra quien mira.
fn autores_de(agenda: &Almacen, e: &Entrada) -> String {
    let nombres: Vec<String> = e.quienes.iter().filter_map(|q| cadena::parsear_dir(q).ok()).map(|w| agenda.quien(&w)).collect();
    nombres.join(", ")
}

/// Lo que se ve de un mensaje al que se responde: quién lo mandó y cómo empieza.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Cita {
    pub quien: String,
    pub texto: String,
}

pub fn cita_de(agenda: &Almacen, e: &Entrada) -> Cita {
    let texto = match e.clase {
        Clase::Audio => "voice note".to_string(),
        Clase::Imagen => "image".to_string(),
        _ => {
            let plano = formato::texto_plano(&e.texto);
            if plano.chars().count() > LARGO_CITA { format!("{}…", plano.chars().take(LARGO_CITA).collect::<String>().trim_end()) } else { plano }
        }
    };
    Cita { quien: agenda.quien_de(e), texto }
}

/// "↩ ana: where do we meet?".
pub fn renglon_de_cita(c: &Cita) -> String {
    format!("↩ {}: {}", c.quien, c.texto)
}

/// Una entrada en una línea, para la lista de salas.
pub fn resumen(agenda: &Almacen, e: &Entrada, tramos: &Tramos) -> String {
    if let Some(linea) = evento(agenda, e, tramos) {
        return linea;
    }
    let quien = agenda.quien_de(e);
    match e.clase {
        Clase::Audio => format!("{quien}: voice note"),
        Clase::Imagen => format!("{quien}: image"),
        Clase::Otro => "unsupported message".into(),
        _ => format!("{quien}: {}", formato::texto_plano(&e.texto)),
    }
}

/// ¿Este mensaje sigue al anterior? (misma persona, el mismo día, poco después)
pub fn sigue_a(antes: Option<&(De, Option<[u8; 20]>, u64, u32)>, e: &Entrada, dia: u32) -> bool {
    antes.is_some_and(|a| (a.0, a.1, a.3) == (e.de, e.wallet, dia) && e.hora.abs_diff(a.2) < SEGUIDOS)
}

/// ¿Son la misma entrada? (una propia sin confirmar, por su id local; las demás, por su tx)
pub fn la_misma(a: &Entrada, b: &Entrada) -> bool {
    match (a.local, b.local) {
        (Some(x), Some(y)) => x == y,
        _ => a.tx.is_some() && a.tx == b.tx && a.marca == b.marca,
    }
}

/// "3/7": cuántos marcos de un adjunto en varias transacciones llegaron, mientras no estén todos.
pub fn progreso_de(e: &Entrada) -> Option<String> {
    e.progreso().map(|(llegaron, son)| format!("{llegaron}/{son}"))
}

/// Lo que va debajo de los mensajes: la caja de escribir, o una línea que la reemplaza.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Barra {
    Escribir,
    /// La clave cambió y a esta wallet no le llegó.
    Bloqueo,
    /// Un canal donde esta wallet no es autora: solo se lee.
    SoloLectura,
    /// Una charla de a dos que espera la clave de la otra wallet.
    Espera,
}

pub fn barra_de(bloqueada: bool, puede_escribir: bool, esperando: bool) -> Barra {
    match (bloqueada, puede_escribir) {
        (true, _) => Barra::Bloqueo,
        (false, false) if esperando => Barra::Espera,
        (false, false) => Barra::SoloLectura,
        (false, true) => Barra::Escribir,
    }
}

/// La marca de una charla de a dos en la lista y en el encabezado.
pub const DIRECTO: &str = "1:1";
/// Lo que dice "new room" de una sala.
pub const AYUDA_SALA: &str = "Everyone with the invite reads and writes. Only you can move it or change its key.";
/// Lo que dice "new room" de un canal.
pub const AYUDA_CANAL: &str = "Everyone with the invite reads; only you write. You can add authors later.";
/// Lo que dice "new room" de una charla de a dos.
pub const AYUDA_DIRECTO: &str =
    "Only your wallet and theirs read and write, with no invite: they create one with your address, on the same chain. Starting it takes two transactions of about 16 kB.";

/// Las cadenas que tienen su botón en "new room" (nombre y chain id); las demás, en "more chains".
pub const CADENAS_DESTACADAS: [(&str, u64); 2] = [("Base", 8453), ("Ethereum", 1)];
/// El nombre (para la accesibilidad) del botón de las demás cadenas en "new room".
pub const MAS_CADENAS: &str = "more chains";
/// El nombre de la lista de las demás cadenas en "new room".
pub const OTRA_CADENA: &str = "other chain";

/// ¿Esa cadena tiene su botón en "new room"?
pub fn destacada(cadena: u64) -> bool {
    CADENAS_DESTACADAS.iter().any(|c| c.1 == cadena)
}

/// Lo que dice el botón de las demás cadenas: "more" si no está elegida ninguna de ellas; si no, la elegida
/// (`propia`: una escrita a mano).
pub fn rotulo_mas_cadenas(cadena: u64, propia: bool) -> String {
    match (propia, destacada(cadena)) {
        (true, _) => "custom".into(),
        (false, true) => "more".into(),
        (false, false) => nombre_medio(cadena),
    }
}

/// La cadena escrita a mano en "new room" y su nodo: (chain id, URL si se escribió). `con_nodo`: ¿esta
/// app ya tiene un nodo para ella? (sin uno, la URL hace falta).
pub fn cadena_propia(id: &str, url: &str, con_nodo: impl Fn(u64) -> bool) -> Result<(u64, Option<String>), String> {
    let cadena = id.trim().parse::<u64>().ok().filter(|c| *c != 0).ok_or("chain id must be a number")?;
    let url = url.trim();
    if url.is_empty() && !con_nodo(cadena) {
        return Err(format!("paste a node URL for chain {cadena}"));
    }
    Ok((cadena, (!url.is_empty()).then(|| url.to_string())))
}
/// Lo que dice la ventana de una charla de a dos en lugar de quién puede cambiarla.
pub const DIRECTO_FIJO: &str = "1:1: nobody can move it, change its key or add anyone.";

/// "key" en la ventana de una charla de a dos.
pub fn rotulo_de_llave(llave: LlaveDirecto) -> &'static str {
    match llave {
        LlaveDirecto::Espera => "waiting: one of you says hi and the other answers",
        LlaveDirecto::Hibrida => "ok · post-quantum (ECDH + FrodoKEM-976): only you two can read and write",
    }
}

/// Lo que dice la barra de una charla de a dos que espera a `quien`, según en qué va el saludo.
pub fn rotulo_de_espera(quien: &str, paso: PasoSaludo) -> String {
    match paso {
        PasoSaludo::Saludar => format!("Waiting for {quien}. They open a 1:1 chat with your address; then one of you says hi and the other answers."),
        PasoSaludo::Saliendo => "sending …".into(),
        PasoSaludo::Saludaste { .. } => format!("You said hi. Waiting for {quien} to open a 1:1 chat with your address and answer."),
        PasoSaludo::Responder => format!("{quien} said hi. Answer to start the chat."),
        PasoSaludo::Respondiste => "You answered. Starting the chat …".into(),
        PasoSaludo::OtroDispositivo => "This chat was set up on another device with this wallet. Restore that device's backup to open it here.".into(),
    }
}

/// El botón de la barra de una charla de a dos que espera: su rótulo y si se puede tocar. `None`: sin botón.
pub fn boton_de_espera(paso: PasoSaludo) -> Option<(&'static str, bool)> {
    match paso {
        PasoSaludo::Saludar => Some(("say hi · 1 tx", true)),
        PasoSaludo::Saliendo => Some(("sending …", false)),
        // Tu saludo todavía no se leyó de la cadena: si se perdió, se puede repetir.
        PasoSaludo::Saludaste { en_cadena: false } => Some(("say hi again", true)),
        PasoSaludo::Responder => Some(("answer · 1 tx", true)),
        PasoSaludo::Saludaste { en_cadena: true } | PasoSaludo::Respondiste | PasoSaludo::OtroDispositivo => None,
    }
}

/// Qué tan fuerte es la clave de una charla de a dos, para su ventana.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LlaveDirecto {
    /// Todavía no está armada.
    Espera,
    /// Armada: ECDH y FrodoKEM.
    Hibrida,
}

/// La línea que reemplaza a la caja en un canal, para quien solo lee.
pub const SOLO_LECTURA: &str = "read-only channel";
/// La marca de un canal en la lista y en el encabezado.
pub const CANAL: &str = "channel";

/// Lo que dice el título de un mensaje propio sobre quiénes lo leyeron (vacío si nadie).
pub fn leido_por(nombres: &[String]) -> String {
    if nombres.is_empty() { String::new() } else { format!(" · read by {}", nombres.join(", ")) }
}

/// "Ana · 0x1234…ABCD · 0.01 ETH": la wallet de la sala elegida y su saldo ahí (sin saldo: "no gas").
pub fn rotulo_de_wallet(nombre: &str, wallet: &[u8; 20], saldo: Option<u128>) -> String {
    let quien = format!("{nombre} · {}", corto(wallet));
    match saldo {
        Some(0) => format!("{quien} · no gas"),
        Some(s) => format!("{quien} · {}", cadena::eth(s)),
        None => quien,
    }
}

/// "Ana · 0x1234…ABCD": una wallet tuya en una lista para elegir.
pub fn rotulo_de_opcion(nombre: &str, wallet: &[u8; 20]) -> String {
    format!("{nombre} · {}", corto(wallet))
}

/// "Base · 8453"; una cadena que no es de fábrica, "chain 5".
pub fn rotulo_cadena(id: u64) -> String {
    match MEDIOS.iter().find(|m| m.1 == id) {
        Some(m) => format!("{} · {id}", m.0),
        None => nombre_medio(id),
    }
}

/// Las cadenas para elegir: las de fábrica y las de tus nodos (`propias`), con `elegida` aunque no esté.
pub fn medios(propias: &[u64], elegida: Option<u64>) -> Vec<(String, u64)> {
    let mut v: Vec<u64> = MEDIOS.iter().map(|m| m.1).collect();
    for id in propias.iter().copied().chain(elegida) {
        if !v.contains(&id) {
            v.push(id);
        }
    }
    v.into_iter().map(|id| (rotulo_cadena(id), id)).collect()
}

/// Un número de bloque, o vacío = `None`.
pub fn bloque_opcional(texto: &str) -> Result<Option<u64>, String> {
    let t = texto.trim().trim_start_matches('#').replace(['.', ','], "");
    if t.is_empty() {
        return Ok(None);
    }
    t.parse().map(Some).map_err(|_| format!("not a block number: {t}"))
}

/// Lo que abre una invitación (después de una mudanza o de un cambio de clave, desde ahí).
pub fn aviso_de_invitacion(cambio: bool) -> &'static str {
    if cambio {
        "⚠ Anyone with this invite can read the room from its last move or new key on."
    } else {
        "⚠ Anyone with this invite can read the room."
    }
}

/// "sure? keeps N of M".
pub fn rotulo_quedan(n: usize, m: usize) -> String {
    format!("sure? keeps {n} of {m}")
}

/// La línea del cambio de sala o de clave pendiente, y si es un error.
pub fn linea_de_cambio(c: &Cambio) -> (String, bool) {
    let que = match (c.clase, c.a) {
        (1, Some(a)) => format!("move to {}", nombre_medio(a.chain_id)),
        (1, None) => "move".into(),
        (3, _) => "authors".into(),
        _ => "new key".to_string(),
    };
    let (como, fallo) = match (c.saliendo, c.en_vuelo, &c.error) {
        (true, ..) => ("sending…", false),
        (_, true, _) => ("sent…", false),
        (_, _, Some(e)) => (e.as_str(), true),
        (_, _, None) if c.sellado => ("not confirmed", true),
        _ => ("not sent", true),
    };
    (format!("{que} · {como}"), fallo)
}

/// El valor de "other…" en la lista de cadenas de la mudanza.
pub const OTRA: &str = "other";

/// La cadena elegida en el formulario de mudanza (la de la lista, o la escrita con "other…").
pub fn cadena_de_mudanza(elegida: &str, otra: &str) -> Option<u64> {
    if elegida == OTRA { otra } else { elegida }.trim().parse().ok().filter(|c| *c != 0)
}

/// "1 room", "2 rooms".
pub fn tantas(n: usize, una: &str, varias: &str) -> String {
    format!("{n} {}", if n == 1 { una } else { varias })
}

/// El aviso de lo que entró de un respaldo.
pub fn texto_de_importe(h: &Importado) -> String {
    let mut partes = vec![];
    if h.nuevas > 0 {
        partes.push(format!("imported {}", tantas(h.nuevas, "room", "rooms")));
    }
    if h.actualizadas > 0 {
        partes.push(format!("updated {}", h.actualizadas));
    }
    if partes.is_empty() {
        let otros: Vec<String> = [(h.wallets, "wallet", "wallets"), (h.contactos, "name", "names"), (h.nodos, "node", "nodes"), (h.temas, "theme", "themes")]
            .into_iter()
            .filter(|x| x.0 > 0)
            .map(|(n, una, varias)| tantas(n, una, varias))
            .collect();
        partes.push(if otros.is_empty() { "nothing new".into() } else { format!("imported {}", otros.join(", ")) });
    }
    if h.salteadas > 0 {
        partes.push(format!("{} skipped", h.salteadas));
    }
    partes.join(" · ")
}

/// "ana nudged you"; si no es en la sala que se está mirando, "ana nudged you in amigos".
pub fn texto_de_zumbido(quien: &str, en_otra: Option<&str>) -> String {
    match en_otra {
        Some(sala) => format!("{quien} nudged you in {sala}"),
        None => format!("{quien} nudged you"),
    }
}

/// "b/w" (1 bit), "gray" o "color".
pub fn rotulo_de_formato(formato: u8) -> &'static str {
    match formato {
        FORMATO_1BIT => "b/w",
        FORMATO_JPEG => "gray",
        _ => "color",
    }
}

/// "send", o "send 4 txs" si sale en más de una transacción.
pub fn rotulo_de_envio(txs: usize) -> String {
    if txs > 1 { format!("send {txs} txs") } else { "send".into() }
}

/// El archivo de un tema exportado: `phunes-theme-<nombre>.json`.
pub fn nombre_de_tema(nombre: &str) -> String {
    let limpio: String = nombre.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    format!("phunes-theme-{limpio}.json")
}

/// El nombre del PNG de una imagen guardada desde el visor.
pub fn nombre_de_imagen(e: &Entrada) -> String {
    format!("phunes-{}.png", e.tx.as_deref().map_or_else(|| e.hora.to_string(), |tx| tx.trim_start_matches("0x").chars().take(12).collect()))
}

/// "N person" / "N people"; en un canal, cuántos escriben: " · channel · N authors".
pub fn rotulo_personas(n: usize, autores: Option<usize>) -> String {
    match autores {
        Some(a) => format!(" · {CANAL} · {a} {}", if a == 1 { "author" } else { "authors" }),
        None => format!(" · {n} {}", if n == 1 { "person" } else { "people" }),
    }
}

/// El aviso de un retiro: "withdrew 0.01 ETH · tx 0x1234567890…".
pub fn texto_de_retiro(hash: &str, valor: u128) -> String {
    format!("withdrew {} · tx {}…", cadena::eth(valor), hash.get(..12).unwrap_or(hash))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use phunes_cliente::modelo::{Foto, NotaVoz};
    use phunes_nucleo::sala5::Lugar;

    const BEA: [u8; 20] = [0x11; 20];

    fn de_bea(clase: Clase) -> Entrada {
        let mut e: Entrada = serde_json::from_str(r#"{"d":"Otro","h":1,"e":"Recibido"}"#).unwrap();
        e.wallet = Some(BEA);
        e.clase = clase;
        e
    }

    fn mia(clase: Clase, estado: Estado) -> Entrada {
        let mut e = de_bea(clase);
        e.de = De::Yo;
        e.wallet = Some([0x77; 20]);
        e.estado = estado;
        e
    }

    fn con_bea() -> Almacen {
        let mut a = Almacen::default();
        a.agenda.insert(cadena::hex_dir(&BEA), "bea".into());
        a
    }

    #[test]
    fn lineas_de_evento() {
        let a = con_bea();
        let tramos = Tramos(vec![(0, 8453), (1, 10)]);
        let mut salida = de_bea(Clase::Texto);
        salida.salida = true;
        assert_eq!(evento(&a, &salida, &tramos).as_deref(), Some("bea left"));
        let mut mudanza = de_bea(Clase::Mudanza);
        mudanza.lugar = Some(Lugar { chain_id: 10, direccion: [1; 20] });
        assert_eq!(evento(&a, &mudanza, &tramos).as_deref(), Some("room moved to Optimism"));
        mudanza.tramo = 1;
        assert_eq!(evento(&a, &mudanza, &tramos).as_deref(), Some("room moved to a new address"));
        let mut propia = mia(Clase::Mudanza, Estado::Enviando);
        propia.lugar = Some(Lugar { chain_id: 8453, direccion: [2; 20] });
        propia.tramo = 1;
        assert_eq!(evento(&a, &propia, &tramos).as_deref(), Some("moving the room to Base …"));
        propia.estado = Estado::Fallo;
        assert_eq!(evento(&a, &propia, &tramos).as_deref(), Some("move to Base failed"));
        propia.estado = Estado::Confirmado;
        assert_eq!(evento(&a, &propia, &tramos).as_deref(), Some("you moved the room to Base"));
        assert_eq!(evento(&a, &mia(Clase::Clave, Estado::Enviado), &tramos).as_deref(), Some("new key …"));
        assert_eq!(evento(&a, &mia(Clase::Clave, Estado::Fallo), &tramos).as_deref(), Some("new key failed"));
        assert_eq!(evento(&a, &de_bea(Clase::Clave), &tramos).as_deref(), Some("new key"));
        // Canal: los autores de ahora, como los nombra quien mira.
        let mut autores = de_bea(Clase::Autores);
        autores.quienes = vec![cadena::hex_dir(&BEA), cadena::hex_dir(&[0x22; 20])];
        assert_eq!(evento(&a, &autores, &tramos).as_deref(), Some("authors: bea, 0x2222…2222"));
        assert_eq!(evento(&a, &mia(Clase::Autores, Estado::Enviando), &tramos).as_deref(), Some("changing authors …"));
        assert_eq!(evento(&a, &mia(Clase::Autores, Estado::Fallo), &tramos).as_deref(), Some("authors change failed"));
        let mut enlace = de_bea(Clase::Enlace);
        assert_eq!(evento(&a, &enlace, &tramos).as_deref(), Some("new invite"));
        enlace.tramo = 3;
        assert_eq!(evento(&a, &enlace, &tramos).as_deref(), Some("new invite · earlier messages not included"));
        assert_eq!(evento(&a, &de_bea(Clase::Hueco), &tramos).as_deref(), Some("older messages unavailable"));
        for clase in [Clase::Texto, Clase::Audio, Clase::Imagen, Clase::Otro] {
            assert_eq!(evento(&a, &de_bea(clase), &tramos), None);
        }
        assert!(Tramos(vec![(2, 1)]).empieza_tarde() && !tramos.empieza_tarde());
    }

    #[test]
    fn resumenes_y_citas() {
        let a = con_bea();
        let t = Tramos::default();
        let mut texto = de_bea(Clase::Texto);
        texto.texto = "**hola**\n> che".into();
        assert_eq!(resumen(&a, &texto, &t), "bea: hola che");
        let mut nota = de_bea(Clase::Audio);
        nota.audio = Some(NotaVoz { codec: 1, ds: 42, bytes: 10 });
        assert_eq!(resumen(&a, &nota, &t), "bea: voice note");
        assert_eq!(resumen(&a, &de_bea(Clase::Imagen), &t), "bea: image");
        assert_eq!(resumen(&a, &de_bea(Clase::Otro), &t), "unsupported message");
        assert_eq!(resumen(&a, &mia(Clase::Texto, Estado::Enviado), &t), "you: ");
        assert_eq!(a.quien_de(&mia(Clase::Texto, Estado::Enviado)), "you");
        // Sin agendar, la dirección corta.
        assert_eq!(Almacen::default().quien_de(&texto), corto(&BEA));
        let largo = de_bea(Clase::Texto);
        let largo = Entrada { texto: "x".repeat(300), ..largo };
        let c = cita_de(&a, &largo);
        assert_eq!((c.quien.as_str(), c.texto.chars().count()), ("bea", LARGO_CITA + 1));
        assert!(c.texto.ends_with('…'));
        let foto = Entrada { imagen: Some(Foto { formato: 1, ancho: 2, alto: 2, bytes: 4 }), ..de_bea(Clase::Imagen) };
        assert_eq!(renglon_de_cita(&cita_de(&a, &foto)), "↩ bea: image");
    }

    #[test]
    fn mensajes_seguidos() {
        let e = Entrada { hora: 1000, ..de_bea(Clase::Texto) };
        let antes = (De::Otro, Some(BEA), 900u64, 7u32);
        assert!(sigue_a(Some(&antes), &e, 7));
        assert!(!sigue_a(Some(&antes), &e, 8));
        assert!(!sigue_a(Some(&(De::Otro, Some(BEA), 600, 7)), &e, 7));
        assert!(!sigue_a(Some(&(De::Yo, Some(BEA), 900, 7)), &e, 7));
        assert!(!sigue_a(None, &e, 7));
        // La misma entrada: por su local o por su tx y su marca.
        let mut x = mia(Clase::Texto, Estado::Enviando);
        x.local = Some(3);
        assert!(la_misma(&x, &x.clone()));
        let y = Entrada { local: None, tx: Some("0xab".into()), marca: Some("m".into()), ..de_bea(Clase::Texto) };
        assert!(la_misma(&y, &y.clone()) && !la_misma(&x, &y));
    }

    #[test]
    fn barras_rotulos_y_textos() {
        assert_eq!(barra_de(false, true, false), Barra::Escribir);
        assert_eq!(barra_de(true, true, false), Barra::Bloqueo);
        assert_eq!(barra_de(false, false, false), Barra::SoloLectura);
        assert_eq!(barra_de(true, false, false), Barra::Bloqueo);
        // Una charla de a dos sin la clave de la otra wallet.
        assert_eq!(barra_de(false, false, true), Barra::Espera);
        assert_eq!(barra_de(true, false, true), Barra::Bloqueo);
        let w = [0x62; 20];
        assert_eq!(rotulo_de_wallet("Hex", &w, Some(0)), format!("Hex · {} · no gas", corto(&w)));
        assert_eq!(rotulo_de_wallet("Hex", &w, None), format!("Hex · {}", corto(&w)));
        assert!(rotulo_de_wallet("Hex", &w, Some(10u128.pow(16))).ends_with("ETH"));
        assert_eq!(rotulo_cadena(8453), "Base · 8453");
        assert_eq!(rotulo_cadena(5), "chain 5");
        let m = medios(&[777001, 8453], Some(5));
        assert_eq!(m.len(), MEDIOS.len() + 2);
        assert_eq!(m.last().unwrap(), &("chain 5".to_string(), 5));
        assert_eq!(bloque_opcional(" #1.234 "), Ok(Some(1234)));
        assert_eq!(bloque_opcional(""), Ok(None));
        assert!(bloque_opcional("x").is_err());
        assert_eq!(cadena_de_mudanza(OTRA, " 77 "), Some(77));
        assert_eq!(cadena_de_mudanza("10", "77"), Some(10));
        assert_eq!(cadena_de_mudanza(OTRA, "0"), None);
        assert_eq!(rotulo_quedan(3, 5), "sure? keeps 3 of 5");
        assert_eq!(texto_de_zumbido("ana", Some("amigos")), "ana nudged you in amigos");
        assert_eq!(texto_de_zumbido("ana", None), "ana nudged you");
        assert_eq!((rotulo_de_formato(1), rotulo_de_formato(2), rotulo_de_formato(3)), ("b/w", "gray", "color"));
        assert_eq!((rotulo_de_envio(1), rotulo_de_envio(4)), ("send".to_string(), "send 4 txs".to_string()));
        assert_eq!(nombre_de_tema("my theme/1"), "phunes-theme-my-theme-1.json");
        assert_eq!(rotulo_personas(1, None), " · 1 person");
        assert_eq!(rotulo_personas(3, None), " · 3 people");
        assert_eq!(rotulo_personas(3, Some(1)), " · channel · 1 author");
        assert_eq!(rotulo_personas(1, Some(2)), " · channel · 2 authors");
        assert_eq!(leido_por(&[]), "");
        assert_eq!(leido_por(&["ana".into(), "0x5a45…24d4".into()]), " · read by ana, 0x5a45…24d4");
        let e = Entrada { tx: Some(format!("0x{}", "ab".repeat(32))), ..de_bea(Clase::Imagen) };
        assert_eq!(nombre_de_imagen(&e), "phunes-abababababab.png");
    }

    #[test]
    fn importes() {
        let base = Importado { nuevas: 0, actualizadas: 0, salteadas: 0, wallets: 0, contactos: 0, nodos: 0, temas: 0 };
        assert_eq!(texto_de_importe(&base), "nothing new");
        assert_eq!(texto_de_importe(&Importado { nuevas: 2, actualizadas: 1, salteadas: 1, ..base }), "imported 2 rooms · updated 1 · 1 skipped");
        assert_eq!(texto_de_importe(&Importado { wallets: 1, nodos: 2, ..base }), "imported 1 wallet, 2 nodes");
    }

    #[test]
    fn cambios_pendientes() {
        let c = Cambio {
            clase: 1,
            a: Some(Lugar { chain_id: 10, direccion: [0; 20] }),
            en_vuelo: false,
            saliendo: true,
            sellado: false,
            error: None,
            puede_reintentar: false,
            puede_mudar_igual: false,
            puede_cancelar: true,
        };
        assert_eq!(linea_de_cambio(&c), ("move to Optimism · sending…".into(), false));
        let c = Cambio { clase: 2, saliendo: false, en_vuelo: false, sellado: true, ..c };
        assert_eq!(linea_de_cambio(&c), ("new key · not confirmed".into(), true));
        let c = Cambio { error: Some("no gas".into()), ..c };
        assert_eq!(linea_de_cambio(&c), ("new key · no gas".into(), true));
        let c = Cambio { clase: 3, error: None, saliendo: true, ..c };
        assert_eq!(linea_de_cambio(&c), ("authors · sending…".into(), false));
    }
}
