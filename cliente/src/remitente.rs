//! Quién mandó una tx, sin creerle al nodo. El `from` que da una fuente (un bloque, Otterscan, el
//! índice) es lo que ella dice: con el secreto de una sala cualquiera arma un marco válido que diga
//! venir de cualquier wallet (el `from` va en los datos asociados), y un nodo que mienta lo haría pasar
//! por de ella. Por eso de cada tx se arma de nuevo la tx firmada entera con los campos que da la
//! fuente: su Keccak tiene que dar el hash que dio la fuente (eso ata `to`, `input` y todo lo demás a
//! la firma), y quien la firmó sale de la firma (secp256k1), no del `from`.
//!
//! Tipos 0 (legacy, con o sin EIP-155), 1 (EIP-2930) y 2 (EIP-1559, el único que manda Phunes).
//! Cualquier otro no es un marco.

use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
use serde_json::Value;
use sha3::{Digest, Keccak256};

use crate::tx::{bytes, lista, sin_ceros};

/// Lo que dice una tx sobre quién la firmó.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prueba {
    /// La tx armada de nuevo da el hash que dio la fuente; falta ver quién firmó `digesto`
    /// (`firmante`, lo caro: se hace solo con lo que ya pasó los filtros baratos).
    Firmada { digesto: [u8; 32], firma: [u8; 64], impar: bool },
    /// La fuente no trae la firma (el índice): hay que pedirle la tx al nodo por su hash.
    Falta,
    /// No es de un tipo que se pueda mirar acá (blob, EIP-7702, depósitos de las L2…): no es un marco.
    Ajena,
    /// Los campos no dan el hash, o la firma no se entiende: la fuente mintió.
    Falsa,
}

impl Prueba {
    /// La wallet que firmó la tx. `None` si no hay una firma que valga.
    pub fn firmante(&self) -> Option<[u8; 20]> {
        Some(phunes_nucleo::direccion_de(&self.clave()?))
    }

    /// La clave pública de quien firmó la tx, comprimida (SEC1, 33 bytes): la de una charla de a dos.
    /// `None` si no hay una firma que valga.
    pub fn llave(&self) -> Option<[u8; 33]> {
        self.clave()?.to_encoded_point(true).as_bytes().try_into().ok()
    }

    fn clave(&self) -> Option<VerifyingKey> {
        let Prueba::Firmada { digesto, firma, impar } = self else { return None };
        let firma = Signature::from_slice(firma).ok()?;
        VerifyingKey::recover_from_prehash(digesto, &firma, RecoveryId::new(*impar, false)).ok()
    }
}

/// Una cantidad de JSON-RPC ("0x1f"; "0x0" es cero), en bytes sin ceros adelante. Hasta 256 bits.
fn cantidad(v: &Value) -> Option<Vec<u8>> {
    let h = v.as_str()?.strip_prefix("0x")?;
    if h.len() > 64 {
        return None;
    }
    let b = hex::decode(if h.len() % 2 == 1 { format!("0{h}") } else { h.to_string() }).ok()?;
    Some(sin_ceros(&b).to_vec())
}

fn datos(v: &Value) -> Option<Vec<u8>> {
    hex::decode(v.as_str()?.strip_prefix("0x")?).ok()
}

fn direccion(v: &Value) -> Option<[u8; 20]> {
    datos(v)?.try_into().ok()
}

/// La lista de acceso (tipos 1 y 2), en RLP: `[[dirección, [claves…]]…]`.
fn acceso(v: Option<&Value>, out: &mut Vec<u8>) -> Option<()> {
    let mut items = vec![];
    for e in v.filter(|v| !v.is_null()).map_or(Some(&vec![]), Value::as_array)? {
        let mut claves = vec![];
        for k in e.get("storageKeys")?.as_array()? {
            let k = datos(k).filter(|k| k.len() == 32)?;
            bytes(&k, &mut claves);
        }
        let mut item = vec![];
        bytes(&direccion(e.get("address")?)?, &mut item);
        lista(&claves, &mut item);
        lista(&item, &mut items);
    }
    lista(&items, out);
    Some(())
}

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

/// Lo que dice la firma de esta tx (un objeto de transacción de JSON-RPC). El hash de la tx entera se
/// compara acá (es barato); quién firmó se recupera después, con `firmante`.
pub fn prueba_de(tx: &Value) -> Prueba {
    let sin = |k: &str| tx.get(k).is_none_or(Value::is_null);
    if sin("r") && sin("s") {
        return Prueba::Falta;
    }
    let tipo = match tx.get("type") {
        // Los nodos viejos no dicen el tipo de una legacy.
        None | Some(Value::Null) => Some(0),
        Some(t) => cantidad(t).filter(|b| b.len() <= 1).map(|b| b.first().copied().unwrap_or(0)),
    };
    match tipo {
        Some(t @ 0..=2) => armar(tx, t).unwrap_or(Prueba::Falsa),
        Some(_) => Prueba::Ajena,
        None => Prueba::Falsa,
    }
}

