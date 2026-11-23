//! Las notas que se pueden escuchar y el único reproductor de la app. El historial guarda solo la ficha de una nota; los bytes llegan con la lectura
//! (`Evento::Audios`), al mandar (los propios) o se le piden al nodo por su tx (`Orden::TraerNota`),
//! comprobados por el motor. Se guardan bajo la clave de su marco (sala, tx, marca), la propia que no
//! salió bajo su `local`, y la recién grabada como `Previa`.
//!
//! Abrir una nota (leer el WebM y decodificar el Opus) se hace en otro hilo; suena cuando llega, si
//! mientras tanto no se tocó otra cosa.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc;

use eframe::egui;
use phunes_cliente::adjunto::SIN_AUDIO;
use phunes_cliente::modelo::{AudioLeido, Entrada};

use super::{abrir, puede_sonar, reloj};
use crate::aparatos::{Parlante, Pcm, Sonando};

/// Cuántas notas quedan listas para escuchar.
const EN_CACHE: usize = 16;

/// De qué es una nota que se puede escuchar.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Clave {
    /// Lo recién grabado, sin mandar.
    Previa,
    /// Una nota propia que todavía no salió, por su `local`.
    Local(u64),
    Tx { sala: u64, tx: String, marca: String },
}

impl Clave {
    pub fn tx(sala: u64, tx: &str, marca: &str) -> Clave {
        Clave::Tx { sala, tx: tx.to_ascii_lowercase(), marca: marca.to_ascii_lowercase() }
    }
}

/// Las claves de una entrada: la de su marco (si tiene tx y marca) y la de su `local`.
pub fn claves_de(sala: u64, e: &Entrada) -> [Option<Clave>; 2] {
    let en_cadena = e.tx.as_deref().zip(e.marca.as_deref()).map(|(tx, marca)| Clave::tx(sala, tx, marca));
    [en_cadena, e.local.map(Clave::Local)]
}

/// El botón de una nota del historial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sonido {
    Quieto,
    /// Se le está pidiendo al nodo, o se está abriendo.
    Cargando,
    Sonando,
    /// Un códec que acá no suena (MP4, códec 2), o que falló al abrir.
    NoSePuede,
    /// El nodo no la dio. Otro toque prueba de nuevo.
    NoLlega,
    /// En varias transacciones, y todavía no llegaron todas.
    Llegando,
}

