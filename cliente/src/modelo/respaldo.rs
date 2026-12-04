//! El respaldo ("export chats" / "import chats"): para pasar todo a otro dispositivo o guardarlo aparte.
//!
//! Lleva las claves, no los mensajes (esos se vuelven a leer de la cadena): tus wallets, tu agenda,
//! tus nodos, los temas que importaste y, por cada sala, su nombre, la wallet que usa, una invitación por
//! cada tramo que este dispositivo tiene y, si la creaste acá, su semilla de control. Una charla de a dos
//! no tiene invitación: lleva con quién es, su cadena, desde qué bloque se lee, tu semilla de FrodoKEM
//! para ella (que no sale de la wallet: sin el respaldo, otro dispositivo no la abre) y, si ya está
//! armada, la clave pública de la otra wallet y el secreto de FrodoKEM.
//!
//! Texto: `PHUNES-BACKUP:` + Base64 de un sobre como el de lo guardado (cabecera || nonce ||
//! XChaCha20-Poly1305), con la misma clave (la de tu contraseña y la sal de este dispositivo), un nonce
//! nuevo, otro primer byte en la cabecera y otro dominio en los datos asociados: un respaldo no se
//! abre como lo guardado, ni al revés.
//!
//! Al importar, todo lo de adentro se toma como ajeno: cada sala se vuelve a armar por los caminos que
//! ya verifican (`Recorrido::de_invitacion`, `fusionar`, `poner_semilla`); nunca se deserializa un
//! `Recorrido`. Lo que no cierra se saltea y lo demás entra.

use phunes_nucleo::semilla;

use super::*;

pub const PREFIJO_RESPALDO: &str = "PHUNES-BACKUP:";
/// Lo que se dice de un texto que no es un respaldo (o que está cortado o cambiado).
pub const NO_ES_RESPALDO: &str = "not a Phunes backup";
/// Tope del texto que se acepta como respaldo (bytes).
pub const MAX_RESPALDO: usize = 2 * 1024 * 1024;

// Etiqueta interna: conserva el nombre viejo (hexchat) a propósito; cambiarla cambiaría el sobre.
const DOMINIO: &[u8] = b"hexchat/respaldo/v1";
/// Primer byte de la cabecera (el de lo guardado es 5).
const FORMATO: u8 = 1;
/// Versión del contenido (el JSON).
const CONTENIDO: u8 = 1;

// Topes de lo que se acepta de adentro de un respaldo.
const MAX_WALLETS: usize = 1000;
const MAX_SALAS: usize = 1000;
const MAX_TRAMOS: usize = 512;
const MAX_CONTACTOS: usize = 5000;
const MAX_NODOS: usize = 200;
const MAX_FRASE: usize = 400;
const MAX_TEMAS: usize = crate::tema::MAX_TEMAS;

#[derive(Serialize, Deserialize)]
struct WalletR {
    #[serde(default)]
    nombre: String,
    /// La clave privada, en hex.
    clave: Zeroizing<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frase: Option<Zeroizing<String>>,
}

#[derive(Serialize, Deserialize)]
struct SalaR {
    #[serde(default)]
    nombre: String,
    /// La dirección de la wallet que usa (una de `wallets`).
    wallet: String,
    /// Una por cada tramo que se tiene, de menor a mayor `n` (`PHUNES:`).
    invitaciones: Vec<Zeroizing<String>>,
    /// La semilla de control, en hex: solo si la sala se creó en el dispositivo que exporta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    semilla: Option<Zeroizing<String>>,
    /// Una charla de a dos (desde 6.2; sin invitaciones: una versión anterior la saltea).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    directo: Option<DirectoR>,
}

#[derive(Serialize, Deserialize)]
struct DirectoR {
    /// La otra wallet.
    con: String,
    cadena: u64,
    /// Desde qué bloque se lee.
    desde: u64,
    /// La clave pública de la otra wallet (comprimida, en hex), si ya está.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    llave: Option<String>,
    /// Tu semilla de FrodoKEM para esta charla, en hex (desde 6.3; sin ella, una charla de 6.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    semilla: Option<Zeroizing<String>>,
    /// El secreto de FrodoKEM, en hex, si la charla ya está armada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pq: Option<Zeroizing<String>>,
}

#[derive(Serialize, Deserialize)]
struct Contenido {
    /// 1.
    v: u8,
    /// Cuándo se hizo (segundos desde 1970).
    #[serde(default)]
    hora: u64,
    #[serde(default)]
    wallets: Vec<WalletR>,
    /// Dirección → nombre.
    #[serde(default)]
    agenda: BTreeMap<String, String>,
    /// Chain id (decimal) → URL.
    #[serde(default)]
    nodos: BTreeMap<String, String>,
    #[serde(default)]
    salas: Vec<SalaR>,
    /// Los temas importados, cada uno su JSON (desde 5.5; una versión anterior no los mira).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    temas: Vec<String>,
}

/// Un respaldo ya abierto (descifrado y con sus topes revisados). Lo de adentro todavía no se validó:
/// eso lo hace `Modelo::importar_respaldo`, cosa por cosa.
pub struct Respaldo(Contenido);

impl Respaldo {
    /// Cuántas salas trae.
    pub fn salas(&self) -> usize {
        self.0.salas.len()
    }
}

/// Un respaldo leído y todavía cerrado: su cabecera (ya revisada) y sus bytes.
pub struct Sobre {
    pub parametros: Parametros,
    pub sal: [u8; 16],
    bytes: Vec<u8>,
}

/// Lee el texto de un respaldo (el archivo, o pegado: los espacios y saltos de línea no cuentan). Revisa
/// el tamaño y la cabecera antes de que nadie derive nada. No lo abre.
pub fn leer_sobre(texto: &str) -> R<Sobre> {
    if texto.len() > MAX_RESPALDO {
        return Err(NO_ES_RESPALDO.into());
    }
    let limpio: String = texto.chars().filter(|c| !c.is_whitespace()).collect();
    let cuerpo = limpio
        .get(..PREFIJO_RESPALDO.len())
        .filter(|p| p.eq_ignore_ascii_case(PREFIJO_RESPALDO))
        .and_then(|_| limpio.get(PREFIJO_RESPALDO.len()..))
        .ok_or(NO_ES_RESPALDO)?;
    let bytes = Base64::decode_vec(cuerpo).map_err(|_| NO_ES_RESPALDO)?;
    let (parametros, sal) = leer_cabecera_de(&bytes, FORMATO).ok_or(NO_ES_RESPALDO)?;
    Ok(Sobre { parametros, sal, bytes })
}

impl Sobre {
    /// ¿Lo cerró esta misma clave? (la misma sal y los mismos parámetros que lo guardado acá: ahí
    /// alcanza con la clave que ya está en memoria, sin preguntar nada)
    pub fn de_esta_clave(&self, m: &Modelo) -> bool {
        m.clave_local.is_some() && self.sal == m.sal && self.parametros == m.parametros
    }

    /// La clave de este respaldo a partir de su contraseña (Argon2id con su sal y sus parámetros).
    pub fn derivar(&self, contrasena: &str) -> R<Zeroizing<[u8; 32]>> {
        derivar(contrasena, &self.sal, self.parametros)
    }

    /// Abre el respaldo con esa clave. `Err("wrong password")` si no es la suya (o si al texto le falta
    /// o le cambiaron algo: no se puede distinguir).
    pub fn abrir(&self, clave: &[u8; 32]) -> R<Respaldo> {
        let claro = abrir_sobre(&self.bytes, clave, DOMINIO).ok_or(CONTRASENA)?;
        let c: Contenido = serde_json::from_slice(&claro).map_err(|_| NO_ES_RESPALDO)?;
        if c.v > CONTENIDO {
            return Err("backup is from a newer version".into());
        }
        let entra = c.v == CONTENIDO
            && c.wallets.len() <= MAX_WALLETS
            && c.salas.len() <= MAX_SALAS
            && c.agenda.len() <= MAX_CONTACTOS
            && c.nodos.len() <= MAX_NODOS
            && c.temas.len() <= MAX_TEMAS
            && c.salas.iter().all(|s| s.invitaciones.len() <= MAX_TRAMOS);
        if !entra {
            return Err(NO_ES_RESPALDO.into());
        }
        Ok(Respaldo(c))
    }
}

/// Lo guardado de un dispositivo que arranca de un respaldo ("restore backup"): vacío, con la contraseña
/// del respaldo. `clave` es la que ya abrió el respaldo: si sus parámetros son los de ahora, lo guardado
/// usa esa misma clave y esa misma sal (no hace falta derivar otra vez, y los respaldos de un dispositivo
/// se abren en el otro sin preguntar); si no, una clave nueva con los de ahora.
pub fn crear_de_respaldo(sobre: &Sobre, clave: Zeroizing<[u8; 32]>, contrasena: &str) -> R<Abierto> {
    if sobre.parametros != PARAMETROS {
        return crear(contrasena);
    }
    Ok(Abierto { almacen: Almacen { version: VERSION, ..Default::default() }, clave, sal: sobre.sal, parametros: sobre.parametros })
}

/// Lo que entró de un respaldo.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Importado {
    /// Salas que no estaban.
    pub nuevas: usize,
    /// Salas que ya estaban y avanzaron (o recibieron la clave de quien las creó).
    pub actualizadas: usize,
    /// Salas que no se pudieron armar (no entraron).
    pub salteadas: usize,
    pub wallets: usize,
    pub contactos: usize,
    pub nodos: usize,
    pub temas: usize,
}

impl Importado {
    /// ¿Entró algo?
    pub fn cambio(&self) -> bool {
        self.nuevas + self.actualizadas + self.wallets + self.contactos + self.nodos + self.temas > 0
    }
}

fn clave_de_hex(texto: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut k = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(texto.trim().trim_start_matches("0x"), &mut k[..]).ok()?;
    Some(k)
}

/// Una wallet del respaldo, si su clave sirve. El nombre pasa por `leer_nombre` (si no sirve, queda sin
/// nombre: "wallet N") y la frase solo queda si es la de esa misma wallet.
fn wallet_de(w: &WalletR) -> Option<WalletLocal> {
    let clave = clave_de_hex(&w.clave)?;
    let wallet = Wallet::desde_clave(&clave).ok()?;
    let nombre = leer_nombre(&w.nombre).ok().flatten().unwrap_or_default();
    let frase = w.frase.as_ref().filter(|f| f.len() <= MAX_FRASE).and_then(|f| {
        let de_la_frase = semilla::wallet_de_frase(f).ok()?;
        (de_la_frase.direccion == wallet.direccion).then(|| semilla::normalizar(f))
    });
    Some(WalletLocal { nombre, direccion: wallet.direccion, clave: wallet.clave, frase, creada: 0 })
}

/// El recorrido de una sala del respaldo, armado solo por caminos que verifican: la primera
/// invitación, cada una de las que siguen (tiene que avanzar) y, al final, la semilla de control (tiene
/// que ser la de esa sala). `None` si algo no cierra.
fn recorrido_de(s: &SalaR) -> Option<Recorrido> {
    let (primera, resto) = s.invitaciones.split_first()?;
    let mut r = Recorrido::de_invitacion(primera).ok()?;
    for invitacion in resto {
        if r.fusionar(&Recorrido::de_invitacion(invitacion).ok()?) != Fusion::Avanza {
            return None;
        }
    }
    if let Some(semilla) = &s.semilla {
        r.poner_semilla(&*clave_de_hex(semilla)?).ok()?;
    }
    Some(r)
}

impl Modelo {
    /// ¿Hay algo que exportar?
    pub fn hay_para_respaldar(&self) -> bool {
        let a = &self.almacen;
        !(a.salas.is_empty() && a.wallets.is_empty() && a.agenda.is_empty() && a.nodos.is_empty() && a.temas.is_empty())
    }

