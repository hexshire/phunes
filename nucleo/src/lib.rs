//! phunes-nucleo, el protocolo (lo usa el motor, `cliente`): las salas v5 (`sala5`), los adjuntos en
//! varias transacciones (`juntador`), las frases semilla (`semilla`) y lo que comparten: wallets,
//! direcciones y la limpieza de lo que se muestra.

pub mod juntador;
pub mod medios;
pub mod pq;
pub mod sala5;
pub mod semilla;

use anyhow::{Result, anyhow};
use zeroize::Zeroizing;

/// Una wallet: clave privada (secp256k1) y dirección.
pub struct Wallet {
    pub clave: Zeroizing<[u8; 32]>,
    pub direccion: [u8; 20],
}

impl Wallet {
    pub fn desde_clave(clave: &[u8; 32]) -> Result<Self> {
        let firmante = k256::ecdsa::SigningKey::from_slice(clave).map_err(|_| anyhow!("invalid wallet key"))?;
        Ok(Wallet { clave: Zeroizing::new(*clave), direccion: direccion_de(firmante.verifying_key()) })
    }
}

/// Dirección Ethereum de una clave pública: últimos 20 bytes del keccak de (x, y).
pub fn direccion_de(clave_publica: &k256::ecdsa::VerifyingKey) -> [u8; 20] {
    use sha3::{Digest as _, Keccak256};
    let punto = clave_publica.to_encoded_point(false);
    Keccak256::digest(&punto.as_bytes()[1..])[12..].try_into().expect("20 bytes")
}

/// Una dirección con las mayúsculas de control de EIP-55 (`0x5aAe…`).
pub fn checksum(a: &[u8; 20]) -> String {
    use sha3::{Digest as _, Keccak256};
    let bajo = hex::encode(a);
    let h = Keccak256::digest(bajo.as_bytes());
    let mut s = String::from("0x");
    for (i, c) in bajo.chars().enumerate() {
        let nibble = (h[i / 2] >> if i % 2 == 0 { 4 } else { 0 }) & 0xf;
        s.push(if c.is_ascii_alphabetic() && nibble >= 8 { c.to_ascii_uppercase() } else { c });
    }
    s
}

/// Saca los caracteres de control y los de dirección de texto (sirven para disfrazar lo que se ve):
/// van como un espacio. Todo queda en un renglón (para los textos con renglones: `sala5::limpiar_texto`).
pub fn limpiar(texto: &str) -> String {
    texto
        .chars()
        .map(|c| match c {
            c if c.is_control() => ' ',
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => ' ',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn direccion_conocida() {
        // Cuenta 0 de anvil.
        let clave: [u8; 32] = hex::decode("ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80").unwrap().try_into().unwrap();
        assert_eq!(hex::encode(Wallet::desde_clave(&clave).unwrap().direccion), "f39fd6e51aad88f6f4ce6ab8827279cfffb92266");
    }

    #[test]
    fn limpia_control_y_direccion_de_texto() {
        assert_eq!(limpiar("a\x1b[31mb\u{202E}c\nd"), "a [31mb c d");
    }
}