fn armar(tx: &Value, tipo: u8) -> Option<Prueba> {
    let campo = |k: &str| tx.get(k).and_then(cantidad);
    let (r, s) = (campo("r").filter(|r| r.len() <= 32)?, campo("s").filter(|s| s.len() <= 32)?);
    let hash: [u8; 32] = datos(tx.get("hash")?)?.try_into().ok()?;
    let to = match tx.get("to") {
        None | Some(Value::Null) => vec![],
        Some(v) => direccion(v)?.to_vec(),
    };
    let input = datos(tx.get("input").or_else(|| tx.get("data"))?)?;
    // Los campos que se firman, en orden.
    let mut base = vec![];
    let cuotas: &[&str] = match tipo {
        2 => &["chainId", "nonce", "maxPriorityFeePerGas", "maxFeePerGas", "gas"],
        1 => &["chainId", "nonce", "gasPrice", "gas"],
        _ => &["nonce", "gasPrice", "gas"],
    };
    for k in cuotas {
        bytes(&campo(k)?, &mut base);
    }
    bytes(&to, &mut base);
    bytes(&campo("value")?, &mut base);
    bytes(&input, &mut base);
    let (para_firmar, mut firmada, impar) = if tipo == 0 {
        // v = 27/28 (sin cadena) o cadena × 2 + 35/36 (EIP-155).
        let v_ = campo("v")?;
        let v = u128::from_be_bytes(<[u8; 16]>::try_from([vec![0u8; 16usize.checked_sub(v_.len())?], v_.clone()].concat()).ok()?);
        let mut para_firmar = vec![];
        let impar = match v {
            27 | 28 => {
                lista(&base, &mut para_firmar);
                v == 28
            }
            35.. => {
                let mut con_cadena = base.clone();
                crate::tx::numero((v - 35) / 2, &mut con_cadena);
                bytes(&[], &mut con_cadena);
                bytes(&[], &mut con_cadena);
                lista(&con_cadena, &mut para_firmar);
                (v - 35) % 2 == 1
            }
            _ => return None,
        };
        bytes(&v_, &mut base);
        (para_firmar, vec![], impar)
    } else {
        acceso(tx.get("accessList"), &mut base)?;
        let y = tx.get("yParity").filter(|y| !y.is_null()).or_else(|| tx.get("v")).and_then(cantidad)?;
        let impar = match y.as_slice() {
            [] => false,
            [1] => true,
            _ => return None,
        };
        let mut para_firmar = vec![tipo];
        lista(&base, &mut para_firmar);
        bytes(&y, &mut base);
        (para_firmar, vec![tipo], impar)
    };
    bytes(&r, &mut base);
    bytes(&s, &mut base);
    lista(&base, &mut firmada);
    if keccak(&firmada) != hash {
        return Some(Prueba::Falsa);
    }
    let mut firma = [0u8; 64];
    firma[32 - r.len()..32].copy_from_slice(&r);
    firma[64 - s.len()..].copy_from_slice(&s);
    Some(Prueba::Firmada { digesto: keccak(&para_firmar), firma, impar })
}

#[cfg(test)]
mod pruebas {
    use k256::ecdsa::SigningKey;
    use serde_json::json;

    use super::*;
    use crate::banco::json_1559;
    use crate::tx::Tx;

    fn firmada(clave: &[u8; 32], datos: Vec<u8>) -> Value {
        let tx = Tx { chain_id: 8453, nonce: 7, prioridad: 1_000_000, max_fee: 9_000_000, gas: 60_000, to: [0xaa; 20], valor: 1, datos };
        json_1559(&tx.firmar(clave).unwrap())
    }

    fn wallet(clave: &[u8; 32]) -> [u8; 20] {
        phunes_nucleo::Wallet::desde_clave(clave).unwrap().direccion
    }

    #[test]
    fn la_firma_dice_quien_mando() {
        let tx = firmada(&[7; 32], vec![1, 2, 3]);
        let p = prueba_de(&tx);
        assert!(matches!(p, Prueba::Firmada { .. }));
        assert_eq!(p.firmante(), Some(wallet(&[7; 32])));
        // Otra clave, otro firmante.
        assert_eq!(prueba_de(&firmada(&[8; 32], vec![1, 2, 3])).firmante(), Some(wallet(&[8; 32])));
    }

