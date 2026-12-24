//! Was die Startseite zeigt: die Begrüßung, sechs Kacheln und die Albumreihen.
//! Eine Reihe ohne Inhalt fällt weg; erfunden wird nichts.

use std::collections::{HashMap, HashSet};

use djqwen_modell::Kennung;

use super::katalog::Katalog;

/// So viele Kacheln stehen unter der Begrüßung.
pub const KACHELN: usize = 6;
/// So viele Alben zeigt eine Reihe höchstens.
pub const JE_REIHE: usize = 12;
const TAG: i64 = 86_400;
/// Ab so vielen Tagen ohne Wiedergabe gilt ein Album als lange nicht gehört.
const LANGE: i64 = 30;

/// Gruß zur Stunde (0..23).
pub fn gruss(stunde: u32) -> &'static str {
    match stunde {
        5..=10 => "Guten Morgen",
        11..=17 => "Guten Tag",
        _ => "Guten Abend",
    }
}

/// Alben als Stellen in `bestand.alben`; keines steht zweimal auf der Seite.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Startseite {
    pub kacheln: Vec<u32>,
    /// Die große Reihe: neu Dazugekommenes, sonst die Alben mit den jüngsten Jahreszahlen.
    pub gross: Vec<u32>,
    pub gross_name: &'static str,
    pub lange: Vec<u32>,
    pub favoriten: Vec<u32>,
    /// Täglich wechselnde Auswahl aus dem Rest.
    pub entdecken: Vec<u32>,
    pub entdecken_name: &'static str,
}

