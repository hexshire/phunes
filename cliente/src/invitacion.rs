//! El archivo de invitación (`<sala>.phunes`), para pasarle una sala a alguien que no sabe qué es un
//! hash: un archivo de texto con la invitación en un renglón y, si la cadena de la sala solo se lee con
//! un nodo propio, el código `PHUNES-NODE:` de ese nodo en el siguiente. Como la invitación, es la clave de
//! la sala. Acá no se guarda ni se contacta nada: el nodo recién se comprueba al aceptar (`join`).

use phunes_nucleo::sala5::PREFIJO_SALA5;

use crate::cadena::R;
use crate::{modelo, nodo};

/// Cómo termina el nombre del archivo.
pub const EXTENSION: &str = ".phunes";
/// Tope de un archivo de invitación (bytes): uno de verdad no llega a 1 kB.
pub const MAX_ARCHIVO: usize = 8 * 1024;
/// El nombre del archivo cuando el de la sala no deja nada que sirva.
const SIN_NOMBRE: &str = "invite";
const ERROR: &str = "invite has an error";

/// Los nombres que Windows no deja usar (con cualquier extensión).
const RESERVADOS: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3",
    "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// ¿Ese carácter no puede ir en el nombre de un archivo? Los de control, los que parten una ruta o
/// tienen otro uso en algún sistema, y los que dan vuelta el sentido del texto.
fn prohibido(c: char) -> bool {
    c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// El nombre del archivo de invitación de una sala: su nombre (como la llamaste) y `.phunes`. Lo que
/// un sistema de archivos no acepta se cambia por `-`; sin puntos ni espacios a los lados; si no queda
/// nada (o queda un nombre que Windows reserva), `invite.phunes`.
pub fn nombre_de_archivo(sala: &str) -> String {
    let limpio: String = sala.chars().map(|c| if prohibido(c) { '-' } else { c }).take(64).collect();
    let base = limpio.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let antes_del_punto = base.split('.').next().unwrap_or_default().trim_end();
    let sirve = !base.is_empty() && base.chars().any(|c| c != '-') && !RESERVADOS.iter().any(|r| r.eq_ignore_ascii_case(antes_del_punto));
    format!("{}{EXTENSION}", if sirve { base } else { SIN_NOMBRE })
}

/// Lo que va adentro del archivo: la invitación y, con `nodo` (cadena y URL de un nodo que sirve), su
/// código en el renglón siguiente.
pub fn texto_de_archivo(invitacion: &str, nodo: Option<(u64, &str)>) -> String {
    match nodo.filter(|(cadena, url)| *cadena != 0 && nodo::url_valida(url.trim())) {
        Some((cadena, url)) => format!("{}\n{}\n", invitacion.trim(), nodo::codigo(cadena, url)),
        None => format!("{}\n", invitacion.trim()),
    }
}

/// Lo que trae un archivo de invitación.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archivo {
    /// La invitación, ya verificada (`modelo::leer_invitacion`).
    pub invitacion: String,
    /// La URL del nodo que vino con ella, si su código es de la cadena de la invitación.
    pub nodo: Option<String>,
}

/// La invitación que hay en esa palabra, si hay: desde su prefijo (`PHUNES:`, en mayúscula o no) y
/// hasta donde siguen letras y números (lo pegado adelante o atrás queda afuera).
fn invitacion_en(palabra: &str) -> Option<&str> {
    let desde = palabra.to_ascii_uppercase().find(PREFIJO_SALA5)?;
    let cuerpo = palabra.get(desde + PREFIJO_SALA5.len()..)?;
    let largo = cuerpo.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(cuerpo.len());
    palabra.get(desde..desde + PREFIJO_SALA5.len() + largo)
}

/// Lee el texto de un archivo de invitación. Aguanta lo que le pueda haber pasado en el camino: una
/// marca de orden de bytes al principio, renglones de Windows, y texto de más antes o después (la
/// invitación es la primera palabra que trae una que sirve). Si no hay una invitación que cierre, o el archivo
/// pasa de `MAX_ARCHIVO`, el error de siempre (`invite has an error`). El nodo es opcional: un código
/// roto, o de otra cadena que la de la invitación, se deja de lado.
pub fn leer_archivo(texto: &str) -> R<Archivo> {
    if texto.len() > MAX_ARCHIVO {
        return Err(ERROR.into());
    }
    let texto = texto.trim_start_matches('\u{feff}');
    // La primera que sirve: "Phunes:" en el texto de un mail no es una invitación.
    let (invitacion, leida) = texto.split_whitespace().filter_map(invitacion_en).find_map(|i| Some((i, modelo::leer_invitacion(i).ok()?))).ok_or(ERROR)?;
    let cadena = leida.tramos.last().ok_or(ERROR)?.lugar.chain_id;
    let nodo = texto.split_whitespace().filter_map(nodo::leer_codigo).find(|(c, _)| *c == cadena).map(|(_, url)| url);
    Ok(Archivo { invitacion: invitacion.to_string(), nodo })
}

