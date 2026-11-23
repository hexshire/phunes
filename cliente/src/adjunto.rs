//! Las notas de voz y las imágenes del lado del motor (§8): lo que mide su marco, los bytes de lo propio
//! que todavía no se confirmó (solo en memoria, por su `local`) y volver a pedir a la cadena el adjunto
//! de una entrada, comprobando que sea el suyo. Grabar, escuchar, elegir y mostrar es de la pantalla
//! (`app/`).

use std::cell::RefCell;
use std::collections::HashMap;

use phunes_nucleo::sala5::{Cuerpo, Hecho, LARGO_RESPUESTA, Recorrido, largo_relleno};

use crate::cadena::{self, EntradaTx, R};
use crate::modelo::{Entrada, SalaLocal};
use crate::motor::con;

/// El error de una nota de voz que no se pudo volver a pedir (o que no es la de la entrada).
pub const SIN_AUDIO: &str = "can't fetch audio";
/// Lo mismo con una imagen.
pub const SIN_IMAGEN: &str = "can't fetch image";

/// "0:07": la duración de una nota para mostrar.
pub fn duracion(ds: u16) -> String {
    let s = (u32::from(ds) + 5) / 10;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Lo que va a medir el marco de una nota de `bytes` bytes en esa sala (para estimar lo que cuesta).
/// `responde`: va como respuesta a otro mensaje.
pub fn largo_de_nota(s: &SalaLocal, bytes: usize, responde: bool) -> usize {
    largo_de_marco(s, 3 + bytes, responde)
}

/// Lo que va a medir en esa sala un marco v5 con un cuerpo de `cuerpo` bytes (y, si `responde`, con
/// la referencia al mensaje al que responde).
pub fn largo_de_marco(s: &SalaLocal, cuerpo: usize, responde: bool) -> usize {
    // S4: la llave va en el marco hasta que la cadena la muestre en este tramo.
    let con_llave = !s.recorrido.soy_admin() && s.vivo().is_some_and(|t| s.anunciada != Some(t.n));
    let claro = 1 + if con_llave { 32 } else { 0 } + if responde { LARGO_RESPUESTA } else { 0 } + 1 + crate::modelo::SIN_NOMBRE.len() + 3 + cuerpo;
    48 + largo_relleno(claro)
}

/// Por qué lo que dio el nodo no es la nota de voz (o la imagen) de una entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falla {
    /// A la entrada le falta algo (nota o imagen, wallet, marca, bloque) o su tramo no está.
    Entrada,
    /// La tx no fue a la dirección de la sala en ese tramo.
    Destino,
    /// No la mandó la wallet de la entrada.
    Remitente,
    /// No es el marco de la entrada.
    Marca,
    /// No abre con la clave del tramo, o no es lo que dice la entrada (otro códec, otra duración, otro
    /// formato, otras medidas, otro largo).
    Contenido,
}

/// §8.4 pasos 2 y 3: ¿lo que el nodo dio por esa tx (`a`, `de`, `datos`) es la nota de voz de la
/// entrada? Devuelve sus bytes. Un nodo que miente no puede poner otro audio: el marco tiene que
/// abrir con la clave guardada del tramo, para esa wallet y con esa marca.
pub fn comprobar_nota(recorrido: &Recorrido, e: &Entrada, tx: &EntradaTx) -> Result<Vec<u8>, Falla> {
    let nota = e.audio.ok_or(Falla::Entrada)?;
    match cuerpo_de_tx(recorrido, e, tx)? {
        Cuerpo::Audio { codec, ds, bytes } if (codec, ds, bytes.len()) == (nota.codec, nota.ds, nota.bytes as usize) => Ok(bytes),
        _ => Err(Falla::Contenido),
    }
}

/// Lo mismo para cualquier adjunto (nota de voz o imagen): el contenido del marco de la entrada, si lo
/// que dio el nodo fue a la sala en su tramo, lo mandó su wallet, lleva su marca y abre con la clave
/// guardada del tramo. Falta comparar ese contenido con lo que la entrada dice que es.
pub fn cuerpo_de_tx(recorrido: &Recorrido, e: &Entrada, tx: &EntradaTx) -> Result<Cuerpo, Falla> {
    let (Some(wallet), Some(marca), Some(bloque)) = (e.wallet, e.marca.as_deref(), e.bloque) else {
        return Err(Falla::Entrada);
    };
    cuerpo_de_marco(recorrido, e.tramo, &wallet, marca, bloque, tx)
}

