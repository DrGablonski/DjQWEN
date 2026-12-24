//! Encoder-Vorlauf aus MP4-Dateien: Symphonia wertet die Schnittliste (`elst`) nicht aus.

use std::io::{Read, Seek, SeekFrom};

/// Größtes `moov`, das noch eingelesen wird.
const MOOV_HOECHSTENS: u64 = 16 << 20;

/// Vorlauf der Tonspur in deren Zeiteinheit und die gültige Länge in Sekunden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Schnitt {
    pub vorlauf: u64,
    pub einheit: u32,
    pub laenge: f64,
}

/// Liest die Schnittliste und setzt den Strom an den Anfang zurück.
pub(crate) fn schnittliste<S: Read + Seek + ?Sized>(strom: &mut S) -> Option<Schnitt> {
    let ergebnis = suchen(strom);
    strom.seek(SeekFrom::Start(0)).ok()?;
    ergebnis
}

fn suchen<S: Read + Seek + ?Sized>(strom: &mut S) -> Option<Schnitt> {
    let mut ort = 0u64;
    // Kaputte Längenangaben dürfen die Schleife nicht endlos machen.
    for _ in 0..256 {
        strom.seek(SeekFrom::Start(ort)).ok()?;
        let mut kopf = [0u8; 8];
        strom.read_exact(&mut kopf).ok()?;
        let mut laenge = u64::from(u32::from_be_bytes(kopf[..4].try_into().ok()?));
        let mut kopflaenge = 8;
        if laenge == 1 {
            let mut gross = [0u8; 8];
            strom.read_exact(&mut gross).ok()?;
            laenge = u64::from_be_bytes(gross);
            kopflaenge = 16;
        }
        if ort == 0 && &kopf[4..] != b"ftyp" {
            return None;
        }
        if &kopf[4..] == b"moov" {
            let n = laenge.checked_sub(kopflaenge)?;
            if n > MOOV_HOECHSTENS {
                return None;
            }
            let mut moov = vec![0u8; n as usize];
            strom.read_exact(&mut moov).ok()?;
            return aus_moov(&moov);
        }
        if laenge < kopflaenge {
            return None;
        }
        ort = ort.checked_add(laenge)?;
    }
    None
}

/// Unterkästen eines Kastens als (Art, Inhalt).
fn kaesten(mut daten: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        if daten.len() < 8 {
            return None;
        }
        let n = u32::from_be_bytes(daten[..4].try_into().ok()?) as usize;
        if n < 8 || n > daten.len() {
            return None;
        }
        let (kasten, rest) = daten.split_at(n);
        daten = rest;
        Some((&kasten[4..8], &kasten[8..]))
    })
}

fn kind<'a>(daten: &'a [u8], art: &[u8]) -> Option<&'a [u8]> {
    kaesten(daten).find(|(a, _)| *a == art).map(|(_, i)| i)
}

fn zahl(daten: &[u8], ab: usize, breite: usize) -> Option<u64> {
    let teil = daten.get(ab..ab + breite)?;
    Some(teil.iter().fold(0, |z, &b| z << 8 | u64::from(b)))
}

/// Zeiteinheit aus `mvhd` oder `mdhd`.
fn einheit(kopf: &[u8]) -> Option<u32> {
    let ab = if *kopf.first()? == 1 { 20 } else { 12 };
    u32::try_from(zahl(kopf, ab, 4)?).ok().filter(|&e| e > 0)
}

fn aus_moov(moov: &[u8]) -> Option<Schnitt> {
    let film = einheit(kind(moov, b"mvhd")?)?;
    for (_, trak) in kaesten(moov).filter(|(a, _)| *a == b"trak") {
        let mdia = kind(trak, b"mdia")?;
        if kind(mdia, b"hdlr").and_then(|h| h.get(8..12)) != Some(b"soun") {
            continue;
        }
        let spur = einheit(kind(mdia, b"mdhd")?)?;
        let elst = kind(kind(trak, b"edts")?, b"elst")?;
        let lang = *elst.first()? == 1;
        let (breite, schritt) = if lang { (8, 20) } else { (4, 12) };
        let anzahl = zahl(elst, 4, 4)?.min(64);
        for i in 0..anzahl as usize {
            let ab = 8 + i * schritt;
            let dauer = zahl(elst, ab, breite)?;
            let start = zahl(elst, ab + breite, breite)?;
            // -1 ist eine leere Schnittstelle (Versatz), keine Tondaten.
            let leer = if lang { u64::MAX } else { u64::from(u32::MAX) };
            if start != leer {
                return Some(Schnitt {
                    vorlauf: start,
                    einheit: spur,
                    laenge: dauer as f64 / f64::from(film),
                });
            }
        }
    }
    None
}
