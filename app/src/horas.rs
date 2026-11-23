//! Las horas de los mensajes en la hora local de esta máquina (con chrono).

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};

const MESES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// La hora local de `t` (segundos desde 1970). Lo que no es una fecha (fuera de rango) es 1970.
fn local(t: u64) -> DateTime<Local> {
    Local.timestamp_opt(i64::try_from(t).unwrap_or(0), 0).single().unwrap_or_else(|| Local.timestamp_opt(0, 0).single().unwrap_or_default())
}

/// "14:02" si es de hoy; si no, "19/11".
pub fn hora(t: u64) -> String {
    let (d, hoy) = (local(t), Local::now());
    if d.date_naive() == hoy.date_naive() { format!("{:02}:{:02}", d.hour(), d.minute()) } else { format!("{:02}/{:02}", d.day(), d.month()) }
}

/// "Nov 19" (con el año si no es este): `mes` de 0 a 11.
pub fn rotulo_dia(anio: i32, mes: u32, dia: u32, este_anio: i32) -> String {
    let mes = MESES[mes.min(11) as usize];
    if anio == este_anio { format!("{mes} {dia}") } else { format!("{mes} {dia}, {anio}") }
}

/// El día (hora local) de un mensaje: un número para comparar y cómo se muestra.
pub fn dia(t: u64) -> (u32, String) {
    let d = local(t);
    let (anio, mes, dia) = (d.year(), d.month0(), d.day());
    let clave = u32::try_from(anio).unwrap_or(0) * 10_000 + mes * 100 + dia;
    (clave, rotulo_dia(anio, mes, dia, Local::now().year()))
}

/// "14:02".
pub fn hora_exacta(t: u64) -> String {
    let d = local(t);
    format!("{:02}:{:02}", d.hour(), d.minute())
}

/// El nombre del archivo de un respaldo hecho ese día (`mes` de 1 a 12): `phunes-backup-2026-11-20.txt`.
pub fn nombre_de_respaldo_en(anio: i32, mes: u32, dia: u32) -> String {
    format!("phunes-backup-{anio:04}-{mes:02}-{dia:02}.txt")
}

/// El de un respaldo hecho hoy.
pub fn nombre_de_respaldo() -> String {
    let hoy = Local::now();
    nombre_de_respaldo_en(hoy.year(), hoy.month(), hoy.day())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn rotulos() {
        assert_eq!(rotulo_dia(2026, 10, 19, 2026), "Nov 19");
        assert_eq!(rotulo_dia(2025, 0, 3, 2026), "Jan 3, 2025");
        assert_eq!(rotulo_dia(2026, 99, 1, 2026), "Dec 1");
        assert_eq!(nombre_de_respaldo_en(2026, 11, 20), "phunes-backup-2026-11-20.txt");
        assert_eq!(nombre_de_respaldo_en(2027, 1, 2), "phunes-backup-2027-01-02.txt");
    }

    #[test]
    fn horas_de_hoy_y_de_otro_dia() {
        let ahora = Local::now().timestamp() as u64;
        assert_eq!(hora(ahora).len(), 5);
        assert!(hora(ahora).contains(':'));
        // Hace diez días: día/mes.
        assert!(hora(ahora - 10 * 86_400).contains('/'));
        let (a, _) = dia(ahora);
        let (b, _) = dia(ahora - 10 * 86_400);
        assert_ne!(a, b);
        assert_eq!(dia(ahora).0, dia(ahora).0);
        assert_eq!(hora_exacta(ahora), hora(ahora));
        // Lo que no es una fecha no revienta.
        let _ = (hora(u64::MAX), dia(u64::MAX), hora_exacta(u64::MAX));
    }
}
