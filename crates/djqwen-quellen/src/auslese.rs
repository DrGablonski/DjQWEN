//! Was nicht in einen DJ-Bestand gehört: Hörbücher, Podcasts, und was der
//! Tonkern nicht abspielen kann.

use std::collections::HashSet;

use djqwen_modell::{Bibliothek, Kennung, Lieferung};

use crate::aehnlich::falten;

/// Was der Tonkern selbst dekodiert.
const ABSPIELBAR: [&str; 12] = [
    "mp3", "flac", "aac", "m4a", "m4b", "mp4", "alac", "ogg", "oga", "wav", "aif", "aiff",
];

/// Unbekannte (leere) Formate bekommen eine Chance beim Dekoder.
pub(crate) fn abspielbar(format: &str) -> bool {
    format.is_empty() || ABSPIELBAR.iter().any(|f| format.eq_ignore_ascii_case(f))
}

fn klingt_gesprochen(name: &str) -> bool {
    let n = falten(name).replace(' ', "");
    ["hoerbuch", "hoerbuech", "hoerspiel", "audiobook", "podcast"]
        .iter()
        .any(|w| n.contains(w))
}

fn sprechgenre(genres: &[String]) -> bool {
    genres
        .iter()
        .any(|g| klingt_gesprochen(g) || falten(g) == "speech")
}

pub(crate) fn bibliothek(id: String, name: String, anzahl: usize) -> Bibliothek {
    let vorschlag = !klingt_gesprochen(&name);
    Bibliothek {
        id,
        name,
        anzahl,
        vorschlag,
    }
}

/// Die zu ladenden Ids. Eine leere Auswahl lädt nichts; passt keine der
/// gewählten Ids mehr (Server neu aufgesetzt), gelten die Vorschläge.
pub(crate) fn gewaehlt(alle: &[(String, String)], auswahl: Option<&[String]>) -> Vec<String> {
    if let Some(a) = auswahl {
        let v: Vec<String> = alle
            .iter()
            .filter(|(id, _)| a.contains(id))
            .map(|(id, _)| id.clone())
            .collect();
        if !v.is_empty() || a.is_empty() {
            return v;
        }
    }
    alle.iter()
        .filter(|(_, name)| !klingt_gesprochen(name))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Entfernt Gesprochenes samt leeren Alben; Playlists zeigen nur auf Geladenes.
pub(crate) fn aussortieren(l: &mut Lieferung) {
    let gesprochen: HashSet<Kennung> = l
        .alben
        .iter()
        .filter(|a| sprechgenre(&a.genres))
        .flat_map(|a| a.titel_ids.iter().cloned())
        .collect();
    l.titel
        .retain(|t| !sprechgenre(&t.genres) && !gesprochen.contains(&t.id));
    let da: HashSet<&Kennung> = l.titel.iter().map(|t| &t.id).collect();
    l.alben.retain_mut(|a| {
        a.titel_ids.retain(|id| da.contains(id));
        !a.titel_ids.is_empty()
    });
    l.playlists.retain_mut(|p| {
        let vorher = p.titel_ids.len();
        p.titel_ids.retain(|id| da.contains(id));
        vorher == 0 || !p.titel_ids.is_empty()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namen_und_genres() {
        for n in ["Hörbücher", "Hoerspiele", "Audio Books", "Meine Podcasts"] {
            assert!(klingt_gesprochen(n), "{n}");
        }
        assert!(!klingt_gesprochen("Musik"));
        assert!(sprechgenre(&["Speech".into()]));
        assert!(sprechgenre(&["Kinder-Hörspiel".into()]));
        assert!(!sprechgenre(&["Spoken Word Jazz".into()]));
    }

    #[test]
    fn auswahl() {
        let alle = [
            ("1".to_owned(), "Musik".to_owned()),
            ("2".to_owned(), "Hörbücher".to_owned()),
        ];
        assert_eq!(gewaehlt(&alle, None), ["1"]);
        assert_eq!(gewaehlt(&alle, Some(&["2".into()])), ["2"]);
        assert_eq!(gewaehlt(&alle, Some(&["weg".into()])), ["1"]);
        assert!(gewaehlt(&alle, Some(&[])).is_empty());
    }
}
