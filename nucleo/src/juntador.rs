//! Juntar los adjuntos en varias transacciones (`sala5`, ÍNDICE y PARTES): lo que llega se guarda en
//! memoria por `Llave` (tramo, wallet que lo manda e id) hasta que están todos los trozos; ahí el
//! adjunto se rearma y se comprueba su largo y su hash.
//!
//! - Una parte cuenta solo para el índice de la misma `Llave`: la de otra wallet o de otro tramo con el
//!   mismo id es de otro adjunto (el id no significa nada entre wallets).
//! - Las partes que llegan antes que su índice quedan sueltas (con lo que el que llama les asoció,
//!   `T`) y se suman cuando llega.
//! - Todo tiene tope antes de guardar nada: el índice dice el largo (a lo sumo `MAX_ADJUNTO`) y cada
//!   trozo tiene que tener exactamente el largo que le toca. Lo guardado no pasa de `MEMORIA` bytes ni
//!   de `MAX_ARMANDO` adjuntos y `MAX_SUELTAS` partes: lo más viejo se suelta (quien llama puede
//!   volver a pedir los marcos a la cadena).
//! - Una parte repetida con los mismos bytes no cambia nada; con otros bytes, o de otro largo, o un
//!   adjunto que no da su hash: roto (se dice una vez, y se olvida).

use sha2::{Digest, Sha256};

use crate::sala5::{Indice, LARGO_ID, MAX_ADJUNTO, MAX_MARCOS, Parte, largo_de_trozo};

/// Lo que se guarda en memoria entre todos los adjuntos y partes sueltas de un `Juntador` (bytes).
pub const MEMORIA: usize = 4 * MAX_ADJUNTO;
/// Adjuntos con su índice que se están juntando a la vez.
pub const MAX_ARMANDO: usize = 8;
/// Partes sin su índice.
pub const MAX_SUELTAS: usize = 64;

/// De quién es un adjunto: el tramo (`Tramo::n`), la wallet que lo manda y su id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Llave {
    pub n: u32,
    pub de: [u8; 20],
    pub id: [u8; LARGO_ID],
}

/// Lo que pasó al sumar un marco.
#[derive(Debug, PartialEq, Eq)]
pub enum Junta<T> {
    /// Ya estaba, con los mismos bytes: nada cambia.
    Repetida,
    /// Una parte sin su índice: queda guardada hasta que llegue.
    Suelta,
    /// Se sumó. `sueltas`: las partes que esperaban a este índice, con lo suyo (vacío si lo que llegó
    /// es una parte). `tiene`: cuántos marcos están ya, de `marcos`.
    Va { sueltas: Vec<(u8, T)>, tiene: u8, marcos: u8 },
    /// Están todos y el adjunto dio su largo y su hash: el adjunto entero.
    Listo { sueltas: Vec<(u8, T)>, datos: Vec<u8> },
    /// Una parte repetida con otros bytes o de otro largo, o el adjunto no dio su hash.
    Roto { sueltas: Vec<(u8, T)> },
}

struct Armado {
    llave: Llave,
    total: usize,
    hash: [u8; 32],
    trozos: Vec<Option<Vec<u8>>>,
}

impl Armado {
    fn bytes(&self) -> usize {
        self.trozos.iter().flatten().map(Vec::len).sum()
    }

    fn tiene(&self) -> u8 {
        self.trozos.iter().flatten().count() as u8
    }

    /// Pone el trozo `numero`. `Err(())` = roto (no le toca ese largo, o ya había otro distinto).
    /// `Ok(false)` = ya estaba igual.
    fn poner(&mut self, numero: u8, trozo: &[u8]) -> Result<bool, ()> {
        let i = usize::from(numero);
        if i >= self.trozos.len() || trozo.len() != largo_de_trozo(self.total, i) {
            return Err(());
        }
        match &self.trozos[i] {
            Some(ya) if ya.as_slice() == trozo => Ok(false),
            Some(_) => Err(()),
            None => {
                self.trozos[i] = Some(trozo.to_vec());
                Ok(true)
            }
        }
    }

