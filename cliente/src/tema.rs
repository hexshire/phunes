//! Los temas: los colores, la fuente y el redondeo de la pantalla, en un JSON chico.
//!
//! ```json
//! {"name": "…", "colors": {"background": "#rrggbb", …}, "font": "system" | "mono" | "pixel", "radius": 0–16}
//! ```
//!
//! - `colors` lleva exactamente los colores de `COLORES` (todos, ninguno más), cada uno `#rgb`,
//!   `#rrggbb` o `#rrggbbaa`. `font` sale de una lista fija (ninguna fuente de afuera: `pixel` es la
//!   Departure Mono que trae la app). `radius`: el redondeo de las esquinas, en píxeles.
//! - Se lee estricto (`leer`): una clave que no va, una que falta, una repetida, un color que no es uno
//!   de esos tres, un nombre de más de 32 caracteres o un texto de más de `MAX_TEMA` bytes, y no entra.
//! - Lo que llega a la hoja de estilo nunca es lo que vino escrito: cada color se lee a números y se
//!   vuelve a escribir (`#rrggbbaa`), la fuente es una de las de la lista y el radio un número. Se pone
//!   con el CSSOM (`style.setProperty` en la raíz), que la política de seguridad deja (`style-src 'self'`
//!   frena el estilo en línea del HTML, no esto).
//!
//! Hay tres de fábrica, en este mismo formato (`temas/*.json`): `light`, `dark` y `classic` (el verde de
//! antes). Con `system` (lo de fábrica) no se pone nada: valen los de la hoja de estilo, que son `light`
//! y, si el sistema pide oscuro, `dark` (una prueba revisa que sean los mismos).
//!
//! El tema elegido queda sin cifrar (`LLAVE`), aparte de lo guardado: así la pantalla
//! de la contraseña ya sale con él. Son solo colores, una fuente y un número: no dice nada de las salas.
//! Los importados van en lo guardado (cifrado) y en el respaldo.
//!
//! Acá está el formato (leer, escribir, los de fábrica); aplicarlo es de la pantalla (`app/src/tema.rs`).

use serde::{Deserialize, Serialize};

/// Tope del JSON de un tema (bytes).
pub const MAX_TEMA: usize = 8 * 1024;
/// Tope del nombre de un tema (caracteres).
pub const MAX_NOMBRE: usize = 32;
/// Cuántos temas importados se guardan.
pub const MAX_TEMAS: usize = 50;
/// Lo de fábrica: seguir al sistema (claro u oscuro).
pub const SISTEMA: &str = "system";
/// Dónde queda el tema elegido, sin cifrar.
pub const LLAVE: &str = "phunes:tema";

/// Los colores de un tema, en el orden en que van en el JSON. Cada uno es la propiedad `--<nombre>` de
/// la hoja de estilo (con `-` en lugar de `_`).
pub const COLORES: [&str; 22] = [
    "background",
    "surface",
    "raised",
    "border",
    "border_strong",
    "text",
    "muted",
    "faint",
    "accent",
    "on_accent",
    "own",
    "own_text",
    "own_label",
    "other",
    "other_text",
    "other_label",
    "link",
    "selection",
    "warning",
    "danger",
    "success",
    "overlay",
];

const LIGHT: &str = include_str!("temas/light.json");
const DARK: &str = include_str!("temas/dark.json");
const CLASSIC: &str = include_str!("temas/classic.json");

/// Un color: rojo, verde, azul y opacidad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    /// `#rgb`, `#rrggbb` o `#rrggbbaa` (mayúsculas o minúsculas). Nada más: ni espacios, ni nombres, ni `rgb()`.
    pub fn leer(texto: &str) -> Option<Color> {
        let hex = texto.strip_prefix('#')?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let digito = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok();
        let par = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        match hex.len() {
            3 => Some(Color([digito(0)? * 17, digito(1)? * 17, digito(2)? * 17, 255])),
            6 => Some(Color([par(0)?, par(2)?, par(4)?, 255])),
            8 => Some(Color([par(0)?, par(2)?, par(4)?, par(6)?])),
            _ => None,
        }
    }

    /// `#rrggbb`, o `#rrggbbaa` si no es opaco: lo que va a la hoja de estilo y al JSON que se exporta.
    pub fn css(&self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
    }

    /// ¿Es oscuro? (luminancia relativa de sRGB por debajo de la mitad)
    pub fn oscuro(&self) -> bool {
        let lineal = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let [r, g, b, _] = self.0;
        0.2126 * lineal(r) + 0.7152 * lineal(g) + 0.0722 * lineal(b) < 0.18
    }
}

