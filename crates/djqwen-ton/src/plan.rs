//! Wann und wie vom laufenden in den nächsten Titel gemischt wird.

use djqwen_modell::{Analyse, WELLE_JE_SEKUNDE};

/// Größte Tempoänderung beim Angleichen.
const SPIELRAUM: f64 = 1.08;
/// Länger wird beim „Jetzt mixen“ nicht auf einen Takt gewartet.
const GEDULD: f64 = 2.5;
/// Vorlauf, damit der Befehl vor seinem Zeitpunkt ankommt.
const VORLAUF: f64 = 0.15;
/// Ab diesem Anteil belegter Schläge (siehe `Analyse::halt`) gilt ein Raster örtlich.
const BELEGT: f64 = 0.3;
/// Beim Ausweichen beginnt die Mischung frühestens bei diesem Anteil des alten Titels …
const FRUEHESTENS: f64 = 0.83;
/// … und der neue Titel setzt höchstens so viele Sekunden nach seinem Anfang ein.
const SPAETESTENS: f64 = 30.0;
/// Ab diesem mittleren Pegel der Wellenform spielt ein Abschnitt voll.
const VOLL: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mischart {
    /// Beide Titel laufen Schlag auf Schlag übereinander.
    Taktgenau,
    Weich,
    /// Harter Wechsel; mit `dauer` über [`KURZ`] klingt der alte Titel als Echo aus.
    Schnitt,
}

/// Bis zu dieser Dauer ist ein Schnitt ein reiner Schnitt ohne Ausklang.
pub(crate) const KURZ: f64 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mischplan {
    /// Zeit im alten Titel, an der die Mischung beginnt.
    pub ab: f64,
    /// Zeit im neuen Titel, die dort zu hören ist.
    pub einstieg: f64,
    pub dauer: f64,
    pub art: Mischart,
    /// Tempo des alten Decks am Anfang und Ende.
    pub tempo_alt: (f64, f64),
    pub tempo_neu: (f64, f64),
}

/// Hörbarer Bereich eines Titels; ohne Analyse 0 bis `dauer`.
fn bereich(a: Option<&Analyse>, dauer: f64) -> (f64, f64) {
    let dauer = a.map_or(dauer, |a| if dauer > 0.0 { dauer } else { a.dauer });
    let von = a.map_or(0.0, |a| a.klang_von.max(0.0));
    let bis = a.map_or(0.0, |a| a.klang_bis);
    let bis = if bis > von { bis } else { dauer };
    (von, if bis > von { bis } else { 0.0 })
}

/// Mittlerer Schlagabstand in Sekunden über `zahl` Schläge ab `ab`.
fn abstand(a: &Analyse, ab: f64, zahl: f64) -> f64 {
    (a.zeit(ab + zahl) - a.zeit(ab)) / zahl
}

/// Wie viele Schläge des alten Decks auf einen des neuen kommen (1, 2 = das neue zählt
/// doppelt, 0,5 = halb); `None` = zu verschieden.
pub(crate) fn verhaeltnis(alt: &Analyse, neu: &Analyse, s_alt: f64, s_neu: f64) -> Option<f64> {
    let (ta, tn) = (abstand(alt, s_alt, 16.0), abstand(neu, s_neu, 16.0));
    if ta.is_nan() || tn.is_nan() || ta <= 0.0 || tn <= 0.0 {
        return None;
    }
    [1.0, 2.0, 0.5].into_iter().find(|&k| {
        let t = tn / k;
        (ta / t).max(t / ta) <= SPIELRAUM + 1e-9
    })
}

/// Stützstelle einer Mischung: Zeit seit Beginn und Stelle beider Titel (Sekunden).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Schritt {
    pub t: f64,
    pub alt: f64,
    pub neu: f64,
}

