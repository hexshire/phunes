//! JSON-RPC a los nodos, los GET y el reloj, por la plataforma (`plataforma`). Sin wallet externa: el
//! motor firma solo.
//!
//! Todo pedido tiene un tope de tiempo: ninguno puede colgar una pasada ni la cola de envío. Al vencer,
//! el error es `timeout`.

use serde_json::Value;

use crate::plataforma;

/// Tope de un pedido (ms).
const ESPERA: u32 = 8_000;
/// Tope de los pedidos que llevan el marco entero.
const ESPERA_LARGA: u32 = 30_000;
/// El texto del error cuando vence el tope.
pub const VENCIDO: &str = "timeout";

fn espera_de(metodo: &str) -> u32 {
    if matches!(metodo, "eth_estimateGas" | "eth_sendRawTransaction") { ESPERA_LARGA } else { ESPERA }
}

/// Milisegundos desde 1970.
pub fn ahora_ms() -> f64 {
    plataforma::ahora_ms()
}

/// Espera `ms` milisegundos.
pub async fn dormir(ms: u32) {
    plataforma::actual().dormir(ms).await;
}

/// Un nodo de una cadena, por URL.
#[derive(Clone)]
pub struct Lector(pub String);

impl Lector {
    pub async fn pedir(&self, metodo: &str, params: Value) -> Result<Value, String> {
        plataforma::actual().rpc(&self.0, metodo, params, espera_de(metodo)).await
    }
}

/// GET que devuelve JSON (el índice de respaldo, Blockscout).
pub async fn get_json(url: &str) -> Result<Value, String> {
    plataforma::actual().get_json(url, ESPERA).await
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_pedidos_con_el_marco_esperan_mas() {
        assert_eq!(espera_de("eth_getBalance"), 8_000);
        assert_eq!(espera_de("eth_blockNumber"), 8_000);
        assert_eq!(espera_de("eth_estimateGas"), 30_000);
        assert_eq!(espera_de("eth_sendRawTransaction"), 30_000);
    }
}
