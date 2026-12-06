//! La plataforma nativa del motor (el MCP, la app de escritorio y la de Android): tokio en un solo hilo (las
//! tareas van con `spawn_local`, así que todo corre dentro de un `LocalSet`), reqwest con rustls (ring, sin OpenSSL) y
//! lo guardado en una carpeta: un archivo por llave, solo para su dueño (0600, en una carpeta 0700),
//! escrito entero y cambiado de un golpe (`rename`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use crate::plataforma::{self, Futuro, Plataforma};
use crate::red::VENCIDO;

pub struct Nativo {
    cliente: reqwest::Client,
    /// Dónde va lo guardado. `None`: no se guarda nada.
    carpeta: Option<PathBuf>,
}

impl Nativo {
    pub fn nueva(carpeta: Option<PathBuf>) -> Result<Nativo, String> {
        // rustls sin proveedor por defecto: ring, el mismo en todos lados (si ya había uno, queda ese).
        let _ = rustls::crypto::ring::default_provider().install_default();
        let constructor = reqwest::Client::builder().user_agent("phunes");
        // En Android, el verificador del sistema (rustls-platform-verifier) pide JNI y un componente de
        // Kotlin que se baja aparte: las raíces de Mozilla compiladas adentro alcanzan para los nodos.
        #[cfg(target_os = "android")]
        let constructor = constructor.tls_certs_only(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|c| reqwest::Certificate::from_der(c).ok()));
        let cliente = constructor.build().map_err(|e| format!("cannot start the HTTP client: {e}"))?;
        Ok(Nativo { cliente, carpeta })
    }

    fn archivo(&self, llave: &str) -> Result<PathBuf, String> {
        let carpeta = self.carpeta.as_ref().ok_or("nothing is saved here")?;
        Ok(carpeta.join(nombre_de_archivo(llave)))
    }
}

/// Pone la nativa como la plataforma de este hilo. `carpeta`: dónde va lo guardado.
pub fn instalar(carpeta: Option<PathBuf>) -> Result<(), String> {
    plataforma::instalar(Rc::new(Nativo::nueva(carpeta)?));
    Ok(())
}

/// El archivo de una llave: sus letras, números, `-` y `_`; lo demás, `-` (`phunes:v5` → `phunes-v5`).
fn nombre_de_archivo(llave: &str) -> String {
    llave.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

/// Crea la carpeta (y las de arriba) si falta; la última, solo para su dueño.
pub fn crear_carpeta(carpeta: &Path) -> Result<(), String> {
    if carpeta.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(carpeta).map_err(|e| format!("cannot create {}: {e}", carpeta.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(carpeta, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("cannot protect {}: {e}", carpeta.display()))?;
    }
    Ok(())
}

/// Escribe el archivo entero al lado (solo para su dueño) y lo pone en su lugar de un golpe.
pub fn escribir_archivo(ruta: &Path, bytes: &[u8]) -> Result<(), String> {
    let carpeta = ruta.parent().ok_or("invalid path")?;
    crear_carpeta(carpeta)?;
    let temporal = ruta.with_extension("nuevo");
    let mut opciones = std::fs::OpenOptions::new();
    opciones.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opciones, 0o600);
    let escrito = opciones.open(&temporal).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = escrito.and_then(|_| std::fs::rename(&temporal, ruta)) {
        let _ = std::fs::remove_file(&temporal);
        return Err(format!("cannot save {}: {e}", ruta.display()));
    }
    Ok(())
}

impl Plataforma for Nativo {
    fn traer(&self, url: &str, cuerpo: Option<&str>, ms: u32) -> Futuro<Result<(u16, String), String>> {
        let pedido = match cuerpo {
            Some(cuerpo) => self.cliente.post(url).header("Content-Type", "application/json").body(cuerpo.to_string()),
            None => self.cliente.get(url),
        }
        .timeout(Duration::from_millis(u64::from(ms)));
        Box::pin(async move {
            // Sin respuesta es "no connection", y al vencer el tope, `timeout`.
            let fallo = |e: reqwest::Error| if e.is_timeout() { VENCIDO.to_string() } else { "no connection".to_string() };
            let respuesta = pedido.send().await.map_err(fallo)?;
            let estado = respuesta.status().as_u16();
            let texto = respuesta.text().await.map_err(fallo)?;
            Ok((estado, texto))
        })
    }

    fn ahora_ms(&self) -> f64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
    }

    fn dormir(&self, ms: u32) -> Futuro<()> {
        Box::pin(tokio::time::sleep(Duration::from_millis(u64::from(ms))))
    }

    fn lanzar(&self, tarea: Futuro<()>) {
        tokio::task::spawn_local(tarea);
    }

    fn leer(&self, llave: &str) -> Result<Option<String>, String> {
        let ruta = self.archivo(llave)?;
        match std::fs::read_to_string(&ruta) {
            Ok(texto) => Ok(Some(texto)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", ruta.display())),
        }
    }

    fn escribir(&self, llave: &str, texto: &str) -> Result<(), String> {
        escribir_archivo(&self.archivo(llave)?, texto.as_bytes())
    }

    fn quitar(&self, llave: &str) -> Result<(), String> {
        let ruta = self.archivo(llave)?;
        match std::fs::remove_file(&ruta) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cannot delete {}: {e}", ruta.display())),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn nombres_de_archivo() {
        assert_eq!(nombre_de_archivo("phunes:v5"), "phunes-v5");
        assert_eq!(nombre_de_archivo("../x/y"), "---x-y");
    }

    #[test]
    fn lo_guardado_en_una_carpeta() {
        let carpeta = std::env::temp_dir().join(format!("phunes-nativo-{}", std::process::id()));
        let p = Nativo::nueva(Some(carpeta.join("adentro"))).unwrap();
        assert_eq!(p.leer("phunes:v5"), Ok(None));
        p.escribir("phunes:v5", "uno").unwrap();
        p.escribir("phunes:v5", "dos").unwrap();
        assert_eq!(p.leer("phunes:v5"), Ok(Some("dos".into())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let modo = |r: &Path| std::fs::metadata(r).unwrap().permissions().mode() & 0o777;
            assert_eq!((modo(&carpeta.join("adentro/phunes-v5")), modo(&carpeta.join("adentro"))), (0o600, 0o700));
        }
        p.quitar("phunes:v5").unwrap();
        assert_eq!(p.leer("phunes:v5"), Ok(None));
        p.quitar("phunes:v5").unwrap();
        assert!(Nativo::nueva(None).unwrap().escribir("x", "y").is_err());
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