/// `cuerpo_de_tx` de un marco cualquiera (también el de una parte de un adjunto en varias
/// transacciones): del tramo `n`, mandado por `wallet`, con esa marca, en ese bloque.
pub fn cuerpo_de_marco(recorrido: &Recorrido, n: u32, wallet: &[u8; 20], marca: &str, bloque: u64, (a, de, datos): &EntradaTx) -> Result<Cuerpo, Falla> {
    let t = recorrido.tramo_n(n).ok_or(Falla::Entrada)?;
    let tramo = recorrido.tramos.get(t).ok_or(Falla::Entrada)?;
    if *a != Some(tramo.lugar.direccion) {
        return Err(Falla::Destino);
    }
    if de != wallet {
        return Err(Falla::Remitente);
    }
    if datos.len() < 8 || !hex::encode(&datos[..8]).eq_ignore_ascii_case(marca) {
        return Err(Falla::Marca);
    }
    // El índice 0 vale: la entrada ya se aceptó, así que su tx estaba antes del fin del tramo.
    match recorrido.leer(t, de, datos, (bloque, 0)) {
        Hecho::Mensaje { cuerpo, .. } => Ok(cuerpo),
        Hecho::Nada => Err(Falla::Contenido),
    }
}

/// Pide la tx de una entrada al nodo de la cadena de su tramo y saca su adjunto con `comprobar` (el de
/// las notas de voz o el de las imágenes). `sin` = el error si no hay a quién pedirla o no es ella.
pub async fn traer<T>(sala: u64, e: &Entrada, sin: &'static str, comprobar: fn(&Recorrido, &Entrada, &EntradaTx) -> Result<T, Falla>) -> R<T> {
    let hash = e.tx.as_deref().ok_or(sin)?;
    let l = con(|m| {
        let s = m.ver(sala)?;
        let tramo = s.recorrido.tramos.get(s.recorrido.tramo_n(e.tramo)?)?;
        m.lector(tramo.lugar.chain_id)
    })
    .ok_or(sin)?;
    let tx = cadena::entrada_de_tx(&l, hash, e.bloque).await?;
    con(|m| m.ver(sala).and_then(|s| comprobar(&s.recorrido, e, &tx).ok())).ok_or_else(|| sin.to_string())
}

/// §8.4 paso 2: pide la tx de la nota al nodo de la cadena de su tramo y comprueba que sea ella.
pub async fn traer_nota(sala: u64, e: &Entrada) -> R<Vec<u8>> {
    // En varias transacciones: cada marco, comprobado, y el adjunto entero con su hash.
    if e.partes.is_some() {
        return crate::partes::traer(sala, e, SIN_AUDIO).await;
    }
    traer(sala, e, SIN_AUDIO, comprobar_nota).await
}

/// Pide la tx de la imagen al nodo de la cadena de su tramo y comprueba que sea ella. Devuelve sus
/// datos como viajaron (comprimidos).
pub async fn traer_imagen(sala: u64, e: &Entrada) -> R<Vec<u8>> {
    // En varias transacciones: cada marco, comprobado, y la imagen entera con su hash.
    if e.partes.is_some() {
        return crate::partes::traer(sala, e, SIN_IMAGEN).await;
    }
    traer(sala, e, SIN_IMAGEN, crate::imagen::comprobar).await
}

// ───────────── lo propio sin confirmar (§8.2) ─────────────

thread_local! {
    /// `local` → los bytes de una nota de voz propia que todavía no se confirmó.
    static AUDIOS: RefCell<HashMap<u64, Vec<u8>>> = RefCell::new(HashMap::new());
    /// `local` → los datos (comprimidos) de una imagen propia que todavía no se confirmó.
    static IMAGENES: RefCell<HashMap<u64, Vec<u8>>> = RefCell::new(HashMap::new());
}