/// Wann die Schläge einer Mischung über `schlaege` Zählzeiten klingen: Das gemeinsame Tempo
/// gleitet gleichmäßig vom alten zum neuen, die Schwankungen beider Schlagzeuger gehen mit
/// dem jeweiligen Anteil ein. So liegt jeder Schlag des einen auf einem des anderen.
pub(crate) fn fahrplan(
    alt: &Analyse,
    neu: &Analyse,
    ab: f64,
    einstieg: f64,
    k: f64,
    schlaege: usize,
) -> Vec<Schritt> {
    let (s_alt, s_neu) = (alt.schlag(ab), neu.schlag(einstieg));
    let m = schlaege.max(1) as f64;
    let ta = abstand(alt, s_alt, m).max(0.05);
    let tn = (abstand(neu, s_neu, m / k) / k).max(0.05);
    let (a, n) = (60.0 / ta, 60.0 / tn);
    let dauer = m * 120.0 / (a + n);
    // Zeit des Schlags `i` beim linear gleitenden Tempo.
    let gleiten = |i: f64| {
        if (n - a).abs() < 1e-9 {
            60.0 * i / a
        } else {
            let wurzel = (a * a + 2.0 * (n - a) * 60.0 * i / dauer).max(0.0).sqrt();
            dauer * (wurzel - a) / (n - a)
        }
    };
    let ort = |i: usize| {
        let i = i as f64;
        (alt.zeit(s_alt + i), neu.zeit(s_neu + i / k))
    };
    let (mut hier_alt, mut hier_neu) = (ab, einstieg);
    let mut t = 0.0;
    let mut plan = Vec::with_capacity(schlaege + 1);
    plan.push(Schritt {
        t,
        alt: hier_alt,
        neu: hier_neu,
    });
    for i in 0..schlaege {
        let (von, bis) = (gleiten(i as f64), gleiten(i as f64 + 1.0));
        let x = (0.5 * (von + bis) / dauer).clamp(0.0, 1.0);
        let (weit_alt, weit_neu) = ort(i + 1);
        let (la, ln) = (weit_alt - hier_alt, weit_neu - hier_neu);
        // Schwankung gegenüber dem örtlichen Mittel.
        let schwankung = (1.0 - x) * la / ta + x * ln / (tn);
        t += (bis - von) * schwankung.clamp(0.9, 1.1);
        (hier_alt, hier_neu) = (weit_alt, weit_neu);
        plan.push(Schritt {
            t,
            alt: hier_alt,
            neu: hier_neu,
        });
    }
    plan
}

/// Ob die Schläge eines Titels um diese Stelle verlässlich sind.
fn verlaesslich(a: &Analyse, von: f64, zahl: f64) -> bool {
    if a.bpm <= 0.0 {
        return false;
    }
    if a.schlaege.is_empty() || a.halt.len() != a.schlaege.len() {
        return a.taktfest();
    }
    let n = a.halt.len();
    let stelle = |s: f64| ((s + f64::from(a.takt_versatz)).max(0.0) as usize).min(n - 1);
    let (i, j) = (stelle(von), stelle(von + zahl));
    let belegt =
        a.halt[i..=j].iter().map(|&h| f64::from(h)).sum::<f64>() / (255.0 * (j - i + 1) as f64);
    // Auch die Liste selbst muss ruhig laufen: Sprünge im Abstand wären hörbar.
    let mittel = abstand(a, von, zahl);
    let unruhig = (0..zahl as usize)
        .filter(|&k| {
            let d = abstand(a, von + k as f64, 1.0);
            (d / mittel - 1.0).abs() > 0.09
        })
        .count();
    // Taktweise darf es kaum abweichen: ein verrutschtes Raster zeigt sich so zuerst.
    let takte_ruhig = (0..(zahl / 4.0) as usize)
        .all(|k| (abstand(a, von + 4.0 * k as f64, 4.0) / mittel - 1.0).abs() <= 0.05);
    belegt >= BELEGT && unruhig * 8 <= zahl as usize && takte_ruhig
}

/// Spielt der Titel zwischen `von` und `bis` laut und dicht?
fn voll(a: &Analyse, von: f64, bis: f64) -> bool {
    let stelle = |t: f64| ((t.max(0.0) * WELLE_JE_SEKUNDE) as usize).min(a.welle.len());
    let teil = &a.welle[stelle(von)..stelle(bis).max(stelle(von))];
    !teil.is_empty()
        && teil.iter().map(|&w| f64::from(w)).sum::<f64>() / (255.0 * teil.len() as f64) >= VOLL
}

/// Erster Schlag eines Takts (Stelle im Raster) bei oder nach `t`.
fn takt_ab(a: &Analyse, t: f64) -> f64 {
    4.0 * (a.schlag(t) / 4.0 - 1e-4).ceil()
}

