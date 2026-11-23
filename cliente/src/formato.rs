//! El formato de los mensajes de texto: un subconjunto de Markdown, de texto a un árbol chico.
//!
//! - En un renglón: `**negrita**`, `*cursiva*` y `_cursiva_`, `__subrayado__` (como en Discord: Markdown
//!   no tiene subrayado), `~~tachado~~` y `` `código` `` (con una, dos o tres comillas invertidas). Se
//!   anidan. Una marca sin su par, o mal cerrada, queda como texto. Ninguna cruza un salto de línea.
//! - Renglones enteros: `> cita`, `- ítem` y `* ítem`, y bloques de código entre dos renglones de tres
//!   comillas invertidas (la palabra que siga a las primeras, el lenguaje, no se muestra). Un bloque sin
//!   cerrar queda como texto.
//! - `\` antes de una marca (`\*`, `\_`, `\~`, `` \` ``, `\>`, `\-`, `\\`) la deja como texto.
//! - No hay títulos, tablas, HTML, imágenes ni links: una dirección (`https://…`) es texto y nada más,
//!   y adentro de ella nada es una marca (se ve y se copia entera). Títulos (`#`, `##`, `###`) solo hay
//!   en un documento (`analizar_documento`: el manual), nunca en un mensaje.
//!
//! `analizar` es una función pura, total (no entra en pánico ni se queda dando vueltas con ningún
//! texto) y de tiempo lineal: cada marca se mira una vez y la pila de marcas abiertas tiene a lo sumo
//! una de cada clase. Quien dibuja arma elementos a partir del árbol; el texto nunca se interpreta como
//! HTML. `texto_plano` es lo mismo en un renglón y sin marcas, para donde un mensaje se ve resumido.
//!
//! La usan la app (`app/`, arma texto de egui) y el MCP: por eso vive en el motor.

/// Un pedazo de un renglón.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trozo {
    /// Texto común. Dentro de un párrafo o de una cita puede traer saltos de línea.
    Texto(String),
    /// Código en el renglón: su contenido, tal cual.
    Codigo(String),
    Negrita(Vec<Trozo>),
    Cursiva(Vec<Trozo>),
    Subrayado(Vec<Trozo>),
    Tachado(Vec<Trozo>),
}

/// Una parte de un mensaje, de arriba abajo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bloque {
    /// Renglones seguidos de texto (los saltos de línea van adentro, en sus `Trozo::Texto`).
    Parrafo(Vec<Trozo>),
    /// Un bloque de código: sus renglones, tal cual.
    Codigo(String),
    /// Renglones seguidos que empiezan con `> `.
    Cita(Vec<Trozo>),
    /// Renglones seguidos que empiezan con `- ` o `* `: un ítem cada uno.
    Lista(Vec<Vec<Trozo>>),
}

/// Lo que abre y cierra un bloque de código.
const VALLA: &str = "```";
/// Lo que `\` deja como texto.
const ESCAPABLES: [char; 7] = ['\\', '*', '_', '~', '`', '>', '-'];
/// Los caracteres que pueden empezar algo dentro de un renglón.
const ESPECIALES: [char; 5] = ['\\', '`', '*', '_', '~'];

/// Las marcas que se abren y se cierran dentro de un renglón.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marca {
    /// `**`
    Negrita,
    /// `*`
    CursivaA,
    /// `__`
    Subrayado,
    /// `_`
    CursivaG,
    /// `~~`
    Tachado,
}

impl Marca {
    fn texto(self) -> &'static str {
        match self {
            Marca::Negrita => "**",
            Marca::CursivaA => "*",
            Marca::Subrayado => "__",
            Marca::CursivaG => "_",
            Marca::Tachado => "~~",
        }
    }

    fn trozo(self, hijos: Vec<Trozo>) -> Trozo {
        match self {
            Marca::Negrita => Trozo::Negrita(hijos),
            Marca::CursivaA | Marca::CursivaG => Trozo::Cursiva(hijos),
            Marca::Subrayado => Trozo::Subrayado(hijos),
            Marca::Tachado => Trozo::Tachado(hijos),
        }
    }
}

/// Agrega texto: si lo último ya era texto, sigue ahí (no quedan dos textos seguidos).
fn empujar_texto(a: &mut Vec<Trozo>, texto: &str) {
    if texto.is_empty() {
        return;
    }
    match a.last_mut() {
        Some(Trozo::Texto(t)) => t.push_str(texto),
        _ => a.push(Trozo::Texto(texto.to_string())),
    }
}

fn empujar(a: &mut Vec<Trozo>, trozos: Vec<Trozo>) {
    for t in trozos {
        match t {
            Trozo::Texto(texto) => empujar_texto(a, &texto),
            otro => a.push(otro),
        }
    }
}

/// Los signos que, al final de una dirección, no son parte de ella (`**https://example.org**.`).
const FIN_DE_DIRECCION: [char; 15] = ['?', '!', '.', ',', ':', ';', '*', '_', '~', '`', ')', ']', '}', '\'', '"'];

/// Los tramos de un renglón que son direcciones (`https://…`, o con otro esquema, hasta el próximo
/// blanco y sin los signos del final): adentro de una dirección nada es una marca, así que se ve y se
/// copia entera, con sus `_` y sus `*`. Van en orden y no se pisan.
fn direcciones(renglon: &str) -> Vec<(usize, usize)> {
    let mut tramos = vec![];
    let mut desde = 0;
    while let Some(resto) = renglon.get(desde..)
        && let Some(p) = resto.find("://").map(|p| desde + p)
    {
        // El esquema: lo que hay pegado antes, de letras, números, `+`, `.` y `-`.
        let es_de_esquema = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-');
        let inicio = renglon[..p].rfind(|c: char| !es_de_esquema(c)).map_or(0, |i| i + renglon[i..].chars().next().map_or(1, char::len_utf8));
        let blanco = renglon[p..].find(char::is_whitespace).map_or(renglon.len(), |b| p + b);
        let fin = renglon[..blanco].trim_end_matches(FIN_DE_DIRECCION).len();
        if inicio < p && fin > p + 3 {
            tramos.push((inicio, fin));
        }
        desde = blanco.max(p + 3);
    }
    tramos
}

/// Una marca abierta y lo que lleva adentro hasta ahora.
struct Abierta {
    marca: Marca,
    hijos: Vec<Trozo>,
}

/// Un renglón a medio leer: lo ya armado, las marcas abiertas (de afuera hacia adentro) y, por clase
/// de marca, en qué lugar de la pila está abierta (cada clase, a lo sumo una vez).
struct Renglon {
    raiz: Vec<Trozo>,
    pila: Vec<Abierta>,
    donde: [Option<usize>; 5],
}

fn es_blanco(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

/// Un signo: lo que no es letra, número ni blanco.
fn es_signo(c: Option<char>) -> bool {
    c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace())
}

impl Renglon {
    fn destino(&mut self) -> &mut Vec<Trozo> {
        match self.pila.last_mut() {
            Some(a) => &mut a.hijos,
            None => &mut self.raiz,
        }
    }

