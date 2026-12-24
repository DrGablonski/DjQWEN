//! Fertige Mixe für die Reihe „Für dich“ und die Zahlen für den Rückblick.
//!
//! Ein Mix behauptet nur, was Metadaten, Analysen oder der Verlauf hergeben. Für die Mixe
//! zählt nur der Verlauf bis Tagesbeginn, damit sie über den Tag gleich bleiben.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use djqwen_modell::{Kennung, Titel, Tonart};

use crate::Analysen;
use crate::auswahl::gefaltet;
use crate::index::{Index, genre_energie};
use crate::text::{kennzahl, streuen};

const TAG: i64 = 86_400;
/// Ab so vielen Tagen ohne Wiedergabe gilt ein Titel als lange nicht gehört.
const LANGE: i64 = 30;
/// So viele der bestbewerteten Kandidaten werden je Mix betrachtet.
const VORAUSWAHL: usize = 1500;
/// Länge der Ranglisten im Rückblick.
const RANGLISTE: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mixregler {
    /// Titel je Mix.
    pub laenge: usize,
    /// Kürzere Mixe fallen weg.
    pub mindestens: usize,
    /// Mixe in der Reihe.
    pub hoechstens: usize,
}

impl Default for Mixregler {
    fn default() -> Self {
        Self {
            laenge: 40,
            mindestens: 15,
            hoechstens: 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    /// Bleibt über Tage und Neustarts gleich.
    pub schluessel: String,
    pub name: String,
    pub satz: String,
    /// In Abspielreihenfolge.
    pub titel: Vec<Arc<Titel>>,
    /// Zwei bis drei prägende Künstler für die Kachel.
    pub kuenstler: Vec<String>,
    pub titelbild: Arc<Titel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zeit {
    Morgen,
    Mittag,
    Nachmittag,
    Abend,
    Nacht,
}

impl Zeit {
    fn zu(stunde: i64) -> Self {
        match stunde {
            5..=10 => Self::Morgen,
            11..=13 => Self::Mittag,
            14..=16 => Self::Nachmittag,
            17..=21 => Self::Abend,
            _ => Self::Nacht,
        }
    }

    /// Name, Satz und passende Energie.
    fn angaben(self) -> (&'static str, &'static str, f32) {
        match self {
            Self::Morgen => ("Am Morgen", "Zum Start in den Tag.", 0.5),
            Self::Mittag => ("Am Mittag", "Für die Mitte des Tages.", 0.62),
            Self::Nachmittag => ("Am Nachmittag", "Für den Nachmittag.", 0.66),
            Self::Abend => ("Am Abend", "Für den Feierabend.", 0.55),
            Self::Nacht => ("In der Nacht", "Für die späten Stunden.", 0.25),
        }
    }
}

/// Was je Titel einmal ermittelt wird.
#[derive(Clone, Copy, Default)]
struct Werte {
    /// Aus der Analyse.
    gemessen: Option<f32>,
    /// Gemessen oder aus dem Genre geschätzt; `None` = unbekannt.
    energie: Option<f32>,
    tempo: Option<f64>,
    tonart: Option<Tonart>,
    gehoert: u32,
    zuletzt: Option<i64>,
    /// Wiedergaben zur jetzigen Tageszeit.
    zur_zeit: u32,
    /// Nähe zum Geschmack, etwa 0..2.
    naehe: f32,
}

enum Art {
    Zeit(Zeit),
    Genre(usize),
    LangeNicht,
    Entdecken,
    Ruhig,
    Wach,
    GuteLaune,
    Konzentriert,
    Jahrzehnt(u16),
    /// Künstler, seine Genres und die Jahre seiner Titel.
    Kuenstler(u32, Vec<bool>, Option<(u16, u16)>),
}

struct Plan {
    art: Art,
    schluessel: String,
    name: String,
    satz: String,
}

fn plan(art: Art, schluessel: impl Into<String>, name: impl Into<String>, satz: &str) -> Plan {
    Plan {
        art,
        schluessel: schluessel.into(),
        name: name.into(),
        satz: satz.to_owned(),
    }
}

struct Werkstatt<'a> {
    index: &'a Index,
    werte: Vec<Werte>,
    /// Je Genre: klingt nach guter Laune bzw. nach Konzentration.
    heiter: Vec<bool>,
    sachlich: Vec<bool>,
    heute: i64,
    /// Der Verlauf reicht weit genug zurück, um „lange nicht“ sagen zu dürfen.
    alter_verlauf: bool,
    regler: Mixregler,
    tag: u64,
    vergeben: Vec<bool>,
    bilder: HashSet<Kennung>,
}

fn brauchbar(t: &Titel) -> bool {
    // Zwischenspiele und überlange Stücke stören in einem Mix.
    t.dauer <= 0.0 || (60.0..=900.0).contains(&t.dauer)
}

impl Werkstatt<'_> {
    fn neu<'a>(
        index: &'a Index,
        verlauf: &[(Kennung, i64)],
        jetzt: i64,
        stunde: u32,
        tag: u64,
        regler: Mixregler,
        analysen: Analysen,
    ) -> Werkstatt<'a> {
        // Zeitzone aus der örtlichen Stunde ableiten.
        let stunde = i64::from(stunde % 24);
        let utc = jetzt.rem_euclid(TAG) / 3600;
        let versatz = ((stunde - utc + 36).rem_euclid(24) - 12) * 3600;
        let heute = jetzt.saturating_add(versatz).div_euclid(TAG) * TAG - versatz;
        let zeit = Zeit::zu(stunde);

