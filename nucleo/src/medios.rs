//! Las cadenas de fábrica: las conoce el motor (sus nodos y sus índices), y las muestra la app.

/// Nombre, chain id, nodo público (probados) e índice de respaldo para
/// ponerse al día (API de Blockscout; contestan JSON con CORS abierto: Optimism, Ethereum, Base Sepolia
/// y Sepolia). El de Optimism va directo a donde hoy redirige `optimism.blockscout.com` (una
/// redirección sin CORS no le sirve a `fetch`). Gnosis quedó sin índice: `gnosis.blockscout.com`
/// redirige a un explorador que no tiene esta API.
pub const MEDIOS: &[(&str, u64, &str, Option<&str>)] = &[
    ("Base", 8453, "https://mainnet.base.org", Some("https://base.blockscout.com")),
    ("Optimism", 10, "https://mainnet.optimism.io", Some("https://explorer.optimism.io")),
    ("Arbitrum One", 42161, "https://arb1.arbitrum.io/rpc", Some("https://arbitrum.blockscout.com")),
    ("Gnosis", 100, "https://rpc.gnosischain.com", None),
    ("Polygon", 137, "https://polygon-bor-rpc.publicnode.com", Some("https://polygon.blockscout.com")),
    ("Ethereum", 1, "https://ethereum-rpc.publicnode.com", Some("https://eth.blockscout.com")),
    ("Base Sepolia (test)", 84532, "https://sepolia.base.org", Some("https://base-sepolia.blockscout.com")),
    ("Sepolia (test)", 11155111, "https://ethereum-sepolia-rpc.publicnode.com", Some("https://eth-sepolia.blockscout.com")),
    ("Anvil (local)", 31337, "http://127.0.0.1:8545", None),
];

/// El nodo de fábrica de esa cadena, si tiene.
pub fn nodo_de_fabrica(cadena: u64) -> Option<&'static str> {
    MEDIOS.iter().find(|m| m.1 == cadena).map(|m| m.2)
}