/// Nächstgelegener Taktanfang.
fn takt_nahe(a: &Analyse, t: f64) -> f64 {
    4.0 * (a.schlag(t) / 4.0).round()
}

/// Erster Taktanfang des neuen Titels am Einstieg.
fn einstiegstakt(n: &Analyse) -> f64 {
    let s = takt_nahe(n, n.einstieg.max(n.klang_von));
    if n.zeit(s) < n.klang_von - 0.05 {
        s + 4.0
    } else {
        s
    }
}

impl Mischplan {
    /// `jetzt` ist die Stelle im alten Titel, `wunsch` die gewünschte Länge in Sekunden.
    /// `sofort` beginnt am nächsten passenden Takt statt am Ausstieg.
    pub fn berechnen(
        alt: Option<&Analyse>,
        neu: Option<&Analyse>,
        jetzt: f64,
        dauer_alt: f64,
        wunsch: f64,
        sofort: bool,
    ) -> Mischplan {
        let jetzt = if jetzt.is_finite() {
            jetzt.max(0.0)
        } else {
            0.0
        };
        let wunsch = if wunsch.is_finite() {
            wunsch.clamp(0.0, 120.0)
        } else {
            8.0
        };
        let (_, alt_bis) = bereich(alt, dauer_alt);
        let (neu_von, neu_bis) = bereich(neu, 0.0);
        let einstieg = neu.map_or(0.0, |n| n.einstieg.max(neu_von));
        let ausstieg = alt.map(|a| a.ausstieg).filter(|&t| t > 0.0 && t < alt_bis);

        if wunsch > 0.5
            && let (Some(a), Some(n)) = (alt, neu)
            && a.bpm > 0.0
            && n.bpm > 0.0
        {
            let lage = Lage {
                a,
                n,
                jetzt,
                alt_bis,
                neu_bis,
                wunsch,
                sofort,
            };
            if let Some(plan) = lage.taktgenau().or_else(|| lage.echo()) {
                return plan;
            }
        }

        let schnitt = wunsch <= 0.5;
        let mut dauer = if schnitt { 0.05 } else { wunsch.max(1.0) };
        if neu_bis > einstieg && !schnitt {
            dauer = dauer.min(((neu_bis - einstieg) * 0.5).max(0.05));
        }
        let frueh = jetzt + VORLAUF;
        let ab = if sofort || alt_bis <= 0.0 {
            frueh
        } else {
            let spaetest = alt_bis - dauer;
            let ziel = match ausstieg {
                Some(t) if !schnitt => t.min(spaetest),
                _ => spaetest,
            };
            ziel.max(frueh)
        };
        if alt_bis > ab && !schnitt {
            dauer = dauer.min((alt_bis - ab).max(0.5));
        }
        Mischplan {
            ab,
            einstieg: if schnitt { neu_von } else { einstieg },
            dauer,
            art: if schnitt {
                Mischart::Schnitt
            } else {
                Mischart::Weich
            },
            tempo_alt: (1.0, 1.0),
            tempo_neu: (1.0, 1.0),
        }
    }
}

struct Lage<'a> {
    a: &'a Analyse,
    n: &'a Analyse,
    jetzt: f64,
    alt_bis: f64,
    neu_bis: f64,
    wunsch: f64,
    sofort: bool,
}