/// Guarda los bytes de una nota propia hasta que la lectura la confirme (para escucharla o reenviarla).
pub fn guardar_audio(local: u64, bytes: Vec<u8>) {
    AUDIOS.with(|p| p.borrow_mut().insert(local, bytes));
}

pub fn soltar_audio(local: u64) {
    AUDIOS.with(|p| p.borrow_mut().remove(&local));
}

/// Los bytes de una nota de voz propia que todavía no se confirmó. Solo viven en memoria: al cerrar
/// la app se van.
pub fn audio_pendiente(local: u64) -> Option<Vec<u8>> {
    AUDIOS.with(|p| p.borrow().get(&local).cloned())
}

/// Guarda los datos de una imagen propia hasta que la lectura la confirme (para verla o reenviarla).
pub fn guardar_imagen(local: u64, datos: Vec<u8>) {
    IMAGENES.with(|p| p.borrow_mut().insert(local, datos));
}

pub fn soltar_imagen(local: u64) {
    IMAGENES.with(|p| p.borrow_mut().remove(&local));
}

/// Los datos de una imagen propia que todavía no se confirmó. Solo viven en memoria: al cerrar
/// la app se van.
pub fn imagen_pendiente(local: u64) -> Option<Vec<u8>> {
    IMAGENES.with(|p| p.borrow().get(&local).cloned())
}