    /// Con todos los trozos: el adjunto, si da su largo y su hash.
    fn rearmar(&self) -> Option<Vec<u8>> {
        let mut datos = Vec::with_capacity(self.total);
        for trozo in &self.trozos {
            datos.extend_from_slice(trozo.as_deref()?);
        }
        (datos.len() == self.total && Sha256::digest(&datos)[..] == self.hash).then_some(datos)
    }
}

struct Suelta<T> {
    llave: Llave,
    numero: u8,
    trozo: Vec<u8>,
    suyo: T,
}

/// Los adjuntos que se están juntando (de una sala).
pub struct Juntador<T> {
    /// Del más viejo al más nuevo.
    armando: Vec<Armado>,
    sueltas: Vec<Suelta<T>>,
}

impl<T> Default for Juntador<T> {
    fn default() -> Self {
        Juntador { armando: vec![], sueltas: vec![] }
    }
}

impl<T> Juntador<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// ¿Se está juntando ese adjunto (llegó su índice y todavía no se terminó ni se soltó)?
    pub fn armando(&self, llave: &Llave) -> bool {
        self.armando.iter().any(|a| a.llave == *llave)
    }

    /// Cuántas partes sueltas hay guardadas.
    pub fn sueltas(&self) -> usize {
        self.sueltas.len()
    }

    /// Los bytes guardados ahora.
    pub fn memoria(&self) -> usize {
        self.armando.iter().map(Armado::bytes).sum::<usize>() + self.sueltas.iter().map(|s| s.trozo.len()).sum::<usize>()
    }

    /// Se olvida de ese adjunto (y de sus partes sueltas).
    pub fn olvidar(&mut self, llave: &Llave) {
        self.armando.retain(|a| a.llave != *llave);
        self.sueltas.retain(|s| s.llave != *llave);
    }

    /// Un ÍNDICE leído (ya auténtico: `Recorrido::leer`), de la wallet y el tramo de `llave` (su id
    /// tiene que ser el de `llave`).
    pub fn indice(&mut self, llave: Llave, indice: &Indice) -> Junta<T> {
        if indice.id != llave.id || usize::from(indice.marcos) > MAX_MARCOS || indice.total as usize > MAX_ADJUNTO {
            return Junta::Roto { sueltas: vec![] };
        }
        if let Some(i) = self.armando.iter().position(|a| a.llave == llave) {
            let a = &mut self.armando[i];
            // El mismo índice otra vez (se reenvió): igual o roto.
            let igual = (a.total, a.hash, a.trozos.len()) == (indice.total as usize, indice.hash, usize::from(indice.marcos));
            return match igual.then(|| a.poner(0, &indice.trozo)) {
                Some(Ok(_)) => Junta::Repetida,
                _ => {
                    self.armando.remove(i);
                    Junta::Roto { sueltas: vec![] }
                }
            };
        }
        let mut armado =
            Armado { llave, total: indice.total as usize, hash: indice.hash, trozos: vec![None; usize::from(indice.marcos)] };
        let mut roto = armado.poner(0, &indice.trozo).is_err();
        // Las partes que esperaban a este índice.
        let (suyas, otras): (Vec<Suelta<T>>, Vec<Suelta<T>>) = std::mem::take(&mut self.sueltas).into_iter().partition(|s| s.llave == llave);
        self.sueltas = otras;
        let mut sueltas = Vec::with_capacity(suyas.len());
        for s in suyas {
            match armado.poner(s.numero, &s.trozo) {
                Ok(true) => sueltas.push((s.numero, s.suyo)),
                Ok(false) => {}
                Err(()) => roto = true,
            }
        }
        if roto {
            return Junta::Roto { sueltas };
        }
        self.terminar(armado, sueltas)
    }

    /// Una PARTE leída (ya auténtica), de la wallet y el tramo de `llave` (su id tiene que ser el de
    /// `llave`). `suyo` = lo que el que llama asocia a este marco (vuelve si queda suelta y llega su índice).
    pub fn parte(&mut self, llave: Llave, parte: &Parte, suyo: T) -> Junta<T> {
        if parte.id != llave.id || parte.numero == 0 || usize::from(parte.numero) >= MAX_MARCOS {
            return Junta::Roto { sueltas: vec![] };
        }
        if let Some(i) = self.armando.iter().position(|a| a.llave == llave) {
            return match self.armando[i].poner(parte.numero, &parte.trozo) {
                Ok(false) => Junta::Repetida,
                Ok(true) => {
                    let armado = self.armando.remove(i);
                    self.terminar(armado, vec![])
                }
                Err(()) => {
                    self.armando.remove(i);
                    Junta::Roto { sueltas: vec![] }
                }
            };
        }
        // Sin su índice: queda suelta (una igual que ya estaba no se guarda dos veces; una distinta con
        // el mismo número sí, y cuando llegue el índice lo deja roto).
        if self.sueltas.iter().any(|s| s.llave == llave && s.numero == parte.numero && s.trozo == parte.trozo) {
            return Junta::Repetida;
        }
        self.sueltas.push(Suelta { llave, numero: parte.numero, trozo: parte.trozo.clone(), suyo });
        self.recortar();
        Junta::Suelta
    }

    /// Un armado con algo nuevo: si están todos, se rearma; si no, queda (el más nuevo).
    fn terminar(&mut self, armado: Armado, sueltas: Vec<(u8, T)>) -> Junta<T> {
        let tiene = armado.tiene();
        if usize::from(tiene) == armado.trozos.len() {
            return match armado.rearmar() {
                Some(datos) => Junta::Listo { sueltas, datos },
                None => Junta::Roto { sueltas },
            };
        }
        let marcos = armado.trozos.len() as u8;
        self.armando.push(armado);
        self.recortar();
        Junta::Va { sueltas, tiene, marcos }
    }

    /// Los topes: primero se van las partes sueltas más viejas, después los adjuntos más viejos.
    fn recortar(&mut self) {
        while self.sueltas.len() > MAX_SUELTAS || (self.memoria() > MEMORIA && !self.sueltas.is_empty()) {
            self.sueltas.remove(0);
        }
        while self.armando.len() > MAX_ARMANDO || (self.memoria() > MEMORIA && self.armando.len() > 1) {
            self.armando.remove(0);
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::sala5::{Adjunto, TROZO, marcos_de};

    const NOTA: Adjunto = Adjunto::Audio { codec: 1, ds: 1200 };

    fn llave(n: u32, de: u8, id: u8) -> Llave {
        Llave { n, de: [de; 20], id: [id; LARGO_ID] }
    }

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

    /// El índice y las partes de un adjunto, como salen.
    fn marcos(datos: &[u8], id: u8) -> (Indice, Vec<Parte>) {
        let indice = Indice::de(NOTA, datos, [id; LARGO_ID]).unwrap();
        let partes = (1..indice.marcos).map(|k| Parte::de(datos, [id; LARGO_ID], k).unwrap()).collect();
        (indice, partes)
    }

    fn listo<T>(j: Junta<T>) -> Option<Vec<u8>> {
        match j {
            Junta::Listo { datos, .. } => Some(datos),
            _ => None,
        }
    }

    #[test]
    fn en_cualquier_orden() {
        let datos = adjunto(4 * TROZO + 123, 7);
        let (indice, partes) = marcos(&datos, 1);
        assert_eq!((indice.marcos, partes.len()), (5, 4));
        // Todas las permutaciones de las cuatro partes, con el índice primero, en el medio o al final.
        fn permutar(hechas: Vec<usize>, quedan: Vec<usize>, todas: &mut Vec<Vec<usize>>) {
            if quedan.is_empty() {
                todas.push(hechas);
                return;
            }
            for (i, x) in quedan.iter().enumerate() {
                let mut resto = quedan.clone();
                resto.remove(i);
                permutar([hechas.clone(), vec![*x]].concat(), resto, todas);
            }
        }
        let mut ordenes = vec![];
        permutar(vec![], vec![0, 1, 2, 3], &mut ordenes);
        assert_eq!(ordenes.len(), 24);
        for orden in &ordenes {
            for donde_indice in 0..=4 {
                let mut j: Juntador<u8> = Juntador::new();
                let mut resultado = None;
                let mut puestas = 0;
                for paso in 0..=4 {
                    let r = if paso == donde_indice {
                        j.indice(llave(0, 9, 1), &indice)
                    } else {
                        let p = &partes[orden[puestas]];
                        puestas += 1;
                        j.parte(llave(0, 9, 1), p, p.numero)
                    };
                    match r {
                        Junta::Listo { datos, sueltas } => {
                            // Al llegar el índice, vuelven las partes que lo esperaban, con lo suyo.
                            assert_eq!(sueltas.len(), if donde_indice == 4 { 4 } else { 0 });
                            resultado = Some(datos);
                        }
                        Junta::Va { tiene, marcos, sueltas } => {
                            assert_eq!(marcos, 5);
                            assert!(paso < 4 && usize::from(tiene) == paso + 1, "{orden:?} {donde_indice} {paso}");
                            if paso == donde_indice {
                                assert_eq!(sueltas.iter().map(|s| s.0).collect::<Vec<_>>(), orden[..paso].iter().map(|i| partes[*i].numero).collect::<Vec<_>>());
                                assert!(sueltas.iter().all(|(n, suyo)| n == suyo));
                            }
                        }
                        Junta::Suelta => assert!(paso < donde_indice),
                        otra => panic!("{otra:?}"),
                    }
                }
                assert_eq!(resultado.as_ref(), Some(&datos), "{orden:?} {donde_indice}");
                assert_eq!((j.memoria(), j.sueltas()), (0, 0));
            }
        }
        // Un adjunto que entra en el índice solo.
        let chico = adjunto(500, 3);
        let (indice, partes) = marcos(&chico, 2);
        assert!(partes.is_empty() && indice.marcos == 1);
        assert_eq!(listo(Juntador::<()>::new().indice(llave(0, 9, 2), &indice)), Some(chico));
        // Justo dos trozos.
        let justo = adjunto(2 * TROZO, 5);
        let (indice, partes) = marcos(&justo, 3);
        assert_eq!((indice.marcos, partes[0].trozo.len()), (2, TROZO));
        let mut j = Juntador::new();
        assert!(matches!(j.parte(llave(0, 9, 3), &partes[0], ()), Junta::Suelta));
        assert_eq!(listo(j.indice(llave(0, 9, 3), &indice)), Some(justo));
    }

    #[test]
    fn otra_wallet_u_otro_tramo_no_cuentan() {
        let datos = adjunto(2 * TROZO + 9, 11);
        let (indice, partes) = marcos(&datos, 4);
        let mut j = Juntador::new();
        assert!(matches!(j.indice(llave(3, 9, 4), &indice), Junta::Va { tiene: 1, marcos: 3, .. }));
        // Las mismas partes (el mismo id) de otra wallet, o del mismo en otro tramo: sueltas, de otro adjunto.
        for otra in [llave(3, 8, 4), llave(4, 9, 4)] {
            for p in &partes {
                assert_eq!(j.parte(otra, p, ()), Junta::Suelta);
            }
        }
        assert_eq!(j.sueltas(), 4);
        // Las de verdad lo completan; las otras siguen sueltas y no lo tocaron.
        assert!(matches!(j.parte(llave(3, 9, 4), &partes[1], ()), Junta::Va { tiene: 2, .. }));
        assert_eq!(listo(j.parte(llave(3, 9, 4), &partes[0], ())), Some(datos.clone()));
        assert_eq!(j.sueltas(), 4);
        // Un índice cuyo id no es el de la llave, o una parte, no se suma.
        assert_eq!(j.indice(llave(3, 9, 5), &indice), Junta::Roto { sueltas: vec![] });
        assert_eq!(j.parte(llave(3, 9, 5), &partes[0], ()), Junta::Roto { sueltas: vec![] });
        // Olvidar una llave se lleva sus sueltas.
        j.olvidar(&llave(3, 8, 4));
        assert_eq!(j.sueltas(), 2);
    }

    #[test]
    fn repetidas_y_rotas() {
        let datos = adjunto(3 * TROZO, 13);
        let (indice, partes) = marcos(&datos, 6);
        let k = llave(0, 1, 6);
        // La misma parte dos veces: la segunda no cambia nada; también suelta.
        let mut j = Juntador::new();
        assert_eq!(j.parte(k, &partes[0], ()), Junta::Suelta);
        assert_eq!(j.parte(k, &partes[0], ()), Junta::Repetida);
        assert!(matches!(j.indice(k, &indice), Junta::Va { tiene: 2, .. }));
        assert_eq!(j.indice(k, &indice), Junta::Repetida);
        assert_eq!(j.parte(k, &partes[0], ()), Junta::Repetida);
        assert_eq!(listo(j.parte(k, &partes[1], ())), Some(datos.clone()));
        // Repetida con otros bytes: rota, con el índice antes o después.
        let mut otra = partes[0].clone();
        otra.trozo[7] ^= 1;
        let mut j = Juntador::new();
        assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
        assert!(matches!(j.parte(k, &partes[0], ()), Junta::Va { .. }));
        assert_eq!(j.parte(k, &otra, ()), Junta::Roto { sueltas: vec![] });
        assert!(!j.armando(&k));
        let mut j = Juntador::new();
        assert_eq!(j.parte(k, &partes[0], 1u8), Junta::Suelta);
        assert_eq!(j.parte(k, &otra, 2u8), Junta::Suelta);
        assert!(matches!(j.indice(k, &indice), Junta::Roto { .. }));
        // De otro largo: rota.
        let mut corta = partes[0].clone();
        corta.trozo.pop();
        let mut j = Juntador::new();
        assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
        assert_eq!(j.parte(k, &corta, ()), Junta::Roto { sueltas: vec![] });
        // Un número que no existe en este adjunto (tiene 3 marcos): rota.
        let mut de_mas = partes[1].clone();
        de_mas.numero = 3;
        let mut j = Juntador::new();
        assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
        assert_eq!(j.parte(k, &de_mas, ()), Junta::Roto { sueltas: vec![] });
        // Otro índice con el mismo id (otro hash): rota.
        let mut j = Juntador::<()>::new();
        assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
        let mut otro = indice.clone();
        otro.hash[0] ^= 1;
        assert_eq!(j.indice(k, &otro), Junta::Roto { sueltas: vec![] });
        // Todos los trozos con su largo, y el hash que no da: rota.
        let mut j = Juntador::new();
        let mut mentira = indice.clone();
        mentira.hash = [0; 32];
        assert!(matches!(j.indice(k, &mentira), Junta::Va { .. }));
        assert!(matches!(j.parte(k, &partes[0], ()), Junta::Va { .. }));
        assert_eq!(j.parte(k, &partes[1], ()), Junta::Roto { sueltas: vec![] });
        assert_eq!(j.memoria(), 0);
        // Una parte con trozo cambiado (el hash no da), aunque el largo sí.
        let mut j = Juntador::new();
        assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
        assert!(matches!(j.parte(k, &otra, ()), Junta::Va { .. }));
        assert_eq!(j.parte(k, &partes[1], ()), Junta::Roto { sueltas: vec![] });
    }

    #[test]
    fn topes() {
        // Lo más grande que puede ser: MAX_ADJUNTO en 17 marcos.
        let grande = adjunto(MAX_ADJUNTO, 17);
        let (indice, partes) = marcos(&grande, 8);
        assert_eq!((indice.marcos as usize, marcos_de(MAX_ADJUNTO)), (17, 17));
        let mut j = Juntador::new();
        assert!(matches!(j.indice(llave(0, 1, 8), &indice), Junta::Va { .. }));
        let mut fin = None;
        for p in partes.iter().rev() {
            fin = Some(j.parte(llave(0, 1, 8), p, ()));
        }
        assert_eq!(fin.and_then(listo), Some(grande));
        // Más de MAX_ADJUNTO o de MAX_MARCOS no se sella ni se suma.
        assert!(Indice::de(NOTA, &vec![0; MAX_ADJUNTO + 1], [1; LARGO_ID]).is_err());
        let mut inflado = indice.clone();
        inflado.total = MAX_ADJUNTO as u32 + 1;
        assert_eq!(Juntador::<()>::new().indice(llave(0, 1, 8), &inflado), Junta::Roto { sueltas: vec![] });
        let mut muchos = indice.clone();
        muchos.marcos = MAX_MARCOS as u8 + 1;
        assert_eq!(Juntador::<()>::new().indice(llave(0, 1, 8), &muchos), Junta::Roto { sueltas: vec![] });
        let mut lejos = partes[0].clone();
        lejos.numero = MAX_MARCOS as u8;
        assert_eq!(Juntador::new().parte(llave(0, 1, 8), &lejos, ()), Junta::Roto { sueltas: vec![] });
        lejos.numero = 0;
        assert_eq!(Juntador::new().parte(llave(0, 1, 8), &lejos, ()), Junta::Roto { sueltas: vec![] });
        // Partes sueltas: a lo sumo MAX_SUELTAS (se van las más viejas) y nunca más de MEMORIA bytes.
        let mut j = Juntador::new();
        for i in 0..(MAX_SUELTAS + 10) {
            let p = Parte { id: [9; LARGO_ID], numero: 1 + (i % 19) as u8, trozo: vec![i as u8; TROZO] };
            assert_eq!(j.parte(llave(i as u32, 1, 9), &p, i), Junta::Suelta);
            assert!(j.memoria() <= MEMORIA && j.sueltas() <= MAX_SUELTAS);
        }
        assert!(j.sueltas() <= MEMORIA / TROZO);
        // La primera ya no está: su índice llega y no la encuentra.
        let datos = adjunto(2 * TROZO, 1);
        let primera = Indice::de(NOTA, &datos, [9; LARGO_ID]).unwrap();
        assert!(matches!(j.indice(llave(0, 1, 9), &primera), Junta::Va { tiene: 1, .. }));
        // Adjuntos a medio juntar: a lo sumo MAX_ARMANDO, y tampoco más de MEMORIA bytes.
        let mut j = Juntador::<()>::new();
        for i in 0..(MAX_ARMANDO + 5) {
            let datos = adjunto(MAX_ADJUNTO, i as u64);
            let indice = Indice::de(NOTA, &datos, [i as u8; LARGO_ID]).unwrap();
            let k = llave(0, 1, i as u8);
            assert!(matches!(j.indice(k, &indice), Junta::Va { .. }));
            for n in 1..10 {
                let _ = j.parte(k, &Parte::de(&datos, [i as u8; LARGO_ID], n).unwrap(), ());
            }
            assert!(j.memoria() <= MEMORIA, "{}", j.memoria());
            assert!(j.armando.len() <= MAX_ARMANDO);
        }
        assert!(!j.armando(&llave(0, 1, 0)) && j.armando(&llave(0, 1, (MAX_ARMANDO + 4) as u8)));
    }
}
