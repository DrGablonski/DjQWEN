//! Freitextwunsch (deutsch, auch englische Wörter) → Deutung → Vorschlag.

use std::sync::Arc;

use djqwen_modell::{Album, Playlist, Titel};

use crate::Analysen;
use crate::auswahl::{Filter, Lage, Regler, Sieb, begruendung};
use crate::index::{Index, Name};
use crate::schlange::{Eintrag, Herkunft};
use crate::text::{abstand, falten, hauptkuenstler, wortguete};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Richtung {
    Schneller,
    Ruhiger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anlass {
    Kochen,
    Party,
    Einschlafen,
    Arbeiten,
    Sport,
    Fahren,
    Entspannen,
    Putzen,
    Aufstehen,
}

impl Anlass {
    pub fn energie(self) -> f64 {
        match self {
            Self::Einschlafen => 0.08,
            Self::Entspannen => 0.25,
            Self::Arbeiten => 0.35,
            Self::Kochen => 0.45,
            Self::Aufstehen => 0.55,
            Self::Fahren => 0.65,
            Self::Putzen => 0.7,
            Self::Party => 0.88,
            Self::Sport => 0.92,
        }
    }

    fn satz(self) -> &'static str {
        match self {
            Self::Kochen => "Fürs Kochen: entspannt, aber nicht zum Einschlafen.",
            Self::Party => "Party: ab jetzt mit Druck.",
            Self::Einschlafen => "Zum Einschlafen: ganz leise Töne.",
            Self::Arbeiten => "Zum Arbeiten: ruhig und ohne Gedrängel.",
            Self::Sport => "Für den Sport: volle Energie.",
            Self::Fahren => "Für unterwegs: gut nach vorn.",
            Self::Entspannen => "Zum Runterkommen: wir lassen es laufen.",
            Self::Putzen => "Zum Anpacken: was mit Schwung.",
            Self::Aufstehen => "Zum Wachwerden: freundlich nach oben.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ziel {
    Titel(Arc<Titel>),
    Kuenstler(String),
    Album(Arc<Album>),
    Genre(String),
    Playlist(Arc<Playlist>),
}

/// Die Deutung eines Satzes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wunsch {
    pub ziel: Option<Ziel>,
    pub richtung: Option<Richtung>,
    pub anlass: Option<Anlass>,
    pub jahre: Option<(u16, u16)>,
    pub neues: bool,
    pub vertraut: bool,
    pub mehr_davon: bool,
    pub ueberraschen: bool,
    /// „nur noch …“
    pub nur: bool,
    /// „nicht so viel …“, „ohne …“
    pub ohne: bool,
    /// Gesuchtes, das es nicht gibt; `ziel` bleibt dann leer.
    pub nicht_gefunden: Option<String>,
    /// Nächstliegendes Angebot zu `nicht_gefunden`.
    pub stattdessen: Option<Ziel>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Neu {
    pub titel: Arc<Titel>,
    pub grund: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vorschlag {
    pub erklaerung: String,
    /// Nummer des Eintrags, der dafür weichen soll.
    pub raus: Option<u64>,
    pub rein: Vec<Neu>,
    pub herkunft: Herkunft,
    /// Neue Reglerstellung und Einschränkungen, die beim Übernehmen gelten sollen.
    pub regler: Regler,
    pub filter: Filter,
}

#[derive(Clone, Copy, PartialEq)]
enum Art {
    Titel,
    Kuenstler,
    Album,
    Playlist,
}

const FUELL: &[&str] = &[
    "spiel",
    "spiele",
    "spielst",
    "spielt",
    "mach",
    "mache",
    "mal",
    "bitte",
    "was",
    "etwas",
    "mir",
    "uns",
    "von",
    "vom",
    "mit",
    "der",
    "die",
    "das",
    "den",
    "dem",
    "ein",
    "eine",
    "einen",
    "einer",
    "zum",
    "zur",
    "zu",
    "fur",
    "beim",
    "bei",
    "aus",
    "und",
    "lieder",
    "songs",
    "tracks",
    "musik",
    "music",
    "play",
    "some",
    "something",
    "for",
    "of",
    "the",
    "a",
    "an",
    "to",
    "me",
    "please",
    "ich",
    "will",
    "mochte",
    "hatte",
    "gern",
    "gerne",
    "hor",
    "horen",
    "lass",
    "laufen",
    "jetzt",
    "noch",
    "mehr",
    "more",
    "so",
    "viel",
    "lieber",
    "bisschen",
    "wenig",
    "in",
    "an",
    "auf",
    "genre",
    "richtung",
    "zeit",
    "jahre",
    "jahren",
    "aber",
    "doch",
    "dann",
    "kannst",
    "du",
    "auch",
    "es",
    "im",
    "am",
    "my",
    "mein",
    "meine",
    "on",
    "put",
    "mag",
    "furs",
    "ins",
    "ans",
    "aufs",
    "leg",
    "lege",
    "muss",
    "gerade",
    "einfach",
    "sofort",
    "gleich",
    "mich",
    "dich",
    "dir",
    "gib",
    "wir",
    "heute",
    "abend",
    "like",
    "this",
    "that",
    "dem",
    "diese",
    "dieser",
    "diesen",
];

fn kleines_wort(w: &str) -> bool {
    matches!(w, "die" | "der" | "das" | "the" | "a")
}

fn jahrzehnt(w: &str) -> Option<(u16, u16)> {
    const WOERTER: [(&str, u16); 12] = [
        ("sechziger", 1960),
        ("siebziger", 1970),
        ("achtziger", 1980),
        ("neunziger", 1990),
        ("nuller", 2000),
        ("zweitausender", 2000),
        ("sixties", 1960),
        ("seventies", 1970),
        ("eighties", 1980),
        ("nineties", 1990),
        ("zehner", 2010),
        ("funfziger", 1950),
    ];
    if let Some(&(_, j)) = WOERTER.iter().find(|(n, _)| w.starts_with(n)) {
        return Some((j, j + 9));
    }
    let ziffern = w.len() - w.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (zahl, rest) = w.split_at(ziffern);
    let jahr: u16 = zahl.parse().ok()?;
    match rest {
        "er" | "ern" | "ers" | "s" | "iger" | "ger" if jahr.is_multiple_of(10) => {
            let voll = match zahl.len() {
                2 if jahr >= 30 => 1900 + jahr,
                1 | 2 => 2000 + jahr,
                4 => jahr,
                _ => return None,
            };
            Some((voll, voll.saturating_add(9)))
        }
        "" if (1900..2100).contains(&jahr) => Some((jahr, jahr)),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Wort {
    Tempo(Richtung),
    Anlass(Anlass),
    Neues,
    Vertraut,
    Davon,
    Ueberraschen,
    Nur,
    Ohne,
}

fn schluesselwort(w: &str) -> Option<Wort> {
    let gleich = |l: &[&str]| l.contains(&w);
    let beginnt = |l: &[&str]| l.iter().any(|p| w.starts_with(p));
    use Wort::*;
    Some(if gleich(&["nur", "only", "ausschliesslich"]) {
        Nur
    } else if gleich(&[
        "nicht", "kein", "keine", "keinen", "ohne", "weniger", "no", "without", "less", "not",
    ]) {
        Ohne
    } else if beginnt(&["feierabend", "relax", "chill", "entspannen"]) {
        Anlass(self::Anlass::Entspannen)
    } else if beginnt(&["koch", "abendessen", "dinner", "cooking"]) || w == "essen" {
        Anlass(self::Anlass::Kochen)
    } else if beginnt(&["party", "feiern", "tanz", "dancing"]) {
        Anlass(self::Anlass::Party)
    } else if beginnt(&["einschlaf", "schlaf", "sleep"]) || w == "bett" {
        Anlass(self::Anlass::Einschlafen)
    } else if beginnt(&["arbeit", "lern", "konzentr", "studier"])
        || gleich(&["fokus", "focus", "work", "working", "study", "buro"])
    {
        Anlass(self::Anlass::Arbeiten)
    } else if beginnt(&["sport", "training", "jogg", "workout", "fitness"])
        || gleich(&["gym", "running"])
    {
        Anlass(self::Anlass::Sport)
    } else if beginnt(&["autofahr", "roadtrip", "autobahn"])
        || gleich(&["auto", "fahrt", "fahren", "driving"])
    {
        Anlass(self::Anlass::Fahren)
    } else if beginnt(&["putz", "abwasch", "haushalt", "aufraum", "cleaning"]) {
        Anlass(self::Anlass::Putzen)
    } else if beginnt(&["aufsteh", "aufwach", "fruhstuck"]) || w == "morgen" {
        Anlass(self::Anlass::Aufstehen)
    } else if beginnt(&["schnell", "flott", "wild", "heftig"])
        || gleich(&[
            "harter", "hart", "hartes", "faster", "harder", "energie", "energy", "dampf", "gas",
            "power", "lauter", "upbeat", "schwung",
        ])
    {
        Tempo(Richtung::Schneller)
    } else if beginnt(&[
        "ruhig",
        "langsam",
        "sanft",
        "leise",
        "gemutlich",
        "entspannt",
        "calm",
    ]) || gleich(&[
        "slower", "slow", "softer", "soft", "mellow", "runter", "laut",
    ]) {
        // „laut“ kommt nur verneint vor („nicht so laut“); unverneint siehe unten.
        Tempo(Richtung::Ruhiger)
    } else if beginnt(&["unbekannt", "entdeck"])
        || gleich(&[
            "neu",
            "neue",
            "neues",
            "neuem",
            "neuen",
            "anderes",
            "andere",
            "new",
            "different",
        ])
    {
        Neues
    } else if beginnt(&[
        "bekannt",
        "liebling",
        "favorit",
        "favorite",
        "favourite",
        "vertraut",
    ]) || gleich(&["klassiker", "gewohnt", "gewohntes"])
    {
        Vertraut
    } else if beginnt(&["ahnlich", "davon", "similar"]) || w == "sowas" {
        Davon
    } else if beginnt(&["uberrasch", "surprise", "zufall", "irgendw"])
        || gleich(&["egal", "random"])
    {
        Ueberraschen
    } else {
        return None;
    })
}

/// Güte, mit der die Eingabewörter einen Namen meinen (0..100).
fn namensguete(index: &Index, woerter: &[&str], name: &Name, neben: Option<&Name>) -> f64 {
    let kern: Vec<&str> = name
        .gefaltet
        .split(' ')
        .filter(|w| !kleines_wort(w))
        .collect();
    let kompakt = name.gefaltet.replace(' ', "");
    let gesagt: String = woerter.concat();
    if !kompakt.is_empty() && (gesagt == kompakt || gesagt == kern.concat()) {
        return 100.0;
    }
    if kern.is_empty() || woerter.is_empty() {
        return 0.0;
    }
    let guete = |f: &str, w: &str| {
        let g = wortguete(f, w);
        // Bruchstücke sind beim Tippen nützlich, in ganzen Sätzen meist Zufall.
        if g == 50 || (g == 80 && f.len() < 4) {
            0
        } else {
            g
        }
    };
    let beste = |f: &str, ws: &[&str]| ws.iter().map(|w| guete(f, w)).max().unwrap_or(0);
    let mut getroffen = vec![false; kern.len()];
    let (mut summe, mut treffer, mut nur_neben) = (0.0, 0, 0);
    for f in woerter {
        let g = beste(f, &kern);
        if g > 0 {
            for (i, w) in kern.iter().enumerate() {
                getroffen[i] |= guete(f, w) == g;
            }
            summe += f64::from(g);
            treffer += 1;
        } else if let Some(n) = neben {
            let g = n
                .woerter
                .iter()
                .map(|&w| guete(f, &index.woerter[w as usize]))
                .max()
                .unwrap_or(0);
            if g > 0 {
                summe += f64::from(g);
                treffer += 1;
                nur_neben += 1;
            }
        }
    }
    if treffer == nur_neben {
        return 0.0;
    }
    let abdeckung = getroffen.iter().filter(|&&g| g).count() as f64 / kern.len() as f64;
    let mittel = summe / f64::from(treffer);
    if treffer as usize == woerter.len() {
        mittel * (0.5 + 0.5 * abdeckung)
    } else if abdeckung >= 1.0 {
        // Der Name ist ganz genannt, der Rest ist Beiwerk.
        mittel * 0.85
    } else {
        0.0
    }
}

fn genre_synonym(w: &str) -> &str {
    match w {
        "classical" | "klassisch" | "klassisches" | "klassische" => "klassik",
        "hiphop" => "hip hop",
        "rockig" | "rockiges" | "rockige" | "rocken" => "rock",
        "metalmusik" => "metal",
        "punkrock" => "punk",
        "elektro" => "electro",
        "jazzig" | "jazziges" => "jazz",
        "poppig" | "poppiges" => "pop",
        _ => w,
    }
}

pub(crate) fn gross(s: &str) -> String {
    let mut z = s.chars();
    z.next()
        .map(|c| c.to_uppercase().chain(z).collect())
        .unwrap_or_default()
}

fn finden(index: &Index, woerter: &[&str], art: Option<Art>) -> Option<Ziel> {
    let mut beste: Option<(f64, Ziel)> = None;
    let mut nimm = |wert: f64, ziel: &dyn Fn() -> Ziel| {
        if wert >= 45.0 && beste.as_ref().is_none_or(|b| wert > b.0) {
            beste = Some((wert, ziel()));
        }
    };
    let erlaubt = |a| art.is_none_or(|x| x == a);
    if erlaubt(Art::Kuenstler) {
        for n in &index.kuenstler {
            nimm(namensguete(index, woerter, n, None) + 3.0, &|| {
                Ziel::Kuenstler(n.roh.clone())
            });
        }
    }
    if erlaubt(Art::Playlist) {
        for p in &index.bestand.playlists {
            let gefaltet = falten(&p.name);
            let teile: Vec<&str> = gefaltet.split(' ').collect();
            let passt = woerter
                .iter()
                .filter(|f| teile.iter().any(|w| wortguete(f, w) >= 70))
                .count();
            let wert = if woerter.concat() == teile.concat() {
                100.0
            } else if passt == woerter.len() && passt > 0 {
                80.0 * (0.5 + 0.5 * passt as f64 / teile.len() as f64)
            } else {
                0.0
            };
            nimm(wert + 2.0, &|| Ziel::Playlist(p.clone()));
        }
    }
    if art.is_none() {
        let satz: Vec<&str> = woerter.iter().map(|w| genre_synonym(w)).collect();
        let satz = satz.join(" ");
        let teile: Vec<&str> = satz.split(' ').collect();
        for n in &index.genres {
            nimm(namensguete(index, &teile, n, None) + 1.5, &|| {
                Ziel::Genre(n.roh.clone())
            });
        }
        // „Metal“ meint auch „Heavy Metal“, selbst wenn es kein Genre genau so gibt.
        if index
            .genres
            .iter()
            .any(|n| teile.iter().all(|f| n.gefaltet.split(' ').any(|w| w == *f)))
        {
            nimm(101.0, &|| {
                Ziel::Genre(teile.iter().map(|w| gross(w)).collect::<Vec<_>>().join(" "))
            });
        }
    }
    if erlaubt(Art::Album) {
        for (a, (name, k)) in index.bestand.alben.iter().zip(&index.alben) {
            nimm(namensguete(index, woerter, name, Some(k)), &|| {
                Ziel::Album(a.clone())
            });
        }
    }
    if erlaubt(Art::Titel) {
        for t in crate::suchen(index, &woerter.join(" "), 20).titel {
            if let Some(m) = index.merkmal(&t) {
                let k = &index.kuenstler[m.kuenstler as usize];
                nimm(
                    namensguete(index, woerter, &m.titel, Some(k)) + 0.5,
                    &|| Ziel::Titel(t.clone()),
                );
            }
        }
    }
    beste.map(|b| b.1)
}

/// Ein Künstler, dessen Name dem Gesagten wenigstens nahekommt.
fn naechstliegend(index: &Index, woerter: &[&str]) -> Option<Ziel> {
    let gesagt = woerter.concat();
    let grenze = (gesagt.len() / 2).clamp(2, 5);
    index
        .kuenstler
        .iter()
        .filter_map(|n| Some((abstand(&gesagt, &n.gefaltet.replace(' ', ""), grenze)?, n)))
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| Ziel::Kuenstler(n.roh.clone()))
}

fn haupt(t: &Titel) -> String {
    djqwen_modell::hauptkuenstler(&t.kuenstler).to_owned()
}

/// Was ist mit diesem Satz gemeint? `aktuell` ist der laufende Titel.
pub fn deuten(index: &Index, text: &str, aktuell: Option<&Titel>) -> Wunsch {
    let gefaltet = falten(text);
    let alle: Vec<&str> = gefaltet.split(' ').filter(|w| !w.is_empty()).collect();
    let mut w = Wunsch::default();
    let art = alle.iter().find_map(|t| match *t {
        "album" | "platte" => Some(Art::Album),
        "playlist" | "liste" | "wiedergabeliste" => Some(Art::Playlist),
        "lied" | "song" | "titel" | "track" => Some(Art::Titel),
        "band" | "kunstler" | "gruppe" => Some(Art::Kuenstler),
        _ => None,
    });
    let artwort = |t: &str| {
        matches!(
            t,
            "album"
                | "platte"
                | "playlist"
                | "liste"
                | "wiedergabeliste"
                | "lied"
                | "song"
                | "titel"
                | "track"
                | "band"
                | "kunstler"
                | "gruppe"
        )
    };

    // Erst der Satz ohne Befehlswörter am Rand: ein genau genannter Name gewinnt,
    // auch wenn er Schlüsselwörter enthält („Party Rock Anthem“).
    const RAND: &[&str] = &[
        "spiel", "spiele", "mach", "mal", "bitte", "was", "etwas", "mir", "von", "play", "please",
        "das", "den", "ein", "einen", "jetzt", "lass", "horen",
    ];
    let rand = |t: &str| RAND.contains(&t) || artwort(t);
    let von = alle.iter().position(|t| !rand(t)).unwrap_or(alle.len());
    let bis = alle.iter().rposition(|t| !rand(t)).map_or(von, |i| i + 1);
    let kern = &alle[von..bis.max(von)];
    let ist_befehl = |t: &str| schluesselwort(t).is_some() || jahrzehnt(t).is_some();
    if kern.len() >= 2
        || kern
            .first()
            .is_some_and(|t| !ist_befehl(t) && !FUELL.contains(t))
    {
        let genau = finden(index, kern, art).filter(|z| {
            let name = match z {
                Ziel::Titel(t) => falten(&t.titel),
                Ziel::Kuenstler(n) => falten(n),
                Ziel::Album(a) => falten(&a.titel),
                Ziel::Playlist(p) => falten(&p.name),
                Ziel::Genre(_) => return false,
            };
            let ohne_artikel = |s: &str| {
                s.split(' ')
                    .filter(|w| !kleines_wort(w))
                    .collect::<Vec<_>>()
                    .join("")
            };
            ohne_artikel(&name) == ohne_artikel(&kern.join(" "))
        });
        if genau.is_some() {
            w.ziel = genau;
            return w;
        }
    }

    let mut rest: Vec<&str> = Vec::new();
    let mut verneint = false;
    for (i, &t) in alle.iter().enumerate() {
        if let Some(j) = jahrzehnt(t) {
            w.jahre = Some(j);
            continue;
        }
        match schluesselwort(t) {
            Some(Wort::Nur) => w.nur = true,
            Some(Wort::Ohne) => verneint = true,
            Some(Wort::Tempo(r)) => {
                let umgekehrt = match r {
                    Richtung::Schneller => Richtung::Ruhiger,
                    Richtung::Ruhiger => Richtung::Schneller,
                };
                // „lauter“ steht oben; blankes „laut“ heißt mehr Druck.
                let r = if t == "laut" { Richtung::Schneller } else { r };
                let r = if verneint && t == "laut" {
                    Richtung::Ruhiger
                } else if verneint {
                    umgekehrt
                } else {
                    r
                };
                w.richtung = Some(r);
                verneint = false;
            }
            Some(Wort::Anlass(a)) => w.anlass = Some(a),
            Some(Wort::Neues) => w.neues = true,
            Some(Wort::Vertraut) => w.vertraut = true,
            Some(Wort::Davon) => w.mehr_davon = true,
            Some(Wort::Ueberraschen) => w.ueberraschen = true,
            None if artwort(t) || FUELL.contains(&t) => {
                if t == "like" && alle.get(i + 1) == Some(&"this") {
                    w.mehr_davon = true;
                }
            }
            None => rest.push(t),
        }
    }
    w.ohne = verneint;
    let von_denen = ["denen", "ihnen", "ihm", "ihr"]
        .iter()
        .any(|p| alle.windows(2).any(|f| f[0] == "von" && f[1] == *p))
        || (art == Some(Art::Kuenstler) && rest.iter().all(|t| *t == "selben" || *t == "gleichen"));
    if von_denen && !alle.is_empty() {
        w.ziel = aktuell.map(|t| Ziel::Kuenstler(haupt(t)));
        return w;
    }
    rest.retain(|t| !matches!(*t, "denen" | "ihnen" | "ihm" | "ihr"));

    let absicht = w.richtung.is_some()
        || w.anlass.is_some()
        || w.jahre.is_some()
        || w.neues
        || w.vertraut
        || w.mehr_davon
        || w.ueberraschen;
    if !rest.is_empty() {
        w.ziel = finden(index, &rest, art);
        if w.ziel.is_none() && (!absicht || art.is_some() || w.ohne || w.nur) {
            w.nicht_gefunden = Some(rest.join(" "));
            w.stattdessen = naechstliegend(index, &rest);
        }
    } else if w.ohne {
        // „weniger davon“ meint den Künstler, der gerade läuft.
        if w.mehr_davon {
            w.mehr_davon = false;
            w.ziel = aktuell.map(|t| Ziel::Kuenstler(haupt(t)));
        } else {
            w.ohne = false;
        }
    } else if !absicht {
        w.ueberraschen = true;
    }
    w
}

/// Ist die Eingabe ein Wunsch (ganzer Satz) und keine bloße Titelsuche?
pub fn ist_wunsch(index: &Index, text: &str) -> bool {
    let klein = falten(text);
    let woerter: Vec<&str> = klein.split(' ').filter(|w| !w.is_empty()).collect();
    if woerter.is_empty() {
        return false;
    }
    let trifft = index
        .merkmale
        .iter()
        .any(|m| m.titel.gefaltet.contains(&klein))
        || index.kuenstler.iter().any(|n| n.gefaltet.contains(&klein))
        || index.alben.iter().any(|a| a.0.gefaltet.contains(&klein));
    let signal = woerter.iter().any(|w| {
        schluesselwort(w).is_some()
            || jahrzehnt(w).is_some()
            || matches!(
                *w,
                "spiel" | "spiele" | "mach" | "bitte" | "etwas" | "mehr" | "play"
            )
    });
    let satzzeichen = text.trim_end().ends_with(['.', '!', '?']);
    !trifft && (signal || satzzeichen || woerter.len() >= 3)
}

fn alle_von(index: &Index, ids: &[djqwen_modell::Kennung], hoechstens: usize) -> Vec<Arc<Titel>> {
    ids.iter()
        .filter_map(|id| index.bestand.titel(id).cloned())
        .take(hoechstens)
        .collect()
}

/// Vorschlag zu einem gedeuteten Wunsch. `variante` zählt das „Anders“.
pub fn vorschlagen(
    index: &Index,
    wunsch: &Wunsch,
    lage: &Lage,
    kommend: &[Eintrag],
    variante: usize,
    analysen: Analysen,
) -> Vorschlag {
    let mut regler = lage.regler;
    let mut filter = lage.filter.clone();
    if let Some(a) = wunsch.anlass {
        regler.energie = a.energie();
    }
    match wunsch.richtung {
        Some(Richtung::Schneller) => regler.energie = (regler.energie + 0.25).min(1.0),
        Some(Richtung::Ruhiger) => regler.energie = (regler.energie - 0.25).max(0.0),
        None => {}
    }
    if wunsch.neues {
        regler.neugier = 0.9;
    } else if wunsch.vertraut {
        regler.neugier = 0.05;
    }

    let ziel = wunsch.ziel.as_ref().or(wunsch.stattdessen.as_ref());
    // Dauerhafte Einschränkungen.
    if wunsch.nur {
        filter.nur_genres.clear();
        filter.nur_kuenstler.clear();
        filter.jahre = wunsch.jahre;
    }
    match ziel {
        Some(Ziel::Genre(g)) if wunsch.ohne => {
            filter.nur_genres.retain(|x| x != g);
            filter.ohne_genres.push(g.clone());
        }
        Some(Ziel::Kuenstler(k)) if wunsch.ohne => {
            filter.nur_kuenstler.retain(|x| x != k);
            filter.ohne_kuenstler.push(k.clone());
        }
        Some(Ziel::Genre(g)) => {
            filter.ohne_genres.retain(|x| x != g);
            if wunsch.nur {
                filter.nur_genres.push(g.clone());
            }
        }
        Some(Ziel::Kuenstler(k)) => {
            filter.ohne_kuenstler.retain(|x| x != k);
            if wunsch.nur {
                filter.nur_kuenstler.push(k.clone());
            }
        }
        _ => {}
    }
    // Nur für diesen Vorschlag.
    let mut probe = filter.clone();
    probe.jahre = wunsch.jahre.or(probe.jahre);
    match ziel {
        Some(Ziel::Genre(g)) if !wunsch.ohne => probe.nur_genres = vec![g.clone()],
        Some(Ziel::Kuenstler(k)) if !wunsch.ohne => {
            probe.nur_kuenstler = vec![k.clone()];
        }
        _ => {}
    }

    let mut rein: Vec<Arc<Titel>> = Vec::new();
    let mut grund_fest = None;
    let mut herkunft = Herkunft::Nutzer;
    let mut ausdruecklich = false;
    let satz = match ziel {
        _ if wunsch.ohne => {
            rein = waehlen(index, wunsch, lage, regler, &probe, variante, 2, analysen);
            match ziel {
                Some(Ziel::Genre(x) | Ziel::Kuenstler(x)) => {
                    format!("Weniger {x} – ich nehme das raus.")
                }
                _ => "Verstanden, ich suche etwas anderes.".to_owned(),
            }
        }
        Some(Ziel::Titel(t)) => {
            ausdruecklich = true;
            rein.push(t.clone());
            grund_fest = Some("Gewünscht".to_owned());
            format!("„{}“ kommt als Nächstes.", t.titel)
        }
        Some(Ziel::Album(a)) => {
            ausdruecklich = true;
            herkunft = Herkunft::Album;
            rein = alle_von(index, &a.titel_ids, 30);
            grund_fest = Some(format!("Aus „{}“", a.titel));
            format!("Das Album „{}“, von vorn.", a.titel)
        }
        Some(Ziel::Playlist(p)) => {
            ausdruecklich = true;
            herkunft = Herkunft::Playlist;
            rein = alle_von(index, &p.titel_ids, 50);
            grund_fest = Some(format!("Aus „{}“", p.name));
            format!("Deine Playlist „{}“ kommt.", p.name)
        }
        Some(Ziel::Kuenstler(k)) => {
            rein = waehlen(index, wunsch, lage, regler, &probe, variante, 3, analysen);
            if wunsch.nur {
                format!("Ab jetzt nur noch {k}.")
            } else {
                format!("Mehr von {k} kommt gleich.")
            }
        }
        other => {
            rein = waehlen(index, wunsch, lage, regler, &probe, variante, 2, analysen);
            match (other, wunsch) {
                (Some(Ziel::Genre(g)), w) if w.nur => format!("Ab jetzt nur noch {g}."),
                (Some(Ziel::Genre(g)), _) => format!("Etwas {g}, passend zum Moment."),
                (_, w) if w.anlass.is_some() => w.anlass.map_or("", Anlass::satz).to_owned(),
                (_, w) if w.richtung == Some(Richtung::Schneller) => {
                    "Gleiche Stimmung, das Tempo zieht an.".to_owned()
                }
                (_, w) if w.richtung == Some(Richtung::Ruhiger) => {
                    "Wir nehmen Tempo raus und bleiben warm.".to_owned()
                }
                (_, w) if w.jahre.is_some() => {
                    let (von, bis) = w.jahre.unwrap_or_default();
                    if von == bis {
                        format!("Zurück ins Jahr {von}.")
                    } else {
                        format!("Zurück in die Jahre {von} bis {bis}.")
                    }
                }
                (_, w) if w.neues => "Etwas, das du selten gehört hast.".to_owned(),
                (_, w) if w.vertraut => "Vertrautes, das du oft hörst.".to_owned(),
                (_, w) if w.ueberraschen => "Lass dich überraschen.".to_owned(),
                _ => "Nah am laufenden Titel.".to_owned(),
            }
        }
    };
    let erklaerung = match (&wunsch.nicht_gefunden, &wunsch.stattdessen) {
        (Some(x), Some(Ziel::Kuenstler(k))) => {
            format!("„{x}“ finde ich nicht. Am nächsten kommt {k}.")
        }
        (Some(x), _) => format!("„{x}“ finde ich nicht – hier etwas, das gerade passt."),
        _ if rein.is_empty() => "Dafür finde ich gerade nichts.".to_owned(),
        _ => satz,
    };

    // Weichen muss, was der DJ selbst eingereiht hat und am schlechtesten passt.
    let mut raus = None;
    if !ausdruecklich && !rein.is_empty() {
        let sieb = Sieb::neu(index, &filter);
        let mut schlecht: Vec<(f64, u64)> = kommend
            .iter()
            .filter(|e| e.ersetzbar())
            .filter_map(|e| {
                let m = index.merkmal(&e.titel)?;
                let energie = analysen(&e.titel.id).map_or(f64::from(m.energie), |a| a.energie);
                let strafe = if sieb.passt(m, &e.titel) { 0.0 } else { 2.0 };
                Some(((energie - regler.energie).abs() + strafe, e.nummer))
            })
            .collect();
        schlecht.sort_by(|a, b| b.0.total_cmp(&a.0));
        if !schlecht.is_empty() {
            raus = Some(schlecht[variante % schlecht.len().min(3)].1);
        }
    }

    let mut vorher = lage.vorher.cloned();
    let rein = rein
        .into_iter()
        .map(|t| {
            let grund = grund_fest.clone().unwrap_or_else(|| {
                vorher
                    .as_ref()
                    .map_or_else(|| "Gewünscht".to_owned(), |v| begruendung(v, &t, analysen))
            });
            vorher = Some(t.clone());
            Neu { titel: t, grund }
        })
        .collect();
    Vorschlag {
        erklaerung,
        raus,
        rein,
        herkunft,
        regler,
        filter,
    }
}

#[allow(clippy::too_many_arguments)]
fn waehlen(
    index: &Index,
    wunsch: &Wunsch,
    lage: &Lage,
    regler: Regler,
    filter: &Filter,
    variante: usize,
    anzahl: usize,
    analysen: Analysen,
) -> Vec<Arc<Titel>> {
    let lage = Lage {
        regler,
        filter,
        startwert: lage.startwert.wrapping_add(variante as u64),
        ..*lage
    };
    let mut vorrat = index.besten(&lage, analysen, 40);
    // Tempo-Wünsche: was wirklich schneller bzw. ruhiger ist, nach vorn.
    if let (Some(r), Some(jetzt)) = (wunsch.richtung, lage.vorher) {
        let mass = |t: &Titel| {
            let a = analysen(&t.id);
            let energie = a
                .as_ref()
                .map(|a| a.energie)
                .or_else(|| index.merkmal(t).map(|m| f64::from(m.energie)))
                .unwrap_or(0.5);
            (a.map(|a| a.bpm).or(t.bpm).filter(|&b| b > 0.0), energie)
        };
        let (bpm, energie) = mass(jetzt);
        vorrat.sort_by_key(|t| {
            let (b, e) = mass(t);
            let mehr = match bpm.zip(b) {
                Some((x, y)) => y - x,
                None => e - energie,
            };
            match r {
                Richtung::Schneller => mehr <= 0.0,
                Richtung::Ruhiger => mehr >= 0.0,
            }
        });
    }
    let start = (variante % 4) * anzahl;
    if start < vorrat.len() && vorrat.len() - start >= anzahl {
        vorrat.drain(..start);
    }
    // Möglichst verschiedene Künstler.
    let mut wahl: Vec<Arc<Titel>> = Vec::new();
    for t in &vorrat {
        if wahl.len() < anzahl
            && !wahl
                .iter()
                .any(|w| hauptkuenstler(&w.kuenstler) == hauptkuenstler(&t.kuenstler))
        {
            wahl.push(t.clone());
        }
    }
    for t in &vorrat {
        if wahl.len() < anzahl && !wahl.iter().any(|w| w.id == t.id) {
            wahl.push(t.clone());
        }
    }
    wahl
}

#[cfg(test)]
mod tests;
