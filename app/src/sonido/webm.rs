//! El WebM de las notas de voz (códec 1 del marco, `audio/webm;codecs=opus`): armarlo con lo que graba
//! la app y leer el que graba Chrome (o la app).
//!
//! Lo que arma es lo que arma Chrome con `MediaRecorder` (la cabecera EBML, un Segment con Info, Tracks
//! con una pista Opus y su `OpusHead`, y Clusters con SimpleBlocks), con dos cosas que Chrome no puede
//! poner porque escribe mientras graba: los tamaños de todo y la duración en Info (así el navegador sabe
//! cuánto dura antes de reproducirla).
//!
//! Lo que lee: cualquier WebM con una pista `A_OPUS`, con tamaños conocidos o "desconocidos" (los de
//! Chrome), SimpleBlocks o BlockGroups, con o sin "lacing". Nada de acá entra en pánico con bytes rotos.

/// Los elementos que se usan (sus ids, con los bits de largo, como van escritos).
const EBML: u32 = 0x1A45_DFA3;
const EBML_VERSION: u32 = 0x4286;
const EBML_READ_VERSION: u32 = 0x42F7;
const EBML_MAX_ID: u32 = 0x42F2;
const EBML_MAX_SIZE: u32 = 0x42F3;
const DOC_TYPE: u32 = 0x4282;
const DOC_TYPE_VERSION: u32 = 0x4287;
const DOC_TYPE_READ_VERSION: u32 = 0x4285;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMECODE_SCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const MUXING_APP: u32 = 0x4D80;
const WRITING_APP: u32 = 0x5741;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_UID: u32 = 0x73C5;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CODEC_DELAY: u32 = 0x56AA;
const SEEK_PRE_ROLL: u32 = 0x56BB;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;
const CLUSTER: u32 = 0x1F43_B675;
const TIMECODE: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;

/// La escala de tiempo: milisegundos (como Chrome).
const ESCALA_NS: u64 = 1_000_000;
/// Un Cluster nuevo cada tanto (ms): el tiempo de cada bloque va relativo al de su Cluster, en 16 bits.
const CLUSTER_MS: u64 = 5_000;
/// Lo que se le pide al reproductor que decodifique antes de un salto (ns): lo que recomienda Opus.
const PRE_ROLL_NS: u64 = 80_000_000;
/// El número de la única pista.
const PISTA: u64 = 1;
/// Un identificador cualquiera de la pista (distinto de 0): basta con que sea único en el archivo.
const PISTA_UID: u64 = 0x6865_7863_6861_7401;

// ───────────── escribir ─────────────

/// El largo de un número en EBML (un "vint"): `n` en el menor largo posible (1 a 8 bytes).
fn vint(n: u64, v: &mut Vec<u8>) {
    let mut largo = 1;
    // Todo en 1 en un largo es "tamaño desconocido": ese valor pasa al largo siguiente.
    while largo < 8 && n >= (1u64 << (7 * largo)) - 1 {
        largo += 1;
    }
    let marcado = n | (1u64 << (7 * largo));
    v.extend_from_slice(&marcado.to_be_bytes()[8 - largo..]);
}

fn id(i: u32, v: &mut Vec<u8>) {
    let b = i.to_be_bytes();
    let desde = b.iter().position(|x| *x != 0).unwrap_or(3);
    v.extend_from_slice(&b[desde..]);
}

fn elemento(i: u32, cuerpo: &[u8], v: &mut Vec<u8>) {
    id(i, v);
    vint(cuerpo.len() as u64, v);
    v.extend_from_slice(cuerpo);
}

fn entero(i: u32, n: u64, v: &mut Vec<u8>) {
    let b = n.to_be_bytes();
    let desde = b.iter().position(|x| *x != 0).unwrap_or(7);
    elemento(i, &b[desde..], v);
}

fn flotante(i: u32, x: f64, v: &mut Vec<u8>) {
    elemento(i, &x.to_be_bytes(), v);
}

/// La cabecera de Opus que va en CodecPrivate (RFC 7845 §5.1): mono, sin ganancia, familia 0.
pub fn cabeza_opus(pre_skip: u16, tasa_original: u32) -> Vec<u8> {
    let mut c = b"OpusHead".to_vec();
    c.push(1);
    c.push(1);
    c.extend_from_slice(&pre_skip.to_le_bytes());
    c.extend_from_slice(&tasa_original.to_le_bytes());
    c.extend_from_slice(&0i16.to_le_bytes());
    c.push(0);
    c
}

