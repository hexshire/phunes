//! Lo que escribe el teclado de un teléfono, como lo entiende egui. El de Android (GameActivity) no manda
//! teclas: manda el texto entero que tiene (lo suyo, para sugerir y corregir) cada vez que cambia. La
//! diferencia con el anterior se aplica donde está el cursor de egui (al final, casi siempre): lo que se
//! borró del final, borrar; lo nuevo, texto; un salto de renglón, Enter. Lo usa `android`; acá, sin nada de
//! Android, para probarlo en cualquier lado.

use eframe::egui::{Event, Key, Modifiers};

/// Los eventos de egui que llevan de `antes` a `ahora`, y si hubo un Enter.
pub fn eventos(antes: &str, ahora: &str) -> (Vec<Event>, bool) {
    let comun = antes.chars().zip(ahora.chars()).take_while(|(a, b)| a == b).count();
    let mut eventos = vec![];
    for _ in comun..antes.chars().count() {
        tecla(&mut eventos, Key::Backspace);
    }
    let nuevo: String = ahora.chars().skip(comun).collect();
    let mut enter = false;
    for (i, parte) in nuevo.split('\n').enumerate() {
        if i > 0 {
            tecla(&mut eventos, Key::Enter);
            enter = true;
        }
        if !parte.is_empty() {
            eventos.push(Event::Text(parte.to_string()));
        }
    }
    (eventos, enter)
}

/// Una tecla tocada: apretada y soltada.
pub fn tecla(eventos: &mut Vec<Event>, key: Key) {
    for pressed in [true, false] {
        eventos.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn teclas(key: Key, n: usize) -> Vec<Event> {
        let mut v = vec![];
        for _ in 0..n {
            tecla(&mut v, key);
        }
        v
    }

    #[test]
    fn del_texto_del_teclado_a_egui() {
        assert_eq!(eventos("", "h"), (vec![Event::Text("h".into())], false));
        assert_eq!(eventos("hol", "hola"), (vec![Event::Text("a".into())], false));
        assert_eq!(eventos("hola", "hol"), (teclas(Key::Backspace, 1), false));
        assert_eq!(eventos("año", "añoñ"), (vec![Event::Text("ñ".into())], false));
        assert_eq!(eventos("igual", "igual"), (vec![], false));
        // Una corrección: se borra desde lo que cambió y se pone lo nuevo.
        let mut esperado = teclas(Key::Backspace, 3);
        esperado.push(Event::Text("he ".into()));
        assert_eq!(eventos("teh ", "the "), (esperado, false));
        // Un salto de renglón es Enter.
        let mut esperado = vec![Event::Text("listo".into())];
        esperado.extend(teclas(Key::Enter, 1));
        assert_eq!(eventos("", "listo\n"), (esperado, true));
    }
}