    fn texto(&mut self, texto: &str) {
        empujar_texto(self.destino(), texto);
    }

    fn abierta(&self, marca: Marca) -> Option<usize> {
        self.donde[marca as usize]
    }

    fn abrir(&mut self, marca: Marca) {
        self.donde[marca as usize] = Some(self.pila.len());
        self.pila.push(Abierta { marca, hijos: vec![] });
    }

    /// Cierra esa marca. Las que quedaron abiertas adentro de ella no tenían par: vuelven a ser texto.
    fn cerrar(&mut self, marca: Marca) {
        let Some(lugar) = self.donde[marca as usize].take() else { return };
        let sueltas: Vec<Abierta> = self.pila.drain(lugar + 1..).collect();
        let Some(mut cerrada) = self.pila.pop() else { return };
        for suelta in sueltas {
            self.donde[suelta.marca as usize] = None;
            empujar_texto(&mut cerrada.hijos, suelta.marca.texto());
            empujar(&mut cerrada.hijos, suelta.hijos);
        }
        if cerrada.hijos.is_empty() {
            // Sin nada adentro no es una marca.
            let literal = marca.texto().repeat(2);
            self.texto(&literal);
        } else {
            let trozo = marca.trozo(cerrada.hijos);
            self.destino().push(trozo);
        }
    }

    /// Una marca de las que están en una corrida: cierra la suya si está abierta y acá se puede cerrar;
    /// si no, la abre si acá se puede abrir; si no, es texto.
    fn unidad(&mut self, marca: Marca, abre: bool, cierra: bool) {
        match self.abierta(marca) {
            Some(_) if cierra => self.cerrar(marca),
            None if abre => self.abrir(marca),
            _ => self.texto(marca.texto()),
        }
    }

    /// `n` veces `c` (`*`, `_` o `~`) seguidas, entre `previo` y `sigue` (`None` = el borde del renglón).
    /// Una sola es la marca simple; dos, la doble; tres, las dos juntas. Lo demás es texto.
    fn corrida(&mut self, c: char, n: usize, previo: Option<char>, sigue: Option<char>) {
        let (simple, doble) = match c {
            '*' => (Some(Marca::CursivaA), Marca::Negrita),
            '_' => (Some(Marca::CursivaG), Marca::Subrayado),
            _ => (None, Marca::Tachado),
        };
        if n > 3 || (simple.is_none() && n != 2) {
            let literal = c.to_string().repeat(n);
            return self.texto(&literal);
        }
        // Como en CommonMark: abre lo que está pegado a lo que sigue, cierra lo que está pegado a lo anterior.
        let izquierda = !es_blanco(sigue) && (!es_signo(sigue) || es_blanco(previo) || es_signo(previo));
        let derecha = !es_blanco(previo) && (!es_signo(previo) || es_blanco(sigue) || es_signo(sigue));
        // El guion bajo no cuenta en el medio de una palabra (`un_nombre_asi`).
        let (abre, cierra) = match c {
            '_' => (izquierda && (!derecha || es_signo(previo)), derecha && (!izquierda || es_signo(sigue))),
            _ => (izquierda, derecha),
        };
        match (n, simple) {
            (1, Some(simple)) => self.unidad(simple, abre, cierra),
            (3, Some(simple)) => {
                // Primero la de más adentro, para que cierren en orden.
                let adentro = match (self.abierta(simple), self.abierta(doble)) {
                    (Some(s), Some(d)) => s > d,
                    (Some(_), None) => true,
                    _ => false,
                };
                let orden = if adentro { [simple, doble] } else { [doble, simple] };
                for marca in orden {
                    self.unidad(marca, abre, cierra);
                }
            }
            _ => self.unidad(doble, abre, cierra),
        }
    }

    /// Lee un renglón (o lo que va después del `> ` o del `- `) y lo agrega a lo ya armado.
    fn leer(&mut self, renglon: &str) {
        let mut i = 0;
        let mut previo: Option<char> = None;
        // Por largo de la corrida de comillas invertidas (1, 2 o 3): ¿puede quedar un cierre más adelante?
        let mut hay_cierre = [true; 3];
        let direcciones = direcciones(renglon);
        let mut proxima = 0;
        while let Some(resto) = renglon.get(i..)
            && let Some(c) = resto.chars().next()
        {
            // Adentro de una dirección: todo lo que le queda es texto.
            while direcciones.get(proxima).is_some_and(|d| d.1 <= i) {
                proxima += 1;
            }
            if let Some(&(inicio, fin)) = direcciones.get(proxima)
                && inicio <= i
                && let Some(direccion) = renglon.get(i..fin)
            {
                self.texto(direccion);
                previo = direccion.chars().next_back();
                i = fin;
                continue;
            }
            match c {
                '\\' => match resto[1..].chars().next() {
                    Some(marca) if ESCAPABLES.contains(&marca) => {
                        self.texto(&resto[1..1 + marca.len_utf8()]);
                        previo = Some(marca);
                        i += 1 + marca.len_utf8();
                    }
                    _ => {
                        self.texto("\\");
                        previo = Some('\\');
                        i += 1;
                    }
                },
                '`' => {
                    let n = resto.bytes().take_while(|b| *b == b'`').count();
                    let cierre = if n <= 3 && hay_cierre[n - 1] { resto[n..].find(&resto[..n]) } else { None };
                    match cierre {
                        // El contenido va tal cual (con dos o tres comillas, sin los espacios de los bordes).
                        Some(largo) if !resto[n..n + largo].trim().is_empty() => {
                            let codigo = &resto[n..n + largo];
                            let codigo = if n > 1 { codigo.trim() } else { codigo };
                            self.destino().push(Trozo::Codigo(codigo.to_string()));
                            i += n + largo + n;
                        }
                        otro => {
                            if otro.is_none() && n <= 3 {
                                hay_cierre[n - 1] = false;
                            }
                            // Una sola comilla de la corrida: las que siguen pueden abrir algo.
                            let literal = if n > 3 { n } else { 1 };
                            self.texto(&resto[..literal]);
                            i += literal;
                        }
                    }
                    previo = Some('`');
                }
                '*' | '_' | '~' => {
                    let n = resto.chars().take_while(|x| *x == c).count();
                    self.corrida(c, n, previo, resto[n..].chars().next());
                    previo = Some(c);
                    i += n;
                }
                _ => {
                    let fin = resto.find(ESPECIALES).unwrap_or(resto.len());
                    self.texto(&resto[..fin]);
                    previo = resto[..fin].chars().next_back();
                    i += fin;
                }
            }
        }
    }

    /// Lo armado. Las marcas que quedaron abiertas no tenían par: son texto.
    fn terminar(self) -> Vec<Trozo> {
        let mut raiz = self.raiz;
        for suelta in self.pila {
            empujar_texto(&mut raiz, suelta.marca.texto());
            empujar(&mut raiz, suelta.hijos);
        }
        raiz
    }
}

