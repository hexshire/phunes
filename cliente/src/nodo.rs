//! Pasarle a un amigo el nodo de una cadena (para hablar en cadenas que casi nadie usa): un código
//! `PHUNES-NODE:<chain id>:<url>` para copiar y pegar (o en el archivo de invitación). No es secreto,
//! y nada se guarda ni se contacta al leerlo: quien lo recibe lo ve escrito y recién al aceptar se
//! comprueba que el nodo sea de esa cadena.

pub const PREFIJO_NODO: &str = "PHUNES-NODE:";
/// Tope de la URL de un nodo (bytes).
pub const MAX_URL: usize = 512;

/// ¿Sirve como URL de un nodo? `http://` o `https://` con un host, sin espacios ni caracteres de
/// control, y hasta `MAX_URL` bytes. Cualquier otro esquema (`javascript:`, `file:`, `data:`…) no.
pub fn url_valida(url: &str) -> bool {
    let Some(resto) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let host = resto.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && url.len() <= MAX_URL && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// El código para pasar un nodo: `PHUNES-NODE:777001:https://…`.
pub fn codigo(cadena: u64, url: &str) -> String {
    format!("{PREFIJO_NODO}{cadena}:{}", url.trim())
}

/// ¿Eso quiere ser un código de nodo? (empieza como uno, esté bien o no)
pub fn parece_codigo(texto: &str) -> bool {
    texto.trim_start().get(..PREFIJO_NODO.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIJO_NODO))
}

/// Lee un código de nodo: (chain id, URL). `None` si no es uno, si la cadena no es un número (o es
/// cero) o si la URL no sirve (`url_valida`).
pub fn leer_codigo(texto: &str) -> Option<(u64, String)> {
    let t = texto.trim();
    if !parece_codigo(t) {
        return None;
    }
    let (cadena, url) = t.get(PREFIJO_NODO.len()..)?.split_once(':')?;
    let cadena = cadena.trim();
    if cadena.is_empty() || !cadena.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let cadena = cadena.parse::<u64>().ok().filter(|c| *c != 0)?;
    let url = url.trim();
    url_valida(url).then(|| (cadena, url.to_string()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn urls_que_sirven() {
        for bien in [
            "http://127.0.0.1:8599",
            "https://rpc.example.org",
            "https://rpc.example.org/v2/abc?key=1&x=y#frag",
            "https://user:pass@rpc.example.org:8443/a%20b",
            "http://[::1]:8545/",
            "https://ñandú.example/π",
        ] {
            assert!(url_valida(bien), "{bien}");
        }
        for mal in [
            "",
            "https://",
            "http:///camino",
            "https://?x=1",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hola",
            "ftp://rpc.example.org",
            "ws://rpc.example.org",
            "//rpc.example.org",
            "rpc.example.org",
            " https://rpc.example.org",
            "https://rpc.example.org/a b",
            "https://rpc.example.org/\n",
            "HTTPS://rpc.example.org",
            "javascript://rpc.example.org/%0Aalert(1)",
        ] {
            assert!(!url_valida(mal), "{mal:?}");
        }
        assert!(url_valida(&format!("https://x/{}", "a".repeat(MAX_URL - 10))));
        assert!(!url_valida(&format!("https://x/{}", "a".repeat(MAX_URL))));
    }

    #[test]
    fn codigo_ida_y_vuelta() {
        let url = "https://rpc.example.org/v2/abc?key=1&x=y:z";
        let c = codigo(777001, url);
        assert_eq!(c, "PHUNES-NODE:777001:https://rpc.example.org/v2/abc?key=1&x=y:z");
        assert_eq!(leer_codigo(&c), Some((777001, url.to_string())));
        // Con espacios alrededor y el prefijo en minúscula, también.
        assert_eq!(leer_codigo("  phunes-node:1: http://127.0.0.1:8545 \n"), Some((1, "http://127.0.0.1:8545".to_string())));
        assert_eq!(leer_codigo(&codigo(u64::MAX, "http://a")), Some((u64::MAX, "http://a".to_string())));
        assert!(parece_codigo(" Phunes-Node:lo que sea") && !parece_codigo("https://rpc") && !parece_codigo("PHUNES-NOD") && !parece_codigo(""));
        // Lo que no cierra: sin cadena, cadena que no es un número (o es cero, o no entra), sin URL, otro esquema.
        for mal in [
            "PHUNES-NODE:",
            "PHUNES-NODE::https://a",
            "PHUNES-NODE:0:https://a",
            "PHUNES-NODE:abc:https://a",
            "PHUNES-NODE:+5:https://a",
            "PHUNES-NODE:-5:https://a",
            "PHUNES-NODE:0x10:https://a",
            "PHUNES-NODE:18446744073709551616:https://a",
            "PHUNES-NODE:5",
            "PHUNES-NODE:5:",
            "PHUNES-NODE:5:javascript:alert(1)",
            "PHUNES-NODE:5:file:///etc/passwd",
            "PHUNES-NODE:https://a",
            "5:https://a",
            "https://a",
            "ñ",
        ] {
            assert_eq!(leer_codigo(mal), None, "{mal}");
        }
    }
}
