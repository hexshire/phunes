//! Una invitación v5 para las pruebas: `cargo run -p phunes-nucleo --example inv5 -- <cadena> <bloque>`.
use phunes_nucleo::sala5::Recorrido;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = Recorrido::nueva(a[1].parse().expect("cadena"), a[2].parse().expect("bloque")).expect("sala");
    println!("{}", r.invitacion().expect("invitación").as_str());
}
