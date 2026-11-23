//! El conductor de las pruebas de punta a punta: la app sin
//! ventana, manejada por órdenes en JSON (`phunes_app::conductor`).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = phunes_app::conductor::correr(&args) {
        eprintln!("conductor: {e}");
        std::process::exit(1);
    }
}
