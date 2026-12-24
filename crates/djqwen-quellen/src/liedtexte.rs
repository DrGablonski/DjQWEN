//! Liedtexte: erst die Mediathek, dann die Quelle, dann LRCLIB.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use djqwen_modell::{Fehler, Liedtext, Musikquelle, Titel, Zeile};
use serde_json::Value;

use crate::Mediathek;
use crate::aehnlich::{kuenstler_passen, namen_passen, ohne_zusaetze};
use crate::netz::{self, feld, text, zahl};

/// So lange gilt „gibt es nicht“.
const FEHLT_GILT: Duration = Duration::from_secs(7 * 24 * 3600);

/// `mm:ss`, `mm:ss.xx` oder `mm:ss:xx` in Sekunden.
fn zeitmarke(s: &str) -> Option<f64> {
    let (min, rest) = s.split_once(':')?;
    let ziffern = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !ziffern(min) || min.len() > 4 {
        return None;
    }
    let (sek, bruch) = match rest.split_once(['.', ':', ',']) {
        Some((s, b)) => (s, Some(b)),
        None => (rest, None),
    };
    if !ziffern(sek) || sek.len() > 2 || bruch.is_some_and(|b| !ziffern(b) || b.len() > 3) {
        return None;
    }
    let bruch = bruch.map_or(Some(0.0), |b| format!("0.{b}").parse::<f64>().ok())?;
    Some(min.parse::<f64>().ok()? * 60.0 + sek.parse::<f64>().ok()? + bruch)
}

/// Endet der Name auf eine Zahl oder Teilangabe („Part II“, „Teil 2“, „(Pt. 3)“)? Früher
/// konnte dabei der Text eines anderen Teils gemerkt werden.
fn endet_auf_teil(titel: &str) -> bool {
    let ende = titel.trim_end_matches([')', ']', '.', ' ']);
    let wort = ende
        .rsplit([' ', '(', '[', '.', '-', '#'])
        .next()
        .unwrap_or_default();
    !wort.is_empty()
        && (wort.bytes().all(|b| b.is_ascii_digit())
            || wort.chars().all(|c| matches!(c, 'I' | 'V' | 'X')))
}

fn ohne_wortmarken(s: &str) -> String {
    let mut aus = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        aus.push_str(&rest[..i]);
        rest = &rest[i..];
        match rest.find('>') {
            Some(j) if zeitmarke(&rest[1..j]).is_some() => rest = &rest[j + 1..],
            _ => {
                aus.push('<');
                rest = &rest[1..];
            }
        }
    }
    aus.push_str(rest);
    aus.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Liest LRC; ohne jede Zeitmarke entstehen Zeilen ohne Zeit.
pub fn lrc_lesen(lrc: &str) -> Vec<Zeile> {
    let mut versatz = 0.0;
    let mut mit_zeit: Vec<(f64, String)> = Vec::new();
    let mut ohne_zeit: Vec<String> = Vec::new();
    for zeile in lrc.lines() {
        let mut rest = zeile.trim().trim_start_matches('\u{feff}');
        let mut marken = Vec::new();
        let mut angabe = false;
        while let Some((innen, danach)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = zeitmarke(innen.trim()) {
                marken.push(t);
            } else if let Some((name, wert)) = innen.split_once(':')
                && matches!(
                    name.trim().to_ascii_lowercase().as_str(),
                    "ar" | "ti" | "al" | "au" | "by" | "offset" | "length" | "re" | "ve" | "la"
                )
            {
                if name.trim().eq_ignore_ascii_case("offset") {
                    versatz = wert
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .map_or(0.0, |v| v / 1000.0);
                }
                angabe = true;
            } else {
                // Etwa „[Refrain]“: gehört zum Text.
                break;
            }
            rest = danach.trim_start();
        }
        let inhalt = ohne_wortmarken(rest);
        if !marken.is_empty() {
            mit_zeit.extend(marken.into_iter().map(|t| (t, inhalt.clone())));
        } else if !(angabe && inhalt.is_empty()) {
            ohne_zeit.push(inhalt);
        }
    }
    if mit_zeit.is_empty() {
        while ohne_zeit.last().is_some_and(String::is_empty) {
            ohne_zeit.pop();
        }
        let leer = ohne_zeit.iter().take_while(|z| z.is_empty()).count();
        return ohne_zeit
            .into_iter()
            .skip(leer)
            .map(|text| Zeile { ab: None, text })
            .collect();
    }
    mit_zeit.sort_by(|a, b| a.0.total_cmp(&b.0));
    mit_zeit
        .into_iter()
        .map(|(t, text)| Zeile {
            // Positiver Versatz: der Text erscheint früher.
            ab: Some((t - versatz).max(0.0)),
            text,
        })
        .collect()
}