    #[test]
    fn una_tx_de_anvil() {
        // Tal cual la dio anvil 1.8.3 (cuenta 0 de prueba, cadena 31337).
        let tx = json!({"type":"0x2","chainId":"0x7a69","nonce":"0x0","gas":"0x5258","maxFeePerGas":"0x77359400",
            "maxPriorityFeePerGas":"0x3b9aca00","to":"0x1111111111111111111111111111111111111111","value":"0x1",
            "accessList":[],"input":"0x0102","r":"0x7c80e042069e637555d2a8e443e4ca41684f0480cef043d17b27112828bba69c",
            "s":"0x450019f247abdb592ecfb1dbfb710c4f784d833864ebd46661807c8136b7e5e9","yParity":"0x0","v":"0x0",
            "hash":"0x9c567f90ed2e5016b95f66a975723f239d470ea6e6e7180ed64859fb68b37c14","blockNumber":"0x1",
            "transactionIndex":"0x0","from":"0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266","gasPrice":"0x77359400"});
        let de = hex::decode("f39fd6e51aad88f6f4ce6ab8827279cfffb92266").unwrap();
        assert_eq!(prueba_de(&tx).firmante().map(|d| d.to_vec()), Some(de));
        // Sin `yParity` (nodos más viejos), con `v`.
        let mut sin = tx.clone();
        sin.as_object_mut().unwrap().remove("yParity");
        assert_eq!(prueba_de(&sin), prueba_de(&tx));
        // anvil con una cuenta suplantada (`anvil_impersonateAccount`): firma de mentira (r = s = 1) y
        // un hash que no es el de la tx. Para el lector, el nodo mintió.
        let mut suplantada = tx.clone();
        suplantada["r"] = json!("0x1");
        suplantada["s"] = json!("0x1");
        assert_eq!(prueba_de(&suplantada), Prueba::Falsa);
    }

    #[test]
    fn legacy_con_y_sin_cadena() {
        // El ejemplo de EIP-155: nonce 9, 20 gwei, 21000, a 0x3535…, 1 ETH, cadena 1, clave 0x4646….
        let crudo = hex::decode("f86c098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a76400008025a028ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276a067cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83").unwrap();
        let tx = json!({ "nonce": "0x9", "gasPrice": "0x4a817c800", "gas": "0x5208", "to": "0x3535353535353535353535353535353535353535",
            "value": "0xde0b6b3a7640000", "input": "0x", "v": "0x25", "r": "0x28ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276",
            "s": "0x67cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83", "hash": format!("0x{}", hex::encode(keccak(&crudo))) });
        assert_eq!(prueba_de(&tx).firmante(), Some(wallet(&[0x46; 32])));
        // Sin cadena (v = 27/28): se firma sin los tres campos de EIP-155.
        let clave = SigningKey::from_slice(&[0x46; 32]).unwrap();
        let mut base = vec![];
        for b in [&[9u8][..], &[1], &hex::decode("5208").unwrap(), &[0x35; 20], &[], &[0xca, 0xfe]] {
            bytes(b, &mut base);
        }
        let mut para_firmar = vec![];
        lista(&base, &mut para_firmar);
        let (firma, rec) = clave.sign_prehash_recoverable(&keccak(&para_firmar)).unwrap();
        let rs = firma.to_bytes();
        let v = 27 + u8::from(rec.is_y_odd());
        let mut toda = base.clone();
        bytes(&[v], &mut toda);
        bytes(sin_ceros(&rs[..32]), &mut toda);
        bytes(sin_ceros(&rs[32..]), &mut toda);
        let mut crudo = vec![];
        lista(&toda, &mut crudo);
        let tx = json!({ "type": "0x0", "nonce": "0x9", "gasPrice": "0x1", "gas": "0x5208", "to": format!("0x{}", "35".repeat(20)),
            "value": "0x0", "input": "0xcafe", "v": format!("0x{v:x}"), "r": format!("0x{}", hex::encode(sin_ceros(&rs[..32]))),
            "s": format!("0x{}", hex::encode(sin_ceros(&rs[32..]))), "hash": format!("0x{}", hex::encode(keccak(&crudo))) });
        assert_eq!(prueba_de(&tx).firmante(), Some(wallet(&[0x46; 32])));
    }

