//! Un anvil propio de la suite (su puerto libre, su chain id, nunca uno de fábrica de la app): se levanta,
//! se le habla por JSON-RPC (fondear wallets, minar, mirar transacciones) y se mata al soltarlo.

use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};

use crate::corrida::{Corrida, R, hasta, puerto_libre};
use crate::http;

pub struct Anvil {
    pub puerto: u16,
    pub cadena: u64,
    pub url: String,
    hijo: Child,
}

impl Anvil {
    /// Levanta `anvil --port <libre> --chain-id <cadena> --silent [extra…]` y espera que conteste.
    pub fn nuevo(c: &Corrida, cadena: u64, extra: &[String]) -> R<Anvil> {
        let puerto = puerto_libre()?;
        let log = std::fs::File::create(c.dir.join(format!("anvil_{cadena}.log"))).map_err(|e| e.to_string())?;
        let hijo = Command::new("anvil")
            .args(["--port", &puerto.to_string(), "--chain-id", &cadena.to_string(), "--silent"])
            .args(extra)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .spawn()
            .map_err(|e| format!("cannot start anvil (is Foundry installed?): {e}"))?;
        let a = Anvil { puerto, cadena, url: format!("http://127.0.0.1:{puerto}"), hijo };
        let id = hasta(30, 100, &format!("anvil on {puerto}"), || a.rpc("eth_chainId", json!([])).ok())?;
        c.igual(crate::numero(&id), Some(cadena), format!("anvil {cadena} up on port {puerto}"))?;
        Ok(a)
    }

    pub fn rpc(&self, metodo: &str, params: Value) -> R<Value> {
        http::rpc(self.puerto, metodo, params)
    }

    /// Le da 1 ETH (o `wei`) a esa wallet.
    pub fn fondear(&self, wallet: &str) -> R<()> {
        self.fondear_con(wallet, 1_000_000_000_000_000_000)
    }

    pub fn fondear_con(&self, wallet: &str, wei: u128) -> R<()> {
        self.rpc("anvil_setBalance", json!([wallet, format!("0x{wei:x}")])).map(|_| ())
    }

    pub fn bloque(&self) -> R<u64> {
        crate::numero(&self.rpc("eth_blockNumber", json!([]))?).ok_or_else(|| "odd block number".into())
    }

    /// Las transacciones mandadas (ya minadas) por esa wallet.
    pub fn nonce(&self, wallet: &str) -> R<u64> {
        crate::numero(&self.rpc("eth_getTransactionCount", json!([wallet, "latest"]))?).ok_or_else(|| "odd nonce".into())
    }

    pub fn minar(&self) -> R<()> {
        self.rpc("evm_mine", json!([])).map(|_| ())
    }

    pub fn tx(&self, hash: &str) -> R<Value> {
        self.rpc("eth_getTransactionByHash", json!([hash]))
    }

    /// Las transacciones de los bloques `desde..=hasta`: (de, a, bytes de datos).
    pub fn txs_entre(&self, desde: u64, hasta_: u64) -> R<Vec<(String, String, usize)>> {
        let mut v = vec![];
        for n in desde..=hasta_ {
            let b = self.rpc("eth_getBlockByNumber", json!([format!("0x{n:x}"), true]))?;
            for t in b["transactions"].as_array().cloned().unwrap_or_default() {
                let datos = t["input"].as_str().unwrap_or("0x").len().saturating_sub(2) / 2;
                v.push((t["from"].as_str().unwrap_or_default().to_lowercase(), t["to"].as_str().unwrap_or_default().to_lowercase(), datos));
            }
        }
        Ok(v)
    }
}

impl Drop for Anvil {
    fn drop(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}