#[cfg(any(test, feature = "banco"))]
pub(crate) fn reiniciar() {
    AUDIOS.with(|p| p.borrow_mut().clear());
    IMAGENES.with(|p| p.borrow_mut().clear());
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL, MUCHO, Otro, billetera, cadena as nodo, esperar};
    use crate::modelo::{Carga, Clase, NotaVoz, ahora};
    use crate::vigia::pasada;
    use phunes_nucleo::sala5::MAX_AUDIO;

    /// La última nota de voz del historial de esa sala.
    fn nota_de(id: u64) -> Entrada {
        con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.clase == Clase::Audio).cloned()).unwrap()
    }
    /// Lo que un nodo honesto da por esa tx.
    fn del_nodo(hash: &str) -> EntradaTx {
        let c = nodo(ANVIL);
        let t = c.txs.iter().find(|t| t.hash == hash).unwrap();
        (Some(t.para), t.de, t.datos.clone())
    }
    fn marca_de(hash: &str) -> String {
        hex::encode(&del_nodo(hash).2[..8])
    }
    fn metodos(desde: usize) -> Vec<String> {
        nodo(ANVIL).pedidos[desde..].iter().map(|p| p.0.clone()).collect()
    }
    #[test]
    fn largo_del_marco() {
        // Lo que se estima es lo que después sale: quien todavía no anunció su llave y quien creó la sala
        // (no la anuncia).
        let (_registro, ajena, _ana) = banco::con_sala_de_otro(ANVIL);
        let propia = con(|m| m.crear_sala("mia", ANVIL, 100, billetera(7))).unwrap();
        nodo(ANVIL).saldos.insert(billetera(7).0.direccion, MUCHO);
        esperar(pasada(ANVIL));
        for id in [ajena, propia] {
            for largo in [1, 24, 25, 700, 2_000, 2_100, 54_000, MAX_AUDIO] {
                let nota = vec![7; largo];
                let estimado = con(|m| largo_de_nota(m.ver(id).unwrap(), largo, false));
                let sellado = con(|m| {
                    let envio = m.preparar_envio(id, Carga::Audio { codec: 1, ds: 10 }, Some(&nota)).unwrap();
                    m.sellar_envio(&envio, Some(&nota), ahora()).unwrap().datos.len()
                });
                assert_eq!(estimado, sellado, "sala {id}, nota de {largo}");
            }
        }
        // Con la llave, una nota de hasta 24 bytes entra en 112 (el nombre no viaja: solo su byte de largo).
        assert_eq!(con(|m| (largo_de_nota(m.ver(ajena).unwrap(), 24, false), largo_de_nota(m.ver(ajena).unwrap(), 25, false))), (112, 176));
        // Con la llave ya anunciada el marco puede ser más corto.
        let antes = con(|m| largo_de_nota(m.ver(ajena).unwrap(), 25, false));
        con(|m| m.sala(ajena).unwrap().anunciada = Some(0));
        assert_eq!((antes, con(|m| largo_de_nota(m.ver(ajena).unwrap(), 25, false))), (176, 112));
        // Como respuesta a otro mensaje: 16 bytes más de claro, y lo estimado sigue siendo lo que sale.
        for id in [ajena, propia] {
            let original = banco::confirmar_texto(id, "a esto");
            for largo in [1, 8, 9, 24, 25, 700, 2_000, 2_100, 54_000, MAX_AUDIO] {
                let nota = vec![7; largo];
                let estimado = con(|m| largo_de_nota(m.ver(id).unwrap(), largo, true));
                let sellado = con(|m| {
                    let envio = m.preparar_respuesta(id, Carga::Audio { codec: 1, ds: 10 }, Some(&nota), Some(&original)).unwrap();
                    m.sellar_envio(&envio, Some(&nota), ahora()).unwrap().datos.len()
                });
                assert_eq!(estimado, sellado, "sala {id}, nota de {largo} que responde");
                assert!(estimado >= con(|m| largo_de_nota(m.ver(id).unwrap(), largo, false)));
            }
        }
        banco::cerrar();
    }
    #[test]
    fn comprobar_la_nota() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let nota = vec![0xab; 700];
        let tx = ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&nota));
        esperar(pasada(ANVIL));
        let e = nota_de(id);
        assert_eq!((e.tx.as_deref(), e.audio, e.marca.clone()), (Some(tx.as_str()), Some(NotaVoz { codec: 1, ds: 30, bytes: 700 }), Some(marca_de(&tx))));
        let probar = |e: &Entrada, tx: &EntradaTx| con(|m| comprobar_nota(&m.ver(id).unwrap().recorrido, e, tx));
        let bien = del_nodo(&tx);
        assert_eq!(probar(&e, &bien), Ok(nota.clone()));
        // La marca guardada en mayúsculas también vale.
        assert_eq!(probar(&Entrada { marca: e.marca.as_ref().map(|m| m.to_uppercase()), ..e.clone() }, &bien), Ok(nota.clone()));

        // Otra dirección de destino (o ninguna: una tx que crea un contrato).
        assert_eq!(probar(&e, &(Some([9; 20]), bien.1, bien.2.clone())), Err(Falla::Destino));
        assert_eq!(probar(&e, &(None, bien.1, bien.2.clone())), Err(Falla::Destino));
        // Otra wallet. Con el marco de ana no abriría igual…
        assert_eq!(probar(&e, &(bien.0, [9; 20], bien.2.clone())), Err(Falla::Remitente));
        // …así que también con un marco que sí abre: la misma nota mandada por ceci, bajo su marca.
        let mut ceci = Otro { m: crate::modelo::Modelo::default(), id: 0 };
        ceci.id = ceci.m.agregar("sala", crate::modelo::leer_invitacion(&ana.invitacion()).unwrap(), billetera(3)).unwrap();
        let de_ceci = ceci.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&nota));
        let con_su_marca = Entrada { marca: Some(marca_de(&de_ceci)), bloque: Some(102), ..e.clone() };
        assert_eq!(probar(&con_su_marca, &del_nodo(&de_ceci)), Err(Falla::Remitente));
        assert_eq!(probar(&Entrada { wallet: Some(billetera(3).0.direccion), ..con_su_marca.clone() }, &del_nodo(&de_ceci)), Ok(nota.clone()));
        // Otra marca: la entrada dice otra, o el nodo da otra nota de la misma persona.
        assert_eq!(probar(&Entrada { marca: Some("00".repeat(8)), ..e.clone() }, &bien), Err(Falla::Marca));
        let otra = ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&nota));
        assert_eq!(probar(&e, &del_nodo(&otra)), Err(Falla::Marca));
        assert_eq!(probar(&e, &(bien.0, bien.1, bien.2[..7].to_vec())), Err(Falla::Marca));
        assert_eq!(probar(&e, &(bien.0, bien.1, vec![])), Err(Falla::Marca));
        // Otro códec, otra duración u otro largo que los de la entrada.
        for audio in [NotaVoz { codec: 2, ds: 30, bytes: 700 }, NotaVoz { codec: 1, ds: 31, bytes: 700 }, NotaVoz { codec: 1, ds: 30, bytes: 701 }] {
            assert_eq!(probar(&Entrada { audio: Some(audio), ..e.clone() }, &bien), Err(Falla::Contenido));
        }
        // Un marco de texto bajo la misma marca.
        let texto = ana.dice("hola");
        assert_eq!(probar(&Entrada { marca: Some(marca_de(&texto)), ..e.clone() }, &del_nodo(&texto)), Err(Falla::Contenido));
        // Un byte cambiado después de la marca, o el marco cortado.
        let mut tocado = bien.clone();
        tocado.2[100] ^= 1;
        assert_eq!(probar(&e, &tocado), Err(Falla::Contenido));
        assert_eq!(probar(&e, &(bien.0, bien.1, bien.2[..200].to_vec())), Err(Falla::Contenido));
        // Un bloque de antes del tramo.
        assert_eq!(probar(&Entrada { bloque: Some(50), ..e.clone() }, &bien), Err(Falla::Contenido));
        // A la entrada le falta algo, o su tramo no está.
        for incompleta in [
            Entrada { audio: None, ..e.clone() },
            Entrada { wallet: None, ..e.clone() },
            Entrada { marca: None, ..e.clone() },
            Entrada { bloque: None, ..e.clone() },
            Entrada { tramo: 7, ..e.clone() },
        ] {
            assert_eq!(probar(&incompleta, &bien), Err(Falla::Entrada));
        }
        banco::cerrar();
    }
    #[test]
    fn nota_del_nodo() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let nota = vec![0xab; 700];
        ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&nota));
        esperar(pasada(ANVIL));
        let e = nota_de(id);
        // Por su hash: un pedido.
        let antes = nodo(ANVIL).pedidos.len();
        assert_eq!(esperar(traer_nota(id, &e)), Ok(nota.clone()));
        assert_eq!(metodos(antes), ["eth_getTransactionByHash"]);
        // Si el nodo no la da así, de su bloque.
        nodo(ANVIL).fallas.insert("eth_getTransactionByHash".into(), "not supported".into());
        let antes = nodo(ANVIL).pedidos.len();
        assert_eq!(esperar(traer_nota(id, &e)), Ok(nota.clone()));
        assert_eq!(metodos(antes), ["eth_getTransactionByHash", "eth_getBlockByNumber"]);
        nodo(ANVIL).fallas.clear();
        // Un nodo que da otra nota (de la misma persona, a la misma sala) bajo ese hash: la firma de la tx
        // es de los datos de verdad.
        let otra = ana.manda(Carga::Audio { codec: 1, ds: 30 }, Some(&[0xcd; 700]));
        let ajeno = del_nodo(&otra).2;
        let propio = std::mem::replace(&mut nodo(ANVIL).txs[0].datos, ajeno);
        assert_eq!(esperar(traer_nota(id, &e)), Err(cadena::FALSA.to_string()));
        nodo(ANVIL).txs[0].datos = propio;
        // …o la tx de verdad, con otro remitente.
        let h = nodo(ANVIL).txs[0].hash.clone();
        nodo(ANVIL).falsos.insert(h, [0x42; 20]);
        assert_eq!(esperar(traer_nota(id, &e)), Err(cadena::FALSA.to_string()));
        nodo(ANVIL).falsos.clear();
        assert!(esperar(traer_nota(id, &e)).is_ok());
        // El nodo no contesta; la entrada no tiene tx; la sala ya no está.
        nodo(ANVIL).caida = Some("timeout".into());
        assert_eq!(esperar(traer_nota(id, &e)), Err("timeout".to_string()));
        nodo(ANVIL).caida = None;
        assert_eq!(esperar(traer_nota(id, &Entrada { tx: None, ..e.clone() })), Err(SIN_AUDIO.to_string()));
        assert_eq!(esperar(traer_nota(99, &e)), Err(SIN_AUDIO.to_string()));
        banco::cerrar();
    }
}