        let bestand = index.bestand();
        let mut werte: Vec<Werte> = index
            .merkmale
            .iter()
            .zip(&bestand.titel)
            .map(|(m, t)| {
                let a = analysen(&t.id);
                let a = a.as_deref();
                let gemessen = a.map(|a| a.energie as f32).filter(|e| e.is_finite());
                let geschaetzt = m
                    .genres
                    .iter()
                    .any(|&g| genre_energie(&index.genres[g as usize].gefaltet).is_some());
                Werte {
                    gemessen,
                    energie: gemessen.or(geschaetzt.then_some(m.energie)),
                    tempo: a
                        .map(|a| a.bpm)
                        .filter(|&b| b > 0.0)
                        .or(t.bpm)
                        .filter(|b| b.is_finite() && *b > 0.0),
                    tonart: a.and_then(|a| a.tonart),
                    ..Werte::default()
                }
            })
            .collect();

        let mut aeltestes = heute;
        for (id, wann) in verlauf {
            if *wann >= heute {
                continue;
            }
            aeltestes = aeltestes.min(*wann);
            let Some(&i) = index.stellen.get(id) else {
                continue;
            };
            let w = &mut werte[i];
            w.gehoert = w.gehoert.saturating_add(1);
            w.zuletzt = w.zuletzt.max(Some(*wann));
            let ort = wann.saturating_add(versatz).rem_euclid(TAG) / 3600;
            w.zur_zeit += u32::from(Zeit::zu(ort) == zeit);
        }

        let gewicht = |w: &Werte, t: &Titel| {
            3.0 * w.gehoert as f32 + t.gespielt.min(50) as f32 + if t.favorit { 3.0 } else { 0.0 }
        };
        let mut kuenstler = vec![0.0f32; index.kuenstler.len()];
        let mut genres = vec![0.0f32; index.genres.len()];
        for ((m, t), w) in index.merkmale.iter().zip(&bestand.titel).zip(&werte) {
            let g = gewicht(w, t) + 0.2;
            kuenstler[m.kuenstler as usize] += g;
            for &n in &m.genres {
                genres[n as usize] += g;
            }
        }
        let groesstes = |v: &[f32]| v.iter().fold(1.0f32, |a, &b| a.max(b));
        let (kg, gg) = (groesstes(&kuenstler), groesstes(&genres));
        for ((m, t), w) in index.merkmale.iter().zip(&bestand.titel).zip(&mut werte) {
            let genre = m
                .genres
                .iter()
                .map(|&n| genres[n as usize])
                .fold(0.0, f32::max);
            w.naehe = (kuenstler[m.kuenstler as usize] / kg).sqrt()
                + 0.5 * (genre / gg).sqrt()
                + 0.03 * gewicht(w, t).min(15.0);
        }

