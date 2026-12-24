//! Kurze Ansagen aus Vorlagen; genannt wird nur, was in den Metadaten steht.

use djqwen_modell::Titel;

use crate::text::{Zufall, falten, hauptkuenstler};

/// Die Situation, die angesagt wird.
#[derive(Clone, Copy, Debug)]
pub struct Ansagelage<'a> {
    /// `None` beim ersten Titel.
    pub vorher: Option<&'a Titel>,
    pub titel: &'a Titel,
    /// Der Titel erfüllt einen Wunsch.
    pub wunsch: bool,
    /// Schläge je Minute davor und jetzt, falls beide bekannt sind.
    pub tempo: Option<(f64, f64)>,
    /// Ortszeit 0..=23.
    pub stunde: Option<u8>,
}

// Platzhalter: {t} Titel, {k} Künstler, {a} Album, {j} Jahr, {g} Genre, {v} voriger Künstler.
const ERSTER: &[&str] = &[
    "Los geht’s mit {t} von {k}.",
    "Schön, dass du da bist. Den Anfang macht {k} mit {t}.",
    "Wir starten mit {t} von {k}.",
    "Zum Aufwärmen: {k} mit {t}.",
    "Erster Titel: {t}.",
    "Wir fangen an mit {t}.",
];
const WUNSCH: &[&str] = &[
    "Wunsch erfüllt: {t} von {k}.",
    "Kommt sofort. {k} mit {t}.",
    "Du wolltest es, hier ist es: {t} von {k}.",
    "Auf deinen Wunsch: {k} mit {t}.",
    "Gern. Jetzt läuft {t}.",
    "Bestellt und geliefert: {t}.",
];
const SCHNELLER: &[&str] = &[
    "Jetzt zieht das Tempo an: {t} von {k}.",
    "Ein Gang höher mit {k} und {t}.",
    "Wir legen eine Schippe drauf. Das ist {t}.",
    "Etwas flotter geht es weiter mit {t}.",
];
const RUHIGER: &[&str] = &[
    "Kurz vom Gas: {t} von {k}.",
    "Jetzt etwas gemächlicher mit {k} und {t}.",
    "Wir nehmen Tempo raus. Das ist {t}.",
    "Runterschalten mit {t}.",
];
const GLEICH: &[&str] = &[
    "Wir bleiben bei {k}: jetzt {t}.",
    "Noch einmal {k}, diesmal mit {t}.",
    "{k} legt nach mit {t}.",
    "Und gleich noch einer von {k}: {t}.",
];
const UEBERGANG: &[&str] = &[
    "Weiter geht’s mit {t} von {k}.",
    "Jetzt: {k} mit {t}.",
    "Als Nächstes {t} von {k}.",
    "Nach {v} kommt jetzt {k} mit {t}.",
    "Von {v} rüber zu {k}: {t}.",
    "Das ist {k} mit {t}.",
    "{t}, hier kommt {k}.",
    "Aus dem Album {a}: {t} von {k}.",
    "Von {j}: {k} mit {t}.",
    "{g} von {k}: {t}.",
    "Weiter mit {t}.",
    "Jetzt läuft {t}.",
    "Und nun {t}.",
];
const MORGENS: &[&str] = &[
    "Guten Morgen. Hier ist {k} mit {t}.",
    "Zum Wachwerden: {t} von {k}.",
];
const MITTAGS: &[&str] = &[
    "Mittagszeit, und dazu {t} von {k}.",
    "Für die Mittagspause: {k} mit {t}.",
];
const ABENDS: &[&str] = &[
    "Guten Abend. Jetzt {t} von {k}.",
    "Für den Abend: {k} mit {t}.",
];
const NACHTS: &[&str] = &[
    "Für alle, die noch wach sind: {t} von {k}.",
    "Spät geworden. Hier ist {k} mit {t}.",
];

