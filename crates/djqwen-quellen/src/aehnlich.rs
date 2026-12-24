//! Namen vergleichen: für die Suche nach Covern und Liedtexten im Netz.

/// Wörter, an denen Zusätze wie „(Deluxe Edition)“ erkannt werden.
const ZUSAETZE: [&str; 15] = [
    "deluxe",
    "remaster",
    "edition",
    "version",
    "expanded",
    "anniversary",
    "bonus",
    "feat",
    "ft.",
    "reissue",
    "explicit",
    "mono",
    "sacd",
    "издание",
    "vinyl rip",
];

fn ist_zusatz(s: &str) -> bool {
    ZUSAETZE.iter().any(|z| s.contains(z))
}

/// Entfernt Klammerzusätze und angehängte „ - Remastered 2011“.
pub(crate) fn ohne_zusaetze(name: &str) -> String {
    let klein = name.to_lowercase();
    let mut aus = String::new();
    let mut klammer = String::new();
    let mut tiefe = 0;
    for c in klein.chars() {
        match c {
            '(' | '[' | '{' => {
                tiefe += 1;
                klammer.push(c);
            }
            ')' | ']' | '}' if tiefe > 0 => {
                tiefe -= 1;
                klammer.push(c);
                if tiefe == 0 {
                    if !ist_zusatz(&klammer) {
                        aus.push_str(&klammer);
                    }
                    klammer.clear();
                }
            }
            _ if tiefe > 0 => klammer.push(c),
            _ => aus.push(c),
        }
    }
    aus.push_str(&klammer);
    while let Some((vorn, hinten)) = aus.rsplit_once(" - ") {
        if !ist_zusatz(hinten) {
            break;
        }
        aus = vorn.to_owned();
    }
    aus.trim().to_owned()
}

/// Nur Buchstaben und Ziffern, Wörter durch ein Leerzeichen getrennt.
pub(crate) fn normal(name: &str) -> String {
    let s = falten(&ohne_zusaetze(name));
    match s.strip_prefix("the ") {
        Some(rest) => rest.to_owned(),
        None => s,
    }
}