        let mit = |worte: &[&str]| -> Vec<bool> {
            index
                .genres
                .iter()
                .map(|g| worte.iter().any(|w| g.gefaltet.contains(w)))
                .collect()
        };
        Werkstatt {
            heiter: mit(&["pop", "funk", "disco", "ska", "reggae", "soul"]),
            sachlich: mit(&[
                "ambient",
                "klassik",
                "classical",
                "jazz",
                "instrumental",
                "soundtrack",
                "post rock",
            ]),
            heute,
            alter_verlauf: aeltestes <= heute - LANGE * TAG,
            regler,
            tag,
            vergeben: vec![false; werte.len()],
            bilder: HashSet::new(),
            index,
            werte,
        }
    }

    /// Wie gut ein Titel in den Mix passt; `None` = gar nicht.
    fn eignung(&self, art: &Art, i: usize) -> Option<f32> {
        let (m, t, w) = (
            &self.index.merkmale[i],
            &self.index.bestand.titel[i],
            &self.werte[i],
        );
        let genre = |f: &[bool]| m.genres.iter().any(|&g| f[g as usize]);
        match *art {
            Art::Zeit(zeit) => {
                let ziel = zeit.angaben().2;
                let abstand = w.energie.map(|e| (e - ziel).abs());
                let passt = abstand.is_some_and(|a| a <= 0.25) || w.zur_zeit > 0;
                passt.then(|| {
                    w.naehe + 0.4 * w.zur_zeit.min(5) as f32 - 2.0 * abstand.unwrap_or(0.25)
                })
            }
            Art::Genre(g) => m.genres.contains(&(g as u32)).then_some(w.naehe),
            Art::LangeNicht => {
                let tage = match w.zuletzt {
                    Some(z) => self.heute.saturating_sub(z) / TAG,
                    // Laut Server gespielt, aber seit Beginn des Verlaufs nicht mehr.
                    None if self.alter_verlauf && t.gespielt > 0 => LANGE,
                    None => 0,
                };
                (tage >= LANGE).then(|| w.naehe + (tage.min(365) as f32) / 365.0)
            }
            Art::Entdecken => (w.gehoert == 0 && t.gespielt == 0).then_some(1.5 * w.naehe),
            Art::Ruhig => w
                .gemessen
                .filter(|&e| e <= 0.38)
                .map(|e| w.naehe + 0.38 - e),
            Art::Wach => w
                .gemessen
                .filter(|&e| e >= 0.68)
                .map(|e| w.naehe + e - 0.68),
            Art::GuteLaune => {
                let dur = w.tonart.is_some_and(|a| !a.moll)
                    && w.gemessen.is_some_and(|e| e >= 0.5)
                    && w.tempo.is_some_and(|b| (95.0..=150.0).contains(&b));
                (dur || genre(&self.heiter)).then_some(w.naehe)
            }
            Art::Konzentriert => {
                let gleichmaessig = w.gemessen.is_some_and(|e| (0.2..=0.5).contains(&e));
                (gleichmaessig || genre(&self.sachlich)).then_some(w.naehe)
            }
            Art::Jahrzehnt(ab) => t.jahr.filter(|j| j / 10 * 10 == ab).map(|_| w.naehe),
            Art::Kuenstler(k, ref genres, jahre) => {
                if m.kuenstler == k {
                    return Some(3.0 + w.naehe);
                }
                // Verwandt ist, was ein Genre teilt, sonst was aus derselben Zeit stammt.
                if genres.contains(&true) {
                    return genre(genres).then_some(w.naehe);
                }
                let zeitnah = match jahre {
                    Some((von, bis)) => t
                        .jahr
                        .is_some_and(|j| j >= von.saturating_sub(3) && j <= bis.saturating_add(3)),
                    None => true,
                };
                zeitnah.then_some(w.naehe)
            }
        }
    }

    /// Titel für einen Mix wählen und ordnen; `None`, wenn es nicht reicht.
    fn bauen(&mut self, plan: &Plan) -> Option<Mix> {
        let Mixregler {
            laenge, mindestens, ..
        } = self.regler;
        let zusatz = match plan.art {
            Art::Zeit(z) => z as u64,
            _ => 0,
        };
        let saat = kennzahl(&plan.schluessel) ^ streuen(self.tag) ^ zusatz;
        let mut liste: Vec<(f32, usize)> = (0..self.werte.len())
            .filter(|&i| brauchbar(&self.index.bestand.titel[i]))
            .filter_map(|i| {
                let e = self.eignung(&plan.art, i)?;
                let x = streuen(saat ^ (i as u64).wrapping_mul(0x2545_F491_4F6C_DD1D));
                Some((e + (x >> 40) as f32 / (1u64 << 24) as f32 * 1.2, i))
            })
            .collect();
        if liste.len() < mindestens {
            return None;
        }
        let ordnung = |a: &(f32, usize), b: &(f32, usize)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
        if liste.len() > VORAUSWAHL {
            liste.select_nth_unstable_by(VORAUSWAHL - 1, ordnung);
            liste.truncate(VORAUSWAHL);
        }
        liste.sort_by(ordnung);

        let merkmale = &self.index.merkmale;
        let (mut wahl, mut songs) = (Vec::with_capacity(laenge), HashSet::new());
        let mut je_kuenstler: HashMap<u32, usize> = HashMap::new();
        let mut aus_vorigen = 0;
        // Erst bunt und unverbraucht, dann mehr je Künstler, zuletzt wenige Wiederholungen.
        for (grenze, doppelt) in [(laenge / 6, 0), (laenge / 2, 0), (laenge / 2, laenge / 5)] {
            for &(_, i) in &liste {
                if wahl.len() >= laenge {
                    break;
                }
                let k = merkmale[i].kuenstler;
                let grenze = match plan.art {
                    Art::Kuenstler(eigener, ..) if eigener == k => laenge * 2 / 5,
                    Art::Kuenstler(..) => grenze.min(laenge / 8).max(2),
                    _ => grenze,
                };
                if (self.vergeben[i] && aus_vorigen >= doppelt)
                    || je_kuenstler.get(&k).copied().unwrap_or(0) >= grenze.max(1)
                    || !songs.insert(merkmale[i].song)
                {
                    continue;
                }
                aus_vorigen += usize::from(self.vergeben[i]);
                *je_kuenstler.entry(k).or_default() += 1;
                wahl.push(i);
            }
        }

        // Überwiegt ein Künstler, ließe er sich nicht mehr trennen: die schwächsten raus.
        while let Some((&k, &n)) = je_kuenstler.iter().max_by_key(|(k, n)| (**n, **k)) {
            if n <= wahl.len() - n + 1 {
                break;
            }
            let stelle = wahl.iter().rposition(|&i| merkmale[i].kuenstler == k)?;
            wahl.remove(stelle);
            je_kuenstler.insert(k, n - 1);
        }
        let zu_wenig_eigene = matches!(plan.art, Art::Kuenstler(k, ..)
            if je_kuenstler.get(&k).copied().unwrap_or(0) < 5);
        if wahl.len() < mindestens || zu_wenig_eigene {
            return None;
        }

        let folge = self.ordnen(wahl, saat);
        for &i in &folge {
            self.vergeben[i] = true;
        }
        Some(self.verpacken(plan, &folge))
    }

    /// Wie ein DJ: Energiebogen mit Höhepunkt nach zwei Dritteln, nahes Tempo, passende
    /// Tonart, nie derselbe Künstler direkt hintereinander.
    fn ordnen(&self, mut offen: Vec<usize>, saat: u64) -> Vec<usize> {
        let merkmale = &self.index.merkmale;
        let energie = |i: usize| self.werte[i].energie.unwrap_or(0.5);
        let mut stufen: Vec<f32> = offen.iter().map(|&i| energie(i)).collect();
        stufen.sort_by(f32::total_cmp);
        let n = offen.len();
        let mut rest: HashMap<u32, usize> = HashMap::new();
        for &i in &offen {
            *rest.entry(merkmale[i].kuenstler).or_default() += 1;
        }
        let mut folge: Vec<usize> = Vec::with_capacity(n);
        while !offen.is_empty() {
            let p = folge.len() as f32 / n.max(2) as f32;
            let hoehe = if p < 0.67 {
                0.2 + p * 1.2
            } else {
                1.0 - (p - 0.67) * 1.8
            };
            let ziel = stufen[((hoehe.clamp(0.0, 1.0) * (n - 1) as f32) as usize).min(n - 1)];
            let vorher = folge.last().copied();
            let zuvor = vorher.map(|i| merkmale[i].kuenstler);
            // Wer die Hälfte des Rests stellt, muss jetzt drankommen.
            let muss = rest
                .iter()
                .find(|&(&k, &z)| z * 2 > offen.len() && Some(k) != zuvor)
                .map(|(&k, _)| k);
            let kosten = |i: usize| {
                let w = &self.werte[i];
                let mut c = (energie(i) - ziel).abs() * 2.0;
                if let Some(v) = vorher {
                    let a = &self.werte[v];
                    if let (Some(x), Some(y)) = (a.tempo, w.tempo) {
                        c += ((gefaltet(x, y) - x).abs() / x * 4.0).min(1.0) as f32;
                    }
                    if let (Some(x), Some(y)) = (a.tonart, w.tonart) {
                        c -= if x.passt_zu(y) { 0.4 } else { 0.0 };
                    }
                    let titel = &self.index.bestand.titel;
                    if let (Some(x), Some(y)) = (titel[v].jahr, titel[i].jahr) {
                        c += f32::from(x.abs_diff(y).min(20)) / 80.0;
                    }
                }
                c + (streuen(saat ^ i as u64) >> 40) as f32 / (1u64 << 24) as f32 * 0.3
            };
            let beste = offen
                .iter()
                .enumerate()
                .filter(|&(_, &i)| {
                    let k = merkmale[i].kuenstler;
                    Some(k) != zuvor && muss.is_none_or(|m| m == k)
                })
                .map(|(stelle, &i)| (kosten(i), stelle))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, stelle)) = beste else {
                break;
            };
            let i = offen.swap_remove(stelle);
            if let Some(z) = rest.get_mut(&merkmale[i].kuenstler) {
                *z -= 1;
            }
            folge.push(i);
        }
        folge
    }

    fn verpacken(&mut self, plan: &Plan, folge: &[usize]) -> Mix {
        let bestand = self.index.bestand();
        let mut zahl: HashMap<u32, (usize, &str)> = HashMap::new();
        for &i in folge {
            let name = djqwen_modell::hauptkuenstler(&bestand.titel[i].kuenstler);
            let e = zahl
                .entry(self.index.merkmale[i].kuenstler)
                .or_insert((0, name));
            e.0 += 1;
        }
        let eigener = match plan.art {
            Art::Kuenstler(k, ..) => Some(k),
            _ => None,
        };
        let mut oben: Vec<(u32, usize, &str)> =
            zahl.into_iter().map(|(k, (z, n))| (k, z, n)).collect();
        oben.sort_by_key(|&(k, z, _)| (Some(k) != eigener, Reverse(z), k));
        let kuenstler: Vec<String> = oben
            .iter()
            .filter(|e| !e.2.is_empty())
            .take(3)
            .map(|e| e.2.to_owned())
            .collect();

        // Titelbild: möglichst vom prägenden Künstler, mit Cover und noch nirgends gezeigt.
        let schluessel = |t: &Titel| t.album_id.clone().unwrap_or_else(|| t.id.clone());
        let vorn = oben.first().map(|e| e.0);
        let bild = folge
            .iter()
            .copied()
            .min_by_key(|&i| {
                let t = &bestand.titel[i];
                (
                    self.bilder.contains(&schluessel(t)),
                    bestand.album_von(t).is_none_or(|a| a.cover.is_none()),
                    Some(self.index.merkmale[i].kuenstler) != vorn,
                )
            })
            .unwrap_or(folge[0]);
        let titelbild = bestand.titel[bild].clone();
        self.bilder.insert(schluessel(&titelbild));

        Mix {
            schluessel: plan.schluessel.clone(),
            name: plan.name.clone(),
            satz: plan.satz.clone(),
            titel: folge.iter().map(|&i| bestand.titel[i].clone()).collect(),
            kuenstler,
            titelbild,
        }
    }

    /// Genres, Jahrzehnte und Künstler nach ihrem Gewicht im Geschmack, stärkste zuerst.
    fn vorlieben(&self) -> (Vec<Plan>, Vec<Plan>, Vec<Plan>) {
        let index = self.index;
        let gesamt: u64 = self.werte.iter().map(|w| u64::from(w.gehoert)).sum();
        let mut genre_gehoert = vec![0u64; index.genres.len()];
        let mut genres = vec![(0usize, 0.0f32); index.genres.len()];
        let mut jahrzehnte: BTreeMap<u16, (usize, f32)> = BTreeMap::new();
        let mut kuenstler = vec![(0usize, 0.0f32, u16::MAX, 0u16); index.kuenstler.len()];
        for ((m, t), w) in index
            .merkmale
            .iter()
            .zip(&index.bestand.titel)
            .zip(&self.werte)
        {
            // Ohne Verlauf entscheidet, was im Bestand stark ist.
            let g = 0.1 + 3.0 * w.gehoert as f32 + 0.3 * t.gespielt.min(50) as f32;
            for &n in &m.genres {
                let e = &mut genres[n as usize];
                *e = (e.0 + 1, e.1 + g);
                genre_gehoert[n as usize] += u64::from(w.gehoert);
            }
            let k = &mut kuenstler[m.kuenstler as usize];
            k.0 += 1;
            k.1 += g;
            if let Some(j) = t.jahr.filter(|&j| (1900..2100).contains(&j)) {
                k.2 = k.2.min(j);
                k.3 = k.3.max(j);
                let e = jahrzehnte.entry(j / 10 * 10).or_default();
                *e = (e.0 + 1, e.1 + g);
            }
        }
        let mindestens = self.regler.mindestens;

        let mut g: Vec<usize> = (0..genres.len())
            .filter(|&n| genres[n].0 >= mindestens && !index.genres[n].gefaltet.is_empty())
            .collect();
        g.sort_by(|&a, &b| genres[b].1.total_cmp(&genres[a].1).then(a.cmp(&b)));
        let g = g
            .into_iter()
            .take(8)
            .map(|n| {
                let name = &index.genres[n];
                let schluessel = format!("genre:{}", name.gefaltet);
                let satz = if genre_gehoert[n] > 0 && genre_gehoert[n] * 10 >= gesamt {
                    "Davon hörst du viel.".to_owned()
                } else {
                    format!("{} aus deiner Sammlung.", name.roh)
                };
                plan(Art::Genre(n), schluessel, name.roh.clone(), &satz)
            })
            .collect();

        let mut j: Vec<(u16, f32)> = jahrzehnte
            .into_iter()
            .filter(|(_, e)| e.0 >= mindestens)
            .map(|(ab, e)| (ab, e.1))
            .collect();
        j.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let j = j
            .into_iter()
            .map(|(ab, _)| {
                let name = if ab < 2000 {
                    format!("Die {}er", ab % 100)
                } else {
                    format!("Die {ab}er")
                };
                let satz = format!("Aus den Jahren {ab} bis {}.", ab + 9);
                plan(Art::Jahrzehnt(ab), format!("jahrzehnt:{ab}"), name, &satz)
            })
            .collect();

        let mut k: Vec<usize> = (0..kuenstler.len())
            .filter(|&n| {
                // Wenigstens fünf eigene Titel, sonst ist es kein Mix um diesen Künstler.
                kuenstler[n].0 >= 5 && !index.kuenstler[n].gefaltet.is_empty()
            })
            .collect();
        k.sort_by(|&a, &b| kuenstler[b].1.total_cmp(&kuenstler[a].1).then(a.cmp(&b)));
        // Unter den Lieblingen wechselt der Künstler von Tag zu Tag.
        let vorn = k.len().min(5);
        if vorn > 0 {
            k[..vorn].rotate_left((self.tag % vorn as u64) as usize);
        }
        let k = k
            .into_iter()
            .take(5)
            .map(|n| {
                let (_, _, von, bis) = kuenstler[n];
                let name = &index.kuenstler[n];
                let jahre = (von <= bis).then_some((von, bis));
                let mut eigene = vec![false; index.genres.len()];
                for m in index.merkmale.iter().filter(|m| m.kuenstler == n as u32) {
                    for &g in &m.genres {
                        eigene[g as usize] = true;
                    }
                }
                let satz = if eigene.contains(&true) {
                    format!("{} und Verwandtes aus denselben Genres.", name.roh)
                } else if jahre.is_some() {
                    format!("{} und anderes aus derselben Zeit.", name.roh)
                } else {
                    format!("{} im Wechsel mit dem Rest.", name.roh)
                };
                plan(
                    Art::Kuenstler(n as u32, eigene, jahre),
                    format!("kuenstler:{}", name.gefaltet),
                    format!("Rund um {}", name.roh),
                    &satz,
                )
            })
            .collect();
        (g, j, k)
    }
}