/// Lee un renglón y lo agrega a `a`.
fn en_renglon(a: &mut Vec<Trozo>, renglon: &str) {
    let mut r = Renglon { raiz: std::mem::take(a), pila: vec![], donde: [None; 5] };
    r.leer(renglon);
    *a = r.terminar();
}

/// ¿La palabra que sigue a las tres comillas es un lenguaje (`rust`, `c++`, `objective-c`)? No se muestra.
fn es_lenguaje(palabra: &str) -> bool {
    palabra.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '#' | '.' | '-'))
}

/// El bloque de código que abre el renglón `i` (`resto` = lo que sigue a sus tres comillas): su
/// contenido y el renglón que sigue al bloque. `None` si no cierra (o si queda vacío): es texto.
/// `cierre[j]` = el primer renglón desde `j` que termina con tres comillas (o `usize::MAX`).
fn bloque_de_codigo(renglones: &[&str], i: usize, resto: &str, cierre: &[usize]) -> Option<(String, usize)> {
    // Todo en un renglón: ```código```
    if let Some(adentro) = resto.trim_end().strip_suffix(VALLA)
        && !adentro.trim().is_empty()
    {
        return Some((adentro.trim().to_string(), i + 1));
    }
    let fin = cierre.get(i + 1).copied().filter(|j| *j != usize::MAX)?;
    let mut codigo: Vec<&str> = vec![];
    // Lo que sigue a las comillas que abren: el lenguaje (no se muestra) o el primer renglón de código.
    if !resto.trim().is_empty() && !es_lenguaje(resto.trim()) {
        codigo.push(resto);
    }
    codigo.extend(renglones.get(i + 1..fin)?);
    // Lo que haya antes de las comillas que cierran es el último renglón.
    let ultimo = renglones.get(fin)?.trim_end().strip_suffix(VALLA).unwrap_or_default();
    if !ultimo.trim().is_empty() {
        codigo.push(ultimo);
    }
    let codigo = codigo.join("\n");
    (!codigo.trim().is_empty()).then_some((codigo, fin + 1))
}

/// Lo citado en un renglón `> cita` (o `>` solo).
fn cita(renglon: &str) -> Option<&str> {
    renglon.strip_prefix("> ").or_else(|| (renglon == ">").then_some(""))
}

/// El ítem de un renglón `- ítem` o `* ítem` (con algo escrito).
fn item(renglon: &str) -> Option<&str> {
    renglon.strip_prefix("- ").or_else(|| renglon.strip_prefix("* ")).map(str::trim_start).filter(|i| !i.is_empty())
}

/// Saca los saltos de línea del final de un párrafo; si no queda nada, saca el párrafo.
fn cerrar_parrafo(bloques: &mut Vec<Bloque>) {
    let Some(Bloque::Parrafo(trozos)) = bloques.last_mut() else { return };
    if let Some(Trozo::Texto(t)) = trozos.last_mut() {
        t.truncate(t.trim_end_matches('\n').len());
        if t.is_empty() {
            trozos.pop();
        }
    }
    if trozos.is_empty() {
        bloques.pop();
    }
}

/// ¿El texto no tiene ninguna marca? (lo de casi todos los mensajes: no hay nada que leer)
fn sin_marcas(texto: &str) -> bool {
    let renglon_marcado = |r: &str| r.starts_with(['>', '-']);
    !texto.contains(ESPECIALES) && !renglon_marcado(texto) && !texto.contains("\n>") && !texto.contains("\n-")
}

/// El árbol de un mensaje de texto. Los renglones vacíos del comienzo, del final y de al lado de un
/// bloque (código, cita, lista) no cuentan: de separar se ocupa quien dibuja.
pub fn analizar(texto: &str) -> Vec<Bloque> {
    if sin_marcas(texto) {
        let texto = texto.trim_matches('\n');
        return if texto.is_empty() { vec![] } else { vec![Bloque::Parrafo(vec![Trozo::Texto(texto.to_string())])] };
    }
    let renglones: Vec<&str> = texto.split('\n').collect();
    let mut cierre = vec![usize::MAX; renglones.len() + 1];
    for (i, renglon) in renglones.iter().enumerate().rev() {
        cierre[i] = if renglon.trim_end().ends_with(VALLA) { i } else { cierre[i + 1] };
    }
    let mut bloques: Vec<Bloque> = vec![];
    let mut i = 0;
    while let Some(renglon) = renglones.get(i).copied() {
        if let Some(resto) = renglon.strip_prefix(VALLA)
            && let Some((codigo, sigue)) = bloque_de_codigo(&renglones, i, resto, &cierre)
        {
            cerrar_parrafo(&mut bloques);
            bloques.push(Bloque::Codigo(codigo));
            i = sigue;
            continue;
        }
        i += 1;
        if let Some(citado) = cita(renglon) {
            cerrar_parrafo(&mut bloques);
            match bloques.last_mut() {
                Some(Bloque::Cita(trozos)) => {
                    empujar_texto(trozos, "\n");
                    en_renglon(trozos, citado);
                }
                _ => {
                    let mut trozos = vec![];
                    en_renglon(&mut trozos, citado);
                    bloques.push(Bloque::Cita(trozos));
                }
            }
        } else if let Some(escrito) = item(renglon) {
            cerrar_parrafo(&mut bloques);
            let mut trozos = vec![];
            en_renglon(&mut trozos, escrito);
            match bloques.last_mut() {
                Some(Bloque::Lista(items)) => items.push(trozos),
                _ => bloques.push(Bloque::Lista(vec![trozos])),
            }
        } else {
            match bloques.last_mut() {
                Some(Bloque::Parrafo(trozos)) => {
                    empujar_texto(trozos, "\n");
                    en_renglon(trozos, renglon);
                }
                // Un renglón vacío no empieza un párrafo.
                _ if renglon.is_empty() => {}
                _ => {
                    let mut trozos = vec![];
                    en_renglon(&mut trozos, renglon);
                    bloques.push(Bloque::Parrafo(trozos));
                }
            }
        }
    }
    cerrar_parrafo(&mut bloques);
    bloques
}

/// Una parte de un documento (`analizar_documento`): un título, o un bloque como los de un mensaje.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parte {
    /// `# título`, `## título` o `### título`: su nivel (1 a 3) y su texto, con las marcas de un renglón.
    Titulo(u8, Vec<Trozo>),
    Bloque(Bloque),
}

/// El título de un renglón `# …`, `## …` o `### …` (con algo escrito): su nivel y su texto.
fn titulo(renglon: &str) -> Option<(u8, &str)> {
    let nivel = renglon.bytes().take_while(|b| *b == b'#').count();
    let texto = renglon[nivel..].strip_prefix(' ')?.trim();
    ((1..=3).contains(&nivel) && !texto.is_empty()).then_some((nivel as u8, texto))
}

/// Lo juntado de un documento hasta un título o un renglón vacío, leído como un mensaje.
fn soltar_tramo(tramo: &mut Vec<&str>, partes: &mut Vec<Parte>) {
    if !tramo.is_empty() {
        partes.extend(analizar(&tramo.join("\n")).into_iter().map(Parte::Bloque));
        tramo.clear();
    }
}

