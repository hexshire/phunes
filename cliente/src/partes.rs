//! Los adjuntos en varias transacciones (`sala5`: ÍNDICE y PARTES) del lado de la app: si algo va en
//! varias, cuántas son y de qué largo (lo que cuestan, antes de mandarlo), y volver a pedir sus marcos
//! a la cadena para ver o escuchar lo que no está en memoria.

use phunes_nucleo::sala5::{Adjunto, Cuerpo, FORMATO_1BIT, MAX_AUDIO, MAX_IMAGEN, Recorrido, largo_de_trozo, largo_relleno, marcos_de};

use crate::adjunto::{Falla, cuerpo_de_marco, largo_de_marco};
use crate::cadena::{self, EntradaTx, R};
use crate::modelo::{Entrada, Partes, Pieza, SIN_NOMBRE, SalaLocal, mismo_indice};
use crate::motor::con;

/// Lo que va antes del trozo en el cuerpo de un índice: qué, ficha, total, marcos, hash e id.
fn cabeza_indice(adjunto: &Adjunto) -> usize {
    let ficha = match adjunto {
        Adjunto::Audio { .. } => 3,
        Adjunto::Imagen { .. } => 5,
    };
    1 + ficha + 4 + 1 + 32 + 16
}

/// ¿Ese adjunto va en varias transacciones? Una nota de voz de más de `MAX_AUDIO` bytes, o una imagen
/// que no es de 1 bit. Lo demás sale en un marco, con su formato de siempre.
pub fn va_en_partes(adjunto: &Adjunto, total: usize) -> bool {
    match adjunto {
        Adjunto::Audio { .. } => total > MAX_AUDIO,
        Adjunto::Imagen { formato, .. } => *formato != FORMATO_1BIT || total > MAX_IMAGEN,
    }
}

/// Lo que va a medir en esa sala cada marco de un adjunto de `total` bytes, uno por transacción.
/// `responde`: va como respuesta a otro mensaje (en un índice, o en el marco suelto).
pub fn largos(s: &SalaLocal, adjunto: &Adjunto, total: usize, responde: bool) -> Vec<usize> {
    if !va_en_partes(adjunto, total) {
        let cabeza = match adjunto {
            Adjunto::Audio { .. } => 3,
            Adjunto::Imagen { .. } => 5,
        };
        return vec![largo_de_marco(s, cabeza + total, responde)];
    }
    (0..marcos_de(total))
        .map(|k| match k {
            // El índice: como cualquier marco de contenido (con la llave hasta que la cadena la muestre).
            0 => largo_de_marco(s, cabeza_indice(adjunto) + largo_de_trozo(total, 0), responde),
            // Una parte: sin llave ni respuesta.
            k => 48 + largo_relleno(1 + 1 + SIN_NOMBRE.len() + 3 + 16 + 1 + largo_de_trozo(total, k)),
        })
        .collect()
}

/// ¿Lo que el nodo dio por la tx del marco `k` es ese marco del adjunto de la entrada? Como con un
/// adjunto de un solo marco (`audio::cuerpo_de_tx`): fue a la sala en el tramo de la entrada, lo mandó
/// su wallet, lleva la marca anotada y abre con la clave guardada del tramo. Además tiene que ser su
/// índice (el mismo adjunto: qué es, largo, marcos y hash) o su parte número `k`, con su id. Devuelve el trozo.
pub fn comprobar_marco(recorrido: &Recorrido, e: &Entrada, p: &Partes, k: usize, x: &Pieza, tx: &EntradaTx) -> Result<Vec<u8>, Falla> {
    let (Some(wallet), Some(marca), Some(bloque)) = (e.wallet, x.marca.as_deref(), x.bloque) else { return Err(Falla::Entrada) };
    match (k, cuerpo_de_marco(recorrido, e.tramo, &wallet, marca, bloque, tx)?) {
        (0, Cuerpo::Indice(i)) if hex::encode(i.id) == p.id && mismo_indice(e, &i) => Ok(i.trozo),
        (k, Cuerpo::Parte(parte)) if k > 0 && hex::encode(parte.id) == p.id && usize::from(parte.numero) == k => Ok(parte.trozo),
        _ => Err(Falla::Contenido),
    }
}