    /// "export chats": el texto del respaldo, cerrado con la clave que está en memoria.
    pub fn exportar_respaldo(&self, ahora: u64) -> R<String> {
        let clave = self.clave_local.as_ref().ok_or("locked")?;
        let a = &self.almacen;
        let de_wallet = |nombre: &str, clave: &[u8; 32], frase: &Option<Zeroizing<String>>| WalletR {
            nombre: nombre.to_string(),
            clave: Zeroizing::new(hex::encode(clave)),
            frase: frase.clone(),
        };
        let mut wallets: Vec<WalletR> = a.wallets.iter().map(|w| de_wallet(&w.nombre, &w.clave, &w.frase)).collect();
        // La wallet de cada sala está en la lista (entra con la sala); si alguna no, va igual.
        let mut sueltas: Vec<[u8; 20]> = vec![];
        for s in a.salas.iter().filter(|s| a.wallet(&s.mi_wallet).is_none()) {
            if !sueltas.contains(&s.mi_wallet) {
                sueltas.push(s.mi_wallet);
                wallets.push(de_wallet("", &s.mi_clave, &s.frase));
            }
        }
        let salas = a.salas.iter()
            .map(|s| SalaR {
                nombre: s.nombre.clone(),
                wallet: cadena::hex_dir(&s.mi_wallet),
                invitaciones: (0..s.recorrido.tramos.len()).filter_map(|t| s.recorrido.invitacion_de(t)).collect(),
                semilla: s.recorrido.semilla_control.as_ref().filter(|_| s.recorrido.soy_admin()).map(|k| Zeroizing::new(hex::encode(&k[..]))),
                directo: s.directo.as_ref().filter(|_| s.es_directo()).and_then(|d| {
                    let t = s.recorrido.tramos.first()?;
                    Some(DirectoR {
                        con: cadena::hex_dir(&d.otro),
                        cadena: t.lugar.chain_id,
                        desde: t.desde_bloque,
                        llave: d.llave().map(hex::encode),
                        semilla: d.semilla.as_ref().map(|k| Zeroizing::new(hex::encode(&k[..]))),
                        pq: d.pq.as_ref().filter(|_| d.armada()).map(|k| Zeroizing::new(hex::encode(k))),
                    })
                }),
            })
            .collect();
        let contenido = Contenido {
            v: CONTENIDO,
            hora: ahora,
            wallets,
            agenda: a.agenda.clone(),
            nodos: a.nodos.iter().map(|(c, url)| (c.to_string(), url.clone())).collect(),
            salas,
            temas: a.temas.clone(),
        };
        let claro = Zeroizing::new(serde_json::to_vec(&contenido).map_err(|e| e.to_string())?);
        let sobre = sellar_sobre(&claro, clave, &cabecera_de(FORMATO, self.parametros, &self.sal), DOMINIO)?;
        let texto = format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&sobre));
        if texto.len() > MAX_RESPALDO {
            return Err("too much to export".into());
        }
        Ok(texto)
    }

    /// "import chats": suma lo del respaldo a lo que hay acá, sin pisar nada.
    ///
    /// - Wallets: entran las que faltan (por dirección).
    /// - Agenda: un nombre entra solo para una dirección que acá no tiene ninguno.
    /// - Nodos: uno entra solo para una cadena que acá no tiene nodo (ni propio ni de fábrica).
    /// - Temas: entra el que se lee bien (`tema::leer`) y tiene un nombre que acá no está.
    /// - Salas: la que no está entra con su wallet, a leerse desde el inicio de su primer tramo
    ///   (`restaurando`). La que está con esa misma wallet recibe las
    ///   invitaciones del respaldo como si se pegaran, de la más vieja a la más nueva (las que ya tiene
    ///   no cambian nada; las que siguen, la hacen avanzar) y, si acá falta, la semilla de control; si
    ///   con eso cambió, se lee toda de nuevo (para no saltear lo que faltaba leer y para saber las
    ///   llaves de los demás). La que está con otra wallet entra como una sala más ("nombre (2)" si el
    ///   nombre está usado).
    ///
    /// Guarda una sola vez, al final; si no se puede guardar, todo queda como estaba.
    pub fn importar_respaldo(&mut self, respaldo: Respaldo, ahora: u64) -> R<Importado> {
        let antes = Zeroizing::new(serde_json::to_vec(&self.almacen).map_err(|e| e.to_string())?);
        let hecho = self.sumar_respaldo(&respaldo.0, ahora);
        if hecho.cambio()
            && let Err(e) = self.guardar()
        {
            self.almacen = serde_json::from_slice(&antes).map_err(|_| e.clone())?;
            // Lo que se haya pedido a un nodo con el estado de recién ya no vale.
            for id in self.almacen.salas.iter().map(|s| s.id).collect::<Vec<_>>() {
                self.subir_generacion(id);
            }
            self.ordenar();
            return Err(e);
        }
        self.ordenar();
        Ok(hecho)
    }

    fn sumar_respaldo(&mut self, c: &Contenido, ahora: u64) -> Importado {
        let mut hecho = Importado::default();
        // Wallets: todas las que sirven quedan a mano para las salas; a la lista entran las que faltan.
        let disponibles: Vec<WalletLocal> = c.wallets.iter().filter_map(wallet_de).collect();
        for w in &disponibles {
            if self.almacen.wallet(&w.direccion).is_none() {
                self.almacen.anotar_wallet(w.clone(), ahora);
                hecho.wallets += 1;
            }
        }
        for (direccion, nombre) in &c.agenda {
            let (Ok(wallet), Ok(Some(nombre))) = (cadena::parsear_dir(direccion), leer_nombre(nombre)) else { continue };
            if let std::collections::btree_map::Entry::Vacant(lugar) = self.almacen.agenda.entry(cadena::hex_dir(&wallet)) {
                lugar.insert(nombre);
                hecho.contactos += 1;
            }
        }
        for (cadena_id, url) in &c.nodos {
            let Some(cadena_id) = cadena_id.parse::<u64>().ok().filter(|c| *c != 0) else { continue };
            let url = url.trim();
            if crate::nodo::url_valida(url) && self.lector(cadena_id).is_none() {
                self.almacen.nodos.insert(cadena_id, url.to_string());
                hecho.nodos += 1;
            }
        }
        for texto in &c.temas {
            let Ok(t) = crate::tema::leer(texto) else { continue };
            if !crate::tema::es_de_fabrica(&t.nombre) && !self.almacen.temas().iter().any(|x| x.nombre == t.nombre) && self.almacen.sumar_tema(&t).is_ok() {
                hecho.temas += 1;
            }
        }
        for sala in &c.salas {
            match self.sumar_sala(sala, &disponibles, ahora) {
                Some(Union::Nueva(_)) => hecho.nuevas += 1,
                Some(Union::Actualizada(_)) => hecho.actualizadas += 1,
                Some(Union::YaEstaba(_)) => {}
                None => hecho.salteadas += 1,
            }
        }
        hecho
    }

    /// Una sala del respaldo. `None` si no se pudo armar (no entra y no cambia nada).
    fn sumar_sala(&mut self, sala: &SalaR, disponibles: &[WalletLocal], ahora: u64) -> Option<Union> {
        if let Some(d) = &sala.directo {
            return self.sumar_directo(sala, d, disponibles, ahora);
        }
        let recorrido = recorrido_de(sala)?;
        let direccion = cadena::parsear_dir(&sala.wallet).ok()?;
        let wallet = disponibles.iter().find(|w| w.direccion == direccion).or_else(|| self.almacen.wallet(&direccion))?.clone();
        let esta = self.almacen.salas.iter().find(|s| s.recorrido.id_sala == recorrido.id_sala && s.mi_wallet == direccion).map(|s| s.id);
        if let Some(id) = esta {
            // Sus invitaciones, de la más vieja a la más nueva, cada una por el camino de una invitación
            // pegada (`Recorrido::fusionar`): la de un tramo que ya está, o anterior a los que hay, no
            // cambia nada; la que sigue, avanza. Con todas (y no solo con la última) quedan también los
            // tramos del medio, y con ellos lo que se dijo ahí.
            let s = self.sala(id)?;
            let (mut avanzo, mut rechazada) = (false, false);
            for invitacion in &sala.invitaciones {
                match s.recorrido.fusionar(&Recorrido::de_invitacion(invitacion).ok()?) {
                    Fusion::Avanza => avanzo = true,
                    Fusion::Igual | Fusion::Vieja => {}
                    Fusion::Rechazada => rechazada = true,
                }
            }
            // La semilla de control, si acá falta (el respaldo la trae y ya se comprobó que es la suya).
            let con_semilla = recorrido.semilla_control.as_ref().filter(|_| !s.recorrido.soy_admin()).is_some_and(|k| s.recorrido.poner_semilla(k).is_ok());
            if !avanzo && !con_semilla {
                return (!rechazada).then_some(Union::YaEstaba(id));
            }
            // Algo cambió: la sala se lee toda de nuevo (lo que ya está no se repite). No salta al tramo
            // nuevo como al pegar una invitación: acá puede faltar leer parte de los de antes; y con la
            // semilla recién puesta faltan las llaves de los demás.
            if avanzo {
                self.soltar_lo_del_tramo(id);
            }
            self.releer_restaurando(id);
            return Some(Union::Actualizada(id));
        }
        let primero = recorrido.tramos.first()?;
        let desde = primero.desde_bloque.saturating_sub(1);
        // Sin un nombre que sirva, el de siempre: su dirección.
        let base = match validar_nombre(&sala.nombre) {
            Ok(()) => sala.nombre.trim().to_string(),
            Err(_) => format!("room {}", cadena::checksum(&recorrido.tramos.last()?.lugar.direccion).chars().take(8).collect::<String>()),
        };
        let nombre = self.almacen.nombre_de_sala_libre(&base);
        let id = self.almacen.proximo_id + 1;
        self.almacen.proximo_id = id;
        self.almacen.anotar_wallet(wallet.clone(), ahora);
        self.almacen.salas.push(SalaLocal {
            id,
            nombre,
            recorrido,
            en: 0,
            escaneado_hasta: desde,
            huella_vista: None,
            control_hasta: desde,
            control_visto: None,
            llaves: vec![],
            anunciada: None,
            intento: None,
            mi_wallet: direccion,
            mi_clave: wallet.clave,
            frase: wallet.frase,
            no_leidos: 0,
            historial: vec![],
            acuses: vec![],
            creada: ahora,
            restaurando: true,
            directo: None,
        });
        Some(Union::Nueva(id))
    }

    /// Una charla de a dos del respaldo: se arma de nuevo con su wallet (`Recorrido::directo`, que
    /// comprueba que la clave pública sea de esa dirección). Con su semilla es de 6.3: armada si trae la
    /// clave de la otra wallet y el secreto de FrodoKEM; si no, espera desde el bloque 1 con esa semilla.
    /// Sin semilla es de 6.2, y solo entra si trae la clave. Si ya está con esa wallet y acá espera lo
    /// que el respaldo trae, lo recibe (con su semilla). `None` si no se pudo armar.
    fn sumar_directo(&mut self, sala: &SalaR, d: &DirectoR, disponibles: &[WalletLocal], ahora: u64) -> Option<Union> {
        let direccion = cadena::parsear_dir(&sala.wallet).ok()?;
        let wallet = disponibles.iter().find(|w| w.direccion == direccion).or_else(|| self.almacen.wallet(&direccion))?.clone();
        let otro = cadena::parsear_dir(&d.con).ok()?;
        let llave: Option<[u8; LARGO_LLAVE_PUBLICA]> = match &d.llave {
            Some(h) => Some(hex::decode(h.trim_start_matches("0x")).ok()?.try_into().ok()?),
            None => None,
        };
        let semilla = match &d.semilla {
            Some(h) => Some(clave_de_hex(h)?),
            None => None,
        };
        let de_frodo: Option<Zeroizing<[u8; LARGO_SECRETO_PQ]>> = match &d.pq {
            Some(h) => Some(Zeroizing::new(hex::decode(h.as_str()).ok()?.try_into().ok()?)),
            None => None,
        };
        let yo = Wallet { clave: wallet.clave.clone(), direccion };
        // Lo que trae para su secreto: (la clave de la otra wallet, el secreto de FrodoKEM si es de 6.3).
        let armada = match (&semilla, llave, &de_frodo) {
            (Some(_), Some(llave), Some(de_frodo)) => Some((llave, Some(de_frodo))),
            (None, Some(llave), _) => Some((llave, None)),
            // Una de 6.2 sin la clave ya no se puede armar.
            (None, None, _) => return None,
            (Some(_), _, _) => None,
        };
        // Sin armar se espera como al crearla: desde el bloque 1.
        let desde = if armada.is_some() { d.desde } else { 1 };
        let recorrido = match armada {
            Some((llave, Some(de_frodo))) => Recorrido::directo(d.cadena, desde, &yo, &otro, Some((&llave, de_frodo))),
            Some((llave, None)) => Recorrido::directo_v1(d.cadena, desde, &yo, &otro, &llave),
            None => Recorrido::directo(d.cadena, desde, &yo, &otro, None),
        }
        .ok()?;
        let esta = self.almacen.salas.iter().find(|s| s.recorrido.id_sala == recorrido.id_sala && s.mi_wallet == direccion).map(|s| s.id);
        if let Some(id) = esta {
            let espera = self.ver(id)?.esperando().is_some();
            return match armada {
                Some((llave, de_frodo)) if espera => {
                    // La semilla del respaldo es la de la charla que quedó armada.
                    if let Some(local) = self.sala(id).and_then(|s| s.directo.as_mut()) {
                        local.semilla = semilla.clone();
                    }
                    self.instalar_llave(id, &llave, de_frodo.map(|f| &**f), desde, ahora).then_some(Union::Actualizada(id))
                }
                _ => Some(Union::YaEstaba(id)),
            };
        }
        let directo = Directo {
            otro,
            llave: llave.map(|l| l.to_vec()),
            saludo: None,
            semilla,
            pq: de_frodo.as_ref().filter(|_| armada.is_some()).map(|f| f.to_vec()),
            inicio: None,
            respuesta: None,
            de_otro_dispositivo: false,
        };
        let base = match validar_nombre(&sala.nombre) {
            Ok(()) => sala.nombre.trim().to_string(),
            Err(_) => format!("direct {}", cadena::checksum(&otro).chars().take(8).collect::<String>()),
        };
        let nombre = self.almacen.nombre_de_sala_libre(&base);
        let id = self.almacen.proximo_id + 1;
        self.almacen.proximo_id = id;
        self.almacen.anotar_wallet(wallet.clone(), ahora);
        let antes = desde.saturating_sub(1);
        self.almacen.salas.push(SalaLocal {
            id,
            nombre,
            recorrido,
            en: 0,
            escaneado_hasta: antes,
            huella_vista: None,
            control_hasta: antes,
            control_visto: None,
            llaves: vec![],
            anunciada: None,
            intento: None,
            mi_wallet: direccion,
            mi_clave: wallet.clave,
            frase: wallet.frase,
            no_leidos: 0,
            historial: vec![],
            acuses: vec![],
            creada: ahora,
            restaurando: true,
            directo: Some(directo),
        });
        Some(Union::Nueva(id))
    }
}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas::{
        BASE, CHICOS, T0, admin, billetera, carta, dir, invitado, nombres, pasada, resumen, texto,
        vaciar_deposito,
    };
    use super::*;

    const OPTIMISM: u64 = 10;
    /// La clave con que se cierran los respaldos de estas pruebas (sin derivar nada).
    const CLAVE: [u8; 32] = [9; 32];
    const SAL: [u8; 16] = [3; 16];

    /// Como recién abierto con su contraseña: con clave, sal y parámetros (puede exportar y guardar).
    fn con_clave(m: &mut Modelo) {
        m.clave_local = Some(Zeroizing::new(CLAVE));
        m.sal = SAL;
        m.parametros = CHICOS;
    }

    fn abrir(texto: &str) -> Respaldo {
        leer_sobre(texto).unwrap().abrir(&CLAVE).unwrap()
    }

    /// Un respaldo con ese contenido, cerrado con `CLAVE`.
    fn cerrar(c: &Contenido) -> String {
        let claro = serde_json::to_vec(c).unwrap();
        let sobre = sellar_sobre(&claro, &CLAVE, &cabecera_de(FORMATO, CHICOS, &SAL), DOMINIO).unwrap();
        format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&sobre))
    }

    /// El contenido de un respaldo, para retocarlo.
    fn contenido(texto: &str) -> Contenido {
        let sobre = leer_sobre(texto).unwrap();
        serde_json::from_slice(&abrir_sobre(&sobre.bytes, &CLAVE, DOMINIO).unwrap()).unwrap()
    }

    fn sala_de<'a>(m: &'a Modelo, nombre: &str) -> &'a SalaLocal {
        m.almacen.salas.iter().find(|s| s.nombre == nombre).unwrap_or_else(|| panic!("no está la sala {nombre}"))
    }

    fn nombres_de_salas(m: &Modelo) -> Vec<String> {
        let mut v: Vec<String> = m.almacen.salas.iter().map(|s| s.nombre.clone()).collect();
        v.sort();
        v
    }

    /// Todo lo que pasó en las cadenas, para que cada dispositivo lo lea cuando le toque.
    #[derive(Default)]
    struct Mundo {
        control: Vec<Carta>,
        contenido: Vec<Carta>,
        /// La cabeza de cada cadena.
        base: u64,
        optimism: u64,
    }

    impl Mundo {
        /// Pasadas de esa sala hasta que no le quede nada por leer. Devuelve los avisos que dejó.
        fn leer(&self, m: &mut Modelo, id: u64, ahora: u64) -> Vec<Nuevo> {
            let mut nuevos = vec![];
            for _ in 0..12 {
                let cadena = m.ver(id).unwrap().tramo().unwrap().lugar.chain_id;
                let cabeza = if cadena == BASE { self.base } else { self.optimism };
                nuevos.extend(pasada(m, id, cabeza, ahora, &self.control, &self.contenido).nuevos);
            }
            nuevos
        }

        /// Un texto de esa sala, minado en ese bloque. Quien lo manda ya leyó todo lo anterior.
        fn dice(&mut self, m: &mut Modelo, id: u64, t: &str, bloque: u64) -> Envio {
            self.leer(m, id, T0);
            let (envio, despacho) = texto(m, id, t, T0);
            self.contenido.push(carta(&despacho, bloque, 0));
            self.cabeza(m, id, bloque);
            envio
        }

        fn cabeza(&mut self, m: &Modelo, id: u64, bloque: u64) {
            let cadena = m.ver(id).unwrap().vivo().unwrap().lugar.chain_id;
            let c = if cadena == BASE { &mut self.base } else { &mut self.optimism };
            *c = (*c).max(bloque);
        }
    }

    /// Un dispositivo y el id de la sala en él.
    type Dispositivo = (Modelo, u64);

    /// Ana (wallet 7) creó una sala en Base; entran Bea (1) y Caro (2) y escriben. Ana saca a Caro
    /// (clave nueva: tramo 1) y después muda la sala a Optimism (tramo 2). Hay mensajes en cada tramo.
    fn historia() -> (Mundo, Dispositivo, Dispositivo, Dispositivo) {
        let mut w = Mundo { base: 110, optimism: 7000, ..Default::default() };
        let (mut ana, a) = admin();
        let (mut bea, b) = invitado(&ana, a, 1);
        let (mut caro, c) = invitado(&ana, a, 2);
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            w.leer(m, id, T0);
        }
        w.dice(&mut bea, b, "soy bea", 111);
        w.dice(&mut caro, c, "soy caro", 112);
        w.dice(&mut ana, a, "hola", 113);
        w.base = 115;
        w.leer(&mut ana, a, T0);
        // Ana saca a Caro.
        let envio = ana.preparar_clave(a, Some(dir(2)), T0).unwrap();
        let clave = ana.sellar_envio(&envio, None, T0).unwrap();
        w.control.push(carta(&clave, 120, 0));
        w.base = 125;
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut caro, c)] {
            w.leer(m, id, T0);
        }
        assert!(caro.ver(c).unwrap().recorrido.bloqueo.is_some());
        w.dice(&mut bea, b, "bea en la 1", 126);
        w.dice(&mut ana, a, "ana en la 1", 127);
        w.base = 130;
        for (m, id) in [(&mut ana, a), (&mut bea, b)] {
            w.leer(m, id, T0);
        }
        // Ana muda la sala a Optimism.
        let destino = Lugar { chain_id: OPTIMISM, direccion: ana.ver(a).unwrap().recorrido.dir_siguiente(OPTIMISM).unwrap() };
        let envio = ana.preparar_mudanza(a, destino, 7000, T0).unwrap();
        let mudanza = ana.sellar_envio(&envio, None, T0).unwrap();
        w.control.push(carta(&mudanza, 131, 0));
        w.base = 135;
        for (m, id) in [(&mut ana, a), (&mut bea, b)] {
            w.leer(m, id, T0);
        }
        w.dice(&mut bea, b, "bea en la 2", 7006);
        w.dice(&mut ana, a, "ana en la 2", 7007);
        w.optimism = 7010;
        for (m, id) in [(&mut ana, a), (&mut bea, b)] {
            w.leer(m, id, T0);
        }
        let s = ana.ver(a).unwrap();
        assert_eq!((s.en, s.recorrido.tramos.len(), s.recorrido.vivo()), (2, 3, Some(2)));
        assert_eq!(nombres(s), ["ana", "bea"]);
        (w, (ana, a), (bea, b), (caro, c))
    }

    /// Lo de `resumen`, con de quién es y en qué quedó cada entrada.
    fn completo(s: &SalaLocal) -> Vec<(Clase, u32, String, De, Estado)> {
        s.historial.iter().map(|e| (e.clase, e.tramo, e.texto.clone(), e.de, e.estado)).collect()
    }

    #[test]
    fn sobre_del_respaldo() {
        vaciar_deposito();
        let (mut m, _) = admin();
        con_clave(&mut m);
        let texto = m.exportar_respaldo(T0).unwrap();
        assert!(texto.starts_with("PHUNES-BACKUP:") && texto.len() < 2000, "{}", texto.len());
        let cuerpo = &texto[PREFIJO_RESPALDO.len()..];
        assert!(cuerpo.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')));
        // La cabecera: formato 1, los parámetros y la sal con que salió la clave.
        let bytes = Base64::decode_vec(cuerpo).unwrap();
        assert_eq!(bytes[0], 1);
        assert_eq!(bytes[..CABECERA], cabecera_de(1, CHICOS, &SAL));
        let sobre = leer_sobre(&texto).unwrap();
        assert_eq!((sobre.parametros, sobre.sal), (CHICOS, SAL));
        assert!(sobre.de_esta_clave(&m));
        // Otra sal, otros parámetros o sin clave en memoria: hay que pedir la contraseña.
        let mut otro = Modelo::default();
        assert!(!sobre.de_esta_clave(&otro));
        con_clave(&mut otro);
        assert!(sobre.de_esta_clave(&otro));
        otro.sal = [4; 16];
        assert!(!sobre.de_esta_clave(&otro));
        otro.sal = SAL;
        otro.parametros = PARAMETROS;
        assert!(!sobre.de_esta_clave(&otro));
        // Cada vez sale con otro nonce, y abre igual.
        let otra_vez = m.exportar_respaldo(T0).unwrap();
        assert_ne!(texto, otra_vez);
        assert_eq!(abrir(&otra_vez).salas(), 1);
        // Pegado con saltos de línea y espacios, o con el prefijo en minúscula: es el mismo.
        let partido: String = texto.chars().enumerate().flat_map(|(i, c)| if i % 60 == 59 { vec![c, '\n', ' '] } else { vec![c] }).collect();
        assert_eq!(leer_sobre(&format!("  {partido}\r\n")).unwrap().abrir(&CLAVE).unwrap().salas(), 1);
        assert_eq!(leer_sobre(&texto.replacen("PHUNES-BACKUP:", "phunes-backup:", 1)).unwrap().abrir(&CLAVE).unwrap().salas(), 1);
        // Otra clave no lo abre; un byte cambiado, tampoco.
        assert_eq!(sobre.abrir(&[8; 32]).err().as_deref(), Some("wrong password"));
        for i in [0usize, 5, 7, CABECERA, CABECERA + NONCE, bytes.len() - 1] {
            let mut tocado = bytes.clone();
            tocado[i] ^= 1;
            let texto = format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&tocado));
            let abierto = leer_sobre(&texto).and_then(|s| s.abrir(&CLAVE));
            assert!(abierto.is_err_and(|e| e == NO_ES_RESPALDO || e == "wrong password"), "byte {i}");
        }
        // Sin clave en memoria no hay con qué cerrarlo.
        assert_eq!(Modelo::default().exportar_respaldo(T0).err().as_deref(), Some("locked"));
        // La contraseña del respaldo da su clave con su sal y sus parámetros.
        assert_eq!(sobre.derivar("contraseña").unwrap(), derivar("contraseña", &SAL, CHICOS).unwrap());
    }

    #[test]
    fn lo_que_no_es_un_respaldo() {
        vaciar_deposito();
        let (mut m, _) = admin();
        con_clave(&mut m);
        let texto = m.exportar_respaldo(T0).unwrap();
        let cuerpo = &texto[PREFIJO_RESPALDO.len()..];
        let bytes = Base64::decode_vec(cuerpo).unwrap();
        let no_es = |t: &str| assert_eq!(leer_sobre(t).err().as_deref(), Some(NO_ES_RESPALDO), "{}", &t[..t.len().min(60)]);
        // Basura, otro prefijo, sin prefijo, solo el prefijo, lo que no es Base64, una invitación.
        for t in ["", "hola", "PHUNES-BACKUP:", "PHUNES-BACKUP:!!!!", "PHUNES-BACKUP:AAAA", "PHUNES:05AABB", "ñandú PHUNES-BACKUP", cuerpo] {
            no_es(t);
        }
        no_es(&format!("PHUNES-BACKUP{cuerpo}"));
        no_es(&format!("x{texto}"));
        // Cortado: o ya no es Base64, o la cabecera no entra, o no abre (no se distingue de otra clave).
        for quedan in [texto.len() - 1, texto.len() - 2, texto.len() - 3, texto.len() - 4, texto.len() / 2 / 4 * 4 + 3, PREFIJO_RESPALDO.len() + 40] {
            let cortado = &texto[..quedan];
            let r = leer_sobre(cortado).and_then(|s| s.abrir(&CLAVE));
            assert!(r.is_err_and(|e| e == NO_ES_RESPALDO || e == "wrong password"), "cortado en {quedan}");
        }
        // Más grande que el tope: ni se mira.
        no_es(&format!("{texto}{}", " ".repeat(MAX_RESPALDO)));
        // Parámetros fuera de lo aceptable en la cabecera: se rechaza antes de derivar nada.
        for (m_kib, t, p) in [(u32::MAX, 3u8, 1u8), (262_145, 3, 1), (19_455, 3, 1), (65_536, 1, 1), (65_536, 9, 1), (65_536, 3, 2), (0, 0, 0)] {
            let mut tocado = bytes.clone();
            tocado[1..5].copy_from_slice(&m_kib.to_be_bytes());
            (tocado[5], tocado[6]) = (t, p);
            no_es(&format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&tocado)));
        }
        // Lo guardado no es un respaldo, ni con el prefijo adelante ni con el primer byte cambiado...
        let guardado = cifrar(&m.almacen, &CLAVE, CHICOS, &SAL).unwrap();
        no_es(&guardado);
        no_es(&format!("{PREFIJO_RESPALDO}{guardado}"));
        let mut disfrazado = Base64::decode_vec(&guardado).unwrap();
        disfrazado[0] = FORMATO;
        let sobre = leer_sobre(&format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&disfrazado))).unwrap();
        assert_eq!(sobre.abrir(&CLAVE).err().as_deref(), Some("wrong password"), "otro dominio: no abre");
        // ...ni un respaldo abre como lo guardado.
        assert_eq!(descifrar(&bytes, &CLAVE).err().as_deref(), Some(DANADO));
        let mut disfrazado = bytes.clone();
        disfrazado[0] = VERSION;
        assert_eq!(descifrar(&disfrazado, &CLAVE).err().as_deref(), Some(CONTRASENA));
        // Un contenido de una versión que no se conoce, o que no es el JSON que va.
        let mut c = contenido(&texto);
        c.v = 2;
        assert_eq!(leer_sobre(&cerrar(&c)).unwrap().abrir(&CLAVE).err().as_deref(), Some("backup is from a newer version"));
        c.v = 0;
        assert_eq!(leer_sobre(&cerrar(&c)).unwrap().abrir(&CLAVE).err().as_deref(), Some(NO_ES_RESPALDO));
        let basura = sellar_sobre(b"[1, 2, 3]", &CLAVE, &cabecera_de(FORMATO, CHICOS, &SAL), DOMINIO).unwrap();
        let texto_basura = format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&basura));
        assert_eq!(leer_sobre(&texto_basura).unwrap().abrir(&CLAVE).err().as_deref(), Some(NO_ES_RESPALDO));
        // Más cosas de las que entran.
        let mut c = contenido(&texto);
        c.wallets = (0..=MAX_WALLETS).map(|_| WalletR { nombre: String::new(), clave: Zeroizing::new("00".into()), frase: None }).collect();
        assert_eq!(leer_sobre(&cerrar(&c)).unwrap().abrir(&CLAVE).err().as_deref(), Some(NO_ES_RESPALDO));
        let mut c = contenido(&texto);
        c.salas[0].invitaciones = vec![Zeroizing::new("x".into()); MAX_TRAMOS + 1];
        assert_eq!(leer_sobre(&cerrar(&c)).unwrap().abrir(&CLAVE).err().as_deref(), Some(NO_ES_RESPALDO));
    }

    #[test]
    fn respaldo_ida_y_vuelta() {
        vaciar_deposito();
        let (_, (mut ana, a), (bea, b), _) = historia();
        con_clave(&mut ana);
        // Lo demás de Ana: otra wallet con su frase, una sala con ella, una sala ajena, agenda y nodos.
        let frase = semilla::frase_nueva().unwrap();
        let segunda = ana.sumar_wallet(&frase, "side").unwrap();
        ana.nombrar_wallet(&dir(7), "main").unwrap();
        let vieja = Recorrido::nueva(BASE, 50).unwrap().invitacion().unwrap();
        ana.agregar("vieja", leer_invitacion(&vieja).unwrap(), ana.almacen.wallet(&segunda).unwrap().clone()).unwrap();
        let (dueno, d) = admin();
        ana.agregar("ajena", leer_invitacion(&dueno.ver(d).unwrap().recorrido.invitacion().unwrap()).unwrap(), billetera(7)).unwrap();
        ana.sala(a).unwrap().nombre = "la mía".into();
        ana.agendar(&dir(1), "bea").unwrap();
        ana.agendar(&dir(2), "caro").unwrap();
        ana.almacen.nodos.insert(777, "https://nodo/777".into());
        ana.almacen.nodos.insert(BASE, "https://privado/base".into());
        let no_leidos_de = |m: &Modelo| m.total_no_leidos();

        let texto = ana.exportar_respaldo(T0 + 5).unwrap();
        // Lo que lleva: las claves, no los mensajes.
        let c = contenido(&texto);
        assert_eq!((c.v, c.hora), (1, T0 + 5));
        assert_eq!(c.wallets.iter().map(|w| w.nombre.as_str()).collect::<Vec<_>>(), ["main", "side"]);
        assert_eq!(c.wallets[0].clave.as_str(), hex::encode([7u8; 32]));
        assert!(c.wallets[0].frase.is_none() && c.wallets[1].frase.as_deref().map(String::as_str) == Some(frase.as_str()));
        assert_eq!(c.agenda.len(), 2);
        assert_eq!(c.nodos, BTreeMap::from([("777".to_string(), "https://nodo/777".to_string()), ("8453".to_string(), "https://privado/base".to_string())]));
        let de = |nombre: &str| c.salas.iter().find(|s| s.nombre == nombre).unwrap();
        let mia = de("la mía");
        assert_eq!(mia.wallet, cadena::hex_dir(&dir(7)));
        assert_eq!(mia.invitaciones.len(), 3, "una por tramo");
        assert!(mia.invitaciones.iter().all(|i| i.starts_with("PHUNES:")));
        assert_eq!(mia.invitaciones[2], ana.ver(a).unwrap().recorrido.invitacion().unwrap());
        assert_eq!(mia.semilla.as_deref().map(String::as_str), ana.ver(a).unwrap().recorrido.semilla_control.as_ref().map(|k| hex::encode(&k[..])).as_deref());
        assert!(de("ajena").semilla.is_none() && de("ajena").invitaciones.len() == 1);
        assert_eq!(de("vieja").invitaciones.iter().map(|i| i.to_string()).collect::<Vec<_>>(), [vieja.to_string()]);
        assert_eq!(de("vieja").wallet, cadena::hex_dir(&segunda));
        let json = String::from_utf8(serde_json::to_vec(&c).unwrap()).unwrap();
        for texto_de_mensaje in ["soy bea", "hola", "ana en la 2"] {
            assert!(!json.contains(texto_de_mensaje));
        }
        assert!(!json.contains("historial") && !json.contains("llaves") && !json.contains("secreto"));

        // En un dispositivo vacío: todo está, y cada sala queda por leerse desde su primer tramo.
        let mut nuevo = Modelo::default();
        let hecho = nuevo.importar_respaldo(abrir(&texto), T0 + 60).unwrap();
        assert_eq!(hecho, Importado { nuevas: 3, actualizadas: 0, salteadas: 0, wallets: 2, contactos: 2, nodos: 1, temas: 0 });
        assert_eq!(nombres_de_salas(&nuevo), ["ajena", "la mía", "vieja"]);
        let w: Vec<(String, [u8; 20], bool, u64)> = nuevo.almacen.wallets.iter().map(|w| (w.nombre.clone(), w.direccion, w.frase.is_some(), w.creada)).collect();
        assert_eq!(w, [("main".to_string(), dir(7), false, T0 + 60), ("side".to_string(), segunda, true, T0 + 60)]);
        assert_eq!(nuevo.almacen.wallets[1].frase.as_deref().map(String::as_str), Some(frase.as_str()));
        assert_eq!(nuevo.almacen.agenda, ana.almacen.agenda);
        // El nodo de una cadena que acá no tiene ninguno entra; el que reemplazaba al de fábrica, no.
        assert_eq!(nuevo.almacen.nodos, BTreeMap::from([(777, "https://nodo/777".to_string())]));
        assert!(nuevo.verificadas.is_empty(), "un nodo importado se comprueba como cualquiera, antes de usarlo");
        for (nombre, tramos, admin) in [("la mía", 3, true), ("ajena", 1, false), ("vieja", 1, false)] {
            let (s, de_ana) = (sala_de(&nuevo, nombre), sala_de(&ana, nombre));
            assert_eq!((s.recorrido.tramos.len(), s.recorrido.soy_admin()), (tramos, admin), "{nombre}");
            assert_eq!(s.recorrido.id_sala, de_ana.recorrido.id_sala);
            assert_eq!((s.mi_wallet, &s.mi_clave[..]), (de_ana.mi_wallet, &de_ana.mi_clave[..]));
            let primero = &s.recorrido.tramos[0];
            assert_eq!((s.en, s.escaneado_hasta, s.control_hasta), (0, primero.desde_bloque - 1, primero.desde_bloque - 1), "{nombre}");
            assert!(s.restaurando && s.historial.is_empty() && s.no_leidos == 0 && s.creada == T0 + 60 && s.huella_vista.is_none());
            assert_eq!(s.recorrido.invitacion(), de_ana.recorrido.invitacion());
            for (x, y) in s.recorrido.tramos.iter().zip(&de_ana.recorrido.tramos) {
                assert_eq!((x.n, x.clase, x.lugar, x.desde_bloque, &x.secreto[..], x.cert), (y.n, y.clase, y.lugar, y.desde_bloque, &y.secreto[..], y.cert));
            }
        }
        // Los tramos de antes quedan con fin desconocido hasta que se lean; el último, vivo.
        let s = sala_de(&nuevo, "la mía");
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.fin).collect::<Vec<_>>(), [Some(Fin::DESCONOCIDO), Some(Fin::DESCONOCIDO), None]);
        assert_eq!(sala_de(&nuevo, "vieja").frase.as_deref().map(String::as_str), Some(frase.as_str()));
        assert_eq!(no_leidos_de(&nuevo), 0);
        assert!(nuevo.sel.is_some());

        // Otra vez el mismo respaldo: nada nuevo, y nada cambia.
        let antes = serde_json::to_string(&nuevo.almacen).unwrap();
        assert_eq!(nuevo.importar_respaldo(abrir(&texto), T0 + 90).unwrap(), Importado::default());
        assert_eq!(serde_json::to_string(&nuevo.almacen).unwrap(), antes);
        // Y en el dispositivo que lo hizo, tampoco (ahí las salas siguen como estaban, con su historial).
        let antes = serde_json::to_string(&ana.almacen).unwrap();
        assert_eq!(ana.importar_respaldo(abrir(&texto), T0 + 90).unwrap(), Importado::default());
        assert_eq!(serde_json::to_string(&ana.almacen).unwrap(), antes);
        assert!(ana.almacen.salas.iter().all(|s| !s.restaurando));

        // El respaldo de quien solo es miembro no lleva la semilla, y quien lo importa no es admin.
        let mut de_bea = bea;
        con_clave(&mut de_bea);
        let texto = de_bea.exportar_respaldo(T0).unwrap();
        assert!(contenido(&texto).salas[0].semilla.is_none());
        let mut otro = Modelo::default();
        assert_eq!(otro.importar_respaldo(abrir(&texto), T0).unwrap().nuevas, 1);
        let s = sala_de(&otro, "sala");
        assert!(!s.recorrido.soy_admin() && s.recorrido.tramos.len() == 3 && s.mi_wallet == dir(1));
        let _ = b;
        // Sin nada que exportar.
        assert!(!Modelo::default().hay_para_respaldar() && ana.hay_para_respaldar() && otro.hay_para_respaldar());
        let mut solo_agenda = Modelo::default();
        solo_agenda.almacen.agenda.insert(cadena::hex_dir(&dir(1)), "bea".into());
        assert!(solo_agenda.hay_para_respaldar());
    }

    /// Los temas importados van en el respaldo y vuelven; uno que no se lee, o con el nombre de uno de
    /// fábrica, no entra; uno con el nombre de uno que ya está, no lo pisa.
    #[test]
    fn temas_en_el_respaldo() {
        vaciar_deposito();
        let tema = |nombre: &str, acento: &str| {
            let mut t = crate::tema::de_fabrica()[1].clone();
            t.nombre = nombre.into();
            t.colores[8] = crate::tema::Color::leer(acento).unwrap();
            t
        };
        let (mut ana, _) = admin();
        con_clave(&mut ana);
        assert_eq!(ana.almacen.sumar_tema(&tema("ocean", "#00aaff")), Ok(true));
        assert_eq!(ana.almacen.sumar_tema(&tema("forest", "#22aa44")), Ok(true));
        // El mismo nombre reemplaza; uno de fábrica no entra.
        assert_eq!(ana.almacen.sumar_tema(&tema("forest", "#33bb55")), Ok(false));
        assert_eq!(ana.almacen.sumar_tema(&tema("dark", "#000")).err().as_deref(), Some("name is built in"));
        assert_eq!(ana.almacen.temas().iter().map(|t| (t.nombre.as_str(), t.colores[8].css())).collect::<Vec<_>>(), [("ocean", "#00aaff".to_string()), ("forest", "#33bb55".to_string())]);
        let texto = ana.exportar_respaldo(T0).unwrap();
        let c = contenido(&texto);
        assert_eq!(c.temas, ana.almacen.temas);
        // En un dispositivo vacío, entran los dos.
        let mut nuevo = Modelo::default();
        let hecho = nuevo.importar_respaldo(abrir(&texto), T0).unwrap();
        assert_eq!(hecho.temas, 2);
        assert_eq!(nuevo.almacen.temas(), ana.almacen.temas());
        // Solo temas también es algo para respaldar.
        let mut solo = Modelo::default();
        solo.almacen.sumar_tema(&tema("x", "#fff")).unwrap();
        assert!(solo.hay_para_respaldar());
        // En otro con su propio "ocean": queda el suyo; entra "forest". Uno roto o de fábrica se saltea.
        let mut otro = Modelo::default();
        otro.almacen.sumar_tema(&tema("ocean", "#ff0000")).unwrap();
        let mut c = contenido(&texto);
        c.temas.push("{\"name\": \"roto\"}".into());
        c.temas.push(c.temas[0].replace("\"ocean\"", "\"light\""));
        c.temas.push(c.temas[0].replace("#00aaff", "red;background:url(x)").replace("\"ocean\"", "\"mal\""));
        let hecho = otro.importar_respaldo(abrir(&cerrar(&c)), T0).unwrap();
        assert_eq!((hecho.temas, hecho.cambio()), (1, true));
        assert_eq!(otro.almacen.temas().iter().map(|t| (t.nombre.as_str(), t.colores[8].css())).collect::<Vec<_>>(), [("ocean", "#ff0000".to_string()), ("forest", "#33bb55".to_string())]);
        // Otra vez: nada nuevo.
        assert_eq!(otro.importar_respaldo(abrir(&cerrar(&c)), T0).unwrap().temas, 0);
        // Más temas de los que entran: no es un respaldo.
        let mut c = contenido(&texto);
        c.temas = vec![c.temas[0].clone(); MAX_TEMAS + 1];
        assert_eq!(leer_sobre(&cerrar(&c)).unwrap().abrir(&CLAVE).err().as_deref(), Some(NO_ES_RESPALDO));
        // Quitar uno.
        assert!(otro.almacen.quitar_tema("ocean") && !otro.almacen.quitar_tema("ocean"));
        assert_eq!(otro.almacen.temas().len(), 1);
    }

    /// Lo que ya hay acá no se pisa: ni una wallet, ni un nombre de la agenda, ni un nodo, ni una sala.
    #[test]
    fn importar_no_pisa() {
        vaciar_deposito();
        let (_, (mut ana, a), _, _) = historia();
        con_clave(&mut ana);
        ana.nombrar_wallet(&dir(7), "main").unwrap();
        ana.sumar_wallet(&hex::encode([8u8; 32]), "side").unwrap();
        let vieja = Recorrido::nueva(BASE, 50).unwrap().invitacion().unwrap();
        ana.agregar("vieja", leer_invitacion(&vieja).unwrap(), ana.almacen.wallet(&dir(8)).unwrap().clone()).unwrap();
        let (dueno, d) = admin();
        let invitacion_ajena = dueno.ver(d).unwrap().recorrido.invitacion().unwrap();
        ana.agregar("ajena", leer_invitacion(&invitacion_ajena).unwrap(), billetera(7)).unwrap();
        ana.sala(a).unwrap().nombre = "la mía".into();
        ana.agendar(&dir(1), "bea").unwrap();
        ana.agendar(&dir(2), "caro").unwrap();
        for (cadena_id, url) in [(777, "https://nodo/777"), (555, "https://nodo/555"), (31337, "http://otro:8545")] {
            ana.almacen.nodos.insert(cadena_id, url.into());
        }
        let texto = ana.exportar_respaldo(T0).unwrap();

        // Otro dispositivo de Ana, con lo suyo: la wallet 7 con otro nombre, a Bea agendada de otra forma,
        // su nodo para la 777; la sala de Ana con la misma wallet pero entrando por la invitación del
        // primer tramo (sin la semilla, y sin haber leído nada); la sala "vieja" con OTRA wallet; y la
        // sala ajena, que entró y borró.
        let mut c = Modelo::default();
        con_clave(&mut c);
        c.sal = [4; 16];
        c.sumar_wallet(&hex::encode([7u8; 32]), "old name").unwrap();
        c.agendar(&dir(1), "amiga").unwrap();
        c.almacen.nodos.insert(777, "https://mio/777".into());
        let primera = ana.ver(a).unwrap().recorrido.invitacion_de(0).unwrap();
        let mia = c.agregar("mia", leer_invitacion(&primera).unwrap(), c.almacen.wallet(&dir(7)).unwrap().clone()).unwrap();
        c.agregar("vieja", leer_invitacion(&vieja).unwrap(), billetera(9)).unwrap();
        let ajena = c.agregar("ajena", leer_invitacion(&invitacion_ajena).unwrap(), c.almacen.wallet(&dir(7)).unwrap().clone()).unwrap();
        c.borrar(ajena).unwrap();
        let generacion = c.generacion.get(&mia).copied().unwrap_or(0);

        let hecho = c.importar_respaldo(abrir(&texto), T0 + 60).unwrap();
        assert_eq!(hecho, Importado { nuevas: 2, actualizadas: 1, salteadas: 0, wallets: 1, contactos: 1, nodos: 1, temas: 0 });
        // Wallets: la que estaba, con su nombre; la que faltaba, con el que traía.
        let w: Vec<(&str, [u8; 20])> = c.almacen.wallets.iter().map(|w| (w.nombre.as_str(), w.direccion)).collect();
        assert_eq!(w, [("old name", dir(7)), ("wallet 1", dir(9)), ("side", dir(8))]);
        // Agenda: el nombre que había queda; el que no había entra.
        assert_eq!(c.almacen.agendado(&dir(1)), Some("amiga"));
        assert_eq!(c.almacen.agendado(&dir(2)), Some("caro"));
        // Nodos: el propio queda, el de una cadena con nodo de fábrica no entra, el que faltaba sí.
        assert_eq!(c.almacen.nodos, BTreeMap::from([(555, "https://nodo/555".to_string()), (777, "https://mio/777".to_string())]));
        // La misma sala con la misma wallet: recibe los tramos que le faltaban y la semilla, y se lee
        // todo de nuevo. Conserva su nombre y su id.
        let s = c.ver(mia).unwrap();
        assert_eq!(s.nombre, "mia");
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.n).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(s.recorrido.soy_admin() && s.restaurando && s.en == 0);
        assert!(s.historial.is_empty());
        assert!(c.generacion.get(&mia).copied().unwrap_or(0) > generacion);
        assert_eq!(c.preparar_clave(mia, None, T0).err().as_deref(), Some("syncing"));
        // La misma sala con otra wallet: una sala más, con el nombre libre que sigue.
        assert_eq!(nombres_de_salas(&c), ["ajena", "mia", "vieja", "vieja (2)"]);
        assert_eq!((sala_de(&c, "vieja").mi_wallet, sala_de(&c, "vieja (2)").mi_wallet), (dir(9), dir(8)));
        assert!(!sala_de(&c, "vieja").restaurando && sala_de(&c, "vieja (2)").restaurando);
        // La que se había borrado acá vuelve (importar es entrar a propósito).
        assert!(sala_de(&c, "ajena").restaurando);
        // Los ids no se repiten.
        let mut ids: Vec<u64> = c.almacen.salas.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4);
        // Quedó guardado: lo que se abre de nuevo es esto mismo.
        let guardado = deposito::leer(LLAVE).unwrap().unwrap();
        let abierto = descifrar(&Base64::decode_vec(&guardado).unwrap(), &CLAVE).unwrap();
        assert_eq!(serde_json::to_string(&abierto).unwrap(), serde_json::to_string(&c.almacen).unwrap());

        // Otra vez: nada nuevo. Y la sala que ya tiene la semilla no se vuelve a leer por eso.
        let s = c.sala(mia).unwrap();
        (s.restaurando, s.en) = (false, 1);
        let antes = serde_json::to_string(&c.almacen).unwrap();
        assert_eq!(c.importar_respaldo(abrir(&texto), T0 + 90).unwrap(), Importado::default());
        assert_eq!(serde_json::to_string(&c.almacen).unwrap(), antes);

        // Si no se puede guardar, no entra nada: todo queda como estaba.
        let mut d = Modelo::default();
        con_clave(&mut d);
        d.sumar_wallet(&hex::encode([7u8; 32]), "old name").unwrap();
        let primera_sala = d.agregar("mia", leer_invitacion(&primera).unwrap(), d.almacen.wallet(&dir(7)).unwrap().clone()).unwrap();
        let antes = serde_json::to_string(&d.almacen).unwrap();
        deposito::TOPE.set(deposito::leer(LLAVE).unwrap().unwrap().len() + 10);
        let r = d.importar_respaldo(abrir(&texto), T0 + 60);
        assert!(r.is_err_and(|e| e.contains("storage full")));
        assert_eq!(serde_json::to_string(&d.almacen).unwrap(), antes);
        assert!(d.ver(primera_sala).is_some_and(|s| !s.restaurando && !s.recorrido.soy_admin() && s.recorrido.tramos.len() == 1));
        deposito::TOPE.set(usize::MAX);
        assert_eq!(d.importar_respaldo(abrir(&texto), T0 + 60).unwrap().nuevas, 2);
        vaciar_deposito();
    }

    /// Lo de adentro de un respaldo es ajeno: lo que no cierra se saltea y lo demás entra.
    #[test]
    fn lo_de_adentro_es_ajeno() {
        vaciar_deposito();
        let (_, (mut ana, a), _, _) = historia();
        con_clave(&mut ana);
        ana.sumar_wallet(&hex::encode([8u8; 32]), "side").unwrap();
        let (mut otra, o) = admin();
        con_clave(&mut otra);
        let base = contenido(&ana.exportar_respaldo(T0).unwrap());
        let de_otra = contenido(&otra.exportar_respaldo(T0).unwrap());
        let buena = || SalaR {
            nombre: "buena".into(),
            wallet: base.salas[0].wallet.clone(),
            invitaciones: base.salas[0].invitaciones.clone(),
            semilla: base.salas[0].semilla.clone(),
            directo: None,
        };
        let importar = |c: &Contenido| {
            let mut m = Modelo::default();
            let hecho = m.importar_respaldo(abrir(&cerrar(c)), T0).unwrap();
            (m, hecho)
        };
        let con_salas = |salas: Vec<SalaR>| Contenido { v: 1, hora: 0, wallets: contenido(&cerrar(&base)).wallets, agenda: BTreeMap::new(), nodos: BTreeMap::new(), salas, temas: vec![] };

        // Salas que no se pueden armar: cada una se saltea; la buena entra igual.
        let mut malas: Vec<SalaR> = vec![];
        let mut sala = buena();
        sala.invitaciones.swap(0, 1);
        malas.push(sala); // fuera de orden
        let mut sala = buena();
        sala.invitaciones.remove(1);
        sala.invitaciones.push(base.salas[0].invitaciones[1].clone());
        malas.push(sala); // la última no avanza
        let mut sala = buena();
        sala.invitaciones.push(base.salas[0].invitaciones[2].clone());
        malas.push(sala); // una repetida
        let mut sala = buena();
        sala.invitaciones.clear();
        malas.push(sala); // sin invitaciones
        let mut sala = buena();
        sala.invitaciones[1] = Zeroizing::new("PHUNES:00".into());
        malas.push(sala); // una que no es una invitación
        let mut sala = buena();
        sala.invitaciones[2] = de_otra.salas[0].invitaciones[0].clone();
        malas.push(sala); // un tramo de otra sala
        let mut sala = buena();
        sala.semilla = de_otra.salas[0].semilla.clone();
        malas.push(sala); // la semilla de otra sala
        let mut sala = buena();
        sala.semilla = Some(Zeroizing::new("zz".into()));
        malas.push(sala); // una semilla que no es hex
        let mut sala = buena();
        sala.wallet = cadena::hex_dir(&dir(5));
        malas.push(sala); // una wallet que no está en el respaldo
        let mut sala = buena();
        sala.wallet = "0x12".into();
        malas.push(sala); // una dirección que no es
        let mut sala = buena();
        sala.invitaciones = vec![Zeroizing::new(format!("PHUNES4:04{}", "00".repeat(52)))];
        malas.push(sala); // una invitación de las salas v4 (de antes de la 5.6)
        let cuantas = malas.len();
        let (m, hecho) = importar(&con_salas(malas.into_iter().chain([buena()]).collect()));
        assert_eq!((hecho.nuevas, hecho.salteadas, hecho.wallets), (1, cuantas, 2));
        assert_eq!(nombres_de_salas(&m), ["buena"]);
        assert!(sala_de(&m, "buena").recorrido.soy_admin());
        // Todas saltearon sin dejar nada: ni ids gastados de más.
        assert_eq!(m.almacen.proximo_id, 1);
        let _ = (a, o);

        // Nombres de sala que no sirven: entra con su dirección. Repetidos: "(2)", "(3)".
        let mut salas = vec![buena(), buena(), buena()];
        salas[0].nombre = "  ".into();
        salas[1].nombre = "x".repeat(33);
        salas[2].nombre = "con\u{7}campana".into();
        let (m, hecho) = importar(&con_salas(salas));
        // Es la misma sala con la misma wallet tres veces: entra una.
        assert_eq!((hecho.nuevas, hecho.salteadas), (1, 0));
        assert!(m.almacen.salas[0].nombre.starts_with("room 0x") && m.almacen.salas[0].nombre.len() == 13);
        let mut salas = vec![buena(), buena()];
        salas[1].wallet = cadena::hex_dir(&dir(8));
        let (m, hecho) = importar(&con_salas(salas));
        assert_eq!(hecho.nuevas, 2);
        assert_eq!(nombres_de_salas(&m), ["buena", "buena (2)"]);

        // Wallets: una clave que no es, se saltea; un nombre que no sirve, "wallet N"; una frase que
        // es de otra wallet no queda; la misma dos veces entra una.
        let frase = semilla::frase_nueva().unwrap();
        let de_frase = semilla::wallet_de_frase(&frase).unwrap();
        let w = |nombre: &str, clave: &str, frase: Option<&str>| WalletR {
            nombre: nombre.into(),
            clave: Zeroizing::new(clave.into()),
            frase: frase.map(|f| Zeroizing::new(f.to_string())),
        };
        let mut c = con_salas(vec![]);
        c.wallets = vec![
            w("corta", "0707", None),
            w("no hex", &"zz".repeat(32), None),
            w("cero", &"00".repeat(32), None),
            w(&"n".repeat(33), &hex::encode([7u8; 32]), Some(frase.as_str())),
            w("  con frase  ", &format!("0x{}", hex::encode(&de_frase.clave[..])), Some(&format!("  {}  ", frase.as_str().to_uppercase()))),
            w("repetida", &hex::encode([7u8; 32]), None),
            w("frase larga", &hex::encode([8u8; 32]), Some(&"palabra ".repeat(60))),
            w("con\ncontrol", &hex::encode([9u8; 32]), Some("no es una frase")),
        ];
        let (m, hecho) = importar(&c);
        assert_eq!(hecho.wallets, 4);
        let lista: Vec<(&str, [u8; 20], bool)> = m.almacen.wallets.iter().map(|w| (w.nombre.as_str(), w.direccion, w.frase.is_some())).collect();
        assert_eq!(lista, [("wallet 1", dir(7), false), ("con frase", de_frase.direccion, true), ("frase larga", dir(8), false), ("wallet 2", dir(9), false)]);
        assert_eq!(m.almacen.wallets[1].frase.as_deref().map(String::as_str), Some(frase.as_str()), "la frase queda normalizada");

        // Agenda y nodos: solo lo que se entiende y sirve.
        let mut c = con_salas(vec![]);
        c.wallets.clear();
        c.agenda = BTreeMap::from([
            (cadena::hex_dir(&dir(1)), " bea ".to_string()),
            (cadena::checksum(&dir(2)), "caro".to_string()),
            ("0x1234".to_string(), "corta".to_string()),
            ("no es".to_string(), "nada".to_string()),
            (cadena::hex_dir(&dir(3)), "x".repeat(33)),
            (cadena::hex_dir(&dir(4)), "  ".to_string()),
            (cadena::hex_dir(&dir(5)), "con\tcontrol".to_string()),
        ]);
        c.nodos = BTreeMap::from([
            ("777".to_string(), " https://nodo/777 ".to_string()),
            ("778".to_string(), "javascript:alert(1)".to_string()),
            ("779".to_string(), "file:///etc/passwd".to_string()),
            ("780".to_string(), "nodo://780".to_string()),
            ("781".to_string(), format!("https://nodo/{}", "a".repeat(600))),
            ("0".to_string(), "https://nodo/0".to_string()),
            ("-1".to_string(), "https://nodo/x".to_string()),
            ("abc".to_string(), "https://nodo/x".to_string()),
            ("8453".to_string(), "https://otro/base".to_string()),
            ("782".to_string(), "https://nodo/7 82".to_string()),
        ]);
        let (m, hecho) = importar(&c);
        assert_eq!((hecho.contactos, hecho.nodos, hecho.cambio()), (2, 1, true));
        assert_eq!(m.almacen.agenda, BTreeMap::from([(cadena::hex_dir(&dir(1)), "bea".to_string()), (cadena::hex_dir(&dir(2)), "caro".to_string())]));
        assert_eq!(m.almacen.nodos, BTreeMap::from([(777, "https://nodo/777".to_string())]));
        // Un respaldo vacío: nada.
        let (m, hecho) = importar(&Contenido { v: 1, hora: 0, wallets: vec![], agenda: BTreeMap::new(), nodos: BTreeMap::new(), salas: vec![], temas: vec![] });
        assert!(!hecho.cambio() && hecho == Importado::default() && !m.hay_para_respaldar());
        // Campos de más o de menos en el JSON: se lee igual (los que faltan, vacíos).
        let suelto = br#"{"v":1,"otra_cosa":[1,2],"salas":[{"wallet":"0x00","invitaciones":[],"mas":true}]}"#;
        let sobre = sellar_sobre(suelto, &CLAVE, &cabecera_de(FORMATO, CHICOS, &SAL), DOMINIO).unwrap();
        let r = abrir(&format!("{PREFIJO_RESPALDO}{}", Base64::encode_string(&sobre)));
        assert_eq!(Modelo::default().importar_respaldo(r, T0).unwrap(), Importado { salteadas: 1, ..Default::default() });
    }

    /// El dispositivo que arranca de un respaldo usa la contraseña del respaldo.
    #[test]
    fn lo_guardado_de_un_respaldo() {
        vaciar_deposito();
        let (mut m, _) = admin();
        con_clave(&mut m);
        // Con los parámetros de ahora: la misma clave y la misma sal (no se deriva de nuevo).
        m.parametros = PARAMETROS;
        let sobre = leer_sobre(&m.exportar_respaldo(T0).unwrap()).unwrap();
        let a = crear_de_respaldo(&sobre, Zeroizing::new(CLAVE), "no se usa").unwrap();
        assert_eq!((a.sal, a.parametros, &a.clave[..]), (SAL, PARAMETROS, &CLAVE[..]));
        assert!(a.almacen.salas.is_empty() && a.almacen.version == VERSION);
        let mut nuevo = Modelo::default();
        nuevo.instalar(a);
        assert!(sobre.de_esta_clave(&nuevo), "los respaldos de uno se abren en el otro sin preguntar");
        assert_eq!(nuevo.importar_respaldo(sobre.abrir(&CLAVE).unwrap(), T0).unwrap().nuevas, 1);
        nuevo.guardar().unwrap();
        let guardado = Base64::decode_vec(&deposito::leer(LLAVE).unwrap().unwrap()).unwrap();
        assert_eq!(leer_cabecera(&guardado).unwrap(), (PARAMETROS, SAL));
        assert_eq!(descifrar(&guardado, &CLAVE).unwrap().salas.len(), 1);
        vaciar_deposito();
    }

    /// Una sala restaurada se lee de nuevo desde la cadena: mientras tanto no avisa ni cuenta no
    /// leídos y no deja cambiar la clave; al terminar, el historial y la gente son los del dispositivo
    /// que exportó, y quien la creó sigue pudiendo cambiar la clave.
    #[test]
    fn restaurada_se_lee_de_nuevo() {
        vaciar_deposito();
        let (mut w, (mut ana, a), (mut bea, b), _) = historia();
        con_clave(&mut ana);
        let texto = ana.exportar_respaldo(T0).unwrap();
        let mut nuevo = Modelo::default();
        assert_eq!(nuevo.importar_respaldo(abrir(&texto), T0).unwrap().nuevas, 1);
        let n = nuevo.almacen.salas[0].id;

        // Tramo por tramo. En cada pasada: sin avisos, sin no leídos, sin cambio de clave.
        let mut vueltas = 0;
        while nuevo.ver(n).unwrap().restaurando {
            let cadena = nuevo.ver(n).unwrap().tramo().unwrap().lugar.chain_id;
            let cabeza = if cadena == BASE { w.base } else { w.optimism };
            assert_eq!(nuevo.preparar_clave(n, None, T0).err().as_deref(), Some("syncing"));
            assert_eq!(nuevo.preparar_clave(n, Some(dir(1)), T0).err().as_deref(), Some("syncing"));
            let paso = pasada(&mut nuevo, n, cabeza, T0, &w.control, &w.contenido);
            assert!(paso.nuevos.is_empty(), "una sala que se restaura no avisa");
            assert_eq!(nuevo.total_no_leidos(), 0);
            vueltas += 1;
            assert!(vueltas < 12, "no termina de restaurarse");
        }
        assert!(vueltas >= 3, "un tramo por pasada, por lo menos");
        let (s, de_ana) = (nuevo.ver(n).unwrap(), ana.ver(a).unwrap());
        assert_eq!((s.en, s.escaneado_hasta, s.recorrido.vivo()), (2, w.optimism, Some(2)));
        // El mismo historial, en el mismo orden, con lo propio como propio y confirmado.
        assert_eq!(completo(s), completo(de_ana));
        assert_eq!(resumen(s), [
            (Clase::Texto, 0, "soy bea".to_string()),
            (Clase::Texto, 0, "soy caro".to_string()),
            (Clase::Texto, 0, "hola".to_string()),
            (Clase::Clave, 0, String::new()),
            (Clase::Texto, 1, "bea en la 1".to_string()),
            (Clase::Texto, 1, "ana en la 1".to_string()),
            (Clase::Mudanza, 1, String::new()),
            (Clase::Texto, 2, "bea en la 2".to_string()),
            (Clase::Texto, 2, "ana en la 2".to_string()),
        ]);
        let linea = |s: &SalaLocal, clase: Clase| s.historial.iter().find(|e| e.clase == clase).map(|e| (e.quienes.clone(), e.lugar, e.tx.clone(), e.bloque)).unwrap();
        assert_eq!(linea(s, Clase::Clave), linea(de_ana, Clase::Clave));
        assert_eq!(linea(s, Clase::Mudanza), linea(de_ana, Clase::Mudanza));
        // Los tramos quedaron cerrados donde los cerró la cadena.
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.fin).collect::<Vec<_>>(), de_ana.recorrido.tramos.iter().map(|t| t.fin).collect::<Vec<_>>());
        // La misma gente: Caro, sacada, no vuelve. Y las mismas llaves para el próximo cambio de clave.
        assert_eq!(nombres(s), ["ana", "bea"]);
        assert_eq!(s.personas(), de_ana.personas());
        let llaves = |s: &SalaLocal| s.plantel(None).iter().map(|l| (l.wallet, l.llave)).collect::<Vec<_>>();
        assert_eq!(llaves(s), llaves(de_ana));
        assert_eq!(llaves(s).len(), 1);
        assert_eq!(s.anunciada, de_ana.anunciada);
        assert!(s.intento.is_none());

        // Ya está al día: lo que llega ahora sí avisa.
        w.dice(&mut bea, b, "nuevo de bea", 7011);
        w.optimism = 7012;
        let nuevos = w.leer(&mut nuevo, n, T0);
        assert_eq!(nuevos, [Nuevo { de: dir(1), clase: Clase::Texto, texto: Some("nuevo de bea".into()) }]);
        w.leer(&mut ana, a, T0);

        // Y quien la creó cambia la clave desde el dispositivo nuevo: Bea la sigue (la semilla viajó).
        let envio = nuevo.preparar_clave(n, None, T0).unwrap();
        assert_eq!(nuevo.ver(n).unwrap().historial.last().unwrap().quienes.len(), 2);
        let clave = nuevo.sellar_envio(&envio, None, T0).unwrap();
        w.control.push(carta(&clave, 7015, 0));
        w.optimism = 7020;
        for (m, id) in [(&mut nuevo, n), (&mut bea, b), (&mut ana, a)] {
            w.leer(m, id, T0);
            let s = m.ver(id).unwrap();
            assert_eq!((s.recorrido.tramos.len(), s.recorrido.vivo(), s.en, s.recorrido.bloqueo), (4, Some(3), 3, None));
        }
        let secreto = |m: &Modelo, id: u64| m.ver(id).unwrap().recorrido.tramos[3].secreto.to_vec();
        assert_eq!(secreto(&nuevo, n), secreto(&bea, b));
        assert_eq!(secreto(&nuevo, n), secreto(&ana, a), "el otro dispositivo de Ana también la sigue: es su wallet");
        // En el que lo hizo queda como un cambio propio confirmado; en el otro de Ana, también es propio.
        for (m, id) in [(&nuevo, n), (&ana, a)] {
            let e = m.ver(id).unwrap().historial.iter().rfind(|e| e.clase == Clase::Clave).unwrap();
            assert_eq!((e.de, e.estado, e.tramo), (De::Yo, Estado::Confirmado, 2));
        }
    }

    /// Un dispositivo que venía atrasado (le faltaba leer parte de su tramo, y los cambios que siguieron)
    /// importa un respaldo más nuevo: la sala recibe los tramos que le faltaban y se lee toda de nuevo;
    /// lo que no había leído no se saltea, y el historial queda como el de quien estuvo siempre.
    #[test]
    fn atrasada_que_avanza_no_saltea() {
        vaciar_deposito();
        let (mut w, (ana, a), (mut bea, b), _) = historia();
        // El otro dispositivo de Bea (su misma wallet) leyó hasta el bloque 112 del primer tramo y se quedó ahí.
        let mut lenta = Modelo::default();
        let primera = ana.ver(a).unwrap().recorrido.invitacion_de(0).unwrap();
        let l = lenta.agregar("la de siempre", leer_invitacion(&primera).unwrap(), billetera(1)).unwrap();
        pasada(&mut lenta, l, 112, T0, &[], &w.contenido);
        assert_eq!(resumen(lenta.ver(l).unwrap()).iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["soy bea", "soy caro"]);
        assert_eq!((lenta.ver(l).unwrap().recorrido.tramos.len(), lenta.ver(l).unwrap().escaneado_hasta), (1, 112));
        // Algo propio que quedó sin confirmar (nunca salió).
        let pendiente = lenta.preparar_envio(l, Carga::Texto("no salió".into()), None).unwrap();
        lenta.sellar_envio(&pendiente, None, T0).unwrap();

        con_clave(&mut bea);
        let texto = bea.exportar_respaldo(T0).unwrap();
        let hecho = lenta.importar_respaldo(abrir(&texto), T0).unwrap();
        assert_eq!(hecho, Importado { actualizadas: 1, ..Default::default() });
        let s = lenta.ver(l).unwrap();
        assert_eq!(s.nombre, "la de siempre");
        assert!(s.restaurando && s.en == 0 && s.escaneado_hasta == 99);
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.n).collect::<Vec<_>>(), [0, 1, 2], "los tramos del medio también");
        // Sin línea de "new invite": lo que pasó lo va a decir la cadena. Lo propio sin confirmar no entró.
        assert_eq!(resumen(s).iter().map(|x| (x.0, x.2.as_str())).collect::<Vec<_>>(), [(Clase::Texto, "soy bea"), (Clase::Texto, "soy caro"), (Clase::Texto, "no salió")]);
        assert_eq!(s.historial[2].estado, Estado::Fallo);
        // Se lee todo de nuevo: aparece lo que faltaba, cada cosa en su lugar.
        assert!(w.leer(&mut lenta, l, T0).is_empty());
        let (s, de_bea) = (lenta.ver(l).unwrap(), bea.ver(b).unwrap());
        assert!(!s.restaurando && s.en == 2);
        let sin_pendiente: Vec<_> = completo(s).into_iter().filter(|x| x.2 != "no salió").collect();
        assert_eq!(sin_pendiente, completo(de_bea));
        assert_eq!(s.personas(), de_bea.personas());
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.fin).collect::<Vec<_>>(), de_bea.recorrido.tramos.iter().map(|t| t.fin).collect::<Vec<_>>());
        // Lo que llega después avisa, como siempre.
        let mut ana = ana;
        w.dice(&mut ana, a, "sigue", 7011);
        w.optimism = 7012;
        assert_eq!(w.leer(&mut lenta, l, T0).len(), 1);
    }

    /// Lo mismo para quien solo es miembro, con un tramo que nunca tuvo (entró después de un cambio de
    /// clave): lee desde su primer tramo, y los cambios quedan como de otro.
    #[test]
    fn restaurada_de_un_miembro() {
        vaciar_deposito();
        let (mut w, (mut ana, a), (mut bea, b), _) = historia();
        // Dani (3) entra con la invitación del tramo 2 y escribe.
        let (mut dani, d) = invitado(&ana, a, 3);
        w.leer(&mut dani, d, T0);
        w.dice(&mut dani, d, "soy dani", 7011);
        w.optimism = 7012;
        for (m, id) in [(&mut ana, a), (&mut bea, b), (&mut dani, d)] {
            w.leer(m, id, T0);
        }
        for (m, id, tramos) in [(&mut bea, b, 3), (&mut dani, d, 1)] {
            con_clave(m);
            let texto = m.exportar_respaldo(T0).unwrap();
            let mut nuevo = Modelo::default();
            assert_eq!(nuevo.importar_respaldo(abrir(&texto), T0).unwrap().nuevas, 1);
            let n = nuevo.almacen.salas[0].id;
            assert_eq!(nuevo.ver(n).unwrap().recorrido.tramos.len(), tramos);
            assert!(w.leer(&mut nuevo, n, T0).is_empty());
            let (s, original) = (nuevo.ver(n).unwrap(), m.ver(id).unwrap());
            assert!(!s.restaurando && !s.recorrido.soy_admin());
            assert_eq!(completo(s), completo(original));
            assert_eq!(s.personas(), original.personas());
            assert!(s.llaves.is_empty(), "quien no la creó no anota llaves");
            assert_eq!(s.anunciada, original.anunciada);
        }
    }

    /// Dos dispositivos con la misma wallet en la misma sala: lo que manda uno, el otro lo ve como
    /// propio y confirmado (sin aviso); si los dos mandan a la vez con el mismo nonce, uno falla y su
    /// reintento sale.
    #[test]
    fn dos_dispositivos_misma_wallet() {
        vaciar_deposito();
        let (mut w, (mut ana, a), (mut bea, b), _) = historia();
        con_clave(&mut ana);
        let texto = ana.exportar_respaldo(T0).unwrap();
        let mut otro = Modelo::default();
        otro.importar_respaldo(abrir(&texto), T0).unwrap();
        let o = otro.almacen.salas[0].id;
        w.leer(&mut otro, o, T0);
        assert!(!otro.ver(o).unwrap().restaurando);
        let de = |m: &Modelo, id: u64, t: &str| m.ver(id).unwrap().historial.iter().filter(|e| e.texto == t).map(|e| (e.de, e.estado, e.wallet)).collect::<Vec<_>>();
        let propio = vec![(De::Yo, Estado::Confirmado, Some(dir(7)))];

        // De uno al otro, en los dos sentidos.
        w.dice(&mut ana, a, "desde el primero", 7011);
        w.optimism = 7012;
        assert!(w.leer(&mut otro, o, T0).is_empty(), "lo propio no avisa");
        assert_eq!(de(&otro, o, "desde el primero"), propio);
        assert_eq!(otro.total_no_leidos(), 0);
        w.dice(&mut otro, o, "desde el segundo", 7013);
        w.optimism = 7014;
        assert!(w.leer(&mut ana, a, T0).is_empty());
        assert_eq!(de(&ana, a, "desde el segundo"), propio);
        // Cada uno confirma lo suyo al leerlo, como siempre.
        w.leer(&mut ana, a, T0);
        w.leer(&mut otro, o, T0);
        assert_eq!((de(&ana, a, "desde el primero"), de(&otro, o, "desde el segundo")), (propio.clone(), propio.clone()));
        // Bea los ve como la misma persona.
        w.leer(&mut bea, b, T0);
        assert_eq!(nombres(bea.ver(b).unwrap()), ["bea", "ana"]);
        // Ninguno anuncia la llave de nuevo ni la anota como ajena: es la wallet de quien creó la sala.
        assert!(otro.ver(o).unwrap().llaves.iter().all(|l| l.wallet != dir(7)));

        // Los dos mandan a la vez: mismo nonce, entra una sola tx. La del primero entra...
        w.dice(&mut ana, a, "choque del primero", 7015);
        // ...y la del segundo, que ya estaba firmada, el nodo la rechaza.
        let (envio, _) = super::super::pruebas::texto(&mut otro, o, "choque del segundo", T0);
        otro.enviado(&envio, "0x00000000000000000000000000000000000000000000000000000000000000c2", T0);
        assert!(otro.no_salio(&envio, &NoSalio { tx: Some("0x00000000000000000000000000000000000000000000000000000000000000c2".into()), error: "nonce too low".into() }));
        w.optimism = 7016;
        w.leer(&mut otro, o, T0);
        w.leer(&mut ana, a, T0);
        assert_eq!(de(&otro, o, "choque del primero"), propio);
        assert_eq!(de(&otro, o, "choque del segundo"), [(De::Yo, Estado::Fallo, Some(dir(7)))]);
        assert!(de(&ana, a, "choque del segundo").is_empty());
        // El reintento de siempre: el nodo no conoce esa tx, así que vuelve a la cola y sale de nuevo.
        let Reintento::Consultar { cadena: donde, tx } = otro.reintentar(o, envio.local) else { panic!("tenía que preguntar por su tx") };
        assert_eq!(donde, OPTIMISM);
        let de_nuevo = otro.reintentar_consultado(o, envio.local, &tx, Ok(false)).unwrap();
        let despacho = otro.sellar_envio(&de_nuevo, None, T0).unwrap();
        w.contenido.push(carta(&despacho, 7017, 0));
        w.optimism = 7018;
        w.leer(&mut otro, o, T0);
        w.leer(&mut ana, a, T0);
        assert_eq!(de(&otro, o, "choque del segundo"), propio, "una sola vez, confirmado");
        assert_eq!(de(&ana, a, "choque del segundo"), propio);
        // Los dos historiales terminan con lo mismo.
        let cola = |m: &Modelo, id: u64| resumen(m.ver(id).unwrap()).into_iter().rev().take(4).map(|x| x.2).collect::<Vec<_>>();
        assert_eq!(cola(&ana, a), ["choque del segundo", "choque del primero", "desde el segundo", "desde el primero"]);
        let mut del_otro = cola(&otro, o);
        del_otro.sort();
        let mut de_ana = cola(&ana, a);
        de_ana.sort();
        assert_eq!(del_otro, de_ana);
    }

    #[test]
    fn canal_en_el_respaldo() {
        // Ana crea un canal y suma a Bea como autora (tramo 1); su respaldo lleva el canal y sus autores.
        let mut ana = Modelo::default();
        let a = ana.crear_canal("canal", BASE, 100, billetera(7)).unwrap();
        pasada(&mut ana, a, 110, T0, &[], &[]);
        let envio = ana.preparar_autores(a, &[dir(7), dir(1)], T0).unwrap();
        let d = ana.sellar_envio(&envio, None, T0).unwrap();
        pasada(&mut ana, a, 130, T0, &[carta(&d, 120, 0)], &[]);
        assert_eq!(ana.ver(a).unwrap().recorrido.tramos.len(), 2);
        con_clave(&mut ana);
        let texto = ana.exportar_respaldo(T0).unwrap();
        let mut nuevo = Modelo::default();
        assert_eq!(nuevo.importar_respaldo(abrir(&texto), T0).unwrap().nuevas, 1);
        let (s, de_ana) = (sala_de(&nuevo, "canal"), sala_de(&ana, "canal"));
        assert!(s.es_canal() && s.recorrido.soy_admin() && s.puedo_escribir());
        assert_eq!(s.recorrido.autores(), de_ana.recorrido.autores());
        assert_eq!(s.recorrido.tramos.iter().map(|t| t.autores.len()).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(s.recorrido.invitacion(), de_ana.recorrido.invitacion());
        // El de un lector también: es canal y no escribe.
        let (mut bea, b) = invitado(&ana, a, 2);
        pasada(&mut bea, b, 130, T0, &[], &[]);
        con_clave(&mut bea);
        let mut otro = Modelo::default();
        otro.importar_respaldo(abrir(&bea.exportar_respaldo(T0).unwrap()), T0).unwrap();
        let s = sala_de(&otro, "sala");
        assert!(s.es_canal() && !s.recorrido.soy_admin() && !s.puedo_escribir());
    }

    #[test]
    fn charla_de_a_dos_en_el_respaldo() {
        use phunes_nucleo::sala5::llave_publica;
        vaciar_deposito();
        let mut ana = Modelo::default();
        con_clave(&mut ana);
        let (bea, ceci) = (billetera(8).0, billetera(9).0);
        let con_bea = ana.crear_directo("bea", BASE, billetera(7), &bea.direccion).unwrap();
        let con_ceci = ana.crear_directo("ceci", BASE, billetera(7), &ceci.direccion).unwrap();
        // Sin nombre: el de su dirección, y si ya está, "(2)". Todo entra en un solo guardado (sin
        // quedar a medias como un canal común).
        let sin_nombre = ana.crear_directo("", OPTIMISM, billetera(7), &bea.direccion).unwrap();
        let otra_wallet = ana.crear_directo(" ", OPTIMISM, billetera(6), &bea.direccion).unwrap();
        let corto = crate::modelo::corto(&bea.direccion);
        assert_eq!(ana.ver(sin_nombre).unwrap().nombre, corto);
        assert_eq!(ana.ver(otra_wallet).unwrap().nombre, format!("{corto} (2)"));
        assert!(ana.ver(sin_nombre).unwrap().es_directo());
        ana.borrar(sin_nombre).unwrap();
        ana.borrar(otra_wallet).unwrap();
        // Con bea ya está armada (la respuesta al saludo, en el bloque 150); con ceci, todavía no.
        let llave = llave_publica(&bea.clave).unwrap();
        let de_frodo = [0x33u8; LARGO_SECRETO_PQ];
        assert!(ana.instalar_llave(con_bea, &llave, Some(&de_frodo), 150, T0));
        let semilla_de = |m: &Modelo, id: u64| m.ver(id).unwrap().directo.as_ref().unwrap().semilla.clone().unwrap();
        assert_ne!(semilla_de(&ana, con_bea), semilla_de(&ana, con_ceci), "una semilla al azar por charla");
        let texto = ana.exportar_respaldo(T0).unwrap();
        let c = contenido(&texto);
        let de = |nombre: &str| c.salas.iter().find(|s| s.nombre == nombre).unwrap();
        // Sin invitaciones ni semilla de control: con quién, la cadena, desde dónde, su semilla de FrodoKEM
        // y, si está armada, la clave de la otra wallet y el secreto de FrodoKEM.
        for (nombre, id, otro, desde, armada) in [("bea", con_bea, &bea, 150, true), ("ceci", con_ceci, &ceci, 1, false)] {
            let s = de(nombre);
            assert!(s.invitaciones.is_empty() && s.semilla.is_none());
            let d = s.directo.as_ref().unwrap();
            assert_eq!((d.con.as_str(), d.cadena, d.desde), (cadena::hex_dir(&otro.direccion).as_str(), BASE, desde));
            assert_eq!((d.llave.is_some(), d.pq.is_some()), (armada, armada));
            assert_eq!(d.semilla.as_ref().map(|h| h.to_string()), Some(hex::encode(&semilla_de(&ana, id)[..])));
        }
        assert_eq!(de("bea").directo.as_ref().unwrap().llave.as_deref(), Some(hex::encode(llave).as_str()));
        assert_eq!(de("bea").directo.as_ref().unwrap().pq.as_ref().map(|h| h.to_string()), Some(hex::encode(de_frodo)));

        // En otro dispositivo: las dos entran y se leen de nuevo; con bea ya se escribe.
        let mut nuevo = Modelo::default();
        con_clave(&mut nuevo);
        let hecho = nuevo.importar_respaldo(abrir(&texto), T0).unwrap();
        assert_eq!((hecho.nuevas, hecho.salteadas), (2, 0));
        for (nombre, espera) in [("bea", None), ("ceci", Some(ceci.direccion))] {
            let s = sala_de(&nuevo, nombre);
            let original = ana.ver(if nombre == "bea" { con_bea } else { con_ceci }).unwrap();
            assert!(s.es_directo() && s.restaurando);
            assert_eq!(s.esperando(), espera);
            // La semilla viaja: sin ella, este dispositivo no podría armar ni volver a armar el secreto.
            assert_eq!(s.directo.as_ref().unwrap().semilla, original.directo.as_ref().unwrap().semilla);
            assert_eq!(s.recorrido.id_sala, original.recorrido.id_sala);
            // El secreto de la que espera es uno al azar, de cada dispositivo: no abre nada.
            assert_eq!(s.vivo().unwrap().secreto == original.vivo().unwrap().secreto, espera.is_none(), "{nombre}");
            assert_eq!(s.escaneado_hasta, original.vivo().unwrap().desde_bloque - 1);
        }
        // Otra vez: nada nuevo.
        let hecho = nuevo.importar_respaldo(abrir(&texto), T0).unwrap();
        assert_eq!((hecho.nuevas, hecho.actualizadas, hecho.salteadas), (0, 0, 0));
        // Donde la charla con bea todavía espera (con otra semilla), el respaldo trae todo lo suyo.
        let mut atras = Modelo::default();
        con_clave(&mut atras);
        let espera = atras.crear_directo("la de bea", BASE, billetera(7), &bea.direccion).unwrap();
        assert_ne!(semilla_de(&atras, espera), semilla_de(&ana, con_bea));
        let hecho = atras.importar_respaldo(abrir(&texto), T0).unwrap();
        assert_eq!(hecho.actualizadas, 1);
        assert!(atras.ver(espera).unwrap().esperando().is_none());
        assert_eq!(atras.ver(espera).unwrap().vivo().unwrap().secreto, ana.ver(con_bea).unwrap().vivo().unwrap().secreto);
        assert_eq!(semilla_de(&atras, espera), semilla_de(&ana, con_bea));
        // Una charla de 6.2 (sin semilla, con la clave de la otra wallet): entra como era, solo con ECDH.
        let mut c = contenido(&texto);
        c.salas.retain(|s| s.nombre == "bea");
        let d = c.salas[0].directo.as_mut().unwrap();
        (d.semilla, d.pq) = (None, None);
        let mut vieja = Modelo::default();
        assert_eq!(vieja.importar_respaldo(abrir(&cerrar(&c)), T0).unwrap().nuevas, 1);
        let s = sala_de(&vieja, "bea");
        assert!(s.es_directo() && s.puedo_escribir() && s.directo.as_ref().unwrap().clasica());
        assert_eq!(s.recorrido.version_directo(), Some(1));
        assert_ne!(s.recorrido.id_sala, ana.ver(con_bea).unwrap().recorrido.id_sala);
        // Una de 6.2 sin la clave ya no se puede armar: no entra.
        c.salas[0].directo.as_mut().unwrap().llave = None;
        assert_eq!(Modelo::default().importar_respaldo(abrir(&cerrar(&c)), T0).unwrap().salteadas, 1);
        // Una clave que no es de esa dirección, o una dirección que es una wallet propia: no entra.
        let mut c = contenido(&texto);
        c.salas.retain(|s| s.nombre == "bea");
        c.salas[0].directo.as_mut().unwrap().llave = Some(hex::encode(llave_publica(&ceci.clave).unwrap()));
        let mut otro = Modelo::default();
        assert_eq!(otro.importar_respaldo(abrir(&cerrar(&c)), T0).unwrap().salteadas, 1);
        c.salas[0].directo.as_mut().unwrap().llave = None;
        c.salas[0].directo.as_mut().unwrap().con = c.salas[0].wallet.clone();
        let mut otro = Modelo::default();
        assert_eq!(otro.importar_respaldo(abrir(&cerrar(&c)), T0).unwrap().salteadas, 1);
    }
}