/// Text für die Sprachausgabe: ohne Klammerzusätze, Sonderzeichen und Abkürzungen.
pub fn sprechtext(text: &str) -> String {
    let mut ohne = String::new();
    let mut tiefe = 0u32;
    for c in text.chars() {
        match c {
            '(' | '[' | '{' => tiefe += 1,
            ')' | ']' | '}' => tiefe = tiefe.saturating_sub(1),
            _ if tiefe == 0 => ohne.push(c),
            _ => {}
        }
    }
    if let Some(i) = ohne.find(" - ") {
        let zusatz = falten(&ohne[i..]);
        if [
            "remaster", "live", "version", "edit", "mix", "mono", "stereo",
        ]
        .iter()
        .any(|z| zusatz.split(' ').any(|w| w.starts_with(z)))
        {
            ohne.truncate(i);
        }
    }
    let worte: Vec<String> = ohne
        .split_whitespace()
        .map(|w| {
            match w.to_lowercase().as_str() {
                "feat." | "feat" | "ft." | "featuring" => "mit",
                "&" | "+" => "und",
                "vol." | "pt." => "Teil",
                "nr." | "no." => "Nummer",
                "vs." | "vs" => "gegen",
                _ => w,
            }
            .to_owned()
        })
        .collect();
    let mut aus = String::new();
    for c in worte.join(" ").chars() {
        match c {
            '&' => aus.push_str(" und "),
            '#' => aus.push_str(" Nummer "),
            '/' | '_' | '|' | '\\' => aus.push(' '),
            c if c.is_alphanumeric() || " .,!?:'’-„“–".contains(c) => aus.push(c),
            _ => {}
        }
    }
    let mut aus = aus.split_whitespace().collect::<Vec<_>>().join(" ");
    for (von, nach) in [
        (" .", "."),
        (" ,", ","),
        (" !", "!"),
        (" ?", "?"),
        (" :", ":"),
    ] {
        aus = aus.replace(von, nach);
    }
    aus
}

/// Entscheidet, wann geredet wird, und wählt die Vorlage.
#[derive(Clone, Debug)]
pub struct Ansager {
    rng: Zufall,
    /// Aufgelaufene Redelust; ab 1 wird gesprochen.
    stau: f64,
    letzte: &'static str,
}

impl Ansager {
    pub fn neu(startwert: u64) -> Self {
        Self {
            rng: Zufall(startwert),
            stau: 0.0,
            letzte: "",
        }
    }

