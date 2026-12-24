//! Klanganalyse eines ganzen Titels.
//!
//! Lautheit und Spitze entstehen beim Dekodieren; für alles Weitere bleibt nur eine
//! Mono-Fassung mit 22,05 kHz im Speicher (rund 5 MB je Minute).

mod aufbau;
mod spektrum;
mod tempo;
mod tonart;

use std::panic::{AssertUnwindSafe, catch_unwind};

use djqwen_modell::{Analyse, Fehler, Tonstrom};
use ebur128::{EbuR128, Mode};

use crate::dekoder::Dekoder;
use crate::umrechner::Umrechner;

/// Fassung des Verfahrens (siehe [`Analyse::fassung`]).
pub const ANALYSE_FASSUNG: u32 = 2;

pub(crate) const RATE: u32 = 22_050;
/// Länger wird nicht untersucht (Speicher).
const HOECHSTENS: usize = 30 * 60 * RATE as usize;

/// Untersucht einen Titel. `weiter` erhält den Fortschritt 0..1 und liefert `false`, um
/// abzubrechen.
pub fn analysieren(
    strom: Box<dyn Tonstrom>,
    format: &str,
    weiter: &dyn Fn(f64) -> bool,
) -> Result<Analyse, Fehler> {
    catch_unwind(AssertUnwindSafe(|| untersuchen(strom, format, weiter))).unwrap_or_else(|_| {
        Err(Fehler::Unlesbar(
            "Der Titel ließ sich nicht untersuchen.".into(),
        ))
    })
}

struct Klang {
    mono: Vec<f32>,
    lufs: f64,
    spitze: f32,
}

fn dekodieren(
    strom: Box<dyn Tonstrom>,
    format: &str,
    weiter: &dyn Fn(f64) -> bool,
) -> Result<Klang, Fehler> {
    let mut dekoder = Dekoder::oeffnen(strom, format)?;
    let rate = dekoder.rate;
    let intern = |e: String| Fehler::Unlesbar(e);
    let mut umrechner = Umrechner::neu(rate, RATE).map_err(intern)?;
    let mut lautheit = EbuR128::new(2, rate, Mode::I).map_err(|e| intern(e.to_string()))?;
    let gesamt = dekoder.gesamt.unwrap_or(0);
    let (mut roh, mut schmal) = (Vec::new(), Vec::new());
    let mut mono = Vec::new();
    let mut spitze = 0.0f32;
    let (mut gelesen, mut gemeldet) = (0u64, 0u64);
    loop {
        roh.clear();
        match dekoder.lesen(&mut roh) {
            Ok(Some(_)) => {}
            Ok(None) => break,
            // Hinter einer kaputten Stelle: untersuchen, was da ist.
            Err(Fehler::Unlesbar(_)) if mono.len() > 5 * RATE as usize => break,
            Err(e) => return Err(e),
        }
        lautheit
            .add_frames_f32(roh.as_flattened())
            .map_err(|e| intern(e.to_string()))?;
        spitze = roh
            .as_flattened()
            .iter()
            .fold(spitze, |m, x| m.max(x.abs()));
        for r in &mut roh {
            *r = [0.5 * (r[0] + r[1]); 2];
        }
        schmal.clear();
        umrechner.schieben(&roh, &mut schmal);
        mono.extend(schmal.iter().map(|r| r[0]));
        gelesen += roh.len() as u64;
        if gelesen >= gemeldet + u64::from(rate) {
            gemeldet = gelesen;
            let anteil = if gesamt > 0 {
                (gelesen as f64 / gesamt as f64).min(1.0)
            } else {
                0.0
            };
            if !weiter(0.6 * anteil) {
                return Err(Fehler::Abgebrochen);
            }
        }
        if mono.len() >= HOECHSTENS {
            break;
        }
    }
    schmal.clear();
    umrechner.abschliessen(&mut schmal);
    mono.extend(schmal.iter().map(|r| r[0]));
    if mono.is_empty() {
        return Err(Fehler::Unlesbar("Die Datei enthält keinen Ton.".into()));
    }
    let lufs = lautheit.loudness_global().unwrap_or(-70.0);
    Ok(Klang {
        mono,
        lufs: if lufs.is_finite() {
            lufs.max(-70.0)
        } else {
            -70.0
        },
        spitze,
    })
}

fn untersuchen(
    strom: Box<dyn Tonstrom>,
    format: &str,
    weiter: &dyn Fn(f64) -> bool,
) -> Result<Analyse, Fehler> {
    if !weiter(0.0) {
        return Err(Fehler::Abgebrochen);
    }
    let klang = dekodieren(strom, format, weiter)?;
    let stufe = |p: f64| {
        if weiter(p) {
            Ok(())
        } else {
            Err(Fehler::Abgebrochen)
        }
    };
    let dauer = klang.mono.len() as f64 / f64::from(RATE);
    let (klang_von, klang_bis) = aufbau::hoerbar(&klang.mono);
    let welle = aufbau::wellenform(&klang.mono);
    let anschlaege = spektrum::anschlaege(&klang.mono);
    stufe(0.7)?;
    let merkmale = tempo::Merkmale::neu(&klang.mono, &anschlaege);
    let takt = tempo::bestimmen(&klang.mono, &anschlaege, &merkmale, klang_von, klang_bis);
    stufe(0.85)?;
    let tonart = tonart::bestimmen(&klang.mono);
    stufe(0.95)?;

    let mut ergebnis = Analyse {
        fassung: ANALYSE_FASSUNG,
        dauer,
        tonart,
        lufs: klang.lufs,
        spitze: f64::from(klang.spitze),
        klang_von,
        klang_bis,
        erster_schlag: klang_von,
        einstieg: klang_von,
        ausstieg: (klang_bis - 15.0).max(klang_von + 0.85 * (klang_bis - klang_von)),
        welle,
        ..Analyse::default()
    };
    if let Some(t) = takt {
        let versatz = merkmale.taktanfang(&t.schlaege);
        ergebnis.bpm = t.bpm;
        ergebnis.sicherheit = t.sicherheit;
        ergebnis.erster_schlag = t.schlaege[versatz];
        ergebnis.takt_versatz = versatz as u8;
        ergebnis.schlaege = t.schlaege.iter().map(|&s| s as f32).collect();
        ergebnis.halt = t.halt;
    }
    ergebnis.energie = aufbau::energie(&anschlaege, klang.lufs, ergebnis.sicherheit);
    if ergebnis.bpm > 0.0 {
        aufbau::marken(&klang.mono, &anschlaege, &mut ergebnis);
    }
    stufe(1.0)?;
    Ok(ergebnis)
}
