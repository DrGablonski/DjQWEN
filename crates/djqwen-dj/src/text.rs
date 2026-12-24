//! Textvergleich (Umlaute, Tippfehler) und kontrollierter Zufall.

/// Kleinschreibung ohne Akzente und Satzzeichen, Wörter durch ein Leerzeichen getrennt.
pub fn falten(s: &str) -> String {
    let mut aus = String::with_capacity(s.len());
    let mut luecke = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        let ersatz = match c {
            'a'..='z' | '0'..='9' => None,
            'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' => Some("a"),
            'ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'ø' => Some("o"),
            'ü' | 'ú' | 'ù' | 'û' => Some("u"),
            'é' | 'è' | 'ê' | 'ë' => Some("e"),
            'í' | 'ì' | 'î' | 'ï' => Some("i"),
            'ñ' => Some("n"),
            'ç' => Some("c"),
            'ß' => Some("ss"),
            'æ' => Some("ae"),
            '\'' | '’' | '´' | '`' => continue,
            _ if c.is_alphanumeric() => None,
            _ => {
                luecke = true;
                continue;
            }
        };
        if luecke && !aus.is_empty() {
            aus.push(' ');
        }
        luecke = false;
        match ersatz {
            Some(e) => aus.push_str(e),
            None => aus.push(c),
        }
    }
    aus
}

/// Erlaubte Tippfehler je nach Wortlänge.
pub(crate) fn fehler_erlaubt(laenge: usize) -> usize {
    match laenge {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Editierabstand mit Buchstabendreher; `None`, sobald er `grenze` übersteigt.
pub(crate) fn abstand(a: &str, b: &str, grenze: usize) -> Option<usize> {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    const MAX: usize = 40;
    if a.len().abs_diff(b.len()) > grenze || a.len() >= MAX || b.len() >= MAX {
        return (a == b).then_some(0);
    }
    let mut vor = [0usize; MAX];
    let mut alt: [usize; MAX] = std::array::from_fn(|i| i);
    let mut neu = [0usize; MAX];
    for i in 1..=a.len() {
        neu[0] = i;
        let mut kleinstes = i;
        for j in 1..=b.len() {
            let kosten = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (alt[j] + 1).min(neu[j - 1] + 1).min(alt[j - 1] + kosten);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(vor[j - 2] + 1);
            }
            neu[j] = d;
            kleinstes = kleinstes.min(d);
        }
        if kleinstes > grenze {
            return None;
        }
        vor = alt;
        alt = neu;
    }
    (alt[b.len()] <= grenze).then_some(alt[b.len()])
}

/// Güte, mit der das Eingabewort `frage` zum Wort `wort` passt (0 = gar nicht).
pub(crate) fn wortguete(frage: &str, wort: &str) -> u8 {
    if frage == wort {
        return 100;
    }
    if wort.starts_with(frage) {
        return 80;
    }
    if frage.len() >= 3 && wort.contains(frage) {
        return 50;
    }
    let grenze = fehler_erlaubt(frage.len());
    if grenze > 0
        && let Some(d) = abstand(frage, wort, grenze)
    {
        return 70 - 15 * d as u8;
    }
    0
}

pub(crate) fn streuen(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub(crate) fn kennzahl(s: &str) -> u64 {
    // FNV-1a
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// Kleiner, wiederholbarer Zufallsgenerator (SplitMix64).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Zufall(pub u64);

impl Zufall {
    pub fn naechste(&mut self) -> u64 {
        let w = streuen(self.0);
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        w
    }

    pub fn unter(&mut self, n: usize) -> usize {
        (self.naechste() % n.max(1) as u64) as usize
    }
}

/// Titel ohne Zusätze wie „(Remastered 2011)“, „- Live“ oder „feat. …“.
pub(crate) fn songname(titel: &str) -> String {
    const ZUSATZ: [&str; 12] = [
        "remaster", "live", "feat", "ft ", "version", "edit", "mix", "mono", "stereo", "acoustic",
        "demo", "deluxe",
    ];
    let ist_zusatz = |s: &str| {
        let s = falten(s);
        ZUSATZ.iter().any(|z| {
            s.split(' ')
                .any(|w| w.starts_with(z.trim_end()) && (z.len() > 3 || w == z.trim_end()))
        })
    };
    let mut rest = String::new();
    let mut klammer = String::new();
    let mut tiefe = 0;
    for c in titel.chars() {
        match c {
            '(' | '[' => tiefe += 1,
            ')' | ']' if tiefe > 0 => {
                tiefe -= 1;
                if tiefe == 0 {
                    if !ist_zusatz(&klammer) {
                        rest.push(' ');
                        rest.push_str(&klammer);
                    }
                    klammer.clear();
                }
            }
            _ if tiefe > 0 => klammer.push(c),
            _ => rest.push(c),
        }
    }
    if let Some(i) = rest.find(" - ")
        && ist_zusatz(&rest[i + 3..])
    {
        rest.truncate(i);
    }
    let gefaltet = falten(&rest);
    let ohne_gast = [" feat ", " ft ", " featuring "]
        .iter()
        .filter_map(|m| gefaltet.find(m))
        .min()
        .map_or(gefaltet.as_str(), |i| &gefaltet[..i]);
    ohne_gast.to_owned()
}

/// Hauptkünstler ohne Gäste, gefaltet.
pub(crate) fn hauptkuenstler(name: &str) -> String {
    falten(djqwen_modell::hauptkuenstler(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falten_entfernt_akzente_und_zeichen() {
        assert_eq!(falten("  Motörhead: Ace’s!  "), "motorhead aces");
        assert_eq!(falten("AC/DC"), "ac dc");
        assert_eq!(falten("Straße & Café"), "strasse cafe");
    }

    #[test]
    fn tippfehler() {
        assert_eq!(abstand("metalica", "metallica", 2), Some(1));
        assert_eq!(abstand("nrivana", "nirvana", 1), Some(1));
        assert_eq!(abstand("abc", "xyz", 1), None);
    }

    #[test]
    fn fassungen_haben_denselben_songnamen() {
        for t in [
            "Paranoid (Remastered 2012)",
            "Paranoid - Live",
            "Paranoid [2009 Remaster]",
            "Paranoid feat. Jemand",
            "Paranoid (feat. X)",
        ] {
            assert_eq!(songname(t), "paranoid", "{t}");
        }
        assert_eq!(songname("Time (Is Running Out)"), "time is running out");
        assert_eq!(songname("Live and Let Die"), "live and let die");
    }
}