/// Las fuentes que puede pedir un tema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fuente {
    /// La del sistema (`system-ui`, San Francisco, Segoe UI…).
    Sistema,
    /// La monoespaciada del sistema.
    Mono,
    /// Departure Mono, la que trae la app (`fuentes/`).
    Pixel,
}

impl Fuente {
    fn leer(texto: &str) -> Option<Fuente> {
        match texto {
            "system" => Some(Fuente::Sistema),
            "mono" => Some(Fuente::Mono),
            "pixel" => Some(Fuente::Pixel),
            _ => None,
        }
    }

    pub fn nombre(&self) -> &'static str {
        match self {
            Fuente::Sistema => "system",
            Fuente::Mono => "mono",
            Fuente::Pixel => "pixel",
        }
    }
}

/// Un tema ya leído y revisado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tema {
    pub nombre: String,
    /// En el orden de `COLORES`.
    pub colores: [Color; 22],
    pub fuente: Fuente,
    /// De 0 a 16 (px).
    pub radio: u8,
}

/// El JSON tal como se acepta: estas claves y ninguna otra.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Crudo {
    name: String,
    colors: Colores,
    font: String,
    radius: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Colores {
    background: String,
    surface: String,
    raised: String,
    border: String,
    border_strong: String,
    text: String,
    muted: String,
    faint: String,
    accent: String,
    on_accent: String,
    own: String,
    own_text: String,
    own_label: String,
    other: String,
    other_text: String,
    other_label: String,
    link: String,
    selection: String,
    warning: String,
    danger: String,
    success: String,
    overlay: String,
}

impl Colores {
    /// En el orden de `COLORES`.
    fn lista(&self) -> [&str; 22] {
        [
            &self.background,
            &self.surface,
            &self.raised,
            &self.border,
            &self.border_strong,
            &self.text,
            &self.muted,
            &self.faint,
            &self.accent,
            &self.on_accent,
            &self.own,
            &self.own_text,
            &self.own_label,
            &self.other,
            &self.other_text,
            &self.other_label,
            &self.link,
            &self.selection,
            &self.warning,
            &self.danger,
            &self.success,
            &self.overlay,
        ]
    }

    fn de(c: &[Color; 22]) -> Colores {
        let s = |i: usize| c[i].css();
        Colores {
            background: s(0),
            surface: s(1),
            raised: s(2),
            border: s(3),
            border_strong: s(4),
            text: s(5),
            muted: s(6),
            faint: s(7),
            accent: s(8),
            on_accent: s(9),
            own: s(10),
            own_text: s(11),
            own_label: s(12),
            other: s(13),
            other_text: s(14),
            other_label: s(15),
            link: s(16),
            selection: s(17),
            warning: s(18),
            danger: s(19),
            success: s(20),
            overlay: s(21),
        }
    }
}

/// Lo que dice serde de un JSON que no es un tema, en pocas palabras.
fn error_de(e: &serde_json::Error) -> String {
    let texto = e.to_string();
    let entre_comillas = |t: &str| t.split('`').nth(1).map(str::to_string);
    if texto.starts_with("unknown field") {
        return format!("unknown key: {}", entre_comillas(&texto).unwrap_or_default());
    }
    if texto.starts_with("missing field") {
        return format!("missing key: {}", entre_comillas(&texto).unwrap_or_default());
    }
    if texto.starts_with("duplicate field") {
        return format!("repeated key: {}", entre_comillas(&texto).unwrap_or_default());
    }
    if texto.contains("expected u8") {
        return "radius: 0 to 16".into();
    }
    "not a theme".into()
}