    #[test]
    fn tipo_1_con_lista_de_acceso() {
        let clave = SigningKey::from_slice(&[5; 32]).unwrap();
        let mut base = vec![];
        for b in [&[1u8][..], &[3], &[0x10], &hex::decode("c350").unwrap(), &[0xaa; 20], &[1], &[0xde, 0xad]] {
            bytes(b, &mut base);
        }
        let acceso_json = json!([{ "address": format!("0x{}", "bb".repeat(20)), "storageKeys": [format!("0x{}", "01".repeat(32))] }]);
        acceso(Some(&acceso_json), &mut base).unwrap();
        let mut para_firmar = vec![1];
        lista(&base, &mut para_firmar);
        let (firma, rec) = clave.sign_prehash_recoverable(&keccak(&para_firmar)).unwrap();
        let rs = firma.to_bytes();
        let mut toda = base.clone();
        bytes(sin_ceros(&[u8::from(rec.is_y_odd())]), &mut toda);
        bytes(sin_ceros(&rs[..32]), &mut toda);
        bytes(sin_ceros(&rs[32..]), &mut toda);
        let mut crudo = vec![1];
        lista(&toda, &mut crudo);
        let q = |b: &[u8]| format!("0x{}", hex::encode(sin_ceros(b)));
        let tx = json!({ "type": "0x1", "chainId": "0x1", "nonce": "0x3", "gasPrice": "0x10", "gas": "0xc350",
            "to": format!("0x{}", "aa".repeat(20)), "value": "0x1", "input": "0xdead", "accessList": acceso_json,
            "yParity": if rec.is_y_odd() { "0x1" } else { "0x0" }, "r": q(&rs[..32]), "s": q(&rs[32..]),
            "hash": format!("0x{}", hex::encode(keccak(&crudo))) });
        assert_eq!(prueba_de(&tx).firmante(), Some(wallet(&[5; 32])));
        // Sin la lista de acceso, otra tx: no da el hash.
        let mut sin = tx.clone();
        sin["accessList"] = json!([]);
        assert_eq!(prueba_de(&sin), Prueba::Falsa);
    }

    #[test]
    fn lo_que_no_cierra() {
        let tx = firmada(&[7; 32], vec![1, 2, 3]);
        // Otros datos con la firma de los de verdad: no dan el hash.
        let mut otros = tx.clone();
        otros["input"] = json!("0x010204");
        assert_eq!(prueba_de(&otros), Prueba::Falsa);
        // …y si el nodo pone el hash de lo que inventó, la firma es de otra cosa: no sale la wallet.
        let mut todo = otros.clone();
        let mut sin_hash = otros.clone();
        sin_hash.as_object_mut().unwrap().remove("hash");
        todo["hash"] = json!(hash_de_campos(&otros));
        let p = prueba_de(&todo);
        assert!(matches!(p, Prueba::Firmada { .. }));
        assert_ne!(p.firmante(), Some(wallet(&[7; 32])));
        assert_eq!(prueba_de(&sin_hash), Prueba::Falsa);
        // Otro destino, otro valor u otra cadena: tampoco.
        for (k, v) in [("to", json!(format!("0x{}", "ab".repeat(20)))), ("value", json!("0x2")), ("chainId", json!("0x1"))] {
            let mut x = tx.clone();
            x[k] = v;
            assert_eq!(prueba_de(&x), Prueba::Falsa, "{k}");
        }
        // Un hash que no es el suyo.
        let mut otro_hash = tx.clone();
        otro_hash["hash"] = json!(format!("0x{}", "11".repeat(32)));
        assert_eq!(prueba_de(&otro_hash), Prueba::Falsa);
        // Paridad que no es 0 ni 1, r de más de 32 bytes, campos que faltan: falsa.
        for (k, v) in [("yParity", json!("0x2")), ("r", json!(format!("0x1{}", "0".repeat(64)))), ("nonce", Value::Null), ("gas", json!("12"))] {
            let mut x = tx.clone();
            x[k] = v;
            assert_eq!(prueba_de(&x), Prueba::Falsa, "{k}");
        }
        // Sin firma (como el índice): hay que pedirla. Otros tipos: no es un marco.
        let mut indice = tx.clone();
        for k in ["r", "s", "v", "yParity"] {
            indice.as_object_mut().unwrap().remove(k);
        }
        assert_eq!(prueba_de(&indice), Prueba::Falta);
        for t in ["0x3", "0x4", "0x7e"] {
            let mut x = tx.clone();
            x["type"] = json!(t);
            assert_eq!(prueba_de(&x), Prueba::Ajena, "{t}");
        }
    }

    /// El hash que tendría una tx con esos campos (lo que haría un nodo que inventa una entera).
    fn hash_de_campos(x: &Value) -> String {
        // Se arma igual que `armar` y se toma el Keccak de lo firmado.
        let campo = |k: &str| cantidad(&x[k]).unwrap();
        let mut base = vec![];
        for k in ["chainId", "nonce", "maxPriorityFeePerGas", "maxFeePerGas", "gas"] {
            bytes(&campo(k), &mut base);
        }
        bytes(&direccion(&x["to"]).unwrap(), &mut base);
        bytes(&campo("value"), &mut base);
        bytes(&datos(&x["input"]).unwrap(), &mut base);
        acceso(Some(&x["accessList"]), &mut base).unwrap();
        for k in ["yParity", "r", "s"] {
            bytes(&campo(k), &mut base);
        }
        let mut crudo = vec![2];
        lista(&base, &mut crudo);
        format!("0x{}", hex::encode(keccak(&crudo)))
    }
}