/// Die Reihe „Für dich“. `stunde` ist die örtliche Stunde, `tag` eine fortlaufende Tagesnummer.
pub fn mixe(
    index: &Index,
    verlauf: &[(Kennung, i64)],
    jetzt: i64,
    stunde: u32,
    tag: u64,
    regler: &Mixregler,
    analysen: Analysen,
) -> Vec<Mix> {
    let mindestens = regler.mindestens.max(2);
    let regler = Mixregler {
        mindestens,
        laenge: regler.laenge.max(mindestens),
        ..*regler
    };
    if regler.hoechstens == 0 {
        return Vec::new();
    }
    let mut w = Werkstatt::neu(index, verlauf, jetzt, stunde, tag, regler, analysen);
    let (genres, jahrzehnte, kuenstler) = w.vorlieben();
    let mut genres = genres.into_iter();
    let mut jahrzehnte = jahrzehnte.into_iter();
    let mut kuenstler = kuenstler.into_iter();

    let entdeckt_satz = if w.werte.iter().any(|x| x.gehoert > 0) {
        "Noch nie gespielt, nah an deinem Geschmack."
    } else {
        "Noch nie gespielt, quer durch deine Sammlung."
    };
    let mut fertig: Vec<Mix> = Vec::new();
    // Ein Platz bleibt für die Tageszeit.
    let platz = regler.hoechstens - 1;
    let mut dazu = |w: &mut Werkstatt, p: &Plan| {
        if fertig.len() < platz
            && let Some(m) = w.bauen(p)
        {
            fertig.push(m);
            return true;
        }
        false
    };

    let mut genre_mixe = 0;
    for p in genres.by_ref() {
        genre_mixe += usize::from(dazu(&mut w, &p));
        if genre_mixe == 2 {
            break;
        }
    }
    dazu(
        &mut w,
        &plan(
            Art::LangeNicht,
            "lange-nicht",
            "Lange nicht gehört",
            "Was du lange nicht gehört hast.",
        ),
    );
    for p in kuenstler.by_ref() {
        if dazu(&mut w, &p) {
            break;
        }
    }
    for p in [
        plan(Art::Ruhig, "ruhig", "Ruhig", "Leise und gelassen."),
        plan(Art::Wach, "wach", "Wach", "Viel Energie."),
        plan(
            Art::GuteLaune,
            "gute-laune",
            "Gute Laune",
            "Heller Klang mit Schwung.",
        ),
        plan(
            Art::Konzentriert,
            "konzentriert",
            "Konzentriert",
            "Gleichmäßig, zum Arbeiten.",
        ),
    ] {
        dazu(&mut w, &p);
    }
    dazu(
        &mut w,
        &plan(Art::Entdecken, "entdecken", "Entdecken", entdeckt_satz),
    );
    for p in genres {
        if genre_mixe == 4 {
            break;
        }
        genre_mixe += usize::from(dazu(&mut w, &p));
    }
    let mut zahl = 0;
    for p in jahrzehnte.by_ref() {
        zahl += usize::from(dazu(&mut w, &p));
        if zahl == 3 {
            break;
        }
    }
    // Gibt der Bestand wenig her, tragen weitere Künstler die Reihe.
    let mut zahl = 0;
    for p in kuenstler {
        if zahl == 2 {
            break;
        }
        zahl += usize::from(dazu(&mut w, &p));
    }

    // Zuletzt, damit der Wechsel der Tageszeit die anderen Mixe nicht verändert.
    let zeit = Zeit::zu(i64::from(stunde % 24));
    let (name, satz, _) = zeit.angaben();
    if let Some(m) = w.bauen(&plan(Art::Zeit(zeit), "tageszeit", name, satz)) {
        fertig.insert(0, m);
    }
    fertig
}