/// Lee un tema (un archivo, o pegado). Estricto: ver el módulo.
pub fn leer(texto: &str) -> Result<Tema, String> {
    if texto.len() > MAX_TEMA {
        return Err("theme too large".into());
    }
    let crudo: Crudo = serde_json::from_str(texto.trim()).map_err(|e| error_de(&e))?;
    let nombre = crudo.name.trim().to_string();
    if nombre.is_empty() || nombre.chars().count() > MAX_NOMBRE || nombre.chars().any(char::is_control) {
        return Err(format!("name: 1 to {MAX_NOMBRE} characters"));
    }
    let mut colores = [Color([0, 0, 0, 255]); 22];
    for (i, valor) in crudo.colors.lista().into_iter().enumerate() {
        colores[i] = Color::leer(valor).ok_or_else(|| format!("bad colour: {}", COLORES[i]))?;
    }
    let fuente = Fuente::leer(&crudo.font).ok_or("font: system, mono or pixel")?;
    if crudo.radius > 16 {
        return Err("radius: 0 to 16".into());
    }
    Ok(Tema { nombre, colores, fuente, radio: crudo.radius })
}

impl Tema {
    /// El JSON del tema, como se exporta (y se guarda): los colores ya escritos de nuevo.
    pub fn json(&self) -> String {
        let crudo = Crudo { name: self.nombre.clone(), colors: Colores::de(&self.colores), font: self.fuente.nombre().into(), radius: self.radio };
        serde_json::to_string_pretty(&crudo).unwrap_or_default()
    }

    pub fn color(&self, nombre: &str) -> Option<Color> {
        COLORES.iter().position(|c| *c == nombre).map(|i| self.colores[i])
    }

    /// ¿Es uno de fondo oscuro?
    pub fn oscuro(&self) -> bool {
        self.colores[0].oscuro()
    }
}

/// Los de fábrica: `light`, `dark` y `classic`.
pub fn de_fabrica() -> Vec<Tema> {
    [LIGHT, DARK, CLASSIC].iter().filter_map(|t| leer(t).ok()).collect()
}

/// ¿Es el nombre de uno de fábrica (o `system`)? Un importado no puede llamarse así.
pub fn es_de_fabrica(nombre: &str) -> bool {
    nombre == SISTEMA || de_fabrica().iter().any(|t| t.nombre == nombre)
}

/// Lo que queda sin cifrar: el nombre del elegido y, si es importado, el tema.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Elegido {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme: Option<serde_json::Value>,
}

/// El texto de la llave sin cifrar para ese tema (`None` = `system`: la llave se borra).
pub fn texto_elegido(t: Option<&Tema>) -> Option<String> {
    let t = t?;
    let theme = (!es_de_fabrica(&t.nombre)).then(|| serde_json::from_str(&t.json()).ok()).flatten();
    serde_json::to_string(&Elegido { name: t.nombre.clone(), theme }).ok()
}

