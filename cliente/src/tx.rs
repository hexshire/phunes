//! Transacciones EIP-1559 armadas y firmadas acá, con la wallet descartable del chat (RLP a mano +
//! secp256k1 de k256). Así no hace falta ninguna wallet externa.

use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};

pub struct Tx {
    pub chain_id: u64,
    pub nonce: u64,
    pub prioridad: u128,
    pub max_fee: u128,
    pub gas: u64,
    pub to: [u8; 20],
    pub valor: u128,
    pub datos: Vec<u8>,
}

pub(crate) fn sin_ceros(b: &[u8]) -> &[u8] {
    let i = b.iter().position(|x| *x != 0).unwrap_or(b.len());
    &b[i..]
}

fn largo(prefijo_corto: u8, prefijo_largo: u8, n: usize, out: &mut Vec<u8>) {
    if n < 56 {
        out.push(prefijo_corto + n as u8);
    } else {
        let l = (n as u64).to_be_bytes();
        let l = sin_ceros(&l);
        out.push(prefijo_largo + l.len() as u8);
        out.extend_from_slice(l);
    }
}

pub(crate) fn bytes(b: &[u8], out: &mut Vec<u8>) {
    if b.len() == 1 && b[0] < 0x80 {
        out.push(b[0]);
    } else {
        largo(0x80, 0xb7, b.len(), out);
        out.extend_from_slice(b);
    }
}

pub(crate) fn numero(n: u128, out: &mut Vec<u8>) {
    bytes(sin_ceros(&n.to_be_bytes()), out);
}

pub(crate) fn lista(contenido: &[u8], out: &mut Vec<u8>) {
    largo(0xc0, 0xf7, contenido.len(), out);
    out.extend_from_slice(contenido);
}

impl Tx {
    fn campos(&self) -> Vec<u8> {
        let mut c = vec![];
        numero(self.chain_id as u128, &mut c);
        numero(self.nonce as u128, &mut c);
        numero(self.prioridad, &mut c);
        numero(self.max_fee, &mut c);
        numero(self.gas as u128, &mut c);
        bytes(&self.to, &mut c);
        numero(self.valor, &mut c);
        bytes(&self.datos, &mut c);
        lista(&[], &mut c); // access list vacía
        c
    }

    /// `0x02 || rlp([..., y_parity, r, s])`, lista para `eth_sendRawTransaction`.
    pub fn firmar(&self, clave: &[u8; 32]) -> Result<Vec<u8>, String> {
        let mut campos = self.campos();
        let mut para_firmar = vec![0x02];
        lista(&campos, &mut para_firmar);
        let hash = Keccak256::digest(&para_firmar);
        let firmante = SigningKey::from_slice(clave).map_err(|_| "invalid wallet key")?;
        let (firma, recuperacion) = firmante.sign_prehash_recoverable(&hash).map_err(|_| "could not sign")?;
        let rs = firma.to_bytes();
        numero(recuperacion.is_y_odd() as u128, &mut campos);
        bytes(sin_ceros(&rs[..32]), &mut campos);
        bytes(sin_ceros(&rs[32..]), &mut campos);
        let mut final_ = vec![0x02];
        lista(&campos, &mut final_);
        Ok(final_)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn rlp_basico() {
        let mut o = vec![];
        numero(0, &mut o);
        numero(15, &mut o);
        numero(1024, &mut o);
        bytes(b"dog", &mut o);
        assert_eq!(o, [0x80, 0x0f, 0x82, 0x04, 0x00, 0x83, b'd', b'o', b'g']);
        let mut l = vec![];
        lista(&[0x83, b'c', b'a', b't', 0x83, b'd', b'o', b'g'], &mut l);
        assert_eq!(l, [0xc8, 0x83, b'c', b'a', b't', 0x83, b'd', b'o', b'g']);
        let mut largo_ = vec![];
        bytes(&[b'a'; 60], &mut largo_);
        assert_eq!(&largo_[..2], &[0xb8, 60]);
    }

    #[test]
    fn la_firma_recupera_la_direccion() {
        use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
        let clave = [7u8; 32];
        let tx = Tx { chain_id: 8453, nonce: 3, prioridad: 1_000_000, max_fee: 9_000_000, gas: 25_000, to: [9; 20], valor: 0, datos: vec![1, 2, 3] };
        let crudo = tx.firmar(&clave).unwrap();
        assert_eq!(crudo[0], 0x02);
        let mut para_firmar = vec![0x02];
        lista(&tx.campos(), &mut para_firmar);
        let hash = Keccak256::digest(&para_firmar);
        let (firma, rec) = SigningKey::from_slice(&clave).unwrap().sign_prehash_recoverable(&hash).unwrap();
        let firma = Signature::from_slice(&firma.to_bytes()).unwrap();
        let recuperada = VerifyingKey::recover_from_prehash(&hash, &firma, RecoveryId::from_byte(rec.to_byte()).unwrap()).unwrap();
        let esperada = phunes_nucleo::Wallet::desde_clave(&clave).unwrap().direccion;
        assert_eq!(phunes_nucleo::direccion_de(&recuperada), esperada);
        assert!(firma.normalize_s().is_none(), "la firma tiene que venir con s bajo");
    }
}
