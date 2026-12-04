//! La parte post-cuántica de una charla de a dos (desde 6.3): FrodoKEM-976 con SHAKE, un mecanismo de
//! encapsulado de claves sobre retículos sin estructura (LWE a secas). No es un estándar del NIST (quedó
//! afuera por el tamaño de sus claves); lo recomiendan el BSI y la ANSSI. Acá va siempre junto al ECDH de
//! las dos wallets (`sala5::Recorrido::directo`): si uno de los dos se rompe, queda el otro.
//!
//! Cada charla tiene en cada dispositivo una semilla al azar (`LARGO_SEMILLA_PQ` bytes) que no sale de la
//! wallet: quien rompa secp256k1 saca la clave privada de una wallet de su clave pública, que está en la
//! cadena, y con ella todo lo que derive de esa clave. De la semilla salen, siempre igual, el par de claves
//! de Frodo (para quien saluda) y lo que se encapsula para la clave del otro (para quien responde): con la
//! semilla y lo que quedó en la cadena, el secreto se vuelve a armar.

use anyhow::{Result, anyhow, ensure};
use frodo_kem::Algorithm;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const ALGORITMO: Algorithm = Algorithm::FrodoKem976Shake;
const DOM: &[u8] = b"phunes/directo/pq/v1";

/// Bytes de la semilla de una charla (al azar, de cada dispositivo).
pub const LARGO_SEMILLA_PQ: usize = 32;
/// Bytes de la clave pública de FrodoKEM-976.
pub const LARGO_LLAVE_PQ: usize = 15_632;
/// Bytes de lo encapsulado (con su sal).
pub const LARGO_SOBRE_PQ: usize = 15_792;
/// Bytes del secreto que comparten.
pub const LARGO_SECRETO_PQ: usize = 24;
/// Lo que Frodo pide para encapsular: el mensaje y la sal.
const LARGO_MU: usize = 24;
const LARGO_SAL: usize = 48;

fn expandir<const N: usize>(semilla: &[u8; LARGO_SEMILLA_PQ], info: &[&[u8]]) -> Zeroizing<[u8; N]> {
    let mut k = Zeroizing::new([0u8; N]);
    Hkdf::<Sha256>::new(Some(DOM), semilla).expand_multi_info(info, &mut k[..]).expect("HKDF-SHA256 da hasta 8160 bytes");
    k
}

/// Los bytes que Frodo le pide al azar para armar un par de claves, sacados de la semilla.
struct Fuente {
    bytes: Zeroizing<[u8; 256]>,
    usados: usize,
}

