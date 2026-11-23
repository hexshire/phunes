//! El manual: un documento en Markdown (`manual.md`, en inglés como toda la pantalla) que va adentro del
//! programa y se dibuja con el mismo formato que los mensajes, más los títulos
//! (`formato::analizar_documento`). Lo usa la app. Sin red: no se pide ninguna
//! página, ni hay links.
//!
//! El índice son los títulos `##` (las secciones); un toque en uno lleva a su sección.

use crate::formato::{self, Parte};

/// El texto del manual.
pub const TEXTO: &str = include_str!("manual.md");

/// El nivel de los títulos que van en el índice.
pub const NIVEL_INDICE: u8 = 2;

/// El manual, listo para dibujar.
pub fn partes() -> Vec<Parte> {
    formato::analizar_documento(TEXTO)
}

/// El índice: el lugar de cada sección entre las partes, y su título.
pub fn indice(partes: &[Parte]) -> Vec<(usize, String)> {
    formato::indice(partes, NIVEL_INDICE)
}

/// El título del manual (su `#`).
pub fn titulo(partes: &[Parte]) -> String {
    formato::indice(partes, 1).into_iter().next().map(|(_, t)| t).unwrap_or_default()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::formato::{Bloque, Trozo};

    /// El texto de cada renglón de los trozos (sin marcas), y si quedó texto con algo que parece una marca.
    fn revisar_trozos(trozos: &[Trozo], dentro_de: &str) {
        for t in trozos {
            match t {
                Trozo::Texto(s) => {
                    for marca in ["`", "*", "~", "__", "\\", "<", "\n"] {
                        assert!(!s.contains(marca), "en {dentro_de:?} quedó {marca:?} como texto: {s:?}");
                    }
                }
                Trozo::Codigo(_) => {}
                Trozo::Negrita(h) | Trozo::Cursiva(h) | Trozo::Subrayado(h) | Trozo::Tachado(h) => revisar_trozos(h, dentro_de),
            }
        }
    }

    fn plano(trozos: &[Trozo]) -> String {
        trozos
            .iter()
            .map(|t| match t {
                Trozo::Texto(s) | Trozo::Codigo(s) => s.clone(),
                Trozo::Negrita(h) | Trozo::Cursiva(h) | Trozo::Subrayado(h) | Trozo::Tachado(h) => plano(h),
            })
            .collect()
    }

    /// El índice es lo que dicen los renglones `## ` del texto, en orden, y cada entrada lleva a su título.
    #[test]
    fn el_indice_son_las_secciones() {
        let partes = partes();
        let indice = indice(&partes);
        let del_texto: Vec<String> = TEXTO.lines().filter_map(|r| r.strip_prefix("## ")).map(|t| t.trim().replace('`', "")).collect();
        assert!(del_texto.len() >= 10, "{del_texto:?}");
        assert_eq!(indice.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>(), del_texto);
        for (i, t) in &indice {
            assert!(matches!(&partes[*i], Parte::Titulo(2, trozos) if plano(trozos) == *t));
        }
        // Un solo título de nivel 1, al comienzo, y las preguntas del FAQ son de nivel 3.
        assert_eq!(titulo(&partes), "Phunes manual");
        assert!(matches!(partes[0], Parte::Titulo(1, _)));
        assert_eq!(partes.iter().filter(|p| matches!(p, Parte::Titulo(1, _))).count(), 1);
        assert_eq!(indice.last().map(|(_, t)| t.as_str()), Some("FAQ"));
    }

    /// Todo lo que el manual marca cierra: no queda ninguna marca suelta como texto, ningún párrafo cortado
    /// en renglones (en la pantalla, un salto de línea se ve) ni demasiado largo, y no hay bloques de código
    /// ni títulos de más de tres `#`.
    #[test]
    fn el_manual_se_lee_entero() {
        for p in partes() {
            match p {
                Parte::Titulo(_, trozos) => revisar_trozos(&trozos, "un título"),
                Parte::Bloque(Bloque::Parrafo(trozos)) => {
                    let texto = plano(&trozos);
                    assert!(texto.chars().count() <= 400, "un párrafo largo: {texto:?}");
                    assert!(!texto.starts_with('#'), "¿un título con un `#` de más?: {texto:?}");
                    revisar_trozos(&trozos, &texto);
                }
                Parte::Bloque(Bloque::Lista(items)) => {
                    for trozos in items {
                        let texto = plano(&trozos);
                        assert!(texto.chars().count() <= 300, "un ítem largo: {texto:?}");
                        revisar_trozos(&trozos, &texto);
                    }
                }
                Parte::Bloque(otro) => panic!("el manual no usa {otro:?}"),
            }
        }
        // Lo que cuenta un amigo en diez minutos: unas dos mil palabras, no el doble.
        let palabras = TEXTO.split_whitespace().count();
        assert!((1500..3200).contains(&palabras), "{palabras} palabras");
    }
}