/// Arma el WebM de una nota: los paquetes Opus en orden (cada uno de `cuadro_ms`), el `pre_skip` del
/// codificador (muestras a 48 kHz) y lo que dura de verdad (ms, sin el relleno del último cuadro).
pub fn armar(paquetes: &[Vec<u8>], cuadro_ms: u64, pre_skip: u16, duracion_ms: f64) -> Vec<u8> {
    let mut cabecera = vec![];
    entero(EBML_VERSION, 1, &mut cabecera);
    entero(EBML_READ_VERSION, 1, &mut cabecera);
    entero(EBML_MAX_ID, 4, &mut cabecera);
    entero(EBML_MAX_SIZE, 8, &mut cabecera);
    elemento(DOC_TYPE, b"webm", &mut cabecera);
    entero(DOC_TYPE_VERSION, 4, &mut cabecera);
    entero(DOC_TYPE_READ_VERSION, 2, &mut cabecera);

    let mut segmento = vec![];
    let mut info = vec![];
    entero(TIMECODE_SCALE, ESCALA_NS, &mut info);
    flotante(DURATION, duracion_ms, &mut info);
    elemento(MUXING_APP, b"phunes", &mut info);
    elemento(WRITING_APP, b"phunes", &mut info);
    elemento(INFO, &info, &mut segmento);

    let mut audio = vec![];
    flotante(SAMPLING_FREQUENCY, 48_000.0, &mut audio);
    entero(CHANNELS, 1, &mut audio);
    let mut pista = vec![];
    entero(TRACK_NUMBER, PISTA, &mut pista);
    entero(TRACK_UID, PISTA_UID, &mut pista);
    entero(TRACK_TYPE, 2, &mut pista);
    elemento(CODEC_ID, b"A_OPUS", &mut pista);
    elemento(CODEC_PRIVATE, &cabeza_opus(pre_skip, 48_000), &mut pista);
    entero(CODEC_DELAY, u64::from(pre_skip) * 1_000_000_000 / 48_000, &mut pista);
    entero(SEEK_PRE_ROLL, PRE_ROLL_NS, &mut pista);
    elemento(AUDIO, &audio, &mut pista);
    let mut pistas = vec![];
    elemento(TRACK_ENTRY, &pista, &mut pistas);
    elemento(TRACKS, &pistas, &mut segmento);

    let mut cluster: Vec<u8> = vec![];
    let mut inicio = 0u64;
    for (i, p) in paquetes.iter().enumerate() {
        let t = i as u64 * cuadro_ms;
        if i == 0 || t - inicio >= CLUSTER_MS {
            if i > 0 {
                elemento(CLUSTER, &cluster, &mut segmento);
            }
            cluster.clear();
            inicio = t;
            entero(TIMECODE, inicio, &mut cluster);
        }
        let mut bloque = Vec::with_capacity(p.len() + 4);
        vint(PISTA, &mut bloque);
        bloque.extend_from_slice(&((t - inicio) as i16).to_be_bytes());
        // Cuadro clave, sin "lacing" (lo que pone Chrome).
        bloque.push(0x80);
        bloque.extend_from_slice(p);
        elemento(SIMPLE_BLOCK, &bloque, &mut cluster);
    }
    if !paquetes.is_empty() {
        elemento(CLUSTER, &cluster, &mut segmento);
    }

    let mut v = Vec::with_capacity(cabecera.len() + segmento.len() + 24);
    elemento(EBML, &cabecera, &mut v);
    elemento(SEGMENT, &segmento, &mut v);
    v
}

/// Lo que agrega el WebM a una nota de `paquetes` paquetes de `bytes` bytes entre todos (para cortar a
/// tiempo mientras se graba): la cabecera, un SimpleBlock por paquete y un Cluster cada `CLUSTER_MS`.
pub fn estimar(paquetes: usize, bytes: usize, cuadro_ms: u64) -> usize {
    let clusters = (paquetes as u64 * cuadro_ms).div_ceil(CLUSTER_MS) as usize;
    // Cabecera y pista: unos 150 bytes. Cada bloque: id, largo (2), pista, tiempo y banderas.
    160 + bytes + paquetes * 6 + clusters * 16
}

// ───────────── leer ─────────────