/// Pide a la cadena cada marco de un adjunto en varias transacciones (al nodo de la cadena de su
/// tramo), comprueba cada uno (`comprobar_marco`) y lo rearma: tiene que dar el largo y el hash de la
/// entrada. `sin` = el error si no hay a quién pedirlo, falta algo o no es él.
pub async fn traer(sala: u64, e: &Entrada, sin: &'static str) -> R<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let p = e.partes.clone().filter(|p| !p.rota && p.completas()).ok_or(sin)?;
    let total = e.audio.map(|v| v.bytes).or(e.imagen.map(|f| f.bytes)).ok_or(sin)? as usize;
    let l = con(|m| {
        let s = m.ver(sala)?;
        let tramo = s.recorrido.tramos.get(s.recorrido.tramo_n(e.tramo)?)?;
        m.lector(tramo.lugar.chain_id)
    })
    .ok_or(sin)?;
    let mut datos = Vec::with_capacity(total);
    for (k, x) in p.piezas.iter().enumerate() {
        let tx = cadena::entrada_de_tx(&l, x.tx.as_deref().ok_or(sin)?, x.bloque).await?;
        let trozo = con(|m| m.ver(sala).and_then(|s| comprobar_marco(&s.recorrido, e, &p, k, x, &tx).ok())).ok_or(sin)?;
        if datos.len() + trozo.len() > total {
            return Err(sin.into());
        }
        datos.extend_from_slice(&trozo);
    }
    if datos.len() != total || hex::encode(Sha256::digest(&datos)) != p.hash {
        return Err(sin.into());
    }
    Ok(datos)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL, MUCHO, Otro, billetera, cadena as nodo, llega};
    use crate::envio::{Reenvio, reintentar};
    use crate::modelo::{Carga, Clase, De, Despacho, Envio, Estado, Modelo, ahora, leer_invitacion};
    use crate::motor;
    use crate::banco::simulacro::esperar;
    use crate::vigia::pasada;
    use phunes_nucleo::sala5::{CODEC_OPUS, FORMATO_JPEG, LARGO_ID, Parte, TROZO};

    const NOTA: Adjunto = Adjunto::Audio { codec: CODEC_OPUS, ds: 1200 };

    /// Bytes que se repiten igual en cada corrida.
    fn adjunto(largo: usize, semilla: u64) -> Vec<u8> {
        let mut estado = semilla | 1;
        (0..largo)
            .map(|_| {
                estado ^= estado << 13;
                estado ^= estado >> 7;
                estado ^= estado << 17;
                (estado >> 24) as u8
            })
            .collect()
    }

    /// Los marcos ya sellados de un adjunto en varias transacciones de `otro` (sin mandar).
    fn sellar(otro: &mut Otro, que: Adjunto, datos: &[u8]) -> (Vec<Envio>, Vec<Despacho>) {
        otro.lee();
        let envios = otro.m.preparar_largo(otro.id, que, datos, None).unwrap();
        let despachos = envios.iter().map(|e| otro.m.sellar_envio(e, Some(datos), ahora()).unwrap()).collect();
        (envios, despachos)
    }

    fn ultima(id: u64, clase: Clase) -> Option<Entrada> {
        con(|m| m.ver(id).unwrap().historial.iter().rfind(|e| e.clase == clase).cloned())
    }

    fn mandados() -> usize {
        nodo(ANVIL).pedidos.iter().filter(|p| p.0 == "eth_sendRawTransaction").count()
    }

    #[test]
    fn de_otro_en_cualquier_orden() {
        let (registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let datos = adjunto(2 * TROZO + 777, 1);
        let (_, d) = sellar(&mut ana, NOTA, &datos);
        assert_eq!(d.len(), 3);
        // Las partes primero, de atrás para adelante: todavía no hay nada en el chat.
        let h2 = llega(ANVIL, &d[2]);
        let h1 = llega(ANVIL, &d[1]);
        esperar(pasada(ANVIL));
        assert!(ultima(id, Clase::Audio).is_none() && registro.nuevos.borrow().is_empty());
        // Llega el índice: la entrada, entera, con lo que la esperaba; se avisa una vez y queda para escuchar.
        let h0 = llega(ANVIL, &d[0]);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        let p = e.partes.clone().unwrap();
        assert_eq!((e.tx.as_deref(), e.de, e.estado, e.progreso(), p.rota), (Some(h0.as_str()), De::Otro, Estado::Recibido, None, false));
        assert_eq!(p.piezas.iter().map(|x| x.tx.clone().unwrap()).collect::<Vec<_>>(), [h0.clone(), h1, h2]);
        assert_eq!(e.audio.map(|v| (v.codec, v.ds, v.bytes as usize)), Some((CODEC_OPUS, 1200, datos.len())));
        assert_eq!(registro.nuevos.borrow().len(), 1);
        let leidas = registro.audios.borrow().clone();
        assert_eq!((leidas.len(), leidas[0].1[0].tx.as_str(), &leidas[0].1[0].bytes), (1, h0.as_str(), &datos));
        // (Entera y sin romper: la pantalla ya la puede escuchar.)
        assert!(e.adjunto().is_some() && e.progreso().is_none());

        // Otra: el índice primero y después las partes. Mientras tanto, "1/3" y "2/3", sin poder escucharla.
        let otra = adjunto(2 * TROZO + 5, 2);
        let (_, d) = sellar(&mut ana, NOTA, &otra);
        llega(ANVIL, &d[0]);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!(e.progreso(), Some((1, 3)));
        assert_eq!(registro.nuevos.borrow().len(), 2);
        llega(ANVIL, &d[2]);
        esperar(pasada(ANVIL));
        assert_eq!(ultima(id, Clase::Audio).unwrap().progreso(), Some((2, 3)));
        llega(ANVIL, &d[1]);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!((e.progreso(), registro.nuevos.borrow().len()), (None, 2));
        assert_eq!(registro.audios.borrow().last().unwrap().1[0].bytes, otra);

        // Sin memoria (se abrió la app de nuevo): se vuelve a pedir cada marco y se comprueba. Lo mismo.
        let antes = nodo(ANVIL).pedidos.len();
        assert_eq!(esperar(traer(id, &e, "no")), Ok(otra.clone()));
        assert_eq!(nodo(ANVIL).pedidos[antes..].iter().filter(|p| p.0 == "eth_getTransactionByHash").count(), 3);
        // Un nodo que miente en una parte (otra parte de ana, de otro adjunto, bajo ese hash): no es ella
        // (no son los datos que firmó).
        let parte_ajena = d[1].datos.clone();
        let i2 = nodo(ANVIL).txs.iter().position(|t| Some(&t.hash) == e.partes.as_ref().unwrap().piezas[2].tx.as_ref()).unwrap();
        let propia = std::mem::replace(&mut nodo(ANVIL).txs[i2].datos, parte_ajena);
        assert_eq!(esperar(traer(id, &e, "no")), Err(crate::cadena::FALSA.to_string()));
        nodo(ANVIL).txs[i2].datos = propia;
        // A una entrada a la que le falta un marco no se le pide nada.
        let mut incompleta = e.clone();
        incompleta.partes.as_mut().unwrap().piezas[1].tx = None;
        assert_eq!(esperar(traer(id, &incompleta, "no")), Err("no".to_string()));
        banco::cerrar();
    }

    #[test]
    fn otra_wallet_y_bytes_cambiados() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        let mut ceci = Otro { m: Modelo::default(), id: 0 };
        ceci.id = ceci.m.agregar("sala", leer_invitacion(&ana.invitacion()).unwrap(), billetera(3)).unwrap();
        nodo(ANVIL).saldos.insert(billetera(3).0.direccion, MUCHO);
        esperar(pasada(ANVIL));
        let datos = adjunto(TROZO + 100, 3);
        let (_, d) = sellar(&mut ana, NOTA, &datos);
        llega(ANVIL, &d[0]);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        let id_adjunto: [u8; LARGO_ID] = hex::decode(&e.partes.as_ref().unwrap().id).unwrap().try_into().unwrap();
        // Una parte de ceci con el mismo id y el mismo número: es de otro adjunto (el de ceci), no cuenta acá.
        ceci.lee();
        let falsa = Parte { id: id_adjunto, numero: 1, trozo: vec![0x55; 100] };
        let s = ceci.m.ver(ceci.id).unwrap();
        let sellado = s.recorrido.sellar(&phunes_nucleo::Wallet::desde_clave(&s.mi_clave).unwrap(), "", &Cuerpo::Parte(falsa), false, None).unwrap();
        let de_ceci = Despacho { chain_id: ANVIL, para: sellado.para.direccion, datos: sellado.datos, de: billetera(3).0.direccion, clave: s.mi_clave.clone() };
        llega(ANVIL, &de_ceci);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!((e.progreso(), e.partes.as_ref().unwrap().rota), (Some((1, 2)), false));
        // La de ana completa la suya.
        llega(ANVIL, &d[1]);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!((e.progreso(), e.partes.as_ref().unwrap().rota), (None, false));
        // La misma parte de ana otra vez (se reenvió), con los mismos bytes: nada cambia.
        let mismo = ana.m.sellar_envio(&Envio { id: ana.id, local: ana.m.ver(ana.id).unwrap().historial.last().unwrap().local.unwrap(), carga: Carga::Trozo(1) }, Some(&datos), ahora()).unwrap();
        llega(ANVIL, &mismo);
        esperar(pasada(ANVIL));
        assert!(!ultima(id, Clase::Audio).unwrap().partes.unwrap().rota);
        // Con otros bytes (otro adjunto con el mismo id, de la misma wallet): rota, y no se puede escuchar.
        let mut otros = datos.clone();
        otros[TROZO + 5] ^= 1;
        let cambiada = Parte::de(&otros, id_adjunto, 1).unwrap();
        let s = ana.m.ver(ana.id).unwrap();
        let sellado = s.recorrido.sellar(&phunes_nucleo::Wallet::desde_clave(&s.mi_clave).unwrap(), "", &Cuerpo::Parte(cambiada), false, None).unwrap();
        llega(ANVIL, &Despacho { chain_id: ANVIL, para: sellado.para.direccion, datos: sellado.datos, de: billetera(9).0.direccion, clave: s.mi_clave.clone() });
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert!(e.partes.as_ref().unwrap().rota);
        // (Rota: la pantalla no la deja escuchar.)
        assert_eq!(e.progreso(), None);
        banco::cerrar();
    }

    #[test]
    fn propia_con_una_parte_que_no_sale() {
        let (registro, id, _ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let datos = adjunto(3 * TROZO + 10, 4);
        let local = motor::enviar_largo(id, NOTA, datos.clone()).unwrap();
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!((e.estado, e.local, e.partes.as_ref().unwrap().piezas.len(), crate::envio::en_cola()), (Estado::Enviando, Some(local), 4, 4));
        // El nodo rechaza el tercer marco que le llega.
        let cuenta = std::rc::Rc::new(std::cell::Cell::new(0));
        let c = cuenta.clone();
        banco::antes(move |cadena, metodo, _| {
            if metodo == "eth_sendRawTransaction" {
                c.set(c.get() + 1);
                if c.get() == 3 {
                    nodo(cadena).fallas.insert(metodo.into(), "nonce too low".into());
                } else {
                    nodo(cadena).fallas.remove(metodo);
                }
            }
        });
        banco::hasta(|| crate::envio::en_cola() == 0 && crate::envio::ocupadas() == 0);
        banco::sin_gancho();
        nodo(ANVIL).fallas.clear();
        // Salieron seguidos, sin esperar recibos: 3 de 4 en el nodo; la entrada dice el error del que falló.
        assert_eq!((mandados(), nodo(ANVIL).txs.len()), (4, 3));
        let e = ultima(id, Clase::Audio).unwrap();
        let estados: Vec<Option<Estado>> = e.partes.as_ref().unwrap().piezas.iter().map(|x| x.estado).collect();
        assert_eq!(estados, [Some(Estado::Enviado), Some(Estado::Enviado), Some(Estado::Fallo), Some(Estado::Enviado)]);
        assert_eq!((e.estado, e.error.as_deref()), (Estado::Fallo, Some("nonce too low")));
        assert!(registro.avisos.borrow().iter().any(|a| a.0 == "not sent: nonce too low"));
        // El adjunto ya se escucha por la tx de su índice.
        assert_eq!(registro.audios.borrow().last().map(|a| (a.1[0].tx.clone(), a.1[0].bytes.clone())), Some((e.tx.clone().unwrap(), datos.clone())));
        // Se minan y se leen los tres: confirmados; la entrada sigue en falla (y con su local, para reenviar).
        banco::minar(ANVIL);
        banco::rondas(3);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        let estados: Vec<Option<Estado>> = e.partes.as_ref().unwrap().piezas.iter().map(|x| x.estado).collect();
        assert_eq!(estados, [Some(Estado::Confirmado), Some(Estado::Confirmado), Some(Estado::Fallo), Some(Estado::Confirmado)]);
        assert_eq!((e.estado, e.local, motor::audio_pendiente(local).is_some()), (Estado::Fallo, Some(local), true));
        // Reenviar manda solo lo que falta: el nodo no conoce esa tx (nunca la tomó), y sale de nuevo.
        assert_eq!(esperar(reintentar(id, local)), Reenvio::EnCola);
        banco::hasta(|| crate::envio::en_cola() == 0 && crate::envio::ocupadas() == 0);
        assert_eq!((mandados(), nodo(ANVIL).txs.len()), (5, 4));
        let ultima_tx = nodo(ANVIL).txs.last().unwrap().clone();
        banco::minar(ANVIL);
        banco::rondas(3);
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        assert_eq!((e.estado, e.local, motor::audio_pendiente(local)), (Estado::Confirmado, None, None));
        assert_eq!(e.partes.as_ref().unwrap().piezas[2].tx.as_deref(), Some(ultima_tx.hash.as_str()));
        // Reenviar algo confirmado no hace nada.
        assert_eq!(esperar(reintentar(id, local)), Reenvio::Nada);
        // Quien la lee la junta entera, aunque el marco 2 haya llegado último y en otro bloque.
        let mut bea = Otro { m: Modelo::default(), id: 0 };
        bea.id = bea.m.agregar("sala", con(|m| m.ver(id).unwrap().recorrido.clone()), billetera(5)).unwrap();
        let paso = bea.lee();
        assert_eq!(paso.audios.iter().map(|a| a.bytes.clone()).collect::<Vec<_>>(), std::slice::from_ref(&datos));
        banco::cerrar();
    }

    #[test]
    fn lo_que_cuesta_es_lo_que_sale() {
        let (_registro, ajena, _ana) = banco::con_sala_de_otro(ANVIL);
        let propia = con(|m| m.crear_sala("mia", ANVIL, 100, billetera(7))).unwrap();
        nodo(ANVIL).saldos.insert(billetera(7).0.direccion, MUCHO);
        esperar(pasada(ANVIL));
        let imagen = Adjunto::Imagen { formato: FORMATO_JPEG, ancho: 1024, alto: 768 };
        for id in [ajena, propia] {
            for (que, largo) in [(NOTA, MAX_AUDIO + 1), (NOTA, TROZO + 1), (NOTA, 3 * TROZO), (imagen, 5_000), (imagen, 2 * TROZO + 3)] {
                let datos = adjunto(largo, largo as u64);
                for responde in [false, true] {
                    let a = responde.then(|| banco::confirmar_texto(id, "a esto"));
                    let estimado = con(|m| largos(m.ver(id).unwrap(), &que, largo, responde));
                    let sellados: Vec<usize> = con(|m| {
                        let envios = m.preparar_largo(id, que, &datos, a.as_deref()).unwrap();
                        envios.iter().map(|e| m.sellar_envio(e, Some(&datos), ahora()).unwrap().datos.len()).collect()
                    });
                    assert_eq!(estimado, sellados, "sala {id}, {que:?} de {largo}, respuesta {responde}");
                }
            }
        }
        // Lo que entra en un marco con su formato de siempre: uno, como antes.
        assert!(!va_en_partes(&NOTA, MAX_AUDIO) && va_en_partes(&NOTA, MAX_AUDIO + 1));
        assert!(!va_en_partes(&Adjunto::Imagen { formato: FORMATO_1BIT, ancho: 512, alto: 512 }, 30_000) && va_en_partes(&imagen, 10));
        assert_eq!(con(|m| largos(m.ver(ajena).unwrap(), &NOTA, 1000, false)).len(), 1);
        banco::cerrar();
    }

    /// El historial guarda la ficha y dónde está cada marco, nunca los bytes; y se lee igual.
    #[test]
    fn se_guarda_sin_los_bytes() {
        let (_registro, id, mut ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let datos = adjunto(TROZO + 50, 9);
        let (_, d) = sellar(&mut ana, NOTA, &datos);
        for x in &d {
            llega(ANVIL, x);
        }
        esperar(pasada(ANVIL));
        let e = ultima(id, Clase::Audio).unwrap();
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"z\":{") && json.len() < 1_000, "{json}");
        let vuelta: Entrada = serde_json::from_str(&json).unwrap();
        assert_eq!((vuelta.partes, vuelta.audio, vuelta.tx), (e.partes.clone(), e.audio, e.tx.clone()));
        // Una entrada sin partes (de antes) se sigue leyendo igual, sin el campo.
        let vieja: Entrada = serde_json::from_str(r#"{"d":"Otro","h":1,"e":"Recibido","c":"Audio"}"#).unwrap();
        assert!(vieja.partes.is_none() && vieja.progreso().is_none());
        banco::cerrar();
    }
}
