//! Leer las cadenas (§7.3): una tarea por cadena, con una pasada cada 3 s. Una cadena lenta o caída
//! solo atrasa a sus salas.
//!
//! Una pasada: la cabeza de la cadena; fase A, el control de cada sala (de eso depende que se pueda
//! mandar); fase B, los saldos propios y el contenido, con 8 s para toda la cadena repartidos por
//! turnos. Qué pedir y qué hacer con lo que vuelve lo decide el `Modelo`; acá se pide y se reparte.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::cadena;
use crate::envio;
use crate::modelo::{Modelo, Paso, Pedido, ahora};
use crate::motor::{self, con, con_aviso};
use crate::red::{self, Lector};

/// Entre una pasada y la siguiente (ms).
const CADA: u32 = 3_000;
/// Lo que puede durar la revisión de control de una sala, y el contenido de toda una cadena (ms).
const PRESUPUESTO: f64 = 8_000.0;

thread_local! {
    /// Las cadenas que ya tienen su tarea.
    static CORRIENDO: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
    /// Cadena → la última sala a la que se le leyó contenido (la fase B sigue después de ella).
    static ULTIMA: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
    /// Cadena → la última sala para la que se pidió tu saldo (la pasada siguiente sigue después de ella).
    static ULTIMO_SALDO: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
    /// Las tx falsificadas por un nodo que ya se avisaron (la punta se lee más de una vez).
    static FALSAS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Las cadenas que necesitan una tarea y no la tienen.
fn faltan(necesarias: &BTreeSet<u64>, corriendo: &BTreeSet<u64>) -> Vec<u64> {
    necesarias.difference(corriendo).copied().collect()
}

/// El orden de la fase B y el de los saldos: las salas por id, empezando después de la última
/// atendida en la pasada anterior. Así una sala con mucho por leer no deja sin turno a las demás.
fn turno(salas: &[u64], ultima: Option<u64>) -> Vec<u64> {
    let mut v = salas.to_vec();
    v.sort_unstable();
    v.dedup();
    let corte = ultima.map_or(0, |u| v.partition_point(|id| *id <= u));
    v.rotate_left(corte);
    v
}

/// Lo que le toca a una sala en la fase A.
#[derive(Debug, PartialEq, Eq)]
enum Control {
    /// Revisar su dirección de control.
    Revisar(Pedido),
    /// No tiene control que leer (tramo ya cerrado): solo anotar si está al día.
    AlDia,
    /// Ya no está, o ya no lee esta cadena.
    Nada,
}

/// ¿La sala sigue leyendo un tramo de esa cadena? Mientras la pasada esperaba al nodo pudo borrarse,
/// mudarse o avanzar.
fn lee_en(m: &Modelo, id: u64, cadena: u64) -> bool {
    m.ver(id).and_then(|s| s.tramo()).is_some_and(|t| t.lugar.chain_id == cadena)
}

fn paso_control(m: &Modelo, cadena: u64, id: u64, cabeza: u64) -> Control {
    if !lee_en(m, id, cadena) {
        return Control::Nada;
    }
    m.pedido_control(id, cabeza).map_or(Control::AlDia, Control::Revisar)
}

fn pedido_contenido(m: &Modelo, cadena: u64, id: u64, cabeza: u64) -> Option<Pedido> {
    m.pedido_contenido(id, cabeza).filter(|p| p.cadena == cadena && lee_en(m, id, cadena))
}

/// Arranca la tarea de cada cadena que hace falta y no la tiene. `vigilar` lo hace cada 3 s; llamarlo
/// después de sumar una sala o un nodo ahorra esa espera.
pub fn despertar() {
    let necesarias = con(|m| m.cadenas());
    for c in CORRIENDO.with(|x| faltan(&necesarias, &x.borrow())) {
        CORRIENDO.with(|x| x.borrow_mut().insert(c));
        motor::lanzar(tarea(c));
    }
}

/// Mantiene una tarea por cada cadena que alguna sala necesita. No termina.
pub async fn vigilar() {
    loop {
        despertar();
        red::dormir(CADA).await;
    }
}

/// Pasadas sobre una cadena, cada 3 s, hasta que ninguna sala la necesite.
async fn tarea(c: u64) {
    loop {
        pasada(c).await;
        red::dormir(CADA).await;
        if !con(|m| m.cadenas().contains(&c)) {
            break;
        }
    }
    CORRIENDO.with(|x| x.borrow_mut().remove(&c));
    ULTIMA.with(|u| u.borrow_mut().remove(&c));
    ULTIMO_SALDO.with(|u| u.borrow_mut().remove(&c));
}

/// Una pasada sobre la cadena `c` (la tarea de la cadena las hace cada 3 s).
pub async fn pasada(c: u64) {
    let Some((l, cabeza)) = paso_cadena(c).await else { return };
    let indice = con(|m| m.indice(c));
    let sin_contenido = fase_control(c, &l, indice.as_deref(), cabeza).await;
    saldos(c, &l).await;
    fase_contenido(c, &l, indice.as_deref(), cabeza, &sin_contenido).await;
    motor::latir();
}

/// La pasada no pudo empezar: sin nodo, nodo de otra cadena o sin cabeza.
fn caida(c: u64, error: String) {
    if con_aviso(|m| m.red_caida(c, error, ahora())) {
        motor::tocar();
    }
    motor::latir();
}

/// Paso 1: el nodo de la cadena (comprobado una vez) y su cabeza.
async fn paso_cadena(c: u64) -> Option<(Lector, u64)> {
    let Some(l) = con(|m| m.lector(c)) else {
        caida(c, motor::sin_nodo(c));
        return None;
    };
    if !con(|m| m.verificadas.contains(&c)) {
        match cadena::chain_id(&l).await {
            // Si mientras tanto cambiaron el nodo, el comprobado fue el anterior.
            Ok(real) if real == c => con(|m| {
                if m.lector(c).is_some_and(|x| x.0 == l.0) {
                    m.verificadas.insert(c);
                }
            }),
            Ok(real) => {
                caida(c, format!("node is on chain {real}"));
                return None;
            }
            Err(e) => {
                caida(c, e);
                return None;
            }
        }
    }
    match cadena::cabeza(&l).await {
        Ok(cabeza) => {
            con(|m| m.red_arriba(c, cabeza, ahora()));
            Some((l, cabeza))
        }
        Err(e) => {
            caida(c, e);
            None
        }
    }
}

/// Fase A (pasos 2 y 3): el control de cada sala que lee esta cadena, primero las que leen su tramo
/// vivo. Devuelve las salas cuyo control falló: en esta pasada no leen contenido.
async fn fase_control(c: u64, l: &Lector, indice: Option<&str>, cabeza: u64) -> HashSet<u64> {
    let mut sin_contenido = HashSet::new();
    for id in con(|m| m.salas_en(c)) {
        match con(|m| paso_control(m, c, id, cabeza)) {
            Control::Revisar(p) => {
                let limite = red::ahora_ms() + PRESUPUESTO;
                let r = revisar(l, indice, id, &p, cabeza, limite).await;
                let paso = con_aviso(|m| m.aplicar_control(id, &p, r, cabeza, ahora()));
                if paso.fallo {
                    sin_contenido.insert(id);
                }
                repartir(id, paso);
            }
            Control::AlDia => {
                if con_aviso(|m| m.marcar_al_dia(id, cabeza, ahora())) {
                    motor::tocar();
                }
            }
            Control::Nada => {}
        }
    }
    sin_contenido
}

/// Tu saldo en esta cadena, para las salas que escriben en ella. Un pedido por wallet; si falla, queda
/// el último valor. Va antes del contenido para que una sala con mucho por leer no lo atrase. A los
/// 8 s no se pide más, y la pasada siguiente sigue por donde quedó esta: con muchas wallets y un nodo
/// lento a todas les llega el turno (un saldo en cero que nadie refresca no deja mandar).
async fn saldos(c: u64, l: &Lector) {
    let limite = red::ahora_ms() + PRESUPUESTO;
    let wallets: HashMap<u64, [u8; 20]> = con(|m| m.wallets_en(c)).into_iter().collect();
    let salas: Vec<u64> = wallets.keys().copied().collect();
    let ultima = ULTIMO_SALDO.with(|u| u.borrow().get(&c).copied());
    let mut vistos: HashMap<[u8; 20], Option<u128>> = HashMap::new();
    for id in turno(&salas, ultima) {
        let wallet = wallets[&id];
        let saldo = match vistos.get(&wallet) {
            Some(s) => *s,
            // Se acabó el tiempo. Las salas de una wallet ya pedida igual reciben su saldo.
            None if red::ahora_ms() >= limite => continue,
            None => {
                ULTIMO_SALDO.with(|u| u.borrow_mut().insert(c, id));
                let s = cadena::saldo(l, &wallet).await.ok();
                vistos.insert(wallet, s);
                s
            }
        };
        // La sala pudo irse o mudarse de cadena mientras tanto: ese saldo ya no es el suyo.
        if let Some(saldo) = saldo {
            con(|m| {
                if m.wallets_en(c).contains(&(id, wallet)) {
                    m.saldos.insert(id, saldo);
                }
            });
        }
    }
}

/// Fase B (pasos 4 y 5): el contenido, con 8 s para toda la cadena. Las salas van por turnos; a las
/// que no se llega les toca primero en la próxima pasada.
async fn fase_contenido(c: u64, l: &Lector, indice: Option<&str>, cabeza: u64, sin_contenido: &HashSet<u64>) {
    let limite = red::ahora_ms() + PRESUPUESTO;
    let ultima = ULTIMA.with(|u| u.borrow().get(&c).copied());
    for id in turno(&con(|m| m.salas_en(c)), ultima) {
        if sin_contenido.contains(&id) {
            continue;
        }
        let Some(p) = con(|m| pedido_contenido(m, c, id, cabeza)) else { continue };
        if red::ahora_ms() >= limite {
            break;
        }
        ULTIMA.with(|u| u.borrow_mut().insert(c, id));
        let r = revisar(l, indice, id, &p, cabeza, limite).await;
        let paso = con_aviso(|m| m.aplicar_contenido(id, &p, r, cabeza, ahora()));
        repartir(id, paso);
    }
}

/// La revisión de un pedido, con el filtro de su tramo (`Modelo::filtro`: el detector, o en una charla
/// de a dos que espera, la otra wallet; para `cadena::revisar`, lo que no pasa ni se mira, y de lo demás
/// el remitente sale de la firma). Si el nodo dio una tx con otro remitente que
/// el de su firma, se avisa una vez; la carta no llega a la sala.
async fn revisar(l: &Lector, indice: Option<&str>, id: u64, p: &Pedido, cabeza: u64, limite: f64) -> cadena::R<cadena::Revision> {
    let filtro = con(|m| m.filtro(id, p));
    let detecta = |de: &[u8; 20], datos: &[u8]| filtro.deja(de, datos);
    let r = cadena::revisar(l, indice, &p.lectura(), cabeza, limite, &detecta).await;
    if let Ok(r) = &r
        && FALSAS.with(|f| r.falsas.iter().fold(false, |nueva, tx| f.borrow_mut().insert(tx.clone()) || nueva))
    {
        motor::avisar(&format!("{}: ignored", cadena::FALSA), true);
    }
    r
}

/// Lo que dejó una revisión aplicada, a quien le interesa.
fn repartir(id: u64, paso: Paso) {
    for local in &paso.confirmados {
        envio::soltar_adjunto(*local);
    }
    if !paso.audios.is_empty() {
        motor::audios(id, paso.audios);
    }
    if !paso.imagenes.is_empty() {
        motor::imagenes(id, paso.imagenes);
    }
    if paso.visible {
        motor::tocar();
    }
    if !paso.nuevos.is_empty() {
        motor::nuevos(id, &paso.nuevos);
    }
    if !paso.zumbidos.is_empty() {
        motor::zumbidos(id, &paso.zumbidos);
    }
}

/// Las cadenas que tienen su tarea (para las pruebas).
#[cfg(any(test, feature = "banco"))]
pub fn corriendo() -> Vec<u64> {
    CORRIENDO.with(|x| x.borrow().iter().copied().collect())
}

#[cfg(any(test, feature = "banco"))]
pub(crate) fn reiniciar() {
    CORRIENDO.with(|x| x.borrow_mut().clear());
    ULTIMA.with(|u| u.borrow_mut().clear());
    ULTIMO_SALDO.with(|u| u.borrow_mut().clear());
    FALSAS.with(|f| f.borrow_mut().clear());
}

#[cfg(test)]
mod pruebas {
    use phunes_nucleo::sala5::Lugar;

    use super::*;
    use crate::banco::{self, ANVIL, MUCHO, OTRA, Otro, TxFalsa, billetera, cadena as nodo};
    use crate::cadena::Revision;
    use crate::modelo::{Carga, Clase, De, Estado, Lista, Nuevo, Red};
    use crate::banco::simulacro::{self, esperar};

    /// Los métodos que se le pidieron al nodo desde `desde`.
    fn metodos(c: u64, desde: usize) -> Vec<String> {
        nodo(c).pedidos[desde..].iter().map(|p| p.0.clone()).collect()
    }

    /// ¿Cuántas veces se pidió el saldo de esa dirección desde `desde`?
    fn saldos_pedidos(c: u64, desde: usize, dir: &[u8; 20]) -> usize {
        let hex = cadena::hex_dir(dir);
        nodo(c).pedidos[desde..].iter().filter(|p| p.0 == "eth_getBalance" && p.1[0].as_str() == Some(hex.as_str())).count()
    }

    fn dir_sala(id: u64) -> [u8; 20] {
        con(|m| m.ver(id).unwrap().tramo().unwrap().lugar.direccion)
    }

    fn dir_control(id: u64) -> [u8; 20] {
        con(|m| {
            let s = m.ver(id).unwrap();
            s.recorrido.dir_control(s.en).unwrap()
        })
    }

    /// 1 wei con datos que no son un marco, minado en ese bloque.
    fn basura(c: u64, bloque: u64, para: [u8; 20]) {
        let nonce = nodo(c).txs.len() as u64;
        nodo(c).txs.push(TxFalsa { bloque: Some(bloque), ..TxFalsa::firmada(&[0x99; 32], c, nonce, para, vec![7; 150]) });
    }

    /// Un nodo que dice que la tx de otro la mandó el autor del canal (o alguien de la sala): el marco,
    /// sellado con el secreto verdadero como si fuera suyo, es válido para él, pero la firma de la tx es
    /// de otra wallet. No llega, no cuenta como nuevo, se avisa una vez, y lo de después llega igual.
    #[test]
    fn remitente_falsificado() {
        use phunes_nucleo::Wallet;
        use phunes_nucleo::sala5::{Cuerpo, Hecho};
        for canal in [true, false] {
            let (registro, id, mut otro) = if canal { banco::con_canal_de_otro(ANVIL) } else { banco::con_sala_de_otro(ANVIL) };
            esperar(pasada(ANVIL));
            // Quien tiene la invitación sella "como" la wallet 9 (quien creó) y manda desde la suya.
            let autor = billetera(9).0.direccion;
            let r = crate::modelo::leer_invitacion(&otro.invitacion()).unwrap();
            let como_autor = Wallet { clave: zeroize::Zeroizing::new([0x5a; 32]), direccion: autor };
            let sellado = r.sellar(&como_autor, "", &Cuerpo::Texto("falso".into()), false, None).unwrap();
            let b = nodo(ANVIL).cabeza + 1;
            nodo(ANVIL).cabeza = b;
            let tx = TxFalsa { bloque: Some(b), ..TxFalsa::firmada(&[0x5a; 32], ANVIL, 0, sellado.para.direccion, sellado.datos.clone()) };
            assert_ne!(tx.de, autor);
            nodo(ANVIL).falsos.insert(tx.hash.clone(), autor);
            nodo(ANVIL).txs.push(tx);
            // Si se le creyera al nodo, sería un mensaje del autor.
            let hecho = con(|m| {
                let s = m.ver(id).unwrap();
                s.recorrido.leer(s.en, &autor, &sellado.datos, (b, 0))
            });
            assert!(matches!(hecho, Hecho::Mensaje { .. }), "canal {canal}");
            let textos = || con(|m| m.ver(id).unwrap().historial.iter().map(|e| e.texto.clone()).collect::<Vec<_>>());
            let falsas = || registro.avisos.borrow().iter().filter(|a| a.0.starts_with(cadena::FALSA)).count();
            esperar(pasada(ANVIL));
            esperar(pasada(ANVIL));
            assert!(!textos().iter().any(|t| t == "falso"), "canal {canal}");
            assert!(registro.nuevos.borrow().is_empty(), "canal {canal}");
            assert_eq!(falsas(), 1, "canal {canal}: un aviso");
            assert_eq!(registro.avisos.borrow().iter().find(|a| a.0.starts_with(cadena::FALSA)).cloned(), Some((format!("{}: ignored", cadena::FALSA), true)));
            // Lo que manda el autor de verdad llega, de él.
            otro.dice("de verdad");
            esperar(pasada(ANVIL));
            assert!(textos().iter().any(|t| t == "de verdad"), "canal {canal}");
            assert_eq!(registro.nuevos.borrow().iter().map(|n| n.1.len()).sum::<usize>(), 1, "canal {canal}");
            assert_eq!(falsas(), 1, "canal {canal}: no se repite");
            assert!(con(|m| m.ver(id).unwrap().historial.iter().all(|e| e.texto != "falso")));
            banco::cerrar();
        }
    }

    #[test]
    fn turnos_y_tareas() {
        let conjunto = |v: &[u64]| v.iter().copied().collect::<BTreeSet<u64>>();
        assert_eq!(faltan(&conjunto(&[1, 10, 8453]), &conjunto(&[10])), [1, 8453]);
        assert_eq!(faltan(&conjunto(&[10]), &conjunto(&[1, 10])), [0u64; 0]);
        assert_eq!(faltan(&conjunto(&[]), &conjunto(&[1])), [0u64; 0]);

        // Por id, empezando después de la última atendida, y dando la vuelta.
        assert_eq!(turno(&[3, 1, 2], None), [1, 2, 3]);
        assert_eq!(turno(&[3, 1, 2], Some(1)), [2, 3, 1]);
        assert_eq!(turno(&[1, 2, 3], Some(2)), [3, 1, 2]);
        assert_eq!(turno(&[1, 2, 3], Some(3)), [1, 2, 3]);
        // La última atendida ya no está: sigue la que venía después.
        assert_eq!(turno(&[1, 4, 6], Some(5)), [6, 1, 4]);
        assert_eq!(turno(&[1, 4, 6], Some(9)), [1, 4, 6]);
        assert_eq!(turno(&[1, 4, 6], Some(0)), [1, 4, 6]);
        assert_eq!(turno(&[7], Some(7)), [7]);
        assert_eq!(turno(&[], Some(7)), [0u64; 0]);
        assert_eq!(turno(&[2, 2, 1], Some(1)), [2, 1]);
    }

    #[test]
    fn que_salas_llevan_control() {
        let (_registro, viva) = banco::con_sala(ANVIL);
        // Una sala v5 leyendo su tramo vivo: se revisa su dirección de control.
        let Control::Revisar(p) = con(|m| paso_control(m, ANVIL, viva, 120)) else { panic!() };
        assert_eq!((p.dir, p.cadena, p.escaneado, p.hasta, p.sin_dueno), (dir_control(viva), ANVIL, 99, 120, true));
        // Esa sala no lee la otra cadena; una sala que no está, tampoco.
        assert_eq!(con(|m| paso_control(m, OTRA, viva, 120)), Control::Nada);
        assert_eq!(con(|m| paso_control(m, ANVIL, 99, 120)), Control::Nada);
        assert_eq!(con(|m| pedido_contenido(m, OTRA, viva, 120)), None);
        // Un tramo ya cerrado (se leyó el marco que lo cerró y falta contenido): no hay más control ahí.
        esperar(pasada(ANVIL));
        crate::motor::cambiar_clave(viva, None).unwrap();
        banco::rondas(2);
        nodo(ANVIL).cabeza = 110;
        basura(ANVIL, 105, dir_sala(viva));
        banco::minar(ANVIL);
        let Control::Revisar(p) = con(|m| paso_control(m, ANVIL, viva, 111)) else { panic!() };
        let lector = con(|m| m.lector(ANVIL)).unwrap();
        let cartas = esperar(revisar(&lector, None, viva, &Pedido { hasta: 111, ..p.clone() }, 111, f64::MAX)).unwrap();
        con(|m| m.aplicar_control(viva, &p, Ok(Revision { hasta: 111, ..cartas }), 111, ahora()));
        let s = con(|m| (m.ver(viva).unwrap().en, m.ver(viva).unwrap().tramo().unwrap().cerrado(), m.ver(viva).unwrap().recorrido.tramos.len()));
        assert_eq!(s, (0, true, 2));
        assert_eq!(con(|m| paso_control(m, ANVIL, viva, 111)), Control::AlDia);
        // El contenido de ese tramo se lee hasta el bloque del marco que lo cerró.
        assert_eq!(con(|m| pedido_contenido(m, ANVIL, viva, 111)).map(|p| p.hasta), Some(111));
        banco::cerrar();
    }

    #[test]
    fn pasada_de_punta_a_punta() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let wallet = con(|m| m.ver(id).unwrap().mi_wallet);
        // La primera pasada: comprobar el nodo, la cabeza, el control, el saldo propio y el contenido.
        esperar(pasada(ANVIL));
        assert_eq!(metodos(ANVIL, 0), ["eth_chainId", "eth_blockNumber", "eth_getBalance", "eth_getBalance", "eth_getBalance"]);
        let pedidos: Vec<String> = nodo(ANVIL).pedidos[2..].iter().map(|p| p.1[0].as_str().unwrap().to_string()).collect();
        assert_eq!(pedidos, [dir_control(id), wallet, dir_sala(id)].map(|d| cadena::hex_dir(&d)));
        assert!(con(|m| matches!(m.redes.get(&ANVIL), Some(Red::Bloque(100))) && m.verificadas.contains(&ANVIL)));
        assert!(con(|m| m.esta_al_dia(id, ahora())));
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(MUCHO));
        assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().escaneado_hasta)), (100, 100));
        assert_eq!((registro.latidos.get(), registro.toques.get()), (1, 0));
        // Sin bloques nuevos: la cabeza y el saldo, nada más.
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        assert_eq!(metodos(ANVIL, antes), ["eth_blockNumber", "eth_getBalance"]);
        // Bloques nuevos sin nada para la sala: una consulta por dirección.
        banco::avanzar(ANVIL, 50);
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        assert_eq!(metodos(ANVIL, antes).len(), 4);
        assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().escaneado_hasta)), (150, 150));
        assert_eq!((registro.latidos.get(), registro.toques.get()), (3, 0));

        // Llega un mensaje: queda en el historial, la pantalla redibuja y se entera de quién es.
        ana.dice("hola");
        esperar(pasada(ANVIL));
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.de, e.estado, e.texto.as_str(), e.bloque), (De::Otro, Estado::Recibido, "hola", Some(151)));
        assert_eq!(*registro.nuevos.borrow(), [(id, vec![Nuevo { de: billetera(9).0.direccion, clase: Clase::Texto, texto: Some("hola".into()) }])]);
        assert_eq!(registro.toques.get(), 1);
        // Una nota de voz: avisa como tal y sus bytes van a quien guarda el audio.
        let nota = vec![0xab; 700];
        let tx = ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&nota));
        // Y un aviso de salida de otra wallet no avisa: es una línea de evento.
        let mut ceci = Otro { m: Modelo::default(), id: 0 };
        ceci.id = ceci.m.agregar("sala", crate::modelo::leer_invitacion(&ana.invitacion()).unwrap(), billetera(3)).unwrap();
        ceci.manda(Carga::Salida, None);
        esperar(pasada(ANVIL));
        assert_eq!(registro.nuevos.borrow().len(), 2);
        assert_eq!(registro.nuevos.borrow()[1], (id, vec![Nuevo { de: billetera(9).0.direccion, clase: Clase::Audio, texto: None }]));
        let audios = registro.audios.borrow().clone();
        assert_eq!(audios.len(), 1);
        assert_eq!((audios[0].0, audios[0].1[0].tx.as_str(), audios[0].1[0].codec, &audios[0].1[0].bytes), (id, tx.as_str(), 1, &nota));
        let h = con(|m| m.ver(id).unwrap().historial.iter().map(|e| (e.clase, e.salida)).collect::<Vec<_>>());
        assert_eq!(h, [(Clase::Texto, false), (Clase::Audio, false), (Clase::Texto, true)]);
        assert_eq!(registro.toques.get(), 2);
        // Una imagen: avisa como tal y sus datos van a quien guarda las imágenes.
        let datos = vec![0xcd; 500];
        let tx = ana.manda(Carga::Imagen { formato: 1, ancho: 64, alto: 48 }, Some(&datos));
        esperar(pasada(ANVIL));
        assert_eq!(registro.nuevos.borrow()[2], (id, vec![Nuevo { de: billetera(9).0.direccion, clase: Clase::Imagen, texto: None }]));
        let imagenes = registro.imagenes.borrow().clone();
        assert_eq!(imagenes.len(), 1);
        let foto = &imagenes[0].1[0];
        assert_eq!((imagenes[0].0, foto.tx.as_str(), foto.formato, foto.ancho, foto.alto, &foto.datos), (id, tx.as_str(), 1, 64, 48, &datos));
        assert_eq!((registro.audios.borrow().len(), registro.toques.get()), (1, 3));
        con(|m| m.sala(id).unwrap().historial.pop());
        registro.nuevos.borrow_mut().pop();

        // Lo propio: sale, se mina, la lectura lo confirma. No se avisa como mensaje nuevo.
        crate::motor::enviar_texto(id, "buenas").unwrap();
        banco::rondas(1);
        banco::minar(ANVIL);
        esperar(pasada(ANVIL));
        let e = con(|m| m.ver(id).unwrap().historial.last().unwrap().clone());
        assert_eq!((e.de, e.estado, e.texto.as_str(), e.local), (De::Yo, Estado::Confirmado, "buenas", None));
        assert_eq!(registro.nuevos.borrow().len(), 2);
        assert!(registro.avisos.borrow().is_empty());
        banco::cerrar();
    }

    /// La carrera de anvil, por la pasada entera: la huella "en la cabeza" sale con el estado del bloque
    /// que se está minando. El mensaje de ese bloque aparece en la pasada siguiente (antes no aparecía más).
    #[test]
    fn la_carrera_de_anvil_en_la_pasada() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        // Pasa el bloque 101, vacío, y el mensaje de ana se mina en el 102 justo cuando la app pregunta
        // por el 101.
        banco::avanzar(ANVIL, 1);
        ana.dice("hola");
        nodo(ANVIL).cabeza = 101;
        nodo(ANVIL).adelanta = true;
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        // La huella de la sala cambió y los bloques bajados no la explican: no se le cree, se pide la
        // de un bloque asentado y la punta queda para leer de nuevo.
        assert_eq!(metodos(ANVIL, antes), ["eth_blockNumber", "eth_getBalance", "eth_getBalance", "eth_getBalance", "eth_getBlockByNumber", "eth_getBlockByNumber", "eth_getBalance"]);
        let s = con(|m| (m.ver(id).unwrap().escaneado_hasta, m.ver(id).unwrap().huella_vista, m.ver(id).unwrap().historial.len()));
        assert_eq!(s, (101, Some(cadena::Huella::default()), 0));
        // La pasada siguiente, con el 102 ya minado: se lee, desde lo firme (el 99, lo asentado).
        nodo(ANVIL).cabeza = 102;
        nodo(ANVIL).adelanta = false;
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        assert_eq!(metodos(ANVIL, antes)[4..], ["eth_getBlockByNumber", "eth_getBlockByNumber", "eth_getBlockByNumber"]);
        let bajados: Vec<String> = nodo(ANVIL).pedidos[antes + 4..].iter().map(|p| p.1[0].as_str().unwrap().to_string()).collect();
        assert_eq!(bajados, [cadena::q(100), cadena::q(101), cadena::q(102)]);
        let e = con(|m| m.ver(id).unwrap().historial[0].clone());
        assert_eq!((e.texto.as_str(), e.bloque, registro.nuevos.borrow().len()), ("hola", Some(102), 1));
        assert_eq!(con(|m| (m.ver(id).unwrap().escaneado_hasta, m.ver(id).unwrap().huella_vista)), (102, Some(cadena::Huella { saldo: 1, nonce: 0 })));
        // Y la sala vuelve a costar una consulta por dirección.
        banco::avanzar(ANVIL, 1);
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        assert_eq!(metodos(ANVIL, antes), ["eth_blockNumber", "eth_getBalance", "eth_getBalance", "eth_getBalance"]);
        banco::cerrar();
    }

    /// Lo que cuesta una pasada, por la pasada entera (una sala: su control, tu saldo y su contenido).
    #[test]
    fn lo_que_cuesta_una_pasada() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let pedidos = |hacer: &mut dyn FnMut()| {
            hacer();
            let antes = nodo(ANVIL).pedidos.len();
            esperar(pasada(ANVIL));
            metodos(ANVIL, antes)
        };
        const HUELLA: &str = "eth_getBalance";
        const BLOQUE: &str = "eth_getBlockByNumber";
        // Quieta, con la cabeza quieta: la cabeza y tu saldo.
        assert_eq!(pedidos(&mut || {}), ["eth_blockNumber", HUELLA]);
        // Quieta, con la cabeza que se movió: además, una consulta por dirección.
        for _ in 0..4 {
            assert_eq!(pedidos(&mut || banco::avanzar(ANVIL, 1)), ["eth_blockNumber", HUELLA, HUELLA, HUELLA]);
        }
        // Llega un mensaje después de un rato quieta: además, los bloques desde lo firme (la cabeza y
        // los dos de antes). Ninguna consulta más.
        assert_eq!(pedidos(&mut || drop(ana.dice("uno"))), ["eth_blockNumber", HUELLA, HUELLA, HUELLA, BLOQUE, BLOQUE, BLOQUE]);
        // Otro enseguida: solo el bloque nuevo.
        assert_eq!(pedidos(&mut || drop(ana.dice("dos"))), ["eth_blockNumber", HUELLA, HUELLA, HUELLA, BLOQUE]);
        assert_eq!(pedidos(&mut || {}), ["eth_blockNumber", HUELLA]);
        assert_eq!(con(|m| m.ver(id).unwrap().historial.len()), 2);
        banco::cerrar();
    }

    #[test]
    fn cadena_caida_solo_frena_lo_suyo() {
        let (registro, a) = banco::con_sala(ANVIL);
        banco::nodo(OTRA);
        nodo(OTRA).cabeza = 500;
        let b = con(|m| m.crear_sala("otra", OTRA, 500, billetera(8))).unwrap();
        // Una tarea por cadena.
        despertar();
        despertar();
        assert_eq!((corriendo(), banco::tareas()), (vec![OTRA, ANVIL], 2));
        // Una no contesta (cada pedido vence a los 8 s); la otra anda.
        nodo(ANVIL).caida = Some("timeout".into());
        nodo(ANVIL).demora = 8_000.0;
        banco::ronda();
        assert!(con(|m| matches!(m.redes.get(&ANVIL), Some(Red::Caida(e)) if e == "timeout")));
        assert!(con(|m| matches!(m.redes.get(&OTRA), Some(Red::Bloque(500)))));
        assert!(con(|m| m.esta_al_dia(b, ahora()) && !m.esta_al_dia(a, ahora())));
        // La que anda hace una pasada cada 3 s (acá, una por ronda), sin esperar a la otra.
        let antes = (nodo(ANVIL).pedidos.len(), nodo(OTRA).pedidos.len());
        let empezo = simulacro::reloj().unwrap();
        for _ in 0..5 {
            banco::avanzar(OTRA, 1);
            banco::ronda();
        }
        // En el reloj de mentira los tiempos de las dos tareas se suman: 3 s de espera cada una y los
        // 8 s del pedido que vence.
        assert_eq!(simulacro::reloj().unwrap() - empezo, 5.0 * (3_000.0 + 3_000.0 + 8_000.0));
        assert_eq!(con(|m| m.ver(b).unwrap().control_hasta), 505);
        assert_eq!((nodo(ANVIL).pedidos.len() - antes.0, nodo(OTRA).pedidos.len() - antes.1), (5, 20));
        assert!(con(|m| m.esta_al_dia(b, ahora())));
        assert_eq!(registro.toques.get(), 0);
        assert!(registro.latidos.get() >= 12);

        // Sin nodo para la cadena, o con uno que es de otra: la pasada no empieza.
        crate::motor::quitar_nodo(OTRA).unwrap();
        esperar(pasada(OTRA));
        assert!(con(|m| matches!(m.redes.get(&OTRA), Some(Red::Caida(e)) if e == "no node for chain 777")));
        banco::nodo(OTRA);
        nodo(OTRA).dice_ser = Some(5);
        let antes = nodo(OTRA).pedidos.len();
        esperar(pasada(OTRA));
        assert!(con(|m| matches!(m.redes.get(&OTRA), Some(Red::Caida(e)) if e == "node is on chain 5")));
        assert_eq!(metodos(OTRA, antes), ["eth_chainId"]);
        // No se da por comprobado un nodo que cambiaron mientras se le preguntaba.
        nodo(OTRA).dice_ser = None;
        banco::antes(|_, metodo, _| {
            if metodo == "eth_chainId" {
                con(|m| m.almacen.nodos.insert(OTRA, "https://nodo/778".into()));
            }
        });
        esperar(pasada(OTRA));
        banco::sin_gancho();
        assert!(con(|m| !m.verificadas.contains(&OTRA)));
        banco::nodo(OTRA);
        esperar(pasada(OTRA));
        assert!(con(|m| m.verificadas.contains(&OTRA) && matches!(m.redes.get(&OTRA), Some(Red::Bloque(505)))));
        // El nodo contesta la cadena pero no la cabeza.
        nodo(OTRA).fallas.insert("eth_blockNumber".into(), "bad gateway".into());
        esperar(pasada(OTRA));
        assert!(con(|m| matches!(m.redes.get(&OTRA), Some(Red::Caida(e)) if e == "bad gateway")));
        nodo(OTRA).fallas.clear();

        // Cuando ninguna sala necesita una cadena, su tarea termina; si vuelve a hacer falta, arranca otra.
        crate::motor::borrar(a).unwrap();
        banco::rondas(2);
        assert_eq!((corriendo(), banco::tareas()), (vec![OTRA], 1));
        let a = con(|m| m.crear_sala("sala", ANVIL, 100, billetera(7))).unwrap();
        assert_eq!(corriendo(), [OTRA]);
        simulacro::poner_reloj(Some(banco::T0));
        crate::motor::lanzar(vigilar());
        banco::ronda();
        assert_eq!((corriendo(), banco::tareas()), (vec![OTRA, ANVIL], 3));
        nodo(ANVIL).caida = None;
        nodo(ANVIL).demora = 0.0;
        banco::rondas(2);
        assert!(con(|m| m.esta_al_dia(a, ahora())));
        banco::cerrar();
    }

    #[test]
    fn presupuesto_por_turnos() {
        let (_registro, uno) = banco::con_sala(ANVIL);
        let dos = con(|m| m.crear_sala("dos", ANVIL, 100, billetera(7))).unwrap();
        let tres = con(|m| m.crear_sala("tres", ANVIL, 100, billetera(7))).unwrap();
        let salas = [uno, dos, tres];
        esperar(pasada(ANVIL));
        // Mil bloques sin leer y algo que llegó a cada sala; el nodo tarda 700 ms por pedido: ponerse al
        // día con una sola se lleva los 8 s.
        nodo(ANVIL).cabeza = 1_100;
        for id in salas {
            basura(ANVIL, 600, dir_sala(id));
        }
        // A la primera le llegó más: no termina en una pasada.
        for bloque in [300, 800, 1_000] {
            basura(ANVIL, bloque, dir_sala(uno));
        }
        nodo(ANVIL).demora = 700.0;
        let mut atendidas = vec![];
        for pasada_n in 1..=7 {
            let antes = nodo(ANVIL).pedidos.len();
            let empezo = simulacro::reloj().unwrap();
            esperar(pasada(ANVIL));
            // Fase A para todas, siempre, antes que nada de contenido: de eso depende poder mandar.
            let primeros = metodos(ANVIL, antes);
            assert_eq!(primeros[0], "eth_blockNumber");
            for id in salas {
                assert!(con(|m| m.ver(id).unwrap().control_hasta) == 1_100, "pasada {pasada_n}");
                assert!(con(|m| m.al_dia.get(&id).copied()).is_some_and(|t| t >= (empezo / 1000.0) as u64), "pasada {pasada_n}");
            }
            // Un solo pedido de saldo propio: las tres salas usan la misma wallet.
            let wallet = con(|m| m.ver(uno).unwrap().mi_wallet);
            assert_eq!(saldos_pedidos(ANVIL, antes, &wallet), 1);
            // La fase B no pasa de sus 8 s más una bajada de la bisección.
            let duro = simulacro::reloj().unwrap() - empezo;
            assert!(duro <= 0.7 * 5.0 * 1000.0 + 8_000.0 + 14.0 * 700.0, "pasada {pasada_n}: {duro}");
            let con_contenido: Vec<u64> = salas.into_iter().filter(|id| saldos_pedidos(ANVIL, antes, &dir_sala(*id)) > 0).collect();
            if pasada_n == 1 {
                assert!(con(|m| m.ver(uno).unwrap().escaneado_hasta) < 1_100, "la primera sala terminó en una pasada");
            }
            atendidas.push(con_contenido);
            simulacro::adelantar(3_000.0);
            if salas.iter().all(|id| con(|m| m.ver(*id).unwrap().escaneado_hasta) == 1_100) {
                break;
            }
        }
        // En la primera pasada solo se llegó a la primera, que no terminó; en la segunda no se siguió
        // con ella: les tocó a las que esperaban, y ella volvió a la fila.
        assert_eq!(atendidas[0], [uno]);
        assert_eq!(atendidas[1], [dos]);
        assert_eq!(atendidas[2].first(), Some(&tres));
        assert!(atendidas.iter().skip(2).flatten().any(|id| *id == uno), "{atendidas:?}");
        // Todas terminan de leer.
        for id in salas {
            assert_eq!(con(|m| m.ver(id).unwrap().escaneado_hasta), 1_100, "{atendidas:?}");
        }
        assert!(atendidas.len() <= 6, "{atendidas:?}");
        println!("presupuesto por turnos: {atendidas:?}");

        // Con el nodo rápido, todas en la misma pasada.
        nodo(ANVIL).demora = 0.0;
        nodo(ANVIL).cabeza = 1_200;
        for id in salas {
            basura(ANVIL, 1_150, dir_sala(id));
        }
        esperar(pasada(ANVIL));
        for id in salas {
            assert_eq!(con(|m| m.ver(id).unwrap().escaneado_hasta), 1_200);
        }
        banco::cerrar();
    }

    #[test]
    fn saldos_de_las_wallets() {
        banco::limpiar();
        nodo(ANVIL).cabeza = 100;
        let id = con(|m| m.crear_sala("sala", ANVIL, 100, billetera(7))).unwrap();
        esperar(pasada(ANVIL));
        // Sin gas en la wallet: el saldo queda en cero y se ve.
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(0));
        // Si el nodo no contesta el saldo, queda el último valor.
        nodo(ANVIL).saldos.insert(billetera(7).0.direccion, 5);
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(5));
        nodo(ANVIL).sin_saldo.insert(billetera(7).0.direccion);
        nodo(ANVIL).saldos.insert(billetera(7).0.direccion, 9);
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(5));
        assert!(con(|m| m.esta_al_dia(id, ahora())));

        // Muchas wallets y un nodo lento: los saldos no se llevan más de 8 s de la pasada.
        banco::limpiar();
        nodo(ANVIL).cabeza = 100;
        for b in 1..=15u8 {
            con(|m| m.crear_sala(&format!("sala {b}"), ANVIL, 100, billetera(b))).unwrap();
        }
        nodo(ANVIL).demora = 700.0;
        let l = con(|m| m.lector(ANVIL)).unwrap();
        esperar(saldos(ANVIL, &l));
        assert_eq!((nodo(ANVIL).pedidos.len(), con(|m| m.saldos.len())), (12, 12));
        // La pasada siguiente sigue por las que quedaron sin pedir, y después da la vuelta: una wallet
        // sin gas a la que le llega saldo se entera, esté donde esté en la lista.
        let salas: Vec<u64> = con(|m| m.wallets_en(ANVIL).iter().map(|w| w.0).collect());
        let sin_pedir: Vec<u64> = salas.iter().copied().filter(|id| con(|m| !m.saldos.contains_key(id))).collect();
        assert_eq!(sin_pedir, salas[12..]);
        let ultima = con(|m| m.ver(salas[14]).unwrap().mi_wallet);
        nodo(ANVIL).saldos.insert(ultima, MUCHO);
        esperar(saldos(ANVIL, &l));
        let pedidas: Vec<String> = nodo(ANVIL).pedidos[12..].iter().map(|p| p.1[0].as_str().unwrap().to_string()).collect();
        let esperadas: Vec<String> = salas[12..].iter().chain(&salas[..9]).map(|id| cadena::hex_dir(&con(|m| m.ver(*id).unwrap().mi_wallet))).collect();
        assert_eq!(pedidas, esperadas);
        assert_eq!(con(|m| (m.saldos.len(), m.saldos.get(&salas[14]).copied())), (15, Some(MUCHO)));
        // Con el nodo rápido entran todas en cada pasada.
        nodo(ANVIL).demora = 0.0;
        for _ in 0..2 {
            let antes = nodo(ANVIL).pedidos.len();
            esperar(saldos(ANVIL, &l));
            assert_eq!(nodo(ANVIL).pedidos.len() - antes, 15);
        }
        // Dos salas con la misma wallet: un pedido, aunque a la segunda le toque fuera de tiempo.
        banco::limpiar();
        nodo(ANVIL).cabeza = 100;
        for b in [1u8, 2, 3, 1] {
            let n = con(|m| m.almacen.salas.len());
            con(|m| m.crear_sala(&format!("sala {n}"), ANVIL, 100, billetera(b))).unwrap();
        }
        nodo(ANVIL).demora = 4_000.0;
        let l = con(|m| m.lector(ANVIL)).unwrap();
        esperar(saldos(ANVIL, &l));
        let salas: Vec<u64> = con(|m| m.wallets_en(ANVIL).iter().map(|w| w.0).collect());
        assert_eq!(nodo(ANVIL).pedidos.len(), 2);
        assert_eq!(salas.iter().map(|id| con(|m| m.saldos.contains_key(id))).collect::<Vec<_>>(), [true, true, false, true]);
        // Y la pasada siguiente sigue después de la última que se pidió, no de la última que lo recibió.
        esperar(saldos(ANVIL, &l));
        assert!(con(|m| m.saldos.contains_key(&salas[2])));
        banco::cerrar();
    }

    /// S1: "al día" cuenta desde que se pidió la cabeza, no desde que se aplica cada revisión de control.
    #[test]
    fn al_dia_desde_la_cabeza() {
        // Tres salas en una cadena cuyo nodo tarda 5 s por pedido: el control de la tercera vuelve 15 s
        // después que la cabeza.
        let (_registro, uno) = banco::con_sala(ANVIL);
        let dos = con(|m| m.crear_sala("dos", ANVIL, 100, billetera(7))).unwrap();
        let tres = con(|m| m.crear_sala("tres", ANVIL, 100, billetera(7))).unwrap();
        esperar(pasada(ANVIL));
        banco::avanzar(ANVIL, 5);
        nodo(ANVIL).demora = 5_000.0;
        simulacro::adelantar(60_000.0);
        let empezo = ahora();
        esperar(pasada(ANVIL));
        let pedida = empezo + 5;
        assert_eq!(con(|m| m.cabezas.get(&ANVIL).copied()), Some((105, pedida)));
        assert!(ahora() >= pedida + 15);
        for id in [uno, dos, tres] {
            assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.al_dia.get(&id).copied())), (105, Some(pedida)));
            // Se puede sellar hasta 20 s después de la cabeza, para todas igual.
            assert_eq!(con(|m| (m.lista_para_enviar(id, pedida + 19), m.lista_para_enviar(id, pedida + 20))), (Lista::Si, Lista::Espera));
        }
        banco::cerrar();
    }

    #[test]
    fn control_fallido_sin_contenido() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        ana.dice("hola");
        // El nodo no sabe decir el saldo de la dirección de control: esa sala no lee contenido.
        nodo(ANVIL).sin_saldo.insert(dir_control(id));
        let antes = nodo(ANVIL).pedidos.len();
        simulacro::adelantar(21_000.0);
        esperar(pasada(ANVIL));
        assert_eq!(saldos_pedidos(ANVIL, antes, &dir_sala(id)), 0);
        assert_eq!(con(|m| m.error_de(id).map(str::to_string)), Some("header not found".into()));
        assert!(con(|m| !m.esta_al_dia(id, ahora()) && m.ver(id).unwrap().historial.is_empty()));
        // El saldo propio se pide igual, y la pantalla se entera del error.
        assert_eq!(saldos_pedidos(ANVIL, antes, &con(|m| m.ver(id).unwrap().mi_wallet)), 1);
        assert_eq!(registro.toques.get(), 1);
        // El mismo error en la pasada siguiente no redibuja de nuevo.
        esperar(pasada(ANVIL));
        assert_eq!(registro.toques.get(), 1);
        // Un error de contenido, en cambio, no saca a la sala de estar al día.
        nodo(ANVIL).sin_saldo.clear();
        nodo(ANVIL).sin_saldo.insert(dir_sala(id));
        esperar(pasada(ANVIL));
        assert!(con(|m| m.esta_al_dia(id, ahora()) && m.error_de(id).is_some() && m.ver(id).unwrap().historial.is_empty()));
        // Con contenido atrasado respecto del control (quedó sin leer por ese error), una pasada en que
        // falla el control tampoco lo lee.
        ana.dice("chau");
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().escaneado_hasta)), (102, 100));
        nodo(ANVIL).sin_saldo.clear();
        nodo(ANVIL).sin_saldo.insert(dir_control(id));
        banco::avanzar(ANVIL, 1);
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        assert_eq!(saldos_pedidos(ANVIL, antes, &dir_sala(id)), 0);
        assert_eq!(con(|m| m.ver(id).unwrap().escaneado_hasta), 100);
        nodo(ANVIL).sin_saldo.clear();
        esperar(pasada(ANVIL));
        assert!(con(|m| m.error_de(id).is_none() && m.ver(id).unwrap().historial.len() == 2));
        assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().escaneado_hasta)), (103, 103));
        banco::cerrar();
    }

    #[test]
    fn lo_que_cambia_mientras_se_espera() {
        // Un "leer todo de nuevo" mientras la revisión de contenido espera al nodo: lo que vuelve se descarta.
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        nodo(ANVIL).cabeza = 300;
        ana.dice("hola");
        let sala = cadena::hex_dir(&dir_sala(id));
        let hecho = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hecho.clone();
        banco::antes(move |_, metodo, p| {
            if metodo == "eth_getBalance" && p[0].as_str() == Some(sala.as_str()) && !h.replace(true) {
                con(|m| m.releer(id, None)).unwrap();
            }
        });
        esperar(pasada(ANVIL));
        assert!(hecho.get());
        let s = con(|m| (m.ver(id).unwrap().escaneado_hasta, m.ver(id).unwrap().huella_vista, m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().historial.len()));
        assert_eq!(s, (99, None, 99, 0));
        assert!(registro.nuevos.borrow().is_empty());
        // La pasada siguiente lee de nuevo desde el principio, una sola vez.
        banco::sin_gancho();
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| (m.ver(id).unwrap().escaneado_hasta, m.ver(id).unwrap().historial.len())), (301, 1));
        assert_eq!(registro.nuevos.borrow().len(), 1);

        // Lo mismo con la revisión de control.
        ana.dice("chau");
        let control = cadena::hex_dir(&dir_control(id));
        let h = std::rc::Rc::new(std::cell::Cell::new(false));
        banco::antes(move |_, metodo, p| {
            if metodo == "eth_getBalance" && p[0].as_str() == Some(control.as_str()) && !h.replace(true) {
                con(|m| m.releer(id, None)).unwrap();
            }
        });
        esperar(pasada(ANVIL));
        banco::sin_gancho();
        let s = con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().control_visto, m.ver(id).unwrap().escaneado_hasta, m.esta_al_dia(id, ahora())));
        assert_eq!(s, (99, None, 99, false));
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| (m.ver(id).unwrap().control_hasta, m.ver(id).unwrap().historial.len())), (302, 2));

        // La sala se borra mientras se revisa su control: no queda nada suyo.
        let control = cadena::hex_dir(&dir_control(id));
        banco::antes(move |_, metodo, p| {
            if metodo == "eth_getBalance" && p[0].as_str() == Some(control.as_str()) {
                let _ = con(|m| m.borrar(id));
            }
        });
        banco::avanzar(ANVIL, 5);
        esperar(pasada(ANVIL));
        banco::sin_gancho();
        assert!(con(|m| m.almacen.salas.is_empty() && m.saldos.is_empty() && m.al_dia.is_empty() && m.errores.is_empty()));

        // La sala se muda de cadena mientras se pide su saldo: el de la cadena vieja no queda como suyo.
        let (_registro, id) = banco::con_sala(ANVIL);
        banco::nodo(OTRA);
        esperar(pasada(ANVIL));
        assert_eq!(con(|m| m.saldos.get(&id).copied()), Some(MUCHO));
        let wallet = cadena::hex_dir(&con(|m| m.ver(id).unwrap().mi_wallet));
        banco::antes(move |_, metodo, p| {
            if metodo == "eth_getBalance" && p[0].as_str() == Some(wallet.as_str()) {
                con(|m| {
                    if m.ver(id).unwrap().intento.is_none() && m.ver(id).unwrap().en == 0 {
                        m.preparar_mudanza(id, Lugar { chain_id: OTRA, direccion: [0x44; 20] }, 500, ahora()).unwrap();
                        m.mudar_igual(id, ahora()).unwrap();
                    }
                });
            }
        });
        banco::avanzar(ANVIL, 5);
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        banco::sin_gancho();
        assert_eq!(con(|m| m.saldos.get(&id).copied()), None);
        // Y su contenido ya no se pide en la cadena vieja.
        assert_eq!(saldos_pedidos(ANVIL, antes, &dir_sala(id)), 0);
        assert_eq!(con(|m| m.cadenas().into_iter().collect::<Vec<_>>()), [OTRA]);

        // "Leer todo de nuevo" mientras la pasada lee otra sala, en una sala cuyo primer tramo quedó
        // (cerrado) en otra cadena: ese tramo no se le pide al nodo de esta.
        banco::limpiar();
        banco::nodo(OTRA);
        let wallet = billetera(7).0.direccion;
        for (c, cabeza) in [(ANVIL, 900), (OTRA, 100)] {
            nodo(c).cabeza = cabeza;
            nodo(c).saldos.insert(wallet, MUCHO);
        }
        let primera = con(|m| m.crear_sala("primera", ANVIL, 900, billetera(7))).unwrap();
        let id = con(|m| m.crear_sala("mudada", OTRA, 100, billetera(7))).unwrap();
        esperar(pasada(OTRA));
        esperar(crate::motor::mudar(id, ANVIL, "")).unwrap();
        banco::rondas(2);
        banco::minar(OTRA);
        esperar(pasada(OTRA));
        let vieja = con(|m| (m.ver(id).unwrap().en, m.ver(id).unwrap().recorrido.tramos[0].cerrado(), m.ver(id).unwrap().recorrido.tramos[0].lugar.direccion));
        assert_eq!((vieja.0, vieja.1), (1, true));
        esperar(pasada(ANVIL));
        assert!(con(|m| m.esta_al_dia(id, ahora()) && m.esta_al_dia(primera, ahora())));
        let otra_sala = cadena::hex_dir(&dir_sala(primera));
        let hecho = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hecho.clone();
        banco::antes(move |c, metodo, p| {
            if c == ANVIL && metodo == "eth_getBalance" && p[0].as_str() == Some(otra_sala.as_str()) && !h.replace(true) {
                con(|m| m.releer(id, None)).unwrap();
            }
        });
        banco::avanzar(ANVIL, 5);
        let antes = nodo(ANVIL).pedidos.len();
        esperar(pasada(ANVIL));
        banco::sin_gancho();
        assert!(hecho.get());
        assert_eq!(saldos_pedidos(ANVIL, antes, &vieja.2), 0);
        assert_eq!(con(|m| (m.ver(id).unwrap().en, m.ver(id).unwrap().escaneado_hasta)), (0, 99));
        // Lo lee la pasada de su cadena, y la sala vuelve a quedar en el tramo vivo.
        esperar(pasada(OTRA));
        assert_eq!(con(|m| m.ver(id).unwrap().en), 1);
        banco::cerrar();
    }

    #[test]
    fn tramo_viejo_muerto_por_la_pasada() {
        // Una sala que se mudó de OTRA a ANVIL y se relee desde el principio, con OTRA caída para siempre.
        let (registro, id) = banco::con_sala(OTRA);
        esperar(pasada(OTRA));
        con(|m| {
            m.preparar_mudanza(id, Lugar { chain_id: ANVIL, direccion: [0x44; 20] }, 100, ahora()).unwrap();
            m.mudar_igual(id, ahora()).unwrap();
            m.releer(id, None).unwrap();
        });
        nodo(ANVIL).cabeza = 100;
        nodo(OTRA).caida = Some("no connection".into());
        let toques = registro.toques.get();
        for vuelta in 1..=25 {
            simulacro::adelantar(31_000.0);
            esperar(pasada(ANVIL));
            esperar(pasada(OTRA));
            let en = con(|m| m.ver(id).unwrap().en);
            // 20 pasadas fallidas y 10 minutos: recién ahí se saltea.
            assert_eq!(en, usize::from(vuelta >= 21), "vuelta {vuelta}");
            if en == 1 {
                break;
            }
        }
        let h = con(|m| m.ver(id).unwrap().historial.iter().map(|e| e.clase).collect::<Vec<_>>());
        assert_eq!(h, [Clase::Enlace, Clase::Hueco]);
        assert_eq!(registro.toques.get(), toques + 1);
        // Ya nadie necesita la cadena muerta.
        assert_eq!(con(|m| m.cadenas().into_iter().collect::<Vec<_>>()), [ANVIL]);
        esperar(pasada(ANVIL));
        assert!(con(|m| m.esta_al_dia(id, ahora())));
        // "Leer todo de nuevo" la vuelve a necesitar: su tarea arranca en el acto.
        despertar();
        assert_eq!(corriendo(), [ANVIL]);
        crate::motor::releer(id, None).unwrap();
        assert_eq!(corriendo(), [OTRA, ANVIL]);
        assert!(con(|m| m.ver(id).unwrap().historial.iter().all(|e| e.clase != Clase::Hueco)));
        banco::cerrar();
    }
}