/// Lo que se saca de un WebM con Opus.
#[derive(Debug, Default)]
pub struct Leido {
    /// El CodecPrivate de la pista Opus (`OpusHead`).
    pub cabeza: Vec<u8>,
    pub paquetes: Vec<Vec<u8>>,
    /// La duración que dice Info, en ms (Chrome no la pone).
    pub duracion_ms: Option<f64>,
}

/// Un número EBML en `d[pos..]`: (valor sin la marca, largo). `desconocido` = todos los bits en 1.
fn leer_vint(d: &[u8], pos: usize, con_marca: bool) -> Option<(u64, usize, bool)> {
    let primero = *d.get(pos)?;
    let largo = primero.leading_zeros() as usize + 1;
    if largo > 8 {
        return None;
    }
    let bytes = d.get(pos..pos + largo)?;
    let mut n = 0u64;
    for b in bytes {
        n = (n << 8) | u64::from(*b);
    }
    let sin_marca = n & !(1u64 << (7 * largo));
    let desconocido = sin_marca == (1u64 << (7 * largo)) - 1;
    Some((if con_marca { n } else { sin_marca }, largo, desconocido))
}

fn leer_entero(c: &[u8]) -> u64 {
    c.iter().take(8).fold(0, |n, b| (n << 8) | u64::from(*b))
}

fn leer_flotante(c: &[u8]) -> Option<f64> {
    match c.len() {
        4 => Some(f64::from(f32::from_be_bytes(c.try_into().ok()?))),
        8 => Some(f64::from_be_bytes(c.try_into().ok()?)),
        _ => None,
    }
}

/// Los cuadros de un bloque (SimpleBlock o Block) de la pista `pista`, según su "lacing".
fn cuadros_de(b: &[u8], pista: u64) -> Result<Vec<Vec<u8>>, &'static str> {
    let (numero, largo, _) = leer_vint(b, 0, false).ok_or("bad block")?;
    if numero != pista {
        return Ok(vec![]);
    }
    let banderas = *b.get(largo + 2).ok_or("bad block")?;
    let mut pos = largo + 3;
    let resto = |pos: usize| b.get(pos..).ok_or("bad block");
    match (banderas >> 1) & 3 {
        0 => Ok(vec![resto(pos)?.to_vec()]),
        lacing => {
            let n = usize::from(*b.get(pos).ok_or("bad block")?) + 1;
            pos += 1;
            let mut largos = Vec::with_capacity(n);
            match lacing {
                // Xiph: cada largo en bytes de 255 que se suman.
                1 => {
                    for _ in 0..n - 1 {
                        let mut l = 0usize;
                        loop {
                            let x = *b.get(pos).ok_or("bad block")?;
                            pos += 1;
                            l += usize::from(x);
                            if x != 255 {
                                break;
                            }
                        }
                        largos.push(l);
                    }
                }
                // EBML: el primero entero, los demás como diferencia con el anterior.
                3 => {
                    let (primero, l, _) = leer_vint(b, pos, false).ok_or("bad block")?;
                    pos += l;
                    let mut anterior = primero as i64;
                    largos.push(primero as usize);
                    for _ in 1..n - 1 {
                        let (d, l, _) = leer_vint(b, pos, false).ok_or("bad block")?;
                        pos += l;
                        let medio = (1i64 << (7 * l - 1)) - 1;
                        anterior += d as i64 - medio;
                        largos.push(usize::try_from(anterior).map_err(|_| "bad block")?);
                    }
                }
                // Fijo: todos del mismo largo.
                _ => {
                    let total = resto(pos)?.len();
                    if total % n != 0 {
                        return Err("bad block");
                    }
                    largos = vec![total / n; n - 1];
                }
            }
            let usados: usize = largos.iter().sum();
            let ultimo = resto(pos)?.len().checked_sub(usados).ok_or("bad block")?;
            largos.push(ultimo);
            let mut v = Vec::with_capacity(n);
            for l in largos {
                v.push(b.get(pos..pos + l).ok_or("bad block")?.to_vec());
                pos += l;
            }
            Ok(v)
        }
    }
}