/// Wie [`normal`], behält aber alle Zusätze.
pub(crate) fn falten(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'å' => s.push('a'),
            'ä' => s.push_str("ae"),
            'ö' => s.push_str("oe"),
            'ü' => s.push_str("ue"),
            'ß' => s.push_str("ss"),
            'è' | 'é' | 'ê' | 'ë' => s.push('e'),
            'ì' | 'í' | 'î' | 'ï' => s.push('i'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' => s.push('o'),
            'ù' | 'ú' | 'û' => s.push('u'),
            'ç' => s.push('c'),
            'ñ' => s.push('n'),
            '&' | '+' => s.push_str(" and "),
            '\'' | '’' | '.' => {}
            c if c.is_alphanumeric() => s.push(c),
            _ => s.push(' '),
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn abstand(a: &[char], b: &[char]) -> usize {
    let mut zeile: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = zeile[0];
        zeile[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let neu = (diagonal + usize::from(x != y))
                .min(zeile[j] + 1)
                .min(zeile[j + 1] + 1);
            diagonal = zeile[j + 1];
            zeile[j + 1] = neu;
        }
    }
    zeile[b.len()]
}

/// Zahlwörter; die Stelle plus eins ist der Wert.
const ZAHLWOERTER: [&[&str]; 2] = [
    &[
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ],
    &[
        "eins", "zwei", "drei", "vier", "fuenf", "sechs", "sieben", "acht", "neun", "zehn", "elf",
        "zwoelf",
    ],
];

/// Römische Zahl bis 39.
fn roemisch(w: &str) -> Option<u32> {
    let rest = w.trim_start_matches('x');
    let zehner = w.len() - rest.len();
    let einer = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"]
        .iter()
        .position(|r| *r == rest)?;
    (!w.is_empty() && zehner <= 3).then_some((10 * zehner + einer) as u32)
}

/// Als Nummer gelesen: Ziffern, römisch, Zahlwort oder ein einzelner Buchstabe.
fn nummer(w: &str) -> Option<String> {
    if let Some(n) = roemisch(w) {
        return Some(n.to_string());
    }
    if let Some(i) = ZAHLWOERTER
        .iter()
        .find_map(|l| l.iter().position(|z| *z == w))
    {
        return Some((i + 1).to_string());
    }
    let ziffern = !w.is_empty() && w.chars().all(|c| c.is_ascii_digit());
    (ziffern || w.chars().count() == 1).then(|| w.to_owned())
}

/// Vereinheitlicht die Nummern am Ende und hinter „Vol.“/„Part“ und gibt sie zusätzlich
/// für sich zurück: Sie müssen genau stimmen.
fn nummern(s: &str) -> (String, Vec<String>) {
    let mut worte: Vec<String> = s
        .split(' ')
        .map(|w| match w {
            "volume" => "vol".into(),
            "part" | "pt" | "teil" => "part".into(),
            _ => w.to_owned(),
        })
        .collect();
    let mut genau = Vec::new();
    let mut am_ende = true;
    // Das erste Wort ist nie eine Nummer des Titels.
    for i in (1..worte.len()).rev() {
        let zaehlt = am_ende || matches!(worte[i - 1].as_str(), "vol" | "part");
        match nummer(&worte[i]).filter(|_| zaehlt) {
            Some(n) => {
                genau.push(n.clone());
                worte[i] = n;
            }
            None => am_ende = false,
        }
    }
    (worte.join(" "), genau)
}

/// Gleich bis auf kleine Schreibfehler; Zahlen müssen genau stimmen.
pub(crate) fn namen_passen(a: &str, b: &str) -> bool {
    let (a, b) = (normal(a), normal(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let ((a, na), (b, nb)) = (nummern(&a), nummern(&b));
    if na != nb {
        return false;
    }
    let ziffern = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    if ziffern(&a) != ziffern(&b) {
        return false;
    }
    let x: Vec<char> = a.chars().take(200).collect();
    let y: Vec<char> = b.chars().take(200).collect();
    abstand(&x, &y) * 100 <= x.len().max(y.len()) * 12
}

/// Wie [`namen_passen`], aber Gastmusiker hinter „feat.“, Komma oder „&“ zählen
/// nicht.
pub(crate) fn kuenstler_passen(a: &str, b: &str) -> bool {
    let haupt = |s: &str| {
        let s = s.to_lowercase();
        let ende = [" feat", " ft.", " featuring", ",", ";", " & ", " / "]
            .iter()
            .filter_map(|t| s.find(t))
            .min()
            .unwrap_or(s.len());
        s[..ende].to_owned()
    };
    namen_passen(a, b) || namen_passen(&haupt(a), &haupt(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zusaetze_und_schreibweisen() {
        assert!(namen_passen("Abbey Road (Remastered 2011)", "Abbey Road"));
        assert!(namen_passen("The Beatles", "beatles"));
        assert!(namen_passen("The Game (2012 SHM-SACD)", "The Game"));
        assert!(namen_passen(
            "If Not Now, When? {Japanese Edition}",
            "If Not Now, When?"
        ));
        assert!(namen_passen("Discovery [Deluxe Edition]", "Discovery"));
        assert!(namen_passen("Help! - Remastered 2009", "Help!"));
        assert!(namen_passen("Die Ärzte", "Die Aerzte"));
        assert!(!namen_passen(
            "Greatest Hits Vol. 1",
            "Greatest Hits Vol. 2"
        ));
        assert!(!namen_passen("Kid A", "Amnesiac"));
        for (a, b) in [
            ("Led Zeppelin II", "Led Zeppelin III"),
            ("Led Zeppelin", "Led Zeppelin II"),
            (
                "Another Brick in the Wall, Part I",
                "Another Brick in the Wall, Part II",
            ),
            ("Shine On (Part V) Reprise", "Shine On (Part I) Reprise"),
            ("Greatest Hits Volume One", "Greatest Hits Volume Two"),
            ("Unser Lieblingsalbum Teil A", "Unser Lieblingsalbum Teil B"),
            ("Symphonie Nummer 5", "Symphonie Nummer 6"),
        ] {
            assert!(!namen_passen(a, b), "{a} / {b}");
        }
        assert!(namen_passen(
            "Greatest Hits Vol. 1",
            "Greatest Hits Volume One"
        ));
        assert!(namen_passen("Chicago XVII", "Chicago 17"));
        assert!(namen_passen(
            "Another Brick, Pt. 2",
            "Another Brick, Part II"
        ));
        assert!(!namen_passen("", ""));
        assert!(kuenstler_passen("Daft Punk feat. Pharrell", "Daft Punk"));
        assert!(!kuenstler_passen("Queen", "Queens of the Stone Age"));
    }
}
