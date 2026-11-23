//! phunes-mcp: los comandos de la terminal (`init`, `join`, `import`, `rooms`, `leave`) y el servidor
//! MCP (`serve`). Todo corre en un hilo: tokio de un hilo con un `LocalSet`, donde el motor deja sus
//! tareas. Lo que se dice va por stderr (stdout es el canal MCP de `serve`).

use phunes_mcp::comandos;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (comando, dir) = match comandos::leer(&args) {
        Ok(c) => c,
        Err(e) => salir_con(&e, 2),
    };
    let tokio = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(t) => t,
        Err(e) => salir_con(&format!("cannot start: {e}"), 1),
    };
    let local = tokio::task::LocalSet::new();
    if let Err(e) = local.block_on(&tokio, comandos::correr(comando, dir)) {
        salir_con(&e, 1);
    }
}

fn salir_con(error: &str, codigo: i32) -> ! {
    eprintln!("phunes-mcp: {}", error.replace(['\n', '\r'], " "));
    std::process::exit(codigo)
}
