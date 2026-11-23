//! phunes-mcp: un servidor MCP (stdio) para que un asistente use salas de Phunes, sobre el motor
//! (`phunes_cliente`) con la plataforma nativa. Las claves viven en lo guardado de este programa
//! (cifrado con la contraseña) y nunca pasan por la conversación: las herramientas no las tocan.

pub mod comandos;
pub mod guardado;
pub mod herramientas;
pub mod servidor;