impl rand_core::TryRng for Fuente {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut b = [0u8; 4];
        self.try_fill_bytes(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut b = [0u8; 8];
        self.try_fill_bytes(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        // Frodo pide una sola vez, y menos de lo que hay: si pidiera de más, que se note.
        let hasta = self.usados + dst.len();
        assert!(hasta <= self.bytes.len(), "FrodoKEM pidió más azar del previsto");
        dst.copy_from_slice(&self.bytes[self.usados..hasta]);
        self.usados = hasta;
        Ok(())
    }
}

impl rand_core::TryCryptoRng for Fuente {}

fn par(semilla: &[u8; LARGO_SEMILLA_PQ]) -> (frodo_kem::EncryptionKey, frodo_kem::DecryptionKey) {
    ALGORITMO.generate_keypair(&mut Fuente { bytes: expandir(semilla, &[b"/par"]), usados: 0 })
}

/// La clave pública de Frodo de esa semilla: lo que lleva el saludo.
pub fn llave_pq(semilla: &[u8; LARGO_SEMILLA_PQ]) -> Vec<u8> {
    par(semilla).0.value().to_vec()
}

/// Encapsula para la clave pública de quien saludó: (lo que va a la cadena, el secreto). Sale igual cada
/// vez con la misma semilla y la misma clave (así quien respondió lo vuelve a armar desde un respaldo).
pub fn encapsular(semilla: &[u8; LARGO_SEMILLA_PQ], llave: &[u8]) -> Result<(Vec<u8>, Zeroizing<[u8; LARGO_SECRETO_PQ]>)> {
    ensure!(llave.len() == LARGO_LLAVE_PQ, "invalid key");
    let publica = ALGORITMO.encryption_key_from_bytes(llave).map_err(|_| anyhow!("invalid key"))?;
    let de_la_llave = Sha256::digest(llave);
    let mu: Zeroizing<[u8; LARGO_MU]> = expandir(semilla, &[b"/mu", &de_la_llave]);
    let sal: Zeroizing<[u8; LARGO_SAL]> = expandir(semilla, &[b"/sal", &de_la_llave]);
    let (sobre, secreto) = ALGORITMO.encapsulate(&publica, &mu[..], &sal[..]).map_err(|_| anyhow!("invalid key"))?;
    Ok((sobre.value().to_vec(), secreto_de(secreto.value())?))
}

/// El secreto de lo que el otro encapsuló para la clave de esta semilla. Con algo que no encapsuló para
/// ella da otro secreto (no un error): la charla no abre, y nada más.
pub fn decapsular(semilla: &[u8; LARGO_SEMILLA_PQ], sobre: &[u8]) -> Result<Zeroizing<[u8; LARGO_SECRETO_PQ]>> {
    ensure!(sobre.len() == LARGO_SOBRE_PQ, "invalid answer");
    let sobre = ALGORITMO.ciphertext_from_bytes(sobre).map_err(|_| anyhow!("invalid answer"))?;
    let (secreto, _) = ALGORITMO.decapsulate(&par(semilla).1, &sobre).map_err(|_| anyhow!("invalid answer"))?;
    secreto_de(secreto.value())
}

fn secreto_de(valor: &[u8]) -> Result<Zeroizing<[u8; LARGO_SECRETO_PQ]>> {
    let mut s = Zeroizing::new([0u8; LARGO_SECRETO_PQ]);
    ensure!(valor.len() == s.len(), "invalid answer");
    s.copy_from_slice(valor);
    Ok(s)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn largos_de_frodo() {
        let p = ALGORITMO.params();
        assert_eq!((p.encryption_key_length, p.ciphertext_length, p.shared_secret_length), (LARGO_LLAVE_PQ, LARGO_SOBRE_PQ, LARGO_SECRETO_PQ));
        assert_eq!((p.message_length, p.salt_length), (LARGO_MU, LARGO_SAL));
    }

    #[test]
    fn ida_y_vuelta() {
        let (ana, beto) = ([7u8; 32], [8u8; 32]);
        let llave = llave_pq(&ana);
        assert_eq!(llave.len(), LARGO_LLAVE_PQ);
        // De la misma semilla, la misma clave; de otra, otra.
        assert_eq!(llave, llave_pq(&ana));
        assert_ne!(llave, llave_pq(&beto));
        let (sobre, de_beto) = encapsular(&beto, &llave).unwrap();
        assert_eq!(sobre.len(), LARGO_SOBRE_PQ);
        assert_eq!(*decapsular(&ana, &sobre).unwrap(), *de_beto);
        // Quien respondió lo vuelve a armar igual; con otra semilla o para otra clave sale otra cosa.
        let (otra_vez, igual) = encapsular(&beto, &llave).unwrap();
        assert!(otra_vez == sobre && *igual == *de_beto);
        let (de_otro, otro) = encapsular(&[9; 32], &llave).unwrap();
        assert!(de_otro != sobre && *otro != *de_beto);
        // Lo que no es para esta clave no da error: da otro secreto.
        let mut tocado = sobre.clone();
        tocado[100] ^= 1;
        assert_ne!(*decapsular(&ana, &tocado).unwrap(), *de_beto);
        assert_ne!(*decapsular(&beto, &sobre).unwrap(), *de_beto);
        // Largos que no son: error.
        assert!(encapsular(&beto, &llave[1..]).is_err());
        assert!(decapsular(&ana, &sobre[1..]).is_err());
    }
}
