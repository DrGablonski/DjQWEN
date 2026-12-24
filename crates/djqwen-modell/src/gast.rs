//! Gastkünstler („feat.“) gehören zum Hauptkünstler. Bands mit „&“, „and“, Komma oder „/“
//! werden nie zerlegt.

/// Der Name ohne Gäste; der volle Name, wenn keiner genannt ist.
pub fn hauptkuenstler(name: &str) -> &str {
    let klein = name.to_ascii_lowercase();
    let b = klein.as_bytes();
    // „with“ nur in Klammern: „Sleeping with Sirens“ ist eine Band.
    let ende = ["feat.", "feat ", "ft.", "ft ", "featuring ", "with "]
        .iter()
        .flat_map(|m| klein.match_indices(m))
        .filter(|&(i, m)| {
            let vorn = i.checked_sub(1).map(|j| b[j]);
            let klammer = matches!(vorn, Some(b'(' | b'['));
            let frei = vorn == Some(b' ') && m != "with ";
            // „10 ft. Ganja Plant“ ist ebenfalls eine Band.
            let mass = m.starts_with("ft") && klein[..i].trim().bytes().all(|c| c.is_ascii_digit());
            (klammer || frei) && !mass && !klein[i + m.len()..].trim().is_empty()
        })
        .map(|(i, _)| i)
        .min();
    let Some(ende) = ende else { return name };
    let vorn = name[..ende].trim_end_matches([' ', '(', '[', ',', ';', '-']);
    if vorn.is_empty() { name } else { vorn }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaeste_fallen_weg() {
        for (voll, haupt) in [
            ("Kelly Clarkson feat. John Legend", "Kelly Clarkson"),
            ("Korn feat. 12th Planet", "Korn"),
            ("Korn Feat Skrillex", "Korn"),
            ("A ft. B", "A"),
            ("A featuring B", "A"),
            ("A (feat. B)", "A"),
            ("A [with B]", "A"),
            ("A, feat. B", "A"),
            ("Mötley Crüe ft. Ärzte", "Mötley Crüe"),
        ] {
            assert_eq!(hauptkuenstler(voll), haupt, "{voll}");
        }
    }

    #[test]
    fn bands_bleiben_ganz() {
        for name in [
            "AC/DC",
            "Earth, Wind & Fire",
            "Simon and Garfunkel",
            "Sleeping with Sirens",
            "Little Feat",
            "10 ft. Ganja Plant",
            "Daft Punk",
            "Featuring X",
            "",
        ] {
            assert_eq!(hauptkuenstler(name), name);
        }
    }
}