/// El árbol de un documento (el manual; los mensajes nunca pasan por acá): lo mismo que un mensaje
/// (`analizar`) y además títulos (`#`, `##` y `###` al comienzo de un renglón) y párrafos separados por
/// un renglón vacío. Un bloque de código queda entero: un `#` adentro de él es código. Como en un
/// mensaje, nada de HTML ni de links. En un mensaje, `# hola` sigue siendo texto.
pub fn analizar_documento(texto: &str) -> Vec<Parte> {
    let renglones: Vec<&str> = texto.split('\n').collect();
    let mut cierre = vec![usize::MAX; renglones.len() + 1];
    for (i, renglon) in renglones.iter().enumerate().rev() {
        cierre[i] = if renglon.trim_end().ends_with(VALLA) { i } else { cierre[i + 1] };
    }
    let mut partes = vec![];
    let mut tramo: Vec<&str> = vec![];
    let mut i = 0;
    while let Some(renglon) = renglones.get(i).copied() {
        // Un bloque de código va entero al tramo (con sus renglones vacíos y sus `#`).
        if let Some(resto) = renglon.strip_prefix(VALLA)
            && let Some((_, sigue)) = bloque_de_codigo(&renglones, i, resto, &cierre)
        {
            tramo.extend_from_slice(&renglones[i..sigue]);
            i = sigue;
            continue;
        }
        i += 1;
        if let Some((nivel, t)) = titulo(renglon) {
            soltar_tramo(&mut tramo, &mut partes);
            let mut trozos = vec![];
            en_renglon(&mut trozos, t);
            partes.push(Parte::Titulo(nivel, trozos));
        } else if renglon.trim().is_empty() {
            soltar_tramo(&mut tramo, &mut partes);
        } else {
            tramo.push(renglon);
        }
    }
    soltar_tramo(&mut tramo, &mut partes);
    partes
}

/// Los títulos de ese nivel de un documento, en orden: su lugar entre las partes y su texto (sin marcas).
/// Es el índice del manual.
pub fn indice(partes: &[Parte], nivel: u8) -> Vec<(usize, String)> {
    partes
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match p {
            Parte::Titulo(n, trozos) if *n == nivel => {
                let mut t = String::new();
                plano_de(trozos, &mut t);
                Some((i, t))
            }
            _ => None,
        })
        .collect()
}

fn plano_de(trozos: &[Trozo], a: &mut String) {
    for t in trozos {
        match t {
            Trozo::Texto(texto) | Trozo::Codigo(texto) => a.push_str(texto),
            Trozo::Negrita(hijos) | Trozo::Cursiva(hijos) | Trozo::Subrayado(hijos) | Trozo::Tachado(hijos) => plano_de(hijos, a),
        }
    }
}

/// El mensaje en un renglón y sin marcas (lo que se ve en la lista de salas, en una cita o en un
/// aviso): el texto de cada parte, con un espacio donde había un salto de línea o varios blancos.
pub fn texto_plano(texto: &str) -> String {
    let mut plano = String::with_capacity(texto.len());
    for bloque in analizar(texto) {
        plano.push('\n');
        match bloque {
            Bloque::Parrafo(trozos) | Bloque::Cita(trozos) => plano_de(&trozos, &mut plano),
            Bloque::Codigo(codigo) => plano.push_str(&codigo),
            Bloque::Lista(items) => {
                for trozos in items {
                    plano.push('\n');
                    plano_de(&trozos, &mut plano);
                }
            }
        }
    }
    let mut renglon = String::with_capacity(plano.len());
    for palabra in plano.split_whitespace() {
        if !renglon.is_empty() {
            renglon.push(' ');
        }
        renglon.push_str(palabra);
    }
    renglon
}