/// Lee un WebM: la cabecera y los paquetes de su pista Opus.
pub fn leer(d: &[u8]) -> Result<Leido, &'static str> {
    let malo = "not a WebM file";
    let (primero, _, _) = leer_vint(d, 0, true).ok_or(malo)?;
    if primero != u64::from(EBML) {
        return Err(malo);
    }
    // Las pistas: (número, códec, CodecPrivate).
    let mut pistas: Vec<(u64, String, Vec<u8>)> = vec![];
    let mut leido = Leido::default();
    let mut escala = ESCALA_NS as f64;
    let mut duracion = None;
    let mut bloques: Vec<&[u8]> = vec![];
    let mut pos = 0;
    while pos < d.len() {
        let (i, li, _) = leer_vint(d, pos, true).ok_or(malo)?;
        let (largo, ll, desconocido) = leer_vint(d, pos + li, false).ok_or(malo)?;
        let cuerpo = pos + li + ll;
        let i = u32::try_from(i).map_err(|_| malo)?;
        // Los que tienen adentro lo que interesa: se entra (sirve aunque el tamaño sea desconocido).
        if matches!(i, SEGMENT | CLUSTER | TRACKS | TRACK_ENTRY | INFO | BLOCK_GROUP) {
            if i == TRACK_ENTRY {
                pistas.push((0, String::new(), vec![]));
            }
            pos = cuerpo;
            continue;
        }
        if desconocido {
            return Err(malo);
        }
        let fin = cuerpo.checked_add(usize::try_from(largo).map_err(|_| malo)?).ok_or(malo)?;
        // Un archivo cortado: lo que entró hasta acá vale.
        let Some(c) = d.get(cuerpo..fin) else { break };
        match i {
            TIMECODE_SCALE => escala = leer_entero(c) as f64,
            DURATION => duracion = leer_flotante(c),
            TRACK_NUMBER => {
                if let Some(p) = pistas.last_mut() {
                    p.0 = leer_entero(c);
                }
            }
            CODEC_ID => {
                if let Some(p) = pistas.last_mut() {
                    p.1 = String::from_utf8_lossy(c).trim_end_matches('\0').to_string();
                }
            }
            CODEC_PRIVATE => {
                if let Some(p) = pistas.last_mut() {
                    p.2 = c.to_vec();
                }
            }
            SIMPLE_BLOCK | BLOCK => bloques.push(c),
            _ => {}
        }
        pos = fin;
    }
    let (pista, _, cabeza) = pistas.into_iter().find(|p| p.1 == "A_OPUS").ok_or("not an Opus voice note")?;
    leido.cabeza = cabeza;
    for b in bloques {
        leido.paquetes.extend(cuadros_de(b, pista)?);
    }
    leido.duracion_ms = duracion.map(|x| x * escala / 1_000_000.0).filter(|x| x.is_finite() && *x > 0.0);
    Ok(leido)
}