#[cfg(test)]
mod pruebas {
    use phunes_nucleo::sala5::Recorrido;

    use super::*;

    /// Una invitación de verdad en esa cadena.
    fn invitacion(cadena: u64) -> String {
        Recorrido::nueva(cadena, 100).unwrap().invitacion().unwrap().to_string()
    }

    #[test]
    fn nombres_de_archivo() {
        for (sala, archivo) in [
            ("amigos", "amigos.phunes"),
            ("  Los del 5º B  ", "Los del 5º B.phunes"),
            ("ñandú 🦙", "ñandú 🦙.phunes"),
            ("a/b\\c:d*e?f\"g<h>i|j", "a-b-c-d-e-f-g-h-i-j.phunes"),
            ("../../etc/passwd", "-..-etc-passwd.phunes"),
            ("..", "invite.phunes"),
            (".oculto", "oculto.phunes"),
            ("fin con punto. ", "fin con punto.phunes"),
            ("sala.phunes", "sala.phunes.phunes"),
            ("", "invite.phunes"),
            ("   ", "invite.phunes"),
            ("///", "invite.phunes"),
            ("con\ttab\ny\0nulo", "con-tab-y-nulo.phunes"),
            ("txt.\u{202e}senuhp", "txt.-senuhp.phunes"),
            ("CON", "invite.phunes"),
            ("nul", "invite.phunes"),
            ("com1.cosas", "invite.phunes"),
            ("LPT9 ", "invite.phunes"),
            ("CONSOLA", "CONSOLA.phunes"),
            ("COM10", "COM10.phunes"),
        ] {
            assert_eq!(nombre_de_archivo(sala), archivo, "{sala:?}");
        }
        // Un nombre de sala tiene hasta 32 caracteres; uno más largo se corta.
        assert_eq!(nombre_de_archivo(&"x".repeat(32)), format!("{}.phunes", "x".repeat(32)));
        assert_eq!(nombre_de_archivo(&"ñ".repeat(200)), format!("{}.phunes", "ñ".repeat(64)));
        // Siempre termina igual y nunca trae una barra ni un carácter de control.
        for sala in ["a", "/", "\\x\\", "\u{7f}", "a\r\nb", "C:\\Users\\x", "~/.ssh/id"] {
            let n = nombre_de_archivo(sala);
            assert!(n.ends_with(EXTENSION) && n.len() > EXTENSION.len() && !n.starts_with('.') && !n.chars().any(prohibido), "{n:?}");
        }
    }

    #[test]
    fn archivo_ida_y_vuelta() {
        let v5 = invitacion(777001);
        let url = "http://127.0.0.1:8599";
        // Sin nodo: un renglón. Con nodo: dos.
        assert_eq!(texto_de_archivo(&v5, None), format!("{v5}\n"));
        assert_eq!(texto_de_archivo(&v5, Some((777001, url))), format!("{v5}\nPHUNES-NODE:777001:{url}\n"));
        assert_eq!(leer_archivo(&texto_de_archivo(&v5, None)), Ok(Archivo { invitacion: v5.clone(), nodo: None }));
        assert_eq!(leer_archivo(&texto_de_archivo(&v5, Some((777001, url)))), Ok(Archivo { invitacion: v5.clone(), nodo: Some(url.into()) }));
        // Un nodo que no sirve como URL (o sin cadena) no se escribe.
        for malo in [(777001, "javascript:alert(1)"), (777001, ""), (777001, "rpc.example.org"), (0, url)] {
            assert_eq!(texto_de_archivo(&v5, Some(malo)), format!("{v5}\n"), "{malo:?}");
        }
        // El archivo es chico: entra de sobra en el tope.
        assert!(texto_de_archivo(&v5, Some((u64::MAX, &format!("https://x/{}", "a".repeat(nodo::MAX_URL - 10))))).len() < MAX_ARCHIVO / 4);
    }

