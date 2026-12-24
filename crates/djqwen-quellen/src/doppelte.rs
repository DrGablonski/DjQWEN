//! Gleichnamige Alben eines Künstlers aus demselben Jahr: Zweitfassungen werden eine
//! Kachel, Teile eines Albums wachsen zusammen, echte Fassungen bekommen einen Zusatz.

use std::collections::{HashMap, HashSet};

use djqwen_modell::{Album, Kennung, Titel, hauptkuenstler};

fn schlicht(s: &str) -> String {
    let klein = s.to_lowercase();
    let kurz: String = klein.chars().filter(|c| c.is_alphanumeric()).collect();
    if kurz.is_empty() { klein } else { kurz }
}

/// Höher ist besser.
fn guete(format: &str) -> u8 {
    match format {
        "flac" | "alac" | "wav" | "aif" | "aiff" => 2,
        "m4a" | "aac" | "ogg" | "opus" => 1,
        _ => 0,
    }
}

struct Fassung {
    /// Stelle in `alben`.
    album: usize,
    /// Stellen in `titel`.
    titel: Vec<usize>,
}

impl Fassung {
    fn format(&self, titel: &[Titel]) -> String {
        let mut zahl: HashMap<&str, usize> = HashMap::new();
        for &i in &self.titel {
            *zahl.entry(titel[i].format.as_str()).or_default() += 1;
        }
        zahl.into_iter()
            .max_by_key(|&(f, n)| (n, f))
            .map_or_else(String::new, |(f, _)| f.to_uppercase())
    }
}

/// Je Titel aus `neu` der gleiche aus `alt`, wenn beide dieselben Titel haben.
fn gleiche(titel: &[Titel], alt: &[usize], neu: &[usize]) -> Option<Vec<(usize, usize)>> {
    if alt.len() != neu.len() {
        return None;
    }
    let mut frei: Vec<usize> = alt.to_vec();
    neu.iter()
        .map(|&n| {
            let name = schlicht(&titel[n].titel);
            let i = frei.iter().position(|&a| {
                schlicht(&titel[a].titel) == name && (titel[a].dauer - titel[n].dauer).abs() <= 2.0
            })?;
            Some((n, frei.swap_remove(i)))
        })
        .collect()
}

/// Ergänzen sich beide? Alle Titel nummeriert, keine Nummer und kein Name doppelt.
fn teile(titel: &[Titel], a: &[usize], b: &[usize]) -> bool {
    let mut nummern = HashSet::new();
    let mut namen = HashSet::new();
    a.iter().chain(b).all(|&i| {
        let t = &titel[i];
        t.nummer.is_some_and(|n| {
            nummern.insert((t.scheibe.unwrap_or(1), n)) && namen.insert(schlicht(&t.titel))
        })
    })
}