impl Sonido {
    /// La línea corta que acompaña al botón ("" = ninguna).
    pub fn texto(self) -> &'static str {
        match self {
            Sonido::Quieto | Sonido::Sonando | Sonido::Llegando => "",
            Sonido::Cargando => "loading",
            Sonido::NoSePuede => "can't play here",
            Sonido::NoLlega => SIN_AUDIO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Estado {
    Cargando,
    NoSePuede,
    NoLlega,
}

/// Lo que está sonando.
struct Puesta {
    clave: Clave,
    sonando: Box<dyn Sonando>,
}

/// Lo que vuelve del hilo que abre las notas.
type Abierta = (Clave, u64, Result<Pcm, &'static str>);

pub struct Notas {
    guardadas: HashMap<Clave, (u8, Arc<Vec<u8>>)>,
    /// De la más vieja a la más nueva (en uso).
    orden: VecDeque<Clave>,
    estados: HashMap<Clave, Estado>,
    puesta: Option<Puesta>,
    /// La que se está abriendo (con el número del toque).
    abriendo: Option<(Clave, u64)>,
    /// La que se le pidió al nodo (con el número del toque).
    esperada: Option<(Clave, u64)>,
    /// Sube con cada toque: lo que llega tarde de un toque viejo no suena solo.
    pedido: u64,
    envia: mpsc::Sender<Abierta>,
    recibe: mpsc::Receiver<Abierta>,
}

impl Default for Notas {
    fn default() -> Self {
        let (envia, recibe) = mpsc::channel();
        Notas {
            guardadas: HashMap::new(),
            orden: VecDeque::new(),
            estados: HashMap::new(),
            puesta: None,
            abriendo: None,
            esperada: None,
            pedido: 0,
            envia,
            recibe,
        }
    }
}

impl Notas {
    fn guardar(&mut self, clave: Clave, codec: u8, bytes: Arc<Vec<u8>>) {
        self.guardadas.insert(clave.clone(), (codec, bytes));
        self.orden.retain(|c| *c != clave);
        self.orden.push_back(clave);
        while self.orden.len() > EN_CACHE {
            // La que suena (o la previa) no se suelta.
            let Some(i) = self.orden.iter().position(|c| *c != Clave::Previa && self.puesta.as_ref().is_none_or(|p| p.clave != *c)) else { break };
            if let Some(vieja) = self.orden.remove(i) {
                self.guardadas.remove(&vieja);
            }
        }
    }

    fn guardada(&self, sala: u64, e: &Entrada) -> Option<Clave> {
        claves_de(sala, e).into_iter().flatten().find(|c| self.guardadas.contains_key(c))
    }

    /// Notas de esa sala que pasaron por la lectura o que acaban de salir.
    pub fn recordar(&mut self, sala: u64, notas: Vec<AudioLeido>) {
        for n in notas {
            let clave = Clave::tx(sala, &n.tx, &n.marca);
            if !self.guardadas.contains_key(&clave) {
                self.estados.remove(&clave);
                self.guardar(clave, n.codec, Arc::new(n.bytes));
            }
        }
    }

    fn renombrar(&mut self, vieja: &Clave, nueva: Clave) {
        if let Some(g) = self.guardadas.remove(vieja) {
            self.guardadas.insert(nueva.clone(), g);
            for c in self.orden.iter_mut().filter(|c| *c == vieja) {
                *c = nueva.clone();
            }
        }
        if let Some(p) = self.puesta.as_mut().filter(|p| p.clave == *vieja) {
            p.clave = nueva.clone();
        }
        if let Some(a) = self.abriendo.as_mut().filter(|a| a.0 == *vieja) {
            a.0 = nueva;
        }
    }

    /// La nota propia `local` salió en esa tx: lo suyo pasa a la clave de su marco.
    pub fn salio(&mut self, sala: u64, local: u64, tx: &str, marca: &str) {
        let (vieja, nueva) = (Clave::Local(local), Clave::tx(sala, tx, marca));
        self.estados.remove(&vieja);
        if !self.guardadas.contains_key(&nueva) {
            self.renombrar(&vieja, nueva);
        }
    }

    /// La grabada se mandó: es la entrada `local` (y si sonaba, sigue sonando).
    pub fn mandada(&mut self, local: u64) {
        self.renombrar(&Clave::Previa, Clave::Local(local));
    }

    /// Lo que dio la cadena por la nota de una entrada.
    pub fn traida(&mut self, ctx: &egui::Context, sala: u64, e: &Entrada, r: Result<Vec<u8>, String>) {
        let (Some(nota), [Some(clave), _]) = (e.audio, claves_de(sala, e)) else { return };
        match r {
            Ok(bytes) => {
                self.estados.remove(&clave);
                let bytes = Arc::new(bytes);
                self.guardar(clave.clone(), nota.codec, bytes.clone());
                if let Some((c, p)) = self.esperada.take() {
                    if c == clave && p == self.pedido {
                        self.abrir_y_tocar(ctx, clave, nota.codec, bytes);
                    } else {
                        self.esperada = Some((c, p));
                    }
                }
            }
            Err(_) => {
                self.estados.insert(clave, Estado::NoLlega);
            }
        }
    }

    /// Abre la nota en otro hilo; suena cuando llega (`recibir`).
    fn abrir_y_tocar(&mut self, ctx: &egui::Context, clave: Clave, codec: u8, bytes: Arc<Vec<u8>>) {
        self.callar();
        self.abriendo = Some((clave.clone(), self.pedido));
        let (envia, ctx, pedido) = (self.envia.clone(), ctx.clone(), self.pedido);
        std::thread::spawn(move || {
            let _ = envia.send((clave, pedido, abrir(codec, &bytes)));
            ctx.request_repaint();
        });
    }

    /// Lo que llegó del hilo que abre las notas (suena), y lo que terminó de sonar. Devuelve un error
    /// del parlante, para el aviso.
    pub fn recibir(&mut self, parlante: &mut dyn Parlante) -> Option<String> {
        let mut error = None;
        while let Ok((clave, pedido, r)) = self.recibe.try_recv() {
            if self.abriendo.as_ref().is_some_and(|a| a.1 == pedido) {
                let clave = self.abriendo.take().map_or(clave, |a| a.0);
                match r.map_err(str::to_string).and_then(|pcm| parlante.tocar(pcm)) {
                    Ok(sonando) => self.puesta = Some(Puesta { clave, sonando }),
                    Err(e) => {
                        if clave != Clave::Previa {
                            self.estados.insert(clave, Estado::NoSePuede);
                        }
                        error = Some(e);
                    }
                }
            }
        }
        if self.puesta.as_ref().is_some_and(|p| p.sonando.termino()) {
            self.puesta = None;
        }
        error
    }

    /// ¿Algo suena o se está abriendo? (para redibujar el avance)
    pub fn ocupado(&self) -> bool {
        self.puesta.is_some() || self.abriendo.is_some()
    }

    /// Calla lo que suena (y lo que se estaba abriendo o pidiendo ya no suena solo).
    pub fn callar(&mut self) {
        self.pedido += 1;
        self.puesta = None;
        self.abriendo = None;
    }

    fn suena(&self, claves: &[Option<Clave>]) -> bool {
        self.puesta.as_ref().is_some_and(|p| claves.iter().flatten().any(|c| *c == p.clave))
    }

    /// Lo que se dibuja del botón de una nota del historial de esa sala.
    pub fn sonido(&self, sala: u64, e: &Entrada) -> Sonido {
        let Some(nota) = e.audio else { return Sonido::Quieto };
        if !puede_sonar(nota.codec) || e.partes.as_ref().is_some_and(|p| p.rota) {
            return Sonido::NoSePuede;
        }
        let claves = claves_de(sala, e);
        if self.suena(&claves) {
            return Sonido::Sonando;
        }
        if self.abriendo.as_ref().is_some_and(|a| claves.iter().flatten().any(|c| *c == a.0)) {
            return Sonido::Cargando;
        }
        let a_mano = self.guardada(sala, e).is_some();
        if e.progreso().is_some() && !a_mano {
            return Sonido::Llegando;
        }
        match claves.iter().flatten().find_map(|c| self.estados.get(c).copied()) {
            Some(Estado::Cargando) => Sonido::Cargando,
            Some(Estado::NoSePuede) => Sonido::NoSePuede,
            Some(Estado::NoLlega) => Sonido::NoLlega,
            None if a_mano || (claves[0].is_some() && e.bloque.is_some()) => Sonido::Quieto,
            None => Sonido::NoLlega,
        }
    }

    /// "0:12": por dónde va esa nota, si es la que suena.
    pub fn avance(&self, sala: u64, e: &Entrada) -> Option<String> {
        let p = self.puesta.as_ref().filter(|_| self.suena(&claves_de(sala, e)))?;
        Some(reloj(p.sonando.segundos() as u32))
    }

    /// El toque en una nota del historial: si suena, se calla; si está en memoria, suena; si no, hay que
    /// pedírsela al nodo (devuelve `true`: la pantalla manda la orden) y queda "loading".
    pub fn tocar(&mut self, ctx: &egui::Context, sala: u64, e: &Entrada) -> bool {
        let Some(nota) = e.audio else { return false };
        if !puede_sonar(nota.codec) || e.partes.as_ref().is_some_and(|p| p.rota) {
            return false;
        }
        let claves = claves_de(sala, e);
        if self.suena(&claves) {
            self.callar();
            return false;
        }
        if let Some(c) = self.guardada(sala, e) {
            let (codec, bytes) = self.guardadas[&c].clone();
            self.orden.retain(|x| *x != c);
            self.orden.push_back(c.clone());
            self.estados.remove(&c);
            self.abrir_y_tocar(ctx, c, codec, bytes);
            return false;
        }
        let ([Some(clave), _], Some(_)) = (claves, e.bloque) else { return false };
        // En varias transacciones, a la cadena se le pide recién cuando están todas.
        if self.estados.get(&clave) == Some(&Estado::Cargando) || e.progreso().is_some() {
            return false;
        }
        self.callar();
        self.estados.insert(clave.clone(), Estado::Cargando);
        self.esperada = Some((clave, self.pedido));
        true
    }

    /// La nota recién grabada: guardarla para escucharla (reemplaza la anterior).
    pub fn poner_previa(&mut self, codec: u8, bytes: Arc<Vec<u8>>) {
        self.soltar_previa();
        self.guardar(Clave::Previa, codec, bytes);
    }

    /// Se descartó lo grabado: si sonaba, se calla.
    pub fn soltar_previa(&mut self) {
        if self.previa_sonando() || self.abriendo.as_ref().is_some_and(|a| a.0 == Clave::Previa) {
            self.callar();
        }
        self.guardadas.remove(&Clave::Previa);
        self.orden.retain(|c| *c != Clave::Previa);
    }

    pub fn previa_sonando(&self) -> bool {
        self.puesta.as_ref().is_some_and(|p| p.clave == Clave::Previa)
    }

    /// Escuchar (o callar) la nota grabada.
    pub fn tocar_previa(&mut self, ctx: &egui::Context) {
        if self.previa_sonando() {
            self.callar();
        } else if let Some((codec, bytes)) = self.guardadas.get(&Clave::Previa).cloned() {
            self.abrir_y_tocar(ctx, Clave::Previa, codec, bytes);
        }
    }

    /// "0:03" de la grabada, si suena.
    pub fn avance_previa(&self) -> Option<String> {
        self.puesta.as_ref().filter(|p| p.clave == Clave::Previa).map(|p| reloj(p.sonando.segundos() as u32))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::aparatos::mentira::{ParlanteFalso, Registro};
    use crate::sonido::{opus, webm};
    use phunes_cliente::modelo::NotaVoz;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    fn nota(segundos: f64) -> Vec<u8> {
        let mut c = opus::Codificador::nuevo().unwrap();
        let mut p = vec![];
        c.empujar(&opus::pruebas::tono(segundos, opus::TASA), &mut p).unwrap();
        c.terminar(&mut p).unwrap();
        webm::armar(&p, opus::CUADRO_MS, c.pre_skip, segundos * 1000.0)
    }

    fn entrada(tx: &str, codec: u8) -> Entrada {
        let mut e: Entrada = serde_json::from_str(r#"{"d":"Otro","h":1,"e":"Recibido","c":"Audio"}"#).unwrap();
        e.audio = Some(NotaVoz { codec, ds: 10, bytes: 100 });
        e.tx = Some(tx.into());
        e.marca = Some("AA".into());
        e.bloque = Some(5);
        e
    }

    fn hasta(n: &mut Notas, p: &mut ParlanteFalso, f: impl Fn(&Notas) -> bool) {
        let t = Instant::now();
        while !f(n) {
            n.recibir(p);
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn escuchar_una_y_despues_otra() {
        let ctx = egui::Context::default();
        let registro = Arc::new(Mutex::new(Registro::default()));
        let mut parlante = ParlanteFalso(registro.clone());
        let mut n = Notas::default();
        let (a, b) = (entrada("0xA1", 1), entrada("0xB2", 1));
        // Sin bytes: el toque pide la nota al nodo y queda "loading".
        assert_eq!(n.sonido(1, &a), Sonido::Quieto);
        assert!(n.tocar(&ctx, 1, &a));
        assert_eq!(n.sonido(1, &a), Sonido::Cargando);
        assert_eq!(n.sonido(1, &a).texto(), "loading");
        // Llega y suena sola (fue el último toque).
        n.traida(&ctx, 1, &a, Ok(nota(1.0)));
        hasta(&mut n, &mut parlante, |n| n.sonido(1, &a) == Sonido::Sonando);
        assert_eq!(n.avance(1, &a).as_deref(), Some("0:00"));
        // La otra llega con la lectura: un toque la hace sonar y calla la primera (una a la vez).
        n.recordar(1, vec![AudioLeido { tx: "0xb2".into(), marca: "aa".into(), codec: 1, bytes: nota(2.0) }]);
        assert!(!n.tocar(&ctx, 1, &b));
        hasta(&mut n, &mut parlante, |n| n.sonido(1, &b) == Sonido::Sonando);
        assert_eq!(n.sonido(1, &a), Sonido::Quieto);
        let tocadas = registro.lock().unwrap().tocadas.clone();
        assert_eq!(tocadas.len(), 2);
        assert!((tocadas[0].segundos - 1.0).abs() < 0.01 && (tocadas[1].segundos - 2.0).abs() < 0.01 && tocadas[1].energia > 0.1);
        // Otro toque en la que suena la calla.
        assert!(!n.tocar(&ctx, 1, &b));
        assert_eq!(n.sonido(1, &b), Sonido::Quieto);
        // La misma tx en otra sala no es esta nota.
        assert_eq!(n.sonido(2, &b), Sonido::Quieto);
        assert!(n.tocar(&ctx, 2, &b));
    }

    #[test]
    fn lo_que_no_suena() {
        let ctx = egui::Context::default();
        let mut parlante = ParlanteFalso(Default::default());
        let mut n = Notas::default();
        // Un MP4 (códec 2): "can't play here", y el toque no hace nada.
        let mp4 = entrada("0xC3", 2);
        assert_eq!(n.sonido(1, &mp4), Sonido::NoSePuede);
        assert_eq!(n.sonido(1, &mp4).texto(), "can't play here");
        assert!(!n.tocar(&ctx, 1, &mp4));
        // El nodo no la dio: "can't fetch audio"; otro toque prueba de nuevo.
        let a = entrada("0xA1", 1);
        assert!(n.tocar(&ctx, 1, &a));
        n.traida(&ctx, 1, &a, Err("no".into()));
        assert_eq!(n.sonido(1, &a).texto(), "can't fetch audio");
        assert!(n.tocar(&ctx, 1, &a));
        // Llegan bytes que no son una nota: "can't play here".
        n.traida(&ctx, 1, &a, Ok(b"basura".to_vec()));
        hasta(&mut n, &mut parlante, |n| n.sonido(1, &a) == Sonido::NoSePuede);
        // Si mientras se pedía se tocó otra cosa, cuando llega no suena sola.
        let b = entrada("0xB2", 1);
        assert!(n.tocar(&ctx, 1, &b));
        n.callar();
        n.traida(&ctx, 1, &b, Ok(nota(0.5)));
        std::thread::sleep(Duration::from_millis(50));
        n.recibir(&mut parlante);
        assert_eq!(n.sonido(1, &b), Sonido::Quieto);
    }

    #[test]
    fn la_grabada_y_la_propia() {
        let ctx = egui::Context::default();
        let mut parlante = ParlanteFalso(Default::default());
        let mut n = Notas::default();
        n.poner_previa(1, Arc::new(nota(0.6)));
        n.tocar_previa(&ctx);
        hasta(&mut n, &mut parlante, Notas::previa_sonando);
        assert_eq!(n.avance_previa().as_deref(), Some("0:00"));
        // Mandada: es la entrada `local` 9 (y sigue sonando); al salir, la de su tx.
        n.mandada(9);
        let mut e = entrada("0xD4", 1);
        e.tx = None;
        e.local = Some(9);
        assert_eq!(n.sonido(1, &e), Sonido::Sonando);
        n.salio(1, 9, "0xd4", "aa");
        e.tx = Some("0xD4".into());
        assert_eq!(n.sonido(1, &e), Sonido::Sonando);
        // Termina sola.
        hasta(&mut n, &mut parlante, |n| !n.ocupado());
        assert_eq!(n.sonido(1, &e), Sonido::Quieto);
        // La previa descartada ya no está.
        n.poner_previa(1, Arc::new(nota(0.3)));
        n.soltar_previa();
        n.tocar_previa(&ctx);
        assert!(!n.ocupado());
    }
}