/// `gehoert`: Titel samt Zeitpunkt, neuestes zuerst. `neu`: neu dazugekommene Alben,
/// neuestes zuerst. `tag` würfelt die Auswahl für heute.
pub fn zusammenstellen(
    k: &Katalog,
    gehoert: &[(Kennung, i64)],
    neu: &[Kennung],
    jetzt: i64,
    tag: u64,
) -> Startseite {
    let album_von = |id: &Kennung| {
        k.titel(id)
            .and_then(|t| t.album_id.as_deref())
            .and_then(|a| k.album_stelle(a))
    };
    // Je Album die letzte Wiedergabe, in der Reihenfolge des Verlaufs.
    let mut reihenfolge = Vec::new();
    let mut zuletzt: HashMap<u32, i64> = HashMap::new();
    for (id, wann) in gehoert {
        if let Some(a) = album_von(id) {
            zuletzt.entry(a).or_insert_with(|| {
                reihenfolge.push(a);
                *wann
            });
        }
    }

    // Alle Alben in der Würfelfolge des Tages.
    let mut gewuerfelt = k.alben_sortiert.clone();
    let mut wurf = tag.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    for i in (1..gewuerfelt.len()).rev() {
        // xorshift: genügt, um über den Tag dieselben Alben vorzuschlagen.
        wurf ^= wurf << 13;
        wurf ^= wurf >> 7;
        wurf ^= wurf << 17;
        gewuerfelt.swap(i, (wurf % (i as u64 + 1)) as usize);
    }

    let mut drin = HashSet::new();
    let mut nimm = |kandidaten: &mut dyn Iterator<Item = u32>, zahl: usize| -> Vec<u32> {
        let mut aus = Vec::new();
        while aus.len() < zahl {
            let Some(a) = kandidaten.next() else { break };
            if drin.insert(a) {
                aus.push(a);
            }
        }
        aus
    };

    let mut kacheln = nimm(&mut reihenfolge.iter().copied(), KACHELN);
    let neue = nimm(&mut neu.iter().filter_map(|a| k.album_stelle(a)), JE_REIHE);
    // Eine kleine Sammlung ohne Verlauf zeigt sich besser in der großen Reihe als in
    // Kacheln, hinter denen nichts mehr kommt.
    let klein = k.bestand.alben.len() <= JE_REIHE && kacheln.is_empty() && neue.is_empty();
    let fehlen = if klein { 0 } else { KACHELN - kacheln.len() };
    kacheln.extend(nimm(&mut gewuerfelt.iter().copied(), fehlen));
    let mut alt: Vec<u32> = reihenfolge
        .iter()
        .copied()
        .filter(|a| jetzt - zuletzt[a] > LANGE * TAG)
        .collect();
    alt.reverse();
    let lange = nimm(&mut alt.into_iter(), JE_REIHE);

    let favoriten = nimm(
        &mut k.alben_sortiert.iter().copied().filter(|&a| {
            k.album_an(a)
                .titel_ids
                .iter()
                .any(|t| k.titel(t).is_some_and(|t| t.favorit))
        }),
        JE_REIHE,
    );
    // Ohne Neues zeigt die große Reihe, was übrig und am jüngsten ist.
    let (gross, gross_name) = if neue.is_empty() {
        let mut juengste = k.alben_sortiert.clone();
        juengste.sort_by_key(|&a| std::cmp::Reverse(k.album_an(a).jahr));
        (
            nimm(&mut juengste.into_iter(), JE_REIHE),
            "Deine neuesten Alben",
        )
    } else {
        (neue, "Neu in deiner Sammlung")
    };
    let entdecken = nimm(&mut gewuerfelt.iter().copied(), JE_REIHE);

    Startseite {
        kacheln,
        gross,
        gross_name,
        lange,
        favoriten,
        entdecken,
        entdecken_name: if reihenfolge.is_empty() {
            "Entdecken"
        } else {
            "Mal wieder hören"
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logik::beispiel;

    #[test]
    fn ohne_verlauf_ist_die_seite_gefuellt_und_nichts_doppelt() {
        let k = super::super::katalog::tests::gross(600);
        let s = zusammenstellen(&k, &[], &[], 0, 7);
        assert_eq!(s.kacheln.len(), KACHELN);
        assert_eq!(s, zusammenstellen(&k, &[], &[], 0, 7));
        assert_ne!(s.entdecken, zusammenstellen(&k, &[], &[], 0, 8).entdecken);
        assert!(s.lange.is_empty());
        assert!(!s.gross.is_empty() && !s.entdecken.is_empty());
        assert_eq!(s.entdecken_name, "Entdecken");
        let jahr = |a: u32| k.album_an(a).jahr;
        assert!(s.gross.windows(2).all(|p| jahr(p[0]) >= jahr(p[1])));
        let alle: Vec<u32> = [&s.kacheln, &s.gross, &s.favoriten, &s.entdecken]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        assert_eq!(alle.iter().collect::<HashSet<_>>().len(), alle.len());
    }

    #[test]
    fn gehoertes_steht_vorn_und_altes_kommt_in_die_reihe() {
        let k = beispiel::katalog();
        let jetzt = 100 * TAG;
        let gehoert = [
            (beispiel::titel_id(10), jetzt - TAG),
            (beispiel::titel_id(0), jetzt - 40 * TAG),
        ];
        let s = zusammenstellen(&k, &gehoert, &[], jetzt, 1);
        let album = |n| {
            let t = k.titel(&beispiel::titel_id(n)).unwrap();
            k.album_stelle(t.album_id.as_deref().unwrap()).unwrap()
        };
        assert_eq!(s.kacheln[..2], [album(10), album(0)]);
        // Was schon oben steht, kommt nicht noch einmal.
        assert!(s.lange.is_empty());
        // Ältestes, das nicht mehr in die Kacheln passt, kommt in die Reihe.
        let viel: Vec<(Kennung, i64)> = k
            .bestand
            .alben
            .iter()
            .take(KACHELN + 2)
            .enumerate()
            .map(|(i, a)| (a.titel_ids[0].clone(), jetzt - (40 + i as i64) * TAG))
            .collect();
        let s = zusammenstellen(&k, &viel, &[], jetzt, 1);
        let stelle = |i: usize| k.album_stelle(&k.bestand.alben[i].id).unwrap();
        assert_eq!(s.lange, vec![stelle(KACHELN + 1), stelle(KACHELN)]);
        assert_eq!(s.entdecken_name, "Mal wieder hören");
    }

    #[test]
    fn kleine_sammlung_zeigt_grosse_cover() {
        let k = beispiel::katalog();
        let s = zusammenstellen(&k, &[], &[], 0, 1);
        assert!(s.kacheln.is_empty());
        assert_eq!(s.gross.len() + s.favoriten.len(), k.bestand.alben.len());
    }

    #[test]
    fn leerer_bestand_bleibt_leer() {
        let s = zusammenstellen(&Katalog::default(), &[], &[], 0, 1);
        assert!(s.kacheln.is_empty() && s.gross.is_empty() && s.entdecken.is_empty());
    }
}
