//! Lo que va a costar mandar algo, para decirlo antes de mandarlo: cuántas transacciones son y, cuando
//! el nodo contestó, la comisión de todas juntas. Lo usan la caja de escribir (un texto es siempre una
//! transacción) y las vistas previas de las notas de voz y de las imágenes, que pueden salir en varias
//! (`partes::largos`): se le pasan los largos de los marcos, uno por transacción, y devuelve la cuenta y la suma.
//!
//! La comisión sale de `cadena::costo_de_marcos`, lo mismo con que se estiman las notas de voz y las
//! imágenes: el gas de cada marco por el tope de comisión de ahora (sin la comisión de L1 de las OP).

use crate::adjunto::largo_de_marco;
use crate::cadena;
use crate::modelo::SalaLocal;
use crate::motor::con;

/// Hasta cuántos bytes de texto no se dice la comisión: lo que entraba en un mensaje antes de los
/// textos largos. Más que eso ya no es "un mensaje de los chicos".
pub const DESDE: usize = 1000;

/// Lo que va a salir: cuántas transacciones y lo que cuestan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Costo {
    pub txs: usize,
    /// La comisión de todas, como mucho (wei). `None`: no se sabe (todavía, o el nodo no contestó).
    pub wei: Option<u128>,
}

impl Costo {
    /// Una transacción, sin decir lo que cuesta: un mensaje de los chicos.
    pub const UNA: Costo = Costo { txs: 1, wei: None };

    /// "1 tx", "4 txs".
    pub fn rotulo(&self) -> String {
        format!("{} {}", self.txs, if self.txs == 1 { "tx" } else { "txs" })
    }

    /// ¿Alcanza ese saldo (`Modelo::saldos`) para mandarlo? Sin saber el costo o el saldo, sí.
    pub fn alcanza(&self, saldo: Option<u128>) -> bool {
        !matches!((self.wei, saldo), (Some(costo), Some(saldo)) if saldo < costo)
    }
}

/// Lo que va a medir en esa sala el marco (v5) de un texto de `bytes` bytes, sin comprimir (lo más que
/// puede medir). `responde`: va como respuesta a otro mensaje.
pub fn largo_de_texto(s: &SalaLocal, bytes: usize, responde: bool) -> usize {
    largo_de_marco(s, bytes, responde)
}

/// Lo que va a medir en esa sala el marco de ese texto, como sale: comprimido si así es más chico
/// (`sala5::largo_de_texto`, desde 6.4). Para decir lo que cuesta antes de mandarlo.
pub fn largo_de_este_texto(s: &SalaLocal, texto: &str, responde: bool) -> usize {
    phunes_nucleo::sala5::largo_de_texto(texto, s.lleva_llave(), responde)
}

/// Lo que cuesta mandar a esa sala un marco por cada largo de `largos` (una transacción cada uno), con
/// la comisión de ahora en la cadena donde está la sala. `None` si no hay nada que mandar, si la sala o
/// su nodo no están, o si el nodo no contestó.
pub async fn estimar(sala: u64, largos: &[usize]) -> Option<Costo> {
    if largos.is_empty() {
        return None;
    }
    let l = con(|m| m.lector(m.ver(sala)?.vivo()?.lugar.chain_id))?;
    let wei = cadena::costo_de_marcos(&l, largos).await.ok()?;
    Some(Costo { txs: largos.len(), wei: Some(wei) })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::banco::{self, ANVIL};
    use crate::banco::simulacro::esperar;
    use crate::vigia::pasada;

    #[test]
    fn rotulos_y_saldo() {
        assert_eq!(Costo::UNA.rotulo(), "1 tx");
        assert_eq!(Costo { txs: 4, wei: Some(7) }.rotulo(), "4 txs");
        assert_eq!(Costo { txs: 2, wei: None }.rotulo(), "2 txs");
        let c = Costo { txs: 1, wei: Some(1_000) };
        assert!(c.alcanza(Some(1_000)) && c.alcanza(Some(5_000)) && c.alcanza(None));
        assert!(!c.alcanza(Some(999)) && !c.alcanza(Some(0)));
        // Sin saber el costo no se frena.
        assert!(Costo::UNA.alcanza(Some(0)));
        assert_eq!(DESDE, 1000);
    }

    #[test]
    fn lo_que_cuesta() {
        let (_registro, id, _ana) = banco::con_sala_de_otro(ANVIL);
        esperar(pasada(ANVIL));
        let l = con(|m| m.lector(ANVIL)).unwrap();
        // Un texto de 12 000 bytes: un marco, una transacción, lo mismo que da `costo_estimado`.
        let largo = con(|m| largo_de_texto(m.ver(id).unwrap(), 12_000, false));
        assert!(largo > 12_000 && largo < 12_000 + 600);
        // Con respuesta, 16 bytes más en el claro: a lo sumo un escalón de relleno más.
        let con_respuesta = con(|m| largo_de_texto(m.ver(id).unwrap(), 12_000, true));
        assert!(con_respuesta >= largo && con_respuesta <= largo + 512);
        let uno = esperar(cadena::costo_estimado(&l, largo)).unwrap();
        assert!(uno > 0);
        assert_eq!(esperar(estimar(id, &[largo])), Some(Costo { txs: 1, wei: Some(uno) }));
        // Varios marcos: una transacción cada uno, y la suma de lo que cuesta cada uno.
        let otro = esperar(cadena::costo_estimado(&l, 61_488)).unwrap();
        assert_eq!(esperar(estimar(id, &[largo, 61_488, 61_488, largo])), Some(Costo { txs: 4, wei: Some(2 * uno + 2 * otro) }));
        assert_eq!(esperar(estimar(id, &[largo, 61_488, 61_488, largo])).unwrap().rotulo(), "4 txs");
        // Nada que mandar, o una sala que no está: no se sabe.
        assert_eq!(esperar(estimar(id, &[])), None);
        assert_eq!(esperar(estimar(id + 99, &[largo])), None);
        // El nodo no contesta: tampoco.
        banco::cadena(ANVIL).caida = Some("boom".into());
        assert_eq!(esperar(estimar(id, &[largo])), None);
        banco::cadena(ANVIL).caida = None;
        banco::cerrar();
    }

    #[test]
    fn un_texto_largo_cuesta_como_sale_comprimido() {
        let (_registro, id) = banco::con_sala(ANVIL);
        let largo = "Resumen: el presupuesto quedó aprobado, falta definir el proveedor. ".repeat(60);
        let corto = "hola, ¿cómo andás?";
        con(|m| {
            let s = m.ver(id).unwrap();
            // Un texto que se repite mide mucho menos de lo que mediría tal cual; uno corto, lo mismo.
            assert!(largo_de_este_texto(s, &largo, false) * 3 < largo_de_texto(s, largo.len(), false));
            assert_eq!(largo_de_este_texto(s, corto, false), largo_de_texto(s, corto.len(), false));
            // Y es lo que sale de verdad.
            let sellado = s.recorrido.sellar(&phunes_nucleo::Wallet::desde_clave(&s.mi_clave).unwrap(), "", &phunes_nucleo::sala5::Cuerpo::Texto(largo.clone()), s.lleva_llave(), None).unwrap();
            assert_eq!(sellado.datos.len(), largo_de_este_texto(s, &largo, false));
        });
        banco::cerrar();
    }
}