    #[test]
    fn archivo_maltratado() {
        let v5 = invitacion(777001);
        let url = "https://rpc.example.org/v2/abc?key=1&x=y";
        let bien = Ok(Archivo { invitacion: v5.clone(), nodo: Some(url.to_string()) });
        let sola = Ok(Archivo { invitacion: v5.clone(), nodo: None });
        let nodo = format!("PHUNES-NODE:777001:{url}");
        // Marca de orden de bytes, renglones de Windows, espacios, renglones vacíos, sin salto al final.
        assert_eq!(leer_archivo(&format!("\u{feff}{v5}\r\n{nodo}\r\n")), bien);
        assert_eq!(leer_archivo(&format!("\n\n   {v5}   \n\n\t{nodo}\t\n\n")), bien);
        assert_eq!(leer_archivo(&format!("{v5}\n{nodo}")), bien);
        assert_eq!(leer_archivo(&format!("{v5} {nodo}")), bien);
        assert_eq!(leer_archivo(&v5), sola);
        // Texto de más, antes y después (un mail reenviado, una firma), y cosas pegadas a la invitación.
        assert_eq!(leer_archivo(&format!("Hi! Open this with Phunes:\r\n\r\n{v5}\r\n{nodo}\r\n\r\n-- \r\nsent from my phone\r\n")), bien);
        assert_eq!(leer_archivo(&format!("invite: \"{v5}\", node: {nodo}")), bien);
        assert_eq!(leer_archivo(&format!("<{v5}>")), sola);
        assert_eq!(leer_archivo(&format!("Phunes: {v5}")), sola);
        assert_eq!(leer_archivo(&format!("PHUNES:hola {v5}")), sola);
        // En minúscula, como quedó escrita (quien la lee no distingue).
        let minus = v5.to_lowercase();
        assert_eq!(leer_archivo(&format!("{minus}\n{}", nodo.replace("PHUNES-NODE", "phunes-node"))), Ok(Archivo { invitacion: minus, nodo: Some(url.to_string()) }));
        // El orden no importa; con dos invitaciones, la primera.
        assert_eq!(leer_archivo(&format!("{nodo}\n{v5}\n")), bien);
        let otra = invitacion(777001);
        assert_eq!(leer_archivo(&format!("{otra}\n{v5}\n")).map(|a| a.invitacion), Ok(otra));
        // El nodo: solo el de la cadena de la invitación. Otro, o uno roto, se deja de lado (la invitación sirve igual).
        for malo in ["PHUNES-NODE:1:https://rpc.example.org", "PHUNES-NODE:777001:javascript:alert(1)", "PHUNES-NODE:777001:", "PHUNES-NODE:", "PHUNES-NODE:abc:https://a", "https://rpc.example.org"] {
            assert_eq!(leer_archivo(&format!("{v5}\n{malo}\n")), sola, "{malo}");
        }
        assert_eq!(leer_archivo(&format!("{v5}\nPHUNES-NODE:1:https://otra.example\n{nodo}\n")), bien);

        // Sin invitación, con una rota, o vacío: el error de siempre.
        let error = Err("invite has an error".to_string());
        let cortada = &v5[..v5.len() - 2];
        let cambiada = format!("{}{}", &v5[..v5.len() - 1], if v5.ends_with('0') { '1' } else { '0' });
        for malo in ["", " \r\n ", "hello", "PHUNES:", "PHUNES:zz", "PHUNES4:00", &nodo, cortada, &cambiada, &format!("{v5}00"), &format!("{v5}{v5}"), "\u{feff}", "\0\0\0"] {
            assert_eq!(leer_archivo(malo), error, "{:?}", malo.chars().take(30).collect::<String>());
        }
        // Partida en dos renglones no es una invitación (va en uno).
        assert_eq!(leer_archivo(&format!("{}\n{}", &v5[..100], &v5[100..])), error);
        // Más de 8 kB: no se lee, aunque adentro haya una invitación buena.
        let relleno = "x".repeat(MAX_ARCHIVO);
        assert_eq!(leer_archivo(&format!("{v5}\n{relleno}")), error);
        let justo = format!("{v5}\n{}", "x".repeat(MAX_ARCHIVO - v5.len() - 1));
        assert_eq!((justo.len(), leer_archivo(&justo)), (MAX_ARCHIVO, sola.clone()));
        assert_eq!(leer_archivo(&format!("{justo}x")), error);
        // Lo que no es texto (bytes sueltos leídos como UTF-8 con reemplazos) tampoco revienta.
        assert_eq!(leer_archivo(&String::from_utf8_lossy(&[0xff, 0xfe, 0x00, 0x48, 0x80, 0x99])), error);
    }
}