/// El `pre_skip` de una `OpusHead` (muestras a 48 kHz que se descartan al principio).
pub fn pre_skip_de(cabeza: &[u8]) -> Option<u16> {
    if cabeza.len() < 19 || &cabeza[..8] != b"OpusHead" {
        return None;
    }
    Some(u16::from_le_bytes([cabeza[10], cabeza[11]]))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn numeros_ebml() {
        for (n, esperado) in [(0u64, vec![0x80]), (1, vec![0x81]), (126, vec![0xFE]), (127, vec![0x40, 0x7F]), (300, vec![0x41, 0x2C]), (16_383, vec![0x20, 0x3F, 0xFF])] {
            let mut v = vec![];
            vint(n, &mut v);
            assert_eq!(v, esperado, "{n}");
            assert_eq!(leer_vint(&v, 0, false).map(|x| (x.0, x.1, x.2)), Some((n, v.len(), false)));
        }
        // "Tamaño desconocido", como lo escribe Chrome en el Segment y los Clusters.
        assert_eq!(leer_vint(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 0, false).map(|x| x.2), Some(true));
        assert_eq!(leer_vint(&[0xFF], 0, false).map(|x| x.2), Some(true));
        assert!(leer_vint(&[0x00, 1, 2], 0, false).is_none());
    }

    #[test]
    fn armar_y_leer() {
        // 130 paquetes de 60 ms (7,8 s: dos Clusters).
        let paquetes: Vec<Vec<u8>> = (0..130u32).map(|i| vec![(i % 251) as u8; 20 + (i as usize % 40)]).collect();
        let w = armar(&paquetes, 60, 312, 7_777.0);
        // La cabecera EBML con DocType "webm", y el Segment.
        assert_eq!(&w[..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        assert!(w.windows(6).any(|x| x == [0x42, 0x82, 0x84, b'w', b'e', b'b']));
        let l = leer(&w).unwrap();
        assert_eq!(l.paquetes, paquetes);
        assert_eq!(l.duracion_ms, Some(7_777.0));
        assert_eq!(pre_skip_de(&l.cabeza), Some(312));
        assert_eq!(l.cabeza, cabeza_opus(312, 48_000));
        // Lo que se estima para cortar a tiempo queda cerca de lo armado.
        let est = estimar(paquetes.len(), paquetes.iter().map(Vec::len).sum(), 60);
        assert!(est >= w.len() && est < w.len() + 200, "estimado {est}, armado {}", w.len());
        // Cortado a la mitad: lo que entró vale, y nada revienta con basura.
        let mitad = leer(&w[..w.len() / 2]).unwrap();
        assert!(!mitad.paquetes.is_empty() && mitad.paquetes.len() < paquetes.len());
        for n in [0, 3, 40, 100, 250] {
            let _ = leer(&w[..n.min(w.len())]);
        }
        let mut roto = w.clone();
        for i in (0..roto.len()).step_by(7) {
            roto[i] ^= 0x5A;
        }
        let _ = leer(&roto);
        assert!(leer(b"OggS....").is_err());
    }

    /// Como lo escribe Chrome: Segment y Cluster de tamaño desconocido, sin Duration, y bloques con
    /// "lacing" (Xiph, fijo y EBML) para que la lectura no dependa de cómo lo arme cada navegador.
    #[test]
    fn leer_como_chrome() {
        let desconocido = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let mut w = vec![];
        let mut cab = vec![];
        elemento(DOC_TYPE, b"webm", &mut cab);
        elemento(EBML, &cab, &mut w);
        id(SEGMENT, &mut w);
        w.extend_from_slice(&desconocido);
        let mut info = vec![];
        entero(TIMECODE_SCALE, ESCALA_NS, &mut info);
        elemento(MUXING_APP, b"Chrome", &mut info);
        elemento(INFO, &info, &mut w);
        let mut pista = vec![];
        elemento(CODEC_ID, b"A_OPUS", &mut pista);
        entero(TRACK_NUMBER, 1, &mut pista);
        elemento(CODEC_PRIVATE, &cabeza_opus(312, 48_000), &mut pista);
        let mut pistas = vec![];
        elemento(TRACK_ENTRY, &pista, &mut pistas);
        elemento(TRACKS, &pistas, &mut w);
        id(CLUSTER, &mut w);
        w.extend_from_slice(&desconocido);
        entero(TIMECODE, 0, &mut w);
        elemento(SIMPLE_BLOCK, &[0x81, 0, 0, 0x80, 1, 2, 3], &mut w);
        // Xiph: 3 cuadros de 2, 300 y 1 bytes.
        let mut xiph = vec![0x81, 0, 20, 0x82, 2, 2, 255, 45];
        xiph.extend(std::iter::repeat_n(9u8, 2));
        xiph.extend(std::iter::repeat_n(8u8, 300));
        xiph.push(7);
        elemento(SIMPLE_BLOCK, &xiph, &mut w);
        // Fijo: 2 cuadros de 3.
        elemento(SIMPLE_BLOCK, &[0x81, 0, 40, 0x84, 1, 4, 4, 4, 5, 5, 5], &mut w);
        // EBML: 3 cuadros de 2, 3 y 1 (el segundo como +1 sobre el primero).
        let mut bg = vec![];
        elemento(BLOCK, &[0x81, 0, 60, 0x06, 2, 0x82, 0xC0, 6, 6, 7, 7, 7, 8], &mut bg);
        elemento(BLOCK_GROUP, &bg, &mut w);
        // Un bloque de otra pista no cuenta.
        elemento(SIMPLE_BLOCK, &[0x82, 0, 80, 0x80, 99], &mut w);
        let l = leer(&w).unwrap();
        let esperado: Vec<Vec<u8>> = vec![vec![1, 2, 3], vec![9, 9], vec![8; 300], vec![7], vec![4, 4, 4], vec![5, 5, 5], vec![6, 6], vec![7, 7, 7], vec![8]];
        assert_eq!(l.paquetes, esperado);
        assert_eq!(l.duracion_ms, None);
        assert_eq!(pre_skip_de(&l.cabeza), Some(312));
    }
}