/// `zwillinge`: ausgeblendete Kennung → sichtbare.
pub(crate) fn zusammenfassen(
    titel: &mut Vec<Titel>,
    alben: &mut Vec<Album>,
    zwillinge: &mut HashMap<Kennung, Kennung>,
) {
    let mut gruppen: HashMap<(String, String, Option<u16>), Vec<usize>> = HashMap::new();
    for (i, a) in alben.iter().enumerate() {
        if !a.titel.trim().is_empty() {
            let kuenstler = hauptkuenstler(&a.kuenstler).to_lowercase();
            gruppen
                .entry((schlicht(&a.titel), kuenstler, a.jahr))
                .or_default()
                .push(i);
        }
    }
    gruppen.retain(|_, g| g.len() > 1);
    if gruppen.is_empty() {
        return;
    }
    let stellen: HashMap<&str, usize> = titel
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_ref(), i))
        .collect();
    let gruppen: Vec<Vec<Fassung>> = gruppen
        .into_values()
        .map(|g| {
            g.into_iter()
                .map(|album| Fassung {
                    album,
                    titel: alben[album]
                        .titel_ids
                        .iter()
                        .filter_map(|id| stellen.get(id.as_ref()).copied())
                        .collect(),
                })
                .filter(|f| !f.titel.is_empty())
                .collect()
        })
        .collect();

    let mut weg_alben = HashSet::new();
    let mut weg_titel: HashMap<Kennung, Kennung> = HashMap::new();
    for mut gruppe in gruppen {
        // Die beste und vollständigste Fassung bleibt.
        gruppe.sort_by_key(|f| {
            let beste = f.titel.iter().map(|&i| guete(&titel[i].format)).min();
            (std::cmp::Reverse((beste, f.titel.len())), f.album)
        });
        let mut bleiben: Vec<Fassung> = Vec::new();
        'naechste: for f in gruppe {
            for b in &mut bleiben {
                if let Some(paare) = gleiche(titel, &b.titel, &f.titel) {
                    for (neu, alt) in paare {
                        titel[alt].favorit |= titel[neu].favorit;
                        weg_titel.insert(titel[neu].id.clone(), titel[alt].id.clone());
                    }
                } else if teile(titel, &b.titel, &f.titel) {
                    let id = alben[b.album].id.clone();
                    for &i in &f.titel {
                        titel[i].album_id = Some(id.clone());
                    }
                    b.titel.extend(&f.titel);
                    b.titel
                        .sort_by_key(|&i| (titel[i].scheibe.unwrap_or(1), titel[i].nummer));
                    alben[b.album].titel_ids =
                        b.titel.iter().map(|&i| titel[i].id.clone()).collect();
                    if alben[b.album].cover.is_none() {
                        alben[b.album].cover = alben[f.album].cover.clone();
                    }
                } else {
                    continue;
                }
                weg_alben.insert(f.album);
                continue 'naechste;
            }
            bleiben.push(f);
        }
        if bleiben.len() < 2 {
            continue;
        }
        let formate: Vec<String> = bleiben.iter().map(|f| f.format(titel)).collect();
        let formate_verschieden = formate.iter().any(|f| *f != formate[0]);
        let zahlen_verschieden = bleiben
            .iter()
            .any(|f| f.titel.len() != bleiben[0].titel.len());
        for (nr, f) in bleiben.iter().enumerate() {
            let mut zusatz = Vec::new();
            if formate_verschieden {
                zusatz.push(formate[nr].clone());
            }
            if zahlen_verschieden {
                zusatz.push(format!("{} Titel", f.titel.len()));
            }
            if zusatz.is_empty() && nr > 0 {
                zusatz.push(format!("{}. Fassung", nr + 1));
            }
            alben[f.album].zusatz = zusatz.join(", ");
        }
    }

    let mut nr = 0;
    alben.retain(|_| {
        nr += 1;
        !weg_alben.contains(&(nr - 1))
    });
    titel.retain(|t| !weg_titel.contains_key(&t.id));
    for ziel in zwillinge.values_mut() {
        if let Some(neu) = weg_titel.get(ziel) {
            *ziel = neu.clone();
        }
    }
    zwillinge.extend(weg_titel);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, name: &str, nr: u32, format: &str) -> Titel {
        Titel {
            id: id.into(),
            titel: name.into(),
            nummer: Some(nr),
            format: format.into(),
            dauer: 100.0,
            ..Titel::default()
        }
    }

    fn a(id: &str, kuenstler: &str, titel: &[&Titel]) -> Album {
        Album {
            id: id.into(),
            titel: "Alice In Chains".into(),
            kuenstler: kuenstler.into(),
            jahr: Some(1995),
            titel_ids: titel.iter().map(|t| t.id.clone()).collect(),
            ..Album::default()
        }
    }

    fn lauf(alben: Vec<(&str, Vec<Titel>)>) -> (Vec<Titel>, Vec<Album>, usize) {
        let mut titel = Vec::new();
        let mut liste = Vec::new();
        for (i, (wer, t)) in alben.into_iter().enumerate() {
            let id = format!("a{i}");
            liste.push(a(&id, wer, &t.iter().collect::<Vec<_>>()));
            titel.extend(t.into_iter().map(|t| Titel {
                album_id: Some(id.as_str().into()),
                ..t
            }));
        }
        let mut z = HashMap::new();
        zusammenfassen(&mut titel, &mut liste, &mut z);
        (titel, liste, z.len())
    }

    #[test]
    fn gleiche_titel_ergeben_eine_kachel() {
        let (titel, alben, zwillinge) = lauf(vec![
            (
                "Alice In Chains",
                vec![t("1", "Grind", 1, "mp3"), t("2", "Brush Away", 2, "mp3")],
            ),
            (
                "Alice in Chains",
                vec![t("3", "Grind", 1, "flac"), t("4", "Brush Away", 2, "flac")],
            ),
        ]);
        assert_eq!((titel.len(), alben.len(), zwillinge), (2, 1, 2));
        assert_eq!(titel[0].format, "flac");
        assert!(alben[0].zusatz.is_empty());
    }

    #[test]
    fn teile_wachsen_zusammen() {
        let (titel, alben, zwillinge) = lauf(vec![
            ("X", vec![t("2", "Zwei", 2, "mp3")]),
            (
                "X",
                vec![t("1", "Eins", 1, "mp3"), t("3", "Drei", 3, "mp3")],
            ),
        ]);
        assert_eq!((titel.len(), alben.len(), zwillinge), (3, 1, 0));
        let ids: Vec<&str> = alben[0].titel_ids.iter().map(|i| i.as_ref()).collect();
        assert_eq!(ids, ["1", "2", "3"]);
        assert!(
            titel
                .iter()
                .all(|t| t.album_id.as_ref() == Some(&alben[0].id))
        );
    }

    #[test]
    fn echte_fassungen_bekommen_einen_zusatz() {
        let (_, alben, _) = lauf(vec![
            ("X", vec![t("1", "Eins", 1, "mp3")]),
            (
                "X",
                vec![t("2", "Eins", 1, "flac"), t("3", "Bonus", 2, "flac")],
            ),
        ]);
        assert_eq!(alben.len(), 2);
        assert_eq!(alben[0].zusatz, "MP3, 1 Titel");
        assert_eq!(alben[1].zusatz, "FLAC, 2 Titel");
    }
}
