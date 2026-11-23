//! La pantalla de la contraseña: abrir lo guardado, crearlo la primera vez, "restore backup" o empezar
//! de cero, y `?` arriba a la derecha: el manual.

use eframe::egui::{self, RichText};
use zeroize::Zeroizing;

use super::comun::{self, Clase};
use super::{App, Espera};
use crate::hilo::Orden;
use crate::tema::tam;

/// Lo mínimo de una contraseña.
const MINIMO: usize = 8;

/// Revisa lo escrito antes de pedir nada: el largo y, la primera vez, que se repitió bien.
pub(crate) fn revisar(contrasena: &str, repetida: &str, primera_vez: bool) -> Result<(), String> {
    if contrasena.chars().count() < MINIMO {
        return Err(format!("password needs at least {MINIMO} characters"));
    }
    if primera_vez && contrasena != repetida {
        return Err("passwords don't match".into());
    }
    Ok(())
}

fn entrar(app: &mut App) {
    if app.inicio.esperando.is_some() {
        return;
    }
    let primera_vez = !app.foto.hay_guardado;
    if let Err(e) = revisar(&app.inicio.contrasena, &app.inicio.repetida, primera_vez) {
        return app.avisar(&e, true);
    }
    let contrasena = Zeroizing::new(app.inicio.contrasena.to_string());
    let p = app.pedir(Orden::Entrar { contrasena, primera_vez }, Espera::Entrar);
    app.inicio.esperando = Some(p);
}

pub(crate) fn dibujar(app: &mut App, ctx: &egui::Context) {
    let p = app.tema.paleta;
    let existe = app.foto.hay_guardado;
    // El manual, arriba a la derecha.
    egui::Area::new(egui::Id::new("ayuda")).anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 12.0)).show(ctx, |ui| {
        if comun::chico(ui, "?").on_hover_text("help").clicked() {
            super::ventanas::abrir_manual(app);
        }
    });
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.fondo)).show(ctx, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let ancho = ui.available_width().min(400.0);
            let alto = ui.available_height();
            ui.add_space((alto * 0.5 - 300.0).max(24.0));
            ui.vertical_centered(|ui| {
                ui.set_max_width(ancho);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), egui::Sense::hover());
                crate::logo::pintar(ui.painter(), rect, p.acento);
                ui.add_space(12.0);
                let titulo = if p.adornos() { "░▒▓ PHUNES ▓▒░" } else { "Phunes" };
                let color = if p.adornos() { p.acento } else { p.texto };
                if p.adornos() {
                    ui.label(RichText::new(titulo).size(tam::LOGO).color(color));
                } else {
                    comun::negrita(ui, titulo, tam::LOGO, color);
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Encrypted rooms on any EVM chain.").color(p.apagado).size(tam::BASE));
                ui.add_space(24.0);
                egui::Frame::new()
                    .fill(p.superficie)
                    .stroke(egui::Stroke::new(1.0, p.borde))
                    .corner_radius(p.radio_grande())
                    .inner_margin(egui::Margin { left: 16, right: 16, top: 16, bottom: 12 })
                    .show(ui, |ui| {
                        ui.set_width(ancho - 32.0);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            let l = comun::rotulo(ui, if existe { "password" } else { "new password" });
                            let r = comun::entrada(ui, &mut app.inicio.contrasena, "", true).labelled_by(l.id);
                            if !app.inicio.enfocado {
                                r.request_focus();
                                app.inicio.enfocado = true;
                            }
                            let mut enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            ui.add_space(6.0);
                            if !existe {
                                let l = comun::rotulo(ui, "repeat");
                                let r = comun::entrada(ui, &mut app.inicio.repetida, "", true).labelled_by(l.id);
                                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                ui.add_space(6.0);
                                ui.label(RichText::new("The password cannot be recovered.").color(p.aviso).size(tam::S));
                                ui.add_space(6.0);
                            }
                            let esperando = app.inicio.esperando.is_some();
                            let rotulo = if esperando {
                                "opening…"
                            } else if existe {
                                "open"
                            } else {
                                "create"
                            };
                            // A todo lo ancho, con el rótulo en el medio.
                            let b = ui.vertical_centered_justified(|ui| {
                                ui.spacing_mut().button_padding = egui::vec2(20.0, 10.0);
                                ui.add_enabled(
                                    !esperando,
                                    egui::Button::new(RichText::new(rotulo).size(tam::L).color(p.sobre_acento).strong())
                                        .fill(p.acento)
                                        .stroke(egui::Stroke::new(1.0, p.acento))
                                        .corner_radius(p.radio_medio()),
                                )
                            });
                            if b.inner.clicked() || enter {
                                entrar(app);
                            }
                        });
                    });
                ui.add_space(12.0);
                if existe {
                    let t = if app.inicio.reiniciar { "sure? deletes every room on this device" } else { "forgot it: start over" };
                    if comun::boton_de(ui, t, Clase::Peligro, true, true).clicked() {
                        if app.inicio.reiniciar {
                            app.pedir(Orden::EmpezarDeCero, Espera::EmpezarDeCero);
                        } else {
                            app.inicio.reiniciar = true;
                        }
                    }
                } else if comun::chico(ui, "restore backup").clicked() {
                    super::ventanas::abrir_importar(app, true);
                }
            });
        });
    });
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_contrasena_se_revisa_antes() {
        assert_eq!(revisar("corta", "corta", true).unwrap_err(), "password needs at least 8 characters");
        assert_eq!(revisar("larga larga", "otra", true).unwrap_err(), "passwords don't match");
        assert!(revisar("larga larga", "otra", false).is_ok());
        assert!(revisar("larga larga", "larga larga", true).is_ok());
        // Cuentan los caracteres, no los bytes.
        assert!(revisar("ñññññññ", "", false).is_err());
    }
}