fn aus_lrclib(a: &Value) -> Option<Liedtext> {
    let synchron = a["syncedLyrics"].as_str().map(lrc_lesen);
    let zeilen = synchron
        .filter(|z| !z.is_empty())
        .or_else(|| a["plainLyrics"].as_str().map(lrc_lesen))
        .unwrap_or_default();
    let instrumental = a["instrumental"].as_bool() == Some(true);
    (instrumental || !zeilen.is_empty()).then(|| Liedtext {
        zeilen,
        herkunft: "LRCLIB".into(),
        instrumental,
    })
}

pub struct Liedtextlager {
    mediathek: Arc<Mediathek>,
    netz: AtomicBool,
    basis: String,
    agent: ureq::Agent,
}

impl Liedtextlager {
    pub fn neu(mediathek: Arc<Mediathek>) -> Self {
        Self {
            mediathek,
            netz: AtomicBool::new(true),
            basis: "https://lrclib.net".into(),
            agent: netz::agent(Some(Duration::from_secs(20))),
        }
    }

    /// Andere Adresse für LRCLIB (Tests, eigener Spiegel).
    pub fn mit_basis(mut self, basis: &str) -> Self {
        self.basis = basis.trim_end_matches('/').to_owned();
        self
    }

    /// Schaltet die Suche bei LRCLIB ein oder aus.
    pub fn netz_erlauben(&self, an: bool) {
        self.netz.store(an, Ordering::Relaxed);
    }

    /// Blockiert; `None` heißt: kein Text zu bekommen.
    pub fn holen(&self, quelle: Option<&dyn Musikquelle>, titel: &Titel) -> Option<Liedtext> {
        // Einmal je Titel neu suchen, wenn ein Text aus der Zeit davor gemerkt sein kann.
        let vermerk = format!("liedtext_geprueft:{}", titel.id);
        let pruefen = self.netz.load(Ordering::Relaxed)
            && endet_auf_teil(&titel.titel)
            && self.mediathek.einstellung(&vermerk).is_none();
        if let Some(gemerkt) = self.mediathek.liedtext(&titel.id)
            && !pruefen
        {
            return gemerkt;
        }
        let passend = quelle.filter(|q| Some(q.art()) == titel.quelle());
        // „Gibt es nicht“ gilt nur, wenn auch die Quelle gefragt werden konnte.
        let mut sicher = passend.is_some() || titel.quelle().is_none();
        if let Some(q) = passend {
            match q.liedtext(titel) {
                Ok(Some(l)) => {
                    self.merken(titel, Some(&l), None);
                    return Some(l);
                }
                Ok(None) | Err(Fehler::NichtGefunden) => {}
                Err(_) => sicher = false,
            }
        }
        if !self.netz.load(Ordering::Relaxed) {
            return None;
        }
        match self.lrclib(titel) {
            Ok(Some(l)) => {
                self.merken(titel, Some(&l), None);
                Some(l)
            }
            Ok(None) => {
                // Nur merken, wenn wirklich alle Stellen geantwortet haben.
                if sicher {
                    self.merken(titel, None, Some(FEHLT_GILT));
                }
                None
            }
            Err(_) => None,
        }
    }

    fn merken(&self, titel: &Titel, text: Option<&Liedtext>, gilt: Option<Duration>) {
        // Ohne Speichern wird beim nächsten Mal wieder gesucht.
        if self
            .mediathek
            .liedtext_speichern(&titel.id, text, gilt)
            .is_ok()
            && endet_auf_teil(&titel.titel)
        {
            let _ = self
                .mediathek
                .einstellung_setzen(&format!("liedtext_geprueft:{}", titel.id), "1");
        }
    }

