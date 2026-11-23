//! Cuándo y qué avisa el sistema, con los ajustes de siempre (`modelo::Avisos`: "notifications", "message text in
//! notifications", "notification sound"):
//!
//! - Mensajes de otros en una sala que no se está mirando (otra sala elegida, una ventana encima o la app
//!   sin el foco): "Phunes · <sala>", con el texto del último (si se pidió) o "New message" / "N new
//!   messages".
//! - Un zumbido de ahora: la sacudida y, con el sonido prendido, el zumbido; el aviso del sistema
//!   ("nudge") solo si la app no tiene el foco.

use phunes_cliente::formato;
use phunes_cliente::modelo::{Avisos, Clase, Nuevo};

use crate::aparatos::Notificacion;
use crate::vista::texto_de_zumbido;

/// Lo que dice un aviso del último mensaje: quién y el texto en un renglón, sin marcas (o "image",
/// "voice note").
pub fn cuerpo_de_aviso(quien: &str, n: &Nuevo) -> String {
    match (&n.texto, n.clase) {
        (Some(t), _) => format!("{quien}: {}", formato::texto_plano(t).chars().take(140).collect::<String>()),
        (None, Clase::Imagen) => format!("{quien}: image"),
        (None, _) => format!("{quien}: voice note"),
    }
}

fn notificacion(sala: &str, cuerpo: String, avisos: &Avisos) -> Notificacion {
    Notificacion { titulo: format!("Phunes · {sala}"), cuerpo, sonido: avisos.sonido }
}

/// El aviso del sistema por `cuantos` mensajes nuevos en una sala (`ultimo`: el cuerpo del último, de
/// `cuerpo_de_aviso`). `None`: se la está mirando o los avisos están apagados.
pub fn de_mensajes(sala: &str, mirando: bool, avisos: &Avisos, ultimo: &str, cuantos: usize) -> Option<Notificacion> {
    if mirando || cuantos == 0 || !avisos.sistema {
        return None;
    }
    let cuerpo = match (avisos.texto, cuantos) {
        (true, _) => ultimo.to_string(),
        (false, 1) => "New message".to_string(),
        (false, n) => format!("{n} new messages"),
    };
    Some(notificacion(sala, cuerpo, avisos))
}

/// Lo que hace un zumbido de ahora en una sala.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlZumbido {
    /// El texto del aviso de la app ("ana nudged you", "… in amigos").
    pub texto: String,
    /// Suena el zumbido (con "notification sound").
    pub sonar: bool,
    /// El aviso del sistema: solo sin el foco.
    pub aviso: Option<Notificacion>,
}

/// Un zumbido de `quien` en la sala `sala` (`elegida`: es la que se ve; `foco`: la app tiene el foco).
/// La ventana se sacude siempre.
pub fn al_zumbido(quien: &str, sala: &str, elegida: bool, foco: bool, avisos: &Avisos) -> AlZumbido {
    AlZumbido {
        texto: texto_de_zumbido(quien, (!elegida).then_some(sala)),
        sonar: avisos.sonido,
        aviso: (!foco && avisos.sistema).then(|| notificacion(sala, "nudge".to_string(), avisos)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn nuevo(clase: Clase, texto: Option<&str>) -> Nuevo {
        Nuevo { de: [1; 20], clase, texto: texto.map(str::to_string) }
    }

    #[test]
    fn cuerpos() {
        assert_eq!(cuerpo_de_aviso("ana", &nuevo(Clase::Texto, Some("**hola**\nqué tal"))), "ana: hola qué tal");
        assert_eq!(cuerpo_de_aviso("ana", &nuevo(Clase::Imagen, None)), "ana: image");
        assert_eq!(cuerpo_de_aviso("ana", &nuevo(Clase::Audio, None)), "ana: voice note");
        let largo = "x".repeat(300);
        assert_eq!(cuerpo_de_aviso("ana", &nuevo(Clase::Texto, Some(&largo))).len(), 5 + 140);
    }

    #[test]
    fn que_mensajes_avisan() {
        let de_fabrica = Avisos::default();
        // De fábrica: avisos y sonido prendidos, sin el texto (el sistema guarda los avisos).
        let n = de_mensajes("amigos", false, &de_fabrica, "ana: hola", 1).unwrap();
        assert_eq!(n, Notificacion { titulo: "Phunes · amigos".into(), cuerpo: "New message".into(), sonido: true });
        assert_eq!(de_mensajes("amigos", false, &de_fabrica, "ana: hola", 3).unwrap().cuerpo, "3 new messages");
        // Con el texto prendido: el del último.
        let con_texto = Avisos { texto: true, ..Avisos::default() };
        assert_eq!(de_mensajes("amigos", false, &con_texto, "ana: hola", 3).unwrap().cuerpo, "ana: hola");
        // Sin sonido: el aviso sale callado.
        let callado = Avisos { sonido: false, ..Avisos::default() };
        assert!(!de_mensajes("amigos", false, &callado, "x", 1).unwrap().sonido);
        // Mirándola, sin nada nuevo o con los avisos apagados: ninguno.
        assert_eq!(de_mensajes("amigos", true, &de_fabrica, "x", 1), None);
        assert_eq!(de_mensajes("amigos", false, &de_fabrica, "x", 0), None);
        assert_eq!(de_mensajes("amigos", false, &Avisos { sistema: false, ..Avisos::default() }, "x", 1), None);
    }

    #[test]
    fn que_hace_un_zumbido() {
        let a = Avisos::default();
        // En la sala que se ve, con el foco: aviso de la app y zumbido, sin aviso del sistema.
        assert_eq!(al_zumbido("ana", "amigos", true, true, &a), AlZumbido { texto: "ana nudged you".into(), sonar: true, aviso: None });
        // En otra sala: lo dice el texto.
        assert_eq!(al_zumbido("ana", "amigos", false, true, &a).texto, "ana nudged you in amigos");
        // Sin el foco: también el del sistema, que dice "nudge".
        let z = al_zumbido("ana", "amigos", true, false, &a);
        assert_eq!(z.aviso, Some(Notificacion { titulo: "Phunes · amigos".into(), cuerpo: "nudge".into(), sonido: true }));
        // Con el sonido apagado: ni zumbido ni sonido en el aviso.
        let z = al_zumbido("ana", "amigos", true, false, &Avisos { sonido: false, ..Avisos::default() });
        assert!(!z.sonar && !z.aviso.unwrap().sonido);
        // Los avisos apagados: sin aviso del sistema.
        assert_eq!(al_zumbido("ana", "amigos", true, false, &Avisos { sistema: false, ..Avisos::default() }).aviso, None);
    }
}
