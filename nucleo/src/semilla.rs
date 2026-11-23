//! Frases semilla (BIP-39) para las wallets: se pueden exportar a Rabby o MetaMask (misma dirección,
//! ruta estándar de Ethereum m/44'/60'/0'/0/0) o entrar a una sala con una frase propia.

use anyhow::{Result, anyhow};
use zeroize::{Zeroize, Zeroizing};

use crate::Wallet;

const RUTA: &str = "m/44'/60'/0'/0/0";

/// 12 palabras nuevas (128 bits al azar del sistema).
pub fn frase_nueva() -> Result<Zeroizing<String>> {
    let mut entropia = [0u8; 16];
    getrandom::getrandom(&mut entropia).map_err(|e| anyhow!("no system randomness: {e}"))?;
    let frase = bip39::Mnemonic::from_entropy(&entropia).map_err(|e| anyhow!("{e}"))?;
    entropia.zeroize();
    Ok(Zeroizing::new(frase.to_string()))
}

/// Minúsculas y un espacio entre palabras.
pub fn normalizar(frase: &str) -> Zeroizing<String> {
    Zeroizing::new(frase.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" "))
}

/// La semilla BIP-39 de una frase (64 bytes, sin contraseña): de ahí sale la wallet.
pub fn semilla_de_frase(frase: &str) -> Result<Zeroizing<[u8; 64]>> {
    let frase = normalizar(frase);
    let m = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &frase)
        .map_err(|_| anyhow!("invalid seed phrase (12 to 24 English words)"))?;
    Ok(Zeroizing::new(m.to_seed("")))
}

/// La wallet de una frase (la primera cuenta, como en Rabby y MetaMask).
pub fn wallet_de_frase(frase: &str) -> Result<Wallet> {
    let semilla = semilla_de_frase(frase)?;
    let ruta: bip32::DerivationPath = RUTA.parse().map_err(|_| anyhow!("invalid derivation path"))?;
    let xprv = bip32::XPrv::derive_from_path(&semilla[..], &ruta).map_err(|e| anyhow!("key derivation failed: {e}"))?;
    let mut clave: [u8; 32] = xprv.private_key().to_bytes().into();
    let w = Wallet::desde_clave(&clave);
    clave.zeroize();
    w
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn frase_de_anvil_da_su_cuenta_0() {
        let w = wallet_de_frase("test test test test test test test test test test test junk").unwrap();
        assert_eq!(hex::encode(w.direccion), "f39fd6e51aad88f6f4ce6ab8827279cfffb92266");
        // Mayúsculas y espacios de más dan lo mismo.
        let w2 = wallet_de_frase("  Test test TEST test test test test test test test test   junk ").unwrap();
        assert_eq!(w2.direccion, w.direccion);
    }

    #[test]
    fn frase_nueva_es_valida_y_de_12() {
        let f = frase_nueva().unwrap();
        assert_eq!(f.split(' ').count(), 12);
        assert!(wallet_de_frase(&f).is_ok());
        assert_ne!(f.as_str(), frase_nueva().unwrap().as_str());
    }

    #[test]
    fn frase_mala_se_rechaza() {
        assert!(wallet_de_frase("test test test test test test test test test test test test").is_err());
        assert!(wallet_de_frase("hola").is_err());
    }
}