    fn frage(&self, pfad: &str, parameter: &[(&str, &str)]) -> Result<Option<Value>, Fehler> {
        let mut url = format!("{}{pfad}", self.basis);
        for (i, (name, wert)) in parameter.iter().enumerate() {
            let trenner = if i == 0 { '?' } else { '&' };
            url.push_str(&format!("{trenner}{name}={}", netz::kodieren(wert)));
        }
        let r = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| netz::netzfehler(&e))?;
        match r.status().as_u16() {
            404 | 400 => Ok(None),
            _ => netz::json(netz::pruefe_status(r)?).map(Some),
        }
    }

    fn lrclib(&self, t: &Titel) -> Result<Option<Liedtext>, Fehler> {
        // Ohne Länge lässt sich die richtige Fassung nicht sicher erkennen.
        if t.titel.is_empty() || t.kuenstler.is_empty() || t.dauer <= 0.0 {
            return Ok(None);
        }
        let passt = |a: &Value| {
            zahl(&a["duration"]).is_some_and(|d| (d - t.dauer).abs() <= 3.0)
                && namen_passen(&text(&a["trackName"]), &t.titel)
                && kuenstler_passen(&text(&a["artistName"]), &t.kuenstler)
        };
        let direkt = self.frage(
            "/api/get",
            &[
                ("artist_name", &t.kuenstler),
                ("track_name", &t.titel),
                ("album_name", &t.album),
                ("duration", &format!("{:.0}", t.dauer)),
            ],
        )?;
        if let Some(l) = direkt.as_ref().and_then(aus_lrclib) {
            return Ok(Some(l));
        }
        let Some(liste) = self.frage(
            "/api/search",
            &[
                ("track_name", &ohne_zusaetze(&t.titel)),
                ("artist_name", &t.kuenstler),
            ],
        )?
        else {
            return Ok(None);
        };
        let treffer: Vec<&Value> = feld(&liste).iter().filter(|a| passt(a)).collect();
        Ok(treffer
            .iter()
            .find(|a| a["syncedLyrics"].as_str().is_some_and(|s| !s.is_empty()))
            .or_else(|| treffer.first())
            .and_then(|a| aus_lrclib(a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_mit_marken_versatz_und_wortzeiten() {
        let z = lrc_lesen(
            "[ar:Wer]\n[offset:500]\n[00:10.50][01:00.00] <00:10.50>Hallo <00:11.00>du\n[00:05.00]\n",
        );
        assert_eq!(z.len(), 3);
        assert_eq!(
            z[0],
            Zeile {
                ab: Some(4.5),
                text: String::new()
            }
        );
        assert_eq!(
            z[1],
            Zeile {
                ab: Some(10.0),
                text: "Hallo du".into()
            }
        );
        assert_eq!(z[2].ab, Some(59.5));
    }

    #[test]
    fn teilangaben_werden_erkannt() {
        for t in [
            "Lied, Part II",
            "Teil 2",
            "Suite (Pt. 3)",
            "Nr. 9",
            "Act IV",
        ] {
            assert!(endet_auf_teil(t), "{t}");
        }
        for t in ["Mix", "Sommer", "Part of me", ""] {
            assert!(!endet_auf_teil(t), "{t}");
        }
    }

    #[test]
    fn alter_text_zu_einem_teil_wird_einmal_neu_gesucht() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Arc::new(Mediathek::oeffnen(&tmp.path().join("m.db")).unwrap());
        // Niemand hört dort: die Suche scheitert, der alte Text darf nicht gelten.
        let lager = Liedtextlager::neu(m.clone()).mit_basis("http://127.0.0.1:1");
        let alt = Liedtext {
            zeilen: lrc_lesen("vom anderen Teil"),
            herkunft: "LRCLIB".into(),
            instrumental: false,
        };
        let titel = Titel {
            id: "navidrome:1".into(),
            titel: "Lied, Part I".into(),
            kuenstler: "Wer".into(),
            dauer: 200.0,
            ..Titel::default()
        };
        m.liedtext_speichern(&titel.id, Some(&alt), None).unwrap();
        assert_eq!(lager.holen(None, &titel), None);
        // Ohne Netzsuche bleibt, was da ist.
        lager.netz_erlauben(false);
        assert_eq!(lager.holen(None, &titel), Some(alt));
    }

    #[test]
    fn reiner_text_bleibt_erhalten() {
        let z = lrc_lesen("\n[Refrain]\nla <3\n\nende\n\n");
        let t: Vec<&str> = z.iter().map(|z| z.text.as_str()).collect();
        assert_eq!(t, ["[Refrain]", "la <3", "", "ende"]);
        assert!(z.iter().all(|z| z.ab.is_none()));
        assert!(lrc_lesen("").is_empty());
    }
}