/// Lo que pone un atajo de teclado (Ctrl/Cmd+B, I, U) en lugar de lo elegido en la caja: lo mismo entre
/// dos `marca` (renglón por renglón, porque una marca no cruza un salto de línea, y con los blancos de
/// los bordes afuera, porque pegada a un blanco no cuenta). Sin nada elegido, el par de marcas. Devuelve
/// el texto y, en unidades de UTF-16 (las de la caja) desde su comienzo, lo que queda elegido: lo de
/// adentro de las marcas si era un renglón, o todo si eran varios; sin nada elegido, el lugar del
/// cursor entre las dos marcas.
pub fn envolver(elegido: &str, marca: &str) -> (String, u32, u32) {
    let largo = |t: &str| t.encode_utf16().count() as u32;
    if elegido.trim().is_empty() {
        let texto = format!("{elegido}{marca}{marca}");
        let cursor = largo(elegido) + largo(marca);
        return (texto, cursor, cursor);
    }
    let mut texto = String::with_capacity(elegido.len() + 2 * marca.len());
    let mut adentro = (0, 0);
    for (i, renglon) in elegido.split('\n').enumerate() {
        if i > 0 {
            texto.push('\n');
        }
        let medio = renglon.trim();
        if medio.is_empty() {
            texto.push_str(renglon);
            continue;
        }
        let antes = &renglon[..renglon.len() - renglon.trim_start().len()];
        let despues = &renglon[antes.len() + medio.len()..];
        texto.push_str(antes);
        texto.push_str(marca);
        adentro.0 = largo(&texto);
        texto.push_str(medio);
        adentro.1 = largo(&texto);
        texto.push_str(marca);
        texto.push_str(despues);
    }
    if elegido.contains('\n') {
        adentro = (0, largo(&texto));
    }
    (texto, adentro.0, adentro.1)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn t(texto: &str) -> Trozo {
        Trozo::Texto(texto.into())
    }
    fn c(texto: &str) -> Trozo {
        Trozo::Codigo(texto.into())
    }
    fn b(hijos: Vec<Trozo>) -> Trozo {
        Trozo::Negrita(hijos)
    }
    fn i(hijos: Vec<Trozo>) -> Trozo {
        Trozo::Cursiva(hijos)
    }
    fn u(hijos: Vec<Trozo>) -> Trozo {
        Trozo::Subrayado(hijos)
    }
    fn s(hijos: Vec<Trozo>) -> Trozo {
        Trozo::Tachado(hijos)
    }
    fn p(trozos: Vec<Trozo>) -> Bloque {
        Bloque::Parrafo(trozos)
    }
    /// Un mensaje de un solo párrafo: sus trozos.
    fn renglon(texto: &str) -> Vec<Trozo> {
        match analizar(texto).as_slice() {
            [Bloque::Parrafo(trozos)] => trozos.clone(),
            otro => panic!("{texto:?} no es un párrafo: {otro:?}"),
        }
    }
    /// Lo que queda como texto, igual que se escribió.
    fn literal(texto: &str) {
        literal_de(texto, texto);
    }
    /// Lo que queda como un solo texto.
    fn literal_de(texto: &str, queda: &str) {
        assert_eq!(renglon(texto), [t(queda)], "{texto:?}");
    }

    #[test]
    fn texto_comun() {
        assert_eq!(analizar(""), []);
        assert_eq!(analizar("\n\n"), []);
        assert_eq!(analizar("hola"), [p(vec![t("hola")])]);
        // Los saltos de línea quedan adentro del texto; los renglones vacíos del medio también.
        assert_eq!(analizar("uno\ndos\n\ntres"), [p(vec![t("uno\ndos\n\ntres")])]);
        assert_eq!(analizar("\n\nuno\n\n"), [p(vec![t("uno")])]);
        // Los espacios de adelante quedan (los del final los saca `limpiar_texto` antes).
        assert_eq!(analizar("  uno\n    dos"), [p(vec![t("  uno\n    dos")])]);
        // Signos que no son marcas.
        for texto in ["2 + 2 = 4", "a < b && b > c", "x - y", "50% (más o menos)", "[x](javascript:alert(1))", "# no es un título", "| a | b |", "1. uno", "a -> b", "ñandú 🙂 <b>no html</b>"] {
            literal(texto);
        }
        // Una dirección es texto y nada más.
        literal("https://example.org/a_b_c?x=1&y=2");
        literal("mirá https://example.org/un_camino/con_guiones_bajos y avisame");
    }

    #[test]
    fn direcciones_enteras() {
        // Adentro de una dirección nada es una marca: se ve (y se copia) como se escribió.
        for texto in [
            "https://example.org/_privado_/x*y*z/~~w~~/`q`",
            "mirá http://127.0.0.1:8545/_a_ y ipfs://bafy*bei*/x_y_",
            "(https://example.org/a_(b)_c)",
            "dos: https://a.example/_x_ https://b.example/*y*",
            "https://example.org/con\\barra\\*x",
        ] {
            literal(texto);
        }
        assert_eq!(direcciones("ver https://a.b/c_d, y (http://e.f/_g_)."), [(4, 19), (24, 37)]);
        assert_eq!(direcciones("://nada a:// ñ://x x://y"), [(20, 25)]);
        // Las marcas de afuera siguen valiendo, y los signos del final no son parte de la dirección.
        assert_eq!(renglon("**https://example.org/a_b_**"), [b(vec![t("https://example.org/a_b_")])]);
        assert_eq!(renglon("mirá *https://a.b/c_d_e* ya"), [t("mirá "), i(vec![t("https://a.b/c_d_e")]), t(" ya")]);
        assert_eq!(renglon("_https://a.b/x_y_, **listo**."), [i(vec![t("https://a.b/x_y")]), t(", "), b(vec![t("listo")]), t(".")]);
        assert_eq!(renglon("`https://a.b/*c*` y https://a.b/*c*"), [c("https://a.b/*c*"), t(" y https://a.b/*c*")]);
        assert_eq!(texto_plano("**nuevo**: https://example.org/_a_/*b*"), "nuevo: https://example.org/_a_/*b*");
    }

    #[test]
    fn marcas_de_un_renglon() {
        assert_eq!(renglon("**negrita**"), [b(vec![t("negrita")])]);
        assert_eq!(renglon("*cursiva*"), [i(vec![t("cursiva")])]);
        assert_eq!(renglon("_cursiva_"), [i(vec![t("cursiva")])]);
        assert_eq!(renglon("__subrayado__"), [u(vec![t("subrayado")])]);
        assert_eq!(renglon("~~tachado~~"), [s(vec![t("tachado")])]);
        assert_eq!(renglon("`código`"), [c("código")]);
        assert_eq!(
            renglon("una **negrita**, una *cursiva* y `código` en el medio"),
            [t("una "), b(vec![t("negrita")]), t(", una "), i(vec![t("cursiva")]), t(" y "), c("código"), t(" en el medio")]
        );
        // Con signos pegados y con otras letras.
        assert_eq!(renglon("(**a**)"), [t("("), b(vec![t("a")]), t(")")]);
        assert_eq!(renglon("**¡hola!**"), [b(vec![t("¡hola!")])]);
        assert_eq!(renglon("**ñandú** y __日本語__"), [b(vec![t("ñandú")]), t(" y "), u(vec![t("日本語")])]);
        assert_eq!(renglon("🙂*hola*🙂"), [t("🙂"), i(vec![t("hola")]), t("🙂")]);
        // Varias palabras.
        assert_eq!(renglon("**dos palabras** y _otras dos_"), [b(vec![t("dos palabras")]), t(" y "), i(vec![t("otras dos")])]);
    }

    #[test]
    fn marcas_anidadas() {
        assert_eq!(renglon("**negrita con *cursiva* adentro**"), [b(vec![t("negrita con "), i(vec![t("cursiva")]), t(" adentro")])]);
        assert_eq!(renglon("*cursiva con **negrita** adentro*"), [i(vec![t("cursiva con "), b(vec![t("negrita")]), t(" adentro")])]);
        assert_eq!(renglon("__sub **neg ~~tach _cur_~~**__"), [u(vec![t("sub "), b(vec![t("neg "), s(vec![t("tach "), i(vec![t("cur")])])])])]);
        // Tres juntas: negrita y cursiva (o subrayado y cursiva).
        assert_eq!(renglon("***las dos***"), [b(vec![i(vec![t("las dos")])])]);
        assert_eq!(renglon("___las dos___"), [u(vec![i(vec![t("las dos")])])]);
        assert_eq!(renglon("***a* b**"), [b(vec![i(vec![t("a")]), t(" b")])]);
        // Tres juntas abren primero la negrita y adentro la cursiva: cierran en ese orden (si no, lo de
        // adentro queda como texto).
        assert_eq!(renglon("***a** b*"), [b(vec![t("*a")]), t(" b*")]);
        assert_eq!(renglon("*a **b***"), [i(vec![t("a "), b(vec![t("b")])])]);
        assert_eq!(renglon("**a *b***"), [b(vec![t("a "), i(vec![t("b")])])]);
        // El código va adentro de las otras, y lo de adentro del código no se lee.
        assert_eq!(renglon("**mirá `x * y` acá**"), [b(vec![t("mirá "), c("x * y"), t(" acá")])]);
        assert_eq!(renglon("`**no** _es_ ~~nada~~ \\*`"), [c("**no** _es_ ~~nada~~ \\*")]);
        assert_eq!(renglon("*a `*` b*"), [i(vec![t("a "), c("*"), t(" b")])]);
        // Cursiva dentro de cursiva, con la otra marca.
        assert_eq!(renglon("*a _b_ c*"), [i(vec![t("a "), i(vec![t("b")]), t(" c")])]);
    }

    #[test]
    fn marcas_sin_par_quedan_como_texto() {
        for texto in [
            "**sin cerrar", "sin abrir**", "*sin cerrar", "sin abrir*", "__sin cerrar", "sin abrir__", "_sin cerrar", "~~sin cerrar", "sin abrir~~",
            "`sin cerrar", "sin abrir`", "``", "** **", "x * *", "__ __", "~~ ~~", "****", "*****", "____", "~~~", "~", "~solo una~", "~~~tres~~~",
            "2 * 3 * 4", "a ** b ** c", "** con espacio**", "**con espacio **", "x * con espacio*", "__ con espacio__",
            // El guion bajo, en el medio de una palabra, nunca.
            "un_nombre_asi", "mi__init__py", "a_b_c_d", "snake_case y otro_mas", "5_000_000",
            // Dos no cierran una, ni una cierra dos.
            "*a**", "**a*", "_a__", "__a_",
        ] {
            literal(texto);
        }
        // Como en CommonMark, lo que está entre dos pares de guiones bajos y pegado a un signo sí cuenta
        // (para que no, va como código o con `\`).
        assert_eq!(renglon("__init__.py"), [u(vec![t("init")]), t(".py")]);
        assert_eq!(renglon("`__init__.py`"), [c("__init__.py")]);
        literal_de("\\_\\_init\\_\\_.py", "__init__.py");
        // Lo que no cierra queda; lo que sí, no.
        assert_eq!(renglon("**a** y **b"), [b(vec![t("a")]), t(" y **b")]);
        assert_eq!(renglon("*a **b* c**"), [i(vec![t("a **b")]), t(" c**")]);
        assert_eq!(renglon("**a *b** c*"), [b(vec![t("a *b")]), t(" c*")]);
        assert_eq!(renglon("**a **b** c**"), [b(vec![t("a **b")]), t(" c**")]);
        assert_eq!(renglon("`a` y `b"), [c("a"), t(" y `b")]);
        // Una marca no cruza un salto de línea.
        assert_eq!(analizar("**uno\ndos**"), [p(vec![t("**uno\ndos**")])]);
        assert_eq!(analizar("`uno\ndos`"), [p(vec![t("`uno\ndos`")])]);
        assert_eq!(analizar("*uno*\n*dos*"), [p(vec![i(vec![t("uno")]), t("\n"), i(vec![t("dos")])])]);
    }

    #[test]
    fn marcas_dentro_de_una_palabra() {
        // El asterisco y la tilde sí (como en CommonMark); el guion bajo no.
        assert_eq!(renglon("in*cre*íble"), [t("in"), i(vec![t("cre")]), t("íble")]);
        assert_eq!(renglon("in**cre**íble"), [t("in"), b(vec![t("cre")]), t("íble")]);
        assert_eq!(renglon("in~~cre~~íble"), [t("in"), s(vec![t("cre")]), t("íble")]);
        literal("in_cre_íble");
        literal("in__cre__íble");
        // Pegado a un signo, el guion bajo sí.
        assert_eq!(renglon("(_a_)"), [t("("), i(vec![t("a")]), t(")")]);
        assert_eq!(renglon("_a_, _b_."), [i(vec![t("a")]), t(", "), i(vec![t("b")]), t(".")]);
        // Una cuenta con espacios queda como está; sin espacios, el asterisco marca (se evita con `\`).
        literal("2 * 3 * 4 = 24");
        assert_eq!(renglon("2*3*4"), [t("2"), i(vec![t("3")]), t("4")]);
        literal_de("2\\*3\\*4", "2*3*4");
    }

    #[test]
    fn escapes() {
        literal("sin \\ nada");
        assert_eq!(renglon("\\*no es cursiva\\*"), [t("*no es cursiva*")]);
        literal_de("\\**a**", "**a**");
        assert_eq!(renglon("\\_\\_x\\_\\_ \\~\\~y\\~\\~ \\`z\\`"), [t("__x__ ~~y~~ `z`")]);
        assert_eq!(renglon("una \\\\ sola"), [t("una \\ sola")]);
        assert_eq!(renglon("\\\\*a*"), [t("\\"), i(vec![t("a")])]);
        // Antes de otra cosa, la barra queda.
        literal("C:\\ruta\\archivo.txt");
        literal("\\n y \\t");
        literal("termina en \\");
        // Al comienzo de un renglón: ni cita ni lista.
        assert_eq!(analizar("\\> no es una cita"), [p(vec![t("> no es una cita")])]);
        assert_eq!(analizar("\\- no es un ítem"), [p(vec![t("- no es un ítem")])]);
        assert_eq!(analizar("\\* tampoco"), [p(vec![t("* tampoco")])]);
        // Lo escapado no abre ni cierra.
        assert_eq!(renglon("**a\\** b**"), [b(vec![t("a** b")])]);
    }

    #[test]
    fn codigo_en_el_renglon() {
        assert_eq!(renglon("`a` `b`"), [c("a"), t(" "), c("b")]);
        // Los espacios de adentro quedan (con una comilla).
        assert_eq!(renglon("` a  b `"), [c(" a  b ")]);
        // Con dos o tres comillas: puede llevar comillas adentro.
        assert_eq!(renglon("``a ` b``"), [c("a ` b")]);
        assert_eq!(renglon("corré ```npm i``` primero"), [t("corré "), c("npm i"), t(" primero")]);
        assert_eq!(renglon("`` `x` ``"), [c("`x`")]);
        // Vacío, o sin cerrar: texto.
        literal("` `");
        literal("`` ``");
        literal("con ````cuatro```` no");
        assert_eq!(renglon("`<img src=x onerror=alert(1)>`"), [c("<img src=x onerror=alert(1)>")]);
    }

    #[test]
    fn bloques_de_codigo() {
        let codigo = |texto: &str| Bloque::Codigo(texto.into());
        assert_eq!(analizar("```\nfn main() {}\n```"), [codigo("fn main() {}")]);
        // El lenguaje no se muestra.
        assert_eq!(analizar("```rust\nfn main() {}\n```"), [codigo("fn main() {}")]);
        assert_eq!(analizar("```c++\nint x;\n```"), [codigo("int x;")]);
        // Adentro nada es una marca, y la sangría y los renglones vacíos quedan.
        let adentro = "if **a** {\n    `b`\n\n> c\n- d\n\\*\n}";
        assert_eq!(analizar(&format!("```\n{adentro}\n```")), [codigo(adentro)]);
        // En un renglón.
        assert_eq!(analizar("```let x = 1;```"), [codigo("let x = 1;")]);
        // Lo que sigue a las comillas que abren, si no es una palabra sola, es código; lo que hay antes
        // de las que cierran, también.
        assert_eq!(analizar("```let x = 1;\nlet y = 2;```"), [codigo("let x = 1;\nlet y = 2;")]);
        // Con texto antes y después.
        assert_eq!(
            analizar("mirá:\n\n```\nuno\ndos\n```\n\ny **eso**"),
            [p(vec![t("mirá:")]), codigo("uno\ndos"), p(vec![t("y "), b(vec![t("eso")])])]
        );
        // Dos bloques.
        assert_eq!(analizar("```\na\n```\n```\nb\n```"), [codigo("a"), codigo("b")]);
        // Sin cerrar, o vacío: texto (y lo que sigue se lee como siempre).
        assert_eq!(analizar("```\nsin cerrar\n**pero esto sí**"), [p(vec![t("```\nsin cerrar\n"), b(vec![t("pero esto sí")])])]);
        assert_eq!(analizar("```rust"), [p(vec![t("```rust")])]);
        assert_eq!(analizar("```"), [p(vec![t("```")])]);
        assert_eq!(analizar("```\n```"), [p(vec![t("```\n```")])]);
        assert_eq!(analizar("```\n\n```"), [p(vec![t("```\n\n```")])]);
        // Las comillas tienen que estar al comienzo del renglón para abrir un bloque.
        assert_eq!(analizar(" ```\nx\n```"), [p(vec![t(" ```\nx\n```")])]);
    }

    #[test]
    fn citas_y_listas() {
        assert_eq!(analizar("> una cita"), [Bloque::Cita(vec![t("una cita")])]);
        assert_eq!(analizar("> uno\n> **dos**\n>\n> tres"), [Bloque::Cita(vec![t("uno\n"), b(vec![t("dos")]), t("\n\ntres")])]);
        assert_eq!(analizar("- uno\n- dos\n* tres"), [Bloque::Lista(vec![vec![t("uno")], vec![t("dos")], vec![t("tres")]])]);
        assert_eq!(analizar("- con *marcas* y `código`"), [Bloque::Lista(vec![vec![t("con "), i(vec![t("marcas")]), t(" y "), c("código")]])]);
        assert_eq!(
            analizar("compras:\n- pan\n- leche\n\n> dijo ana\n\nlisto"),
            [p(vec![t("compras:")]), Bloque::Lista(vec![vec![t("pan")], vec![t("leche")]]), Bloque::Cita(vec![t("dijo ana")]), p(vec![t("listo")])]
        );
        // Sin el espacio, o sin nada escrito, no.
        for texto in [">sin espacio", ">:(", ">>> tres", "-sin espacio", "-", "- ", "*", "-- dos", "--- regla", "-5 grados", "->"] {
            assert_eq!(analizar(texto), [p(vec![t(texto)])], "{texto:?}");
        }
        // `* ítem` es una lista; `*cursiva*` al comienzo de un renglón, no.
        assert_eq!(analizar("* uno *dos*"), [Bloque::Lista(vec![vec![t("uno "), i(vec![t("dos")])]])]);
        assert_eq!(analizar("*uno* dos"), [p(vec![i(vec![t("uno")]), t(" dos")])]);
        // Una marca no pasa de un ítem (ni de un renglón de una cita) al otro.
        assert_eq!(analizar("- **a\n- b**"), [Bloque::Lista(vec![vec![t("**a")], vec![t("b**")]])]);
    }

    #[test]
    fn en_un_renglon_y_sin_marcas() {
        for (texto, plano) in [
            ("", ""),
            ("hola", "hola"),
            ("uno\ndos\n\ntres", "uno dos tres"),
            ("**negrita** y *cursiva*, __subrayado__, ~~tachado~~ y `código`", "negrita y cursiva, subrayado, tachado y código"),
            ("***todo* junto**", "todo junto"),
            ("```rust\nfn main() {\n    hola();\n}\n```", "fn main() { hola(); }"),
            ("> una cita\n> de dos renglones\n\nrespuesta", "una cita de dos renglones respuesta"),
            ("compras:\n- pan\n- leche", "compras: pan leche"),
            ("\\*sin marca\\*", "*sin marca*"),
            ("**sin cerrar y un_nombre_asi", "**sin cerrar y un_nombre_asi"),
            ("  con   blancos  \n  de más  ", "con blancos de más"),
            ("https://example.org/a_b_c", "https://example.org/a_b_c"),
            ("<img src=x onerror=alert(1)>", "<img src=x onerror=alert(1)>"),
        ] {
            assert_eq!(texto_plano(texto), plano, "{texto:?}");
        }
    }

    #[test]
    fn atajos() {
        // Sin nada elegido: el par, con el cursor en el medio.
        assert_eq!(envolver("", "**"), ("****".into(), 2, 2));
        assert_eq!(envolver("", "*"), ("**".into(), 1, 1));
        assert_eq!(envolver("", "__"), ("____".into(), 2, 2));
        // Lo elegido queda entre las marcas, y sigue elegido.
        assert_eq!(envolver("hola", "**"), ("**hola**".into(), 2, 6));
        assert_eq!(envolver("dos palabras", "__"), ("__dos palabras__".into(), 2, 14));
        // Los blancos de los bordes quedan afuera (pegada a un blanco, la marca no cuenta).
        assert_eq!(envolver("  hola ", "*"), ("  *hola* ".into(), 3, 7));
        // Las posiciones son las de la caja (UTF-16): un emoji son dos.
        assert_eq!(envolver("🙂 ñ", "**"), ("**🙂 ñ**".into(), 2, 6));
        // Varios renglones: cada uno con las suyas; los vacíos, como están. Queda todo elegido.
        assert_eq!(envolver("uno\n\n  dos", "**"), ("**uno**\n\n  **dos**".into(), 0, 18));
        // Solo blancos: como sin nada elegido, después de ellos.
        assert_eq!(envolver("  ", "**"), ("  ****".into(), 4, 4));
        // Y lo que queda, se lee como lo que es.
        for (marca, hecho) in [("**", b(vec![t("x y")])), ("*", i(vec![t("x y")])), ("__", u(vec![t("x y")]))] {
            assert_eq!(renglon(&envolver("x y", marca).0), [hecho]);
        }
    }

    /// Números al azar que se repiten igual en cada corrida (xorshift).
    struct Azar(u64);
    impl Azar {
        fn n(&mut self, tope: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % tope as u64) as usize
        }
    }

    /// Cuántos trozos y qué tan hondo.
    fn medir(trozos: &[Trozo], hondo: usize) -> (usize, usize) {
        let mut total = (trozos.len(), hondo);
        for x in trozos {
            if let Trozo::Negrita(h) | Trozo::Cursiva(h) | Trozo::Subrayado(h) | Trozo::Tachado(h) = x {
                assert!(!h.is_empty(), "una marca sin nada adentro");
                let (n, mas_hondo) = medir(h, hondo + 1);
                total = (total.0 + n, total.1.max(mas_hondo));
            }
        }
        total
    }

    /// Lo que tiene que cumplir cualquier texto: no entra en pánico, el árbol es chico y poco hondo, no
    /// quedan dos textos seguidos, y de él no sale nada que no estuviera escrito.
    fn revisar(texto: &str) {
        let bloques = analizar(texto);
        let mut trozos = 0;
        for bloque in &bloques {
            let listas: Vec<&Vec<Trozo>> = match bloque {
                Bloque::Parrafo(x) | Bloque::Cita(x) => vec![x],
                Bloque::Lista(items) => items.iter().collect(),
                Bloque::Codigo(codigo) => {
                    assert!(!codigo.trim().is_empty());
                    vec![]
                }
            };
            for lista in listas {
                let (n, hondo) = medir(lista, 0);
                assert!(hondo <= 5, "a lo sumo una marca abierta de cada clase");
                trozos += n;
            }
        }
        assert!(bloques.len() + trozos <= texto.len() + 1, "el árbol no es más grande que el texto");
        let plano = texto_plano(texto);
        assert!(plano.len() <= texto.len(), "sin marcas no es más largo");
        assert!(!plano.contains('\n') && !plano.starts_with(' ') && !plano.ends_with(' '));
        // Las letras y los números que salen estaban, y en ese orden.
        let mut escritas = texto.chars().filter(|c| c.is_alphanumeric());
        for letra in plano.chars().filter(|c| c.is_alphanumeric()) {
            assert!(escritas.any(|e| e == letra), "{letra:?} no estaba en {texto:?}");
        }
    }

    #[test]
    fn cualquier_texto() {
        // Al azar, con muchas marcas.
        const PIEZAS: [&str; 32] = [
            "://", "http://x", "*", "**", "***", "_", "__", "___", "~", "~~", "`", "``", "```", "\\", "\n", "\n\n", " ", "> ", "- ", "* ", "a", "b c", "ñ", "🙂", "(", ")", ".", "0", "\t", "<b>", "\r", "[x](y)",
        ];
        let mut azar = Azar(0x9E37_79B9_7F4A_7C15);
        for _ in 0..4000 {
            let largo = azar.n(60);
            let texto: String = (0..largo).map(|_| PIEZAS[azar.n(PIEZAS.len())]).collect();
            revisar(&texto);
        }
        // Bytes al azar (lo que no es UTF-8 llega ya reemplazado).
        for _ in 0..500 {
            let bytes: Vec<u8> = (0..azar.n(300)).map(|_| azar.n(256) as u8).collect();
            revisar(&String::from_utf8_lossy(&bytes));
        }
        // Hecho para molestar: del tamaño del mensaje más largo.
        const N: usize = 16_000;
        for pieza in [
            "*", "_", "~", "`", "\\", "\n", ">", "-", " ", "**", "__", "~~", "***", "``", "```", "*a", "a*", "*a ", " a*", "**a", "a**", "_a ", " a_", "~~a", "`a", "a`", "*_", "_*", "*_~",
            "://", "a://", "a://b", "a://b ", "a://*b* ", "-://", "\\-a://_b_ ",
            "**a*", "*a**", "> ", "- ", "> *", "- `", "```\n", "```\na\n", "\n```", "a\n", "*\n", "`\n`", "\\*", "\\\\", "*`", "`*`", "[x](y)", "<b>", "🙂*", "é_",
        ] {
            revisar(&pieza.repeat(N / pieza.len()));
        }
        // Muchas marcas abiertas que cierran al final, y al revés.
        revisar(&format!("{}{}", "*a ".repeat(N / 6), " a*".repeat(N / 6)));
        revisar(&format!("{}{}", "**a __b ~~c *d _e ".repeat(N / 40), " e_ d* c~~ b__ a**".repeat(N / 40)));
        revisar(&format!("{}x{}", "`".repeat(N / 2), "`".repeat(N / 2)));
        revisar(&format!("```\n{}", "a\n".repeat(N / 2)));
        revisar(&format!("{}\n```", "```\n".repeat(N / 4)));
        assert_eq!(renglon(&"*".repeat(N)), [t(&"*".repeat(N))]);
    }

    /// El tiempo es lineal: un texto cincuenta veces más largo que el mensaje más largo, de los que hacen
    /// trabajar de más a un analizador que vuelve atrás, se lee enseguida (uno cuadrático tardaría horas).
    #[test]
    fn tiempo_lineal() {
        const N: usize = 800_000;
        let empieza = std::time::Instant::now();
        for pieza in ["*a ", "**a __b ~~c *d _e ", "`a ", "``a ", "```\na\n", "> *a\n", "- _a\n", "*a* ", "\\*", "_a_b", "a`", "a://", "a://b_c_ ", "a"] {
            let texto = pieza.repeat(N / pieza.len());
            let bloques = analizar(&texto);
            assert!(!bloques.is_empty());
            assert!(texto_plano(&texto).len() <= texto.len());
        }
        assert!(empieza.elapsed().as_secs() < 20, "tardó {:?}", empieza.elapsed());
    }

    fn tit(nivel: u8, trozos: Vec<Trozo>) -> Parte {
        Parte::Titulo(nivel, trozos)
    }
    fn bl(b: Bloque) -> Parte {
        Parte::Bloque(b)
    }

    /// Un documento (el manual): títulos de tres niveles, con las marcas de un renglón, y párrafos
    /// separados por un renglón vacío; lo demás, como en un mensaje.
    #[test]
    fn documento_con_titulos() {
        let doc = "# The **manual**\n\nOne line.\nSame paragraph.\n\nAnother `one`.\n## Start\n- a\n- b\n### How do I *x*?\n> quoted";
        assert_eq!(
            analizar_documento(doc),
            [
                tit(1, vec![t("The "), b(vec![t("manual")])]),
                bl(p(vec![t("One line.\nSame paragraph.")])),
                bl(p(vec![t("Another "), c("one"), t(".")])),
                tit(2, vec![t("Start")]),
                bl(Bloque::Lista(vec![vec![t("a")], vec![t("b")]])),
                tit(3, vec![t("How do I "), i(vec![t("x")]), t("?")]),
                bl(Bloque::Cita(vec![t("quoted")])),
            ]
        );
        // No son títulos: cuatro `#`, sin el blanco, sin texto, o con algo adelante.
        for no in ["#### four", "#tag", "#", "## ", " # x", "a # b"] {
            assert!(analizar_documento(no).iter().all(|p| matches!(p, Parte::Bloque(_))), "{no:?}");
        }
        // Adentro de un bloque de código, un `#` y un renglón vacío son código.
        assert_eq!(
            analizar_documento("## Code\n```\n# not a title\n\nstill code\n```\nafter"),
            [tit(2, vec![t("Code")]), bl(Bloque::Codigo("# not a title\n\nstill code".into())), bl(p(vec![t("after")]))]
        );
        // Una marca no cruza el título.
        assert_eq!(analizar_documento("## a *b\nc* d"), [tit(2, vec![t("a *b")]), bl(p(vec![t("c* d")]))]);
        assert_eq!(analizar_documento(""), []);
        assert_eq!(analizar_documento("\n\n\n"), []);
    }

    /// En un mensaje no hay títulos: `# x` y un renglón vacío son lo de siempre.
    #[test]
    fn en_un_mensaje_no_hay_titulos() {
        assert_eq!(analizar("# x"), [p(vec![t("# x")])]);
        assert_eq!(analizar("## Title\ntext\n\nmore"), [p(vec![t("## Title\ntext\n\nmore")])]);
        assert_eq!(analizar("### **a**"), [p(vec![t("### "), b(vec![t("a")])])]);
        assert_eq!(texto_plano("# x\n## y"), "# x ## y");
    }

    #[test]
    fn indice_de_un_documento() {
        let partes = analizar_documento("# Doc\n## One\ntext\n### Sub\n## Two `b`\n## Three");
        assert_eq!(indice(&partes, 2), [(1, "One".to_string()), (4, "Two b".to_string()), (5, "Three".to_string())]);
        assert_eq!(indice(&partes, 1), [(0, "Doc".to_string())]);
        assert_eq!(indice(&partes, 3), [(3, "Sub".to_string())]);
    }
}