impl Lage<'_> {
    /// Taktanfang zum Aussteigen für eine Mischung über `zahl` Schläge: am Ausstieg, sonst
    /// ganze Phrasen (vier Takte) früher.
    fn ausstiegstakt(&self, zahl: f64) -> f64 {
        let a = self.a;
        let ausstieg = if a.ausstieg > 0.0 {
            a.ausstieg
        } else {
            self.alt_bis
        };
        let mut s = takt_nahe(a, ausstieg);
        if self.alt_bis > 0.0 {
            // Ein halber Takt Überstand am Ende ist unhörbar.
            let spaetest = 4.0 * ((a.schlag(self.alt_bis) - zahl + 2.0) / 4.0 + 1e-4).floor();
            if s > spaetest {
                let zurueck = s - 16.0 * ((s - spaetest) / 16.0).ceil();
                s = if a.zeit(zurueck) >= self.jetzt + VORLAUF {
                    zurueck
                } else {
                    spaetest
                };
            }
        }
        s.max(takt_ab(a, self.jetzt + VORLAUF))
    }

    fn taktgenau(&self) -> Option<Mischplan> {
        let (a, n) = (self.a, self.n);
        let s_neu = einstiegstakt(n);
        let frueh = self.jetzt + VORLAUF;
        // Das Tempo an der Stelle, um die es geht.
        let s_etwa = if self.sofort {
            takt_ab(a, frueh)
        } else {
            self.ausstiegstakt(32.0)
        };
        let takt = 4.0 * abstand(a, s_etwa, 16.0);
        let mut laengen = [4.0, 8.0, 16.0];
        laengen.sort_by(|x: &f64, y| {
            (x * takt - self.wunsch)
                .abs()
                .total_cmp(&(y * takt - self.wunsch).abs())
        });
        let wunschlaenge = laengen[0];
        let kandidaten = laengen
            .into_iter()
            .filter(|&l| l <= wunschlaenge)
            .chain([8.0, 4.0]);

        for takte in kandidaten {
            let zahl = 4.0 * takte;
            // (Beginn im alten Titel, Zählzeit, mit der es losgeht)
            let beginne: Vec<(f64, f64)> = if self.sofort {
                let naechster = takt_ab(a, frueh);
                if a.zeit(naechster) - self.jetzt <= GEDULD {
                    vec![(naechster, 0.0)]
                } else {
                    // Am nächsten Schlag beginnen und im neuen Titel dieselbe Zählzeit
                    // nehmen, so bleibt die Eins auf der Eins.
                    let zaehlzeit = (a.schlag(frueh) - (naechster - 4.0) - 1e-4).ceil();
                    vec![(naechster - 4.0 + zaehlzeit, zaehlzeit)]
                }
            } else {
                // Wackelt es am Ausstieg, eine oder zwei Phrasen früher.
                let haupt = self.ausstiegstakt(zahl);
                [0.0, 16.0, 32.0]
                    .into_iter()
                    .map(|z| (haupt - z, 0.0))
                    .filter(|&(s, _)| {
                        s == haupt || a.zeit(s) >= frueh.max(FRUEHESTENS * self.alt_bis)
                    })
                    .collect()
            };
            // Ebenso beim Einstieg eine Phrase später, solange er früh genug bleibt.
            let einstiege = [s_neu, s_neu + 16.0]
                .into_iter()
                .filter(|&s| s == s_neu || n.zeit(s) <= n.klang_von + SPAETESTENS);
            for s_neu in einstiege {
                for &(s_alt, zaehlzeit) in &beginne {
                    if let Some(plan) = self.abschnitt(s_alt, s_neu, zaehlzeit, takte) {
                        return Some(plan);
                    }
                }
            }
        }
        None
    }

    /// Taktgenaue Mischung über `takte` Takte an dieser Stelle, falls sie dort trägt.
    fn abschnitt(&self, s_alt: f64, s_neu: f64, zaehlzeit: f64, takte: f64) -> Option<Mischplan> {
        let (a, n) = (self.a, self.n);
        let zahl = 4.0 * takte;
        let k = verhaeltnis(a, n, s_alt, s_neu)?;
        let ab = a.zeit(s_alt);
        let einstieg = n.zeit(s_neu + zaehlzeit / k).max(0.0);
        let plan = fahrplan(a, n, ab, einstieg, k, zahl as usize);
        let ende = *plan.last()?;
        // Ein halber Takt Überstand am Ende ist unhörbar.
        let alt_reicht =
            self.alt_bis <= 0.0 || ende.alt <= self.alt_bis + 2.0 * abstand(a, s_alt, zahl);
        let neu_reicht = self.neu_bis <= 0.0 || ende.neu <= self.neu_bis;
        // Zwei volle Titel übereinander ermüden: höchstens acht Takte.
        let zu_voll = takte > 8.0 && voll(a, ab, ende.alt) && voll(n, einstieg, ende.neu);
        if !alt_reicht
            || !neu_reicht
            || zu_voll
            || !verlaesslich(a, s_alt, zahl)
            || !verlaesslich(n, s_neu, zahl / k)
        {
            return None;
        }
        let q = (abstand(a, s_alt, zahl) / (abstand(n, s_neu, zahl / k) / k)).clamp(0.85, 1.18);
        Some(Mischplan {
            ab,
            einstieg,
            dauer: ende.t,
            art: Mischart::Taktgenau,
            tempo_alt: (1.0, q),
            tempo_neu: (1.0 / q, 1.0),
        })
    }

    /// Passen die Tempi nicht zusammen, aber beide Raster sind klar: auf die Eins schneiden
    /// und den alten Titel als Echo ausklingen lassen.
    fn echo(&self) -> Option<Mischplan> {
        let (a, n) = (self.a, self.n);
        let s_neu = einstiegstakt(n);
        let einstieg = n.zeit(s_neu).max(0.0);
        let s_alt = if self.sofort {
            takt_ab(a, self.jetzt + VORLAUF)
        } else {
            self.ausstiegstakt(4.0)
        };
        if verhaeltnis(a, n, s_alt, s_neu).is_some()
            || !verlaesslich(a, s_alt - 8.0, 8.0)
            || !verlaesslich(n, s_neu, 8.0)
        {
            return None;
        }
        let ab = a.zeit(s_alt);
        if ab < self.jetzt + VORLAUF || (self.alt_bis > 0.0 && ab > self.alt_bis) {
            return None;
        }
        // Ein Takt Ausklang.
        let dauer = (4.0 * abstand(a, s_alt - 4.0, 4.0)).clamp(1.2, 3.0);
        Some(Mischplan {
            ab,
            einstieg,
            dauer,
            art: Mischart::Schnitt,
            tempo_alt: (1.0, 1.0),
            tempo_neu: (1.0, 1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(bpm: f64, erster: f64, dauer: f64) -> Analyse {
        Analyse {
            bpm,
            sicherheit: 0.9,
            erster_schlag: erster,
            dauer,
            klang_bis: dauer,
            einstieg: erster,
            ausstieg: dauer - 30.0,
            ..Analyse::default()
        }
    }

    fn auf_takt(t: f64, a: &Analyse) -> bool {
        let s = a.schlag(t) / 4.0;
        (s - s.round()).abs() < 1e-6
    }

    #[test]
    fn ganze_takte_und_eins_auf_eins() {
        let (x, y) = (a(120.0, 0.5, 240.0), a(126.0, 0.25, 200.0));
        let p = Mischplan::berechnen(Some(&x), Some(&y), 10.0, 240.0, 16.0, false);
        assert_eq!(p.art, Mischart::Taktgenau);
        assert!(auf_takt(p.ab, &x), "{p:?}");
        assert!(auf_takt(p.einstieg, &y), "{p:?}");
        let takte = p.dauer * (120.0 + 126.0) / 2.0 / 60.0 / 4.0;
        assert!((takte - 8.0).abs() < 1e-9, "{takte}");
        assert!((p.tempo_alt.1 - 1.05).abs() < 1e-9);
        assert!((p.tempo_neu.0 - 120.0 / 126.0).abs() < 1e-9);
        assert!((p.ab - 210.0).abs() < 1.1, "{p:?}");
    }

    #[test]
    fn halbes_und_doppeltes_tempo() {
        let (x, y) = (a(140.0, 0.0, 240.0), a(72.0, 0.0, 200.0));
        let p = Mischplan::berechnen(Some(&x), Some(&y), 1.0, 240.0, 14.0, false);
        assert_eq!(p.art, Mischart::Taktgenau);
        assert!((p.tempo_alt.1 - 144.0 / 140.0).abs() < 1e-9);
        let p = Mischplan::berechnen(Some(&y), Some(&x), 1.0, 200.0, 14.0, false);
        assert!((p.tempo_alt.1 - 70.0 / 72.0).abs() < 1e-9);
    }

    #[test]
    fn sofort_wartet_hoechstens_kurz() {
        let (x, y) = (a(72.0, 0.0, 240.0), a(72.0, 0.0, 200.0));
        for jetzt in [10.0, 10.5, 11.3, 13.0, 13.29] {
            let p = Mischplan::berechnen(Some(&x), Some(&y), jetzt, 240.0, 12.0, true);
            assert!(
                p.ab >= jetzt && p.ab - jetzt <= 2.5 + 1e-6,
                "{jetzt}: {p:?}"
            );
            // Gleiche Zählzeit in beiden Titeln.
            let d = (x.schlag(p.ab) - y.schlag(p.einstieg)).rem_euclid(4.0);
            assert!(!(1e-6..=4.0 - 1e-6).contains(&d), "{jetzt}: {p:?}");
        }
    }

    #[test]
    fn schwankendem_tempo_folgt_der_plan() {
        // Zwei Schlagzeuger: der eine zieht an, der andere schleppt, beide mit Zittern.
        let liste = |start: f64, abstand: f64, drift: f64| {
            let mut t = start;
            let schlaege: Vec<f32> = (0..400)
                .map(|i| {
                    let hier = t;
                    t += abstand
                        * (1.0 + drift * (i as f64 / 40.0).sin() + 0.004 * (i as f64 * 2.3).sin());
                    hier as f32
                })
                .collect();
            Analyse {
                bpm: 60.0 / abstand,
                dauer: t,
                klang_bis: t,
                einstieg: f64::from(schlaege[8]),
                ausstieg: f64::from(schlaege[320]),
                halt: vec![200; schlaege.len()],
                schlaege,
                ..Analyse::default()
            }
        };
        let (x, y) = (liste(0.3, 0.5, 0.012), liste(0.5, 0.48, -0.015));
        let p = Mischplan::berechnen(Some(&x), Some(&y), 5.0, x.dauer, 16.0, false);
        assert_eq!(p.art, Mischart::Taktgenau, "{p:?}");
        assert!(auf_takt(p.ab, &x) && auf_takt(p.einstieg, &y), "{p:?}");
        let folge = fahrplan(&x, &y, p.ab, p.einstieg, 1.0, 32);
        assert!((folge[32].t - p.dauer).abs() < 1e-6, "{p:?}");
        let (s_alt, s_neu) = (x.schlag(p.ab), y.schlag(p.einstieg));
        for (i, s) in folge.iter().enumerate() {
            // Jede Stützstelle liegt in beiden Titeln genau auf einem Schlag.
            assert!((x.schlag(s.alt) - s_alt - i as f64).abs() < 1e-3);
            assert!((y.schlag(s.neu) - s_neu - i as f64).abs() < 1e-3);
        }
        for w in folge.windows(2) {
            let tempo = |d: f64| d / (w[1].t - w[0].t);
            for t in [tempo(w[1].alt - w[0].alt), tempo(w[1].neu - w[0].neu)] {
                assert!((0.9..1.1).contains(&t), "{t}");
            }
        }
    }

    #[test]
    fn sonst_weich_oder_schnitt() {
        let (x, y) = (a(100.0, 0.0, 240.0), a(125.0, 0.0, 200.0));
        // Zu verschieden zum Angleichen: Schnitt auf die Eins mit Ausklang von einem Takt.
        let p = Mischplan::berechnen(Some(&x), Some(&y), 0.0, 240.0, 8.0, false);
        assert_eq!(p.art, Mischart::Schnitt);
        assert!(auf_takt(p.ab, &x) && auf_takt(p.einstieg, &y), "{p:?}");
        assert!((p.dauer - 2.4).abs() < 1e-9 && p.dauer > KURZ, "{p:?}");
        assert!((p.ab - 210.0).abs() < 2.5, "{p:?}");
        let mut z = a(100.0, 0.0, 200.0);
        z.sicherheit = 0.2;
        let p = Mischplan::berechnen(Some(&x), Some(&z), 5.0, 240.0, 8.0, true);
        assert_eq!(p.art, Mischart::Weich);
        assert!(p.ab - 5.0 < 0.5);
        let p = Mischplan::berechnen(None, None, 0.0, 180.0, 6.0, false);
        assert!((p.ab - 174.0).abs() < 1e-9 && p.einstieg == 0.0);
        let p = Mischplan::berechnen(None, None, 5.0, 0.0, 6.0, false);
        assert!(p.ab < 5.5);
        let p = Mischplan::berechnen(Some(&x), Some(&x), 0.0, 240.0, 0.0, false);
        assert_eq!(p.art, Mischart::Schnitt);
        assert!(p.ab > 239.0);
    }
}
