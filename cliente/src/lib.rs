//! phunes-cliente, el motor de Phunes sin pantalla: el estado y sus reglas, lo guardado (cifrado con
//! la contraseña), el respaldo, la lectura de las cadenas (una tarea por cadena; el remitente de cada tx
//! sale de su firma, no del nodo), las colas de envío (una por wallet), las acciones, los adjuntos en
//! varias transacciones, el JPEG, la firma EIP-1559, lo que cuesta mandar y el formato (Markdown) de los
//! textos.
//!
//! Lo que depende de dónde corre (pedidos HTTP, reloj, tareas, lo guardado) lo pone cada uno con
//! `plataforma::instalar`: la app y el MCP (`nativo`, con tokio) o las pruebas (`banco`). La pantalla se
//! entera de lo que pasa por un `motor::Oyente`.

pub mod adjunto;
#[cfg(any(test, feature = "banco"))]
pub mod banco;
pub mod cadena;
pub mod costo;
pub mod envio;
pub mod formato;
pub mod imagen;
pub mod invitacion;
pub mod jpeg;
pub mod manual;
pub mod modelo;
pub mod motor;
#[cfg(feature = "nativo")]
pub mod nativo;
pub mod nodo;
pub mod partes;
pub mod plataforma;
pub mod red;
pub mod remitente;
pub mod tema;
pub mod tx;
pub mod vigia;