    /// Ist jetzt eine Ansage fällig? `gerede`: 0 = nie, 1 = jedes Mal.
    ///
    /// Beim ersten Titel und bei Wünschen wird immer gesprochen, außer bei 0.
    pub fn faellig(&mut self, lage: &Ansagelage, gerede: f64) -> bool {
        let gerede = if gerede.is_finite() {
            gerede.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if gerede <= 0.0 {
            return false;
        }
        self.stau += gerede;
        if lage.vorher.is_none() || lage.wunsch || self.stau >= 1.0 - 1e-9 {
            self.stau = 0.0;
            return true;
        }
        false
    }

    pub fn ansage(&mut self, lage: &Ansagelage, gerede: f64) -> Option<String> {
        if self.faellig(lage, gerede) {
            self.text(lage)
        } else {
            None
        }
    }

    /// Eine Ansage ohne Rücksicht auf den Regler.
    pub fn text(&mut self, lage: &Ansagelage) -> Option<String> {
        let t = lage.titel;
        let titel = sprechtext(&t.titel);
        if titel.is_empty() {
            return None;
        }
        let kuenstler = sprechtext(&t.kuenstler);
        let vorig = lage
            .vorher
            .map(|v| sprechtext(&v.kuenstler))
            .unwrap_or_default();
        let gleich = lage
            .vorher
            .is_some_and(|v| hauptkuenstler(&v.kuenstler) == hauptkuenstler(&t.kuenstler));
        let tempo = lage
            .tempo
            .filter(|&(a, b)| a > 0.0 && b > 0.0)
            .map(|(a, b)| {
                // Halbes und doppeltes Tempo sind kein Wechsel.
                let b = [b * 0.5, b, b * 2.0]
                    .into_iter()
                    .min_by(|x, y| (x - a).abs().total_cmp(&(y - a).abs()))
                    .unwrap_or(b);
                b - a
            });
        let mut vorrat: Vec<&'static str> = if lage.wunsch {
            WUNSCH.to_vec()
        } else if lage.vorher.is_none() {
            ERSTER.to_vec()
        } else if gleich && !kuenstler.is_empty() {
            GLEICH.to_vec()
        } else if tempo.is_some_and(|d| d >= 12.0) {
            SCHNELLER.to_vec()
        } else if tempo.is_some_and(|d| d <= -12.0) {
            RUHIGER.to_vec()
        } else {
            UEBERGANG.to_vec()
        };
        // Die Uhrzeit nur gelegentlich erwähnen.
        if !lage.wunsch
            && let Some(stunde) = lage.stunde
            && (lage.vorher.is_none() || self.rng.unter(5) == 0)
        {
            vorrat.extend_from_slice(match stunde {
                5..=10 => MORGENS,
                11..=13 => MITTAGS,
                18..=22 => ABENDS,
                23 | 0..=4 => NACHTS,
                _ => &[],
            });
        }
        let album = sprechtext(&t.album);
        let genre = t.genres.first().map(|g| sprechtext(g)).unwrap_or_default();
        let jahr = t.jahr.map(|j| j.to_string()).unwrap_or_default();
        let werte = [
            ("{t}", titel),
            ("{k}", kuenstler),
            ("{a}", album),
            ("{j}", jahr),
            ("{g}", genre),
            ("{v}", if gleich { String::new() } else { vorig }),
        ];
        let moeglich = |v: &&str| werte.iter().all(|(p, w)| !w.is_empty() || !v.contains(p));
        vorrat.retain(|v| moeglich(v) && *v != self.letzte);
        if vorrat.is_empty() {
            vorrat = UEBERGANG
                .iter()
                .copied()
                .filter(|v| moeglich(v) && *v != self.letzte)
                .collect();
        }
        let vorlage = *vorrat.get(self.rng.unter(vorrat.len()))?;
        self.letzte = vorlage;
        // In einem Durchgang ersetzen, damit Metadaten nie als Platzhalter gelten.
        let mut aus = String::new();
        let mut rest = vorlage;
        while let Some(i) = rest.find('{') {
            aus.push_str(&rest[..i]);
            let marke = rest.get(i..i + 3).unwrap_or("");
            aus.push_str(werte.iter().find(|w| w.0 == marke).map_or("", |w| &w.1));
            rest = rest.get(i + 3..).unwrap_or("");
        }
        aus.push_str(rest);
        // „… mit Help!.“ vermeiden.
        for (von, nach) in [("!.", "!"), ("?.", "?"), ("..", ".")] {
            aus = aus.replace(von, nach);
        }
        Some(aus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbestand::index;

    fn lage<'a>(vorher: Option<&'a Titel>, titel: &'a Titel) -> Ansagelage<'a> {
        Ansagelage {
            vorher,
            titel,
            wunsch: false,
            tempo: None,
            stunde: Some(8),
        }
    }

    #[test]
    fn regler_bestimmt_die_haeufigkeit() {
        let i = index();
        let t = &i.bestand().titel;
        for (gerede, erwartet) in [(0.0, 0), (0.25, 25), (0.5, 50), (1.0, 100)] {
            let mut a = Ansager::neu(1);
            let n = (0..100)
                .filter(|_| a.ansage(&lage(Some(&t[0]), &t[9]), gerede).is_some())
                .count();
            assert_eq!(n, erwartet, "{gerede}");
        }
        assert!(Ansager::neu(1).ansage(&lage(None, &t[0]), 0.0).is_none());
        assert!(Ansager::neu(1).ansage(&lage(None, &t[0]), 0.1).is_some());
    }

    #[test]
    fn nie_zweimal_dieselbe_vorlage_und_hoechstens_zwei_saetze() {
        let i = index();
        let t = &i.bestand().titel;
        let mut a = Ansager::neu(2);
        let mut vorige = "";
        for n in 0..600 {
            let mut l = lage((n % 7 != 0).then(|| &*t[n % 13]), &t[n % t.len()]);
            l.wunsch = n % 11 == 0;
            l.tempo = [None, Some((100.0, 130.0)), Some((130.0, 100.0))][n % 3];
            l.stunde = Some((n % 24) as u8);
            let satz = a.text(&l).unwrap();
            assert_ne!(a.letzte, vorige);
            vorige = a.letzte;
            assert!(!satz.contains(['{', '}', '(']), "{satz}");
            assert!(satz.matches(['.', '!', '?']).count() <= 2, "{satz}");
        }
    }

    #[test]
    fn ohne_metadaten_wird_nichts_erfunden() {
        let t = Titel {
            titel: "Nur ein {k} Titel".into(),
            ..Titel::default()
        };
        let mut a = Ansager::neu(3);
        for _ in 0..40 {
            let s = a.text(&lage(None, &t)).unwrap();
            assert!(s.contains("Nur ein") && !s.contains("von"), "{s}");
        }
        assert!(a.text(&lage(None, &Titel::default())).is_none());
    }

    #[test]
    fn saeubern() {
        assert_eq!(
            sprechtext("Song (Radio Edit) [2011] feat. A & B"),
            "Song mit A und B"
        );
        assert_eq!(sprechtext("Paranoid - 2012 Remaster"), "Paranoid");
        assert_eq!(sprechtext("AC/DC"), "AC DC");
        assert_eq!(sprechtext("Vol. 4 ★ #1"), "Teil 4 Nummer 1");
    }
}