/// Zahlen für den Rückblick; die Ranglisten sind absteigend sortiert.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statistik {
    pub wiedergaben: usize,
    /// Gehörte Zeit, gerechnet mit der Titellänge.
    pub stunden: f64,
    pub titel: Vec<(Arc<Titel>, usize)>,
    pub kuenstler: Vec<(String, usize)>,
    /// Album, Künstler, Wiedergaben.
    pub alben: Vec<(String, String, usize)>,
    pub genres: Vec<(String, usize)>,
    /// Längste Folge von Tagen mit mindestens einer Wiedergabe.
    pub serie: usize,
}

fn rangliste<K: Ord + Copy>(zahl: HashMap<K, usize>) -> Vec<(K, usize)> {
    let mut liste: Vec<(K, usize)> = zahl.into_iter().collect();
    liste.sort_by_key(|&(k, z)| (Reverse(z), k));
    liste.truncate(RANGLISTE);
    liste
}

/// Auswertung der Wiedergaben von `von` (einschließlich) bis `bis` (ausschließlich).
///
/// Tage zählen ab Mitternacht der übergebenen Zeit; für örtliche Tage müssen Verlauf und
/// Grenzen um die Zeitzone verschoben sein.
pub fn hoerstatistik(index: &Index, verlauf: &[(Kennung, i64)], von: i64, bis: i64) -> Statistik {
    let mut s = Statistik::default();
    let mut titel: HashMap<usize, usize> = HashMap::new();
    let mut tage: Vec<i64> = Vec::new();
    for (id, wann) in verlauf {
        if !(von..bis).contains(wann) {
            continue;
        }
        s.wiedergaben += 1;
        tage.push(wann.div_euclid(TAG));
        if let Some(&i) = index.stellen.get(id) {
            *titel.entry(i).or_default() += 1;
        }
    }

    let (mut kuenstler, mut alben, mut genres) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (&i, &z) in &titel {
        let (m, t) = (&index.merkmale[i], &index.bestand.titel[i]);
        s.stunden += t.dauer.max(0.0) * z as f64 / 3600.0;
        if !index.kuenstler[m.kuenstler as usize].gefaltet.is_empty() {
            *kuenstler.entry(m.kuenstler).or_default() += z;
        }
        if !t.album.is_empty() {
            *alben.entry((m.album, m.kuenstler)).or_default() += z;
        }
        for &g in &m.genres {
            *genres.entry(g).or_default() += z;
        }
    }
    s.titel = rangliste(titel)
        .into_iter()
        .map(|(i, z)| (index.bestand.titel[i].clone(), z))
        .collect();
    let name = |k: u32| index.kuenstler[k as usize].roh.clone();
    s.kuenstler = rangliste(kuenstler)
        .into_iter()
        .map(|(k, z)| (name(k), z))
        .collect();
    s.alben = rangliste(alben)
        .into_iter()
        .map(|((a, k), z)| (index.albumnamen[a as usize].roh.clone(), name(k), z))
        .collect();
    s.genres = rangliste(genres)
        .into_iter()
        .map(|(g, z)| (index.genres[g as usize].roh.clone(), z))
        .collect();

    tage.sort_unstable();
    tage.dedup();
    let (mut lauf, mut vorher) = (0, None);
    for t in tage {
        lauf = if vorher == Some(t - 1) { lauf + 1 } else { 1 };
        s.serie = s.serie.max(lauf);
        vorher = Some(t);
    }
    s
}

#[cfg(test)]
mod tests;