/// El tema que dice la llave sin cifrar (`None` = `system`, o algo que no se entiende). Se lee como
/// cualquier tema que llega: lo que haya ahí también se revisa entero.
pub fn de_texto_elegido(texto: &str) -> Option<Tema> {
    if texto.len() > 2 * MAX_TEMA {
        return None;
    }
    let e: Elegido = serde_json::from_str(texto).ok()?;
    match e.theme {
        Some(v) => leer(&v.to_string()).ok().filter(|t| t.nombre == e.name && !es_de_fabrica(&t.nombre)),
        None => de_fabrica().into_iter().find(|t| t.nombre == e.name),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn con(cambio: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut v: serde_json::Value = serde_json::from_str(LIGHT).unwrap();
        cambio(&mut v);
        v.to_string()
    }

    #[test]
    fn los_de_fabrica() {
        let t = de_fabrica();
        assert_eq!(t.iter().map(|t| t.nombre.as_str()).collect::<Vec<_>>(), ["light", "dark", "classic"]);
        assert_eq!(t.iter().map(|t| (t.fuente, t.radio, t.oscuro())).collect::<Vec<_>>(), [(Fuente::Sistema, 12, false), (Fuente::Sistema, 12, true), (Fuente::Pixel, 0, true)]);
        // classic es el verde de antes: la paleta de la versión 5.4.
        let c = &t[2];
        for (nombre, color) in [("background", "#040b06"), ("surface", "#0a1e10"), ("text", "#b8ffc4"), ("accent", "#39ff6a"), ("warning", "#ffbf3f"), ("danger", "#ff5a4e")] {
            assert_eq!(c.color(nombre).unwrap().css(), color, "{nombre}");
        }
        // Cada uno sale igual de su propio JSON exportado.
        for tema in &t {
            assert_eq!(leer(&tema.json()).as_ref(), Ok(tema));
            assert!(es_de_fabrica(&tema.nombre));
        }
        assert!(es_de_fabrica(SISTEMA) && !es_de_fabrica("ocean"));
    }

    /// El ejemplo de la documentación (`docs/themes.md`) es un tema que entra, con todos los colores en el
    /// orden de `COLORES`.
    #[test]
    fn el_ejemplo_de_la_documentacion() {
        let pagina = include_str!("../../docs/themes.md");
        let desde = pagina.find("## Format").unwrap();
        let bloque = &pagina[desde..];
        let (i, j) = (bloque.find("```json\n").unwrap() + 8, bloque.find("\n```\n").unwrap());
        let t = leer(&bloque[i..j]).unwrap();
        assert_eq!((t.nombre.as_str(), t.fuente, t.radio), ("ocean", Fuente::Mono, 6));
        let claves: Vec<&str> = bloque[i..j].lines().filter_map(|l| l.trim().strip_prefix('"')?.split('"').next()).filter(|k| COLORES.contains(k)).collect();
        assert_eq!(claves, COLORES);
        assert!(!es_de_fabrica(&t.nombre));
    }

    #[test]
    fn colores() {
        assert_eq!(Color::leer("#fff"), Some(Color([255, 255, 255, 255])));
        assert_eq!(Color::leer("#0A1e10"), Some(Color([10, 30, 16, 255])));
        assert_eq!(Color::leer("#00000080"), Some(Color([0, 0, 0, 128])));
        for malo in ["", "#", "fff", "#ff", "#ffff", "#fffff", "#fffffff", "#gggggg", "red", "#fff ", " #fff", "#ff ff ff", "rgb(0,0,0)", "#ffffff;", "#+1+2+3"] {
            assert_eq!(Color::leer(malo), None, "{malo:?}");
        }
        assert_eq!((Color([1, 2, 3, 255]).css(), Color([1, 2, 3, 4]).css()), ("#010203".to_string(), "#01020304".to_string()));
        assert!(Color([16, 19, 23, 255]).oscuro() && !Color([237, 240, 244, 255]).oscuro());
    }

    #[test]
    fn lo_que_no_es_un_tema() {
        // Bien: con colores cortos y largos, mayúsculas, otro nombre y otra fuente.
        let bien = con(|v| {
            v["name"] = "Ocean breeze".into();
            v["colors"]["accent"] = "#0AF".into();
            v["colors"]["overlay"] = "#00000080".into();
            v["font"] = "mono".into();
            v["radius"] = 16.into();
        });
        let t = leer(&bien).unwrap();
        assert_eq!((t.nombre.as_str(), t.color("accent").unwrap().css(), t.color("overlay").unwrap().css(), t.fuente, t.radio), ("Ocean breeze", "#00aaff".to_string(), "#00000080".to_string(), Fuente::Mono, 16));
        // Una clave de más, una que falta, una repetida: no.
        assert_eq!(leer(&con(|v| v["extra"] = 1.into())).err().as_deref(), Some("unknown key: extra"));
        assert_eq!(leer(&con(|v| v["colors"]["shadow"] = "#000".into())).err().as_deref(), Some("unknown key: shadow"));
        assert_eq!(leer(&con(|v| { v["colors"].as_object_mut().unwrap().remove("link"); })).err().as_deref(), Some("missing key: link"));
        assert_eq!(leer(&con(|v| { v.as_object_mut().unwrap().remove("font"); })).err().as_deref(), Some("missing key: font"));
        let repetida = LIGHT.replacen("\"radius\": 12", "\"radius\": 12, \"radius\": 3", 1);
        assert_eq!(leer(&repetida).err().as_deref(), Some("repeated key: radius"));
        // Colores que no son colores; y lo que intenta meterse en la hoja de estilo.
        for malo in ["red", "#12345", "rgb(1,2,3)", "red;background:url(x)", "#fff;background:url(https://x/y)", "#fff}body{display:none", "var(--text)", "#ffffff!important"] {
            assert_eq!(leer(&con(|v| v["colors"]["text"] = malo.into())).err().as_deref(), Some("bad colour: text"), "{malo}");
        }
        assert_eq!(leer(&con(|v| v["colors"]["text"] = 255.into())).err().as_deref(), Some("not a theme"));
        // Fuente de afuera, radio fuera de rango, nombre vacío o largo.
        for fuente in ["Comic Sans", "url(x)", "Departure Mono", ""] {
            assert_eq!(leer(&con(|v| v["font"] = fuente.into())).err().as_deref(), Some("font: system, mono or pixel"));
        }
        for radio in [serde_json::json!(17), serde_json::json!(-1), serde_json::json!(4.5), serde_json::json!("4"), serde_json::json!(300)] {
            assert!(leer(&con(|v| v["radius"] = radio.clone())).is_err(), "{radio}");
        }
        assert_eq!(leer(&con(|v| v["radius"] = 17.into())).err().as_deref(), Some("radius: 0 to 16"));
        for nombre in ["", "   ", &"x".repeat(33), "a\nb"] {
            assert_eq!(leer(&con(|v| v["name"] = nombre.into())).err().as_deref(), Some("name: 1 to 32 characters"), "{nombre:?}");
        }
        assert!(leer(&con(|v| v["name"] = "ñ".repeat(32).into())).is_ok());
        // Grande, vacío, basura, otra cosa.
        let grande = con(|v| v["name"] = "x".into()).replacen('{', &format!("{{{}", " ".repeat(MAX_TEMA)), 1);
        assert_eq!(leer(&grande).err().as_deref(), Some("theme too large"));
        for basura in ["", "{}", "[]", "null", "hola", "{\"name\": \"x\"}"] {
            assert!(leer(basura).is_err(), "{basura}");
        }
    }

    #[test]
    fn el_elegido_sin_cifrar() {
        let fabrica = de_fabrica();
        // De fábrica: solo el nombre. `system`: nada.
        assert_eq!(texto_elegido(Some(&fabrica[1])).as_deref(), Some(r#"{"name":"dark"}"#));
        assert_eq!(texto_elegido(None), None);
        assert_eq!(de_texto_elegido(r#"{"name":"dark"}"#), Some(fabrica[1].clone()));
        // Importado: con el tema, que se vuelve a revisar al leerlo.
        let propio = leer(&con(|v| v["name"] = "ocean".into())).unwrap();
        let texto = texto_elegido(Some(&propio)).unwrap();
        assert_eq!(de_texto_elegido(&texto), Some(propio.clone()));
        let tocado = texto.replace("#2e6be6", "red;x:url(y)");
        assert_eq!(de_texto_elegido(&tocado), None);
        // Un nombre que no es el del tema que trae, o un tema que dice ser de fábrica: no.
        assert_eq!(de_texto_elegido(&texto.replacen("\"name\":\"ocean\"", "\"name\":\"other\"", 1)), None);
        let falso_light = format!(r#"{{"name":"light","theme":{}}}"#, con(|v| v["colors"]["text"] = "#ff0000".into()));
        assert_eq!(de_texto_elegido(&falso_light), None);
        for basura in ["", "x", "{}", r#"{"name":"nadie"}"#, r#"{"name":"dark","otra":1}"#] {
            assert_eq!(de_texto_elegido(basura), None, "{basura}");
        }
    }
}
