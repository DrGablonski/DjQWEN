//! Prüfwerkzeug für echte Musik.
//!
//! `pruefen analyse <ordner> [ziel]` untersucht alle Titel parallel und gibt eine Tabelle aus;
//! mit `ziel` landen Schlagzeiten je Titel als Textdatei dort.
//!
//! `pruefen mischen <ordner> [alt:neu ...]` mischt Paare (Nummern aus der Tabelle, ohne Angabe
//! eine Auswahl) wirklich durch den Spieler und misst am ausgegebenen Signal Pegellöcher,
//! Spitzen und Sprünge. Für den Versatz der Schläge läuft jedes Deck noch einmal allein, mit
//! Klicks statt Musik: auf den Schlagzeiten der Analyse (misst den Mischer) und, wenn in
//! `PRUEFEN_SCHLAEGE` je Titel eine Datei mit Zeiten eines fremden Verfahrens liegt, auf
//! diesen (misst Analyse und Mischer zusammen).

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use djqwen_modell::{Analyse, Tonstrom};
use djqwen_ton::analysieren;

fn titel(ordner: &Path) -> Vec<PathBuf> {
    let mut liste: Vec<PathBuf> = fs::read_dir(ordner)
        .expect("Ordner lesen")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    liste.sort();
    liste
}

fn oeffnen(pfad: &Path) -> (Box<dyn Tonstrom>, String) {
    let format = pfad
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    (Box::new(File::open(pfad).expect("Datei öffnen")), format)
}

fn name(pfad: &Path) -> String {
    pfad.file_stem()
        .map(|n| n.to_string_lossy().chars().take(38).collect())
        .unwrap_or_default()
}

fn untersuchen(pfad: &Path) -> Analyse {
    let (strom, format) = oeffnen(pfad);
    analysieren(strom, &format, &|_| true).expect("Analyse")
}

fn alle_untersuchen(liste: &[PathBuf]) -> Vec<(Analyse, f64)> {
    let naechster = AtomicUsize::new(0);
    let fertig: Vec<Mutex<Option<(Analyse, f64)>>> =
        liste.iter().map(|_| Mutex::new(None)).collect();
    let faeden = std::thread::available_parallelism().map_or(4, |n| n.get().min(6));
    std::thread::scope(|s| {
        for _ in 0..faeden {
            s.spawn(|| {
                loop {
                    let i = naechster.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = liste.get(i) else { break };
                    let ab = Instant::now();
                    let a = untersuchen(p);
                    *fertig[i].lock().unwrap() = Some((a, ab.elapsed().as_secs_f64()));
                }
            });
        }
    });
    fertig
        .into_iter()
        .map(|m| m.into_inner().unwrap().expect("fehlt"))
        .collect()
}

fn tabelle(liste: &[PathBuf], ergebnisse: &[(Analyse, f64)]) {
    println!(
        "{:38} {:>6} {:>4} {:>6} {:>4} {:>4} {:>6} {:>5} {:>6} {:>5} {:>4}",
        "Titel", "BPM", "Sich", "Eins", "Ton", "Ener", "LUFS", "Ein", "Aus", "Dauer", "s"
    );
    for (p, (a, zeit)) in liste.iter().zip(ergebnisse) {
        println!(
            "{:38} {:6.1} {:4.2} {:6.2} {:>4} {:4.2} {:6.1} {:5.1} {:6.1} {:5.0} {:4.1}",
            name(p),
            a.bpm,
            a.sicherheit,
            a.erster_schlag,
            a.tonart.map_or("-".into(), |t| t.camelot()),
            a.energie,
            a.lufs,
            a.einstieg,
            a.ausstieg,
            a.dauer,
            zeit
        );
    }
}

fn main() {
    let argumente: Vec<String> = std::env::args().skip(1).collect();
    match argumente.first().map(String::as_str) {
        Some("analyse") => {
            let liste = titel(Path::new(&argumente[1]));
            let ergebnisse = alle_untersuchen(&liste);
            tabelle(&liste, &ergebnisse);
            if let Some(ziel) = argumente.get(2) {
                fs::create_dir_all(ziel).expect("Zielordner");
                for (p, (a, _)) in liste.iter().zip(&ergebnisse) {
                    schreiben(Path::new(ziel), p, a);
                }
            }
        }
        Some("mischen") => messen::mischen(&titel(Path::new(&argumente[1])), &argumente[2..]),
        _ => eprintln!("pruefen analyse <ordner> [ziel] | pruefen mischen <ordner> [alt:neu ...]"),
    }
}

mod messen {
    //! Mischungen offline rechnen und messen.

    use std::io::Cursor;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use djqwen_ton::{Ladung, Mischart, Mischplan, Spieler};
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    use super::*;

    const HZ: f64 = 48_000.0;

    struct Titel {
        /// Verschachteltes Stereo.
        pcm: Vec<i16>,
        rate: u32,
        a: Arc<Analyse>,
        /// Schlagzeiten eines fremden Verfahrens, falls vorhanden.
        fremd: Vec<f64>,
    }

    fn dekodieren(pfad: &Path) -> (Vec<i16>, u32) {
        let mss = MediaSourceStream::new(
            Box::new(File::open(pfad).expect("Datei öffnen")),
            Default::default(),
        );
        let mut hinweis = Hint::new();
        if let Some(e) = pfad.extension() {
            hinweis.with_extension(&e.to_string_lossy());
        }
        let mut leser = symphonia::default::get_probe()
            .probe(
                &hinweis,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .expect("Format");
        let spur = leser.default_track(TrackType::Audio).expect("Tonspur");
        let Some(CodecParameters::Audio(angaben)) = &spur.codec_params else {
            panic!("keine Tonspur");
        };
        let mut dekoder = symphonia::default::get_codecs()
            .make_audio_decoder(angaben, &AudioDecoderOptions::default())
            .expect("Dekoder");
        let (id, rate) = (spur.id, angaben.sample_rate.expect("Rate"));
        let (mut pcm, mut roh) = (Vec::new(), Vec::<f32>::new());
        while let Ok(Some(paket)) = leser.next_packet() {
            if paket.track_id != id {
                continue;
            }
            let Ok(puffer) = dekoder.decode(&paket) else {
                continue;
            };
            let k = puffer.spec().channels().count().max(1);
            roh.clear();
            puffer.copy_to_vec_interleaved::<f32>(&mut roh);
            for r in roh.chunks_exact(k) {
                for x in [r[0], r[1.min(k - 1)]] {
                    pcm.push((x.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
        }
        (pcm, rate)
    }

    fn wav(pcm: &[i16], rate: u32) -> Vec<u8> {
        let daten = (pcm.len() * 2) as u32;
        let mut w = Vec::with_capacity(44 + daten as usize);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + daten).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * 4).to_le_bytes());
        w.extend_from_slice(&4u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&daten.to_le_bytes());
        w.extend(pcm.iter().flat_map(|x| x.to_le_bytes()));
        w
    }

    /// Stille um `zeit` und dort ein kurzer Knack: daran wird die Ausgabe ausgerichtet.
    fn marke(pcm: &mut [i16], rate: u32, zeit: f64) {
        let stelle = |t: f64| ((t * f64::from(rate)) as usize * 2).min(pcm.len());
        let (von, mitte, bis) = (stelle(zeit - 0.4), stelle(zeit), stelle(zeit + 0.4));
        pcm[von..bis].fill(0);
        pcm[mitte..mitte + 16].fill(29_000);
    }

    fn ladung(kennung: &str, pcm: &[i16], rate: u32, a: &Arc<Analyse>, ab: f64) -> Ladung {
        Ladung {
            kennung: kennung.into(),
            strom: Box::new(Cursor::new(wav(pcm, rate))),
            format: "wav".into(),
            dauer: a.dauer,
            analyse: Some(a.clone()),
            lufs: Some(a.lufs),
            ab,
        }
    }

    /// Spielt die Mischung stumm durch und gibt den linken Kanal und die höchste Spitze zurück.
    fn rendern(alt: &Titel, neu: &Titel, p: Mischplan, x: &[i16], y: &[i16]) -> (Vec<f32>, f32) {
        let ton = Arc::new(Mutex::new((Vec::<f32>::new(), 0.0f32)));
        let ziel = ton.clone();
        let (spieler, _) = Spieler::mit_abgriff(
            6.0,
            Box::new(move |block, _| {
                let mut m = ziel.lock().unwrap();
                m.1 = block.iter().fold(m.1, |s, v| s.max(v.abs()));
                m.0.extend(block.iter().step_by(2));
            }),
        );
        spieler.spielen(ladung("alt", x, alt.rate, &alt.a, (p.ab - 4.0).max(0.0)));
        spieler.vorbereiten(ladung("neu", y, neu.rate, &neu.a, p.einstieg));
        spieler.mischen(p);
        let beginn = Instant::now();
        let mut fertig_bei = None;
        loop {
            std::thread::sleep(Duration::from_millis(3));
            let s = spieler.stand();
            let laenge = ton.lock().unwrap().0.len();
            if fertig_bei.is_none() && s.aktuell.as_deref() == Some("neu") && s.mischung.is_none() {
                fertig_bei = Some(laenge);
            }
            if fertig_bei.is_some_and(|f| laenge > f + 4 * HZ as usize) {
                break;
            }
            assert!(beginn.elapsed() < Duration::from_secs(120), "hängt: {s:?}");
        }
        drop(spieler);
        let m = ton.lock().unwrap();
        (m.0.clone(), m.1)
    }

    /// Stelle des Knacks in der Ausgabe.
    fn marke_finden(x: &[f32]) -> Option<usize> {
        let still = |a: usize, b: usize| {
            x.get(a..b)
                .is_some_and(|t| t.iter().all(|v| v.abs() < 2e-3))
        };
        (14_400..x.len())
            .find(|&i| x[i].abs() > 0.2 && still(i - 14_400, i - 96) && still(i + 960, i + 14_400))
    }

    /// Stille mit einem leisen Klick an jeder Zeit; so klingt nur der Fahrplan des Decks.
    fn klickspur(laenge: usize, rate: u32, zeiten: &[f64]) -> Vec<i16> {
        let mut pcm = vec![0i16; laenge];
        let lang = rate as usize / 500;
        for &t in zeiten.iter().filter(|&&t| t >= 0.0) {
            let ab = (t * f64::from(rate)).round() as usize;
            for k in 0..lang {
                let v =
                    1_600.0 * (1.0 - k as f64 / lang as f64) * if k % 6 < 3 { 1.0 } else { -1.0 };
                if let Some(z) = pcm.get_mut((ab + k) * 2..(ab + k) * 2 + 2) {
                    z.fill(v as i16);
                }
            }
        }
        pcm
    }

    /// Einsätze der Klicks zwischen `von` und `bis`.
    fn klicks(x: &[f32], von: usize, bis: usize) -> Vec<usize> {
        let mut aus = Vec::new();
        let mut i = von;
        while i < bis.min(x.len()) {
            if x[i].abs() > 0.002 {
                let gipfel = x[i..(i + 480).min(x.len())]
                    .iter()
                    .fold(0.0f32, |m, v| m.max(v.abs()));
                let einsatz = i + x[i..]
                    .iter()
                    .position(|v| v.abs() >= 0.5 * gipfel)
                    .unwrap_or(0);
                aus.push(einsatz);
                i += 4_800;
            } else {
                i += 1;
            }
        }
        aus
    }

    /// Versatz (ms) jedes Schlags des selteneren Decks zum nächsten des anderen.
    fn versatz(alt: &[usize], neu: &[usize]) -> Vec<f64> {
        let (wenig, viel) = if alt.len() < neu.len() {
            (alt, neu)
        } else {
            (neu, alt)
        };
        wenig
            .iter()
            .filter_map(|&k| viel.iter().map(|&j| j.abs_diff(k)).min())
            .map(|d| d as f64 / HZ * 1000.0)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
    }

    /// Linker Kanal eines Titels mit der Lautheitsangleichung des Spielers.
    fn vorlage(t: &Titel, von: f64, dauer: f64) -> Vec<f32> {
        let gain = 10f64.powf((-14.0 - t.a.lufs).clamp(-24.0, 8.0) / 20.0) as f32;
        let stelle = |s: f64| ((s.max(0.0) * f64::from(t.rate)) as usize * 2).min(t.pcm.len());
        t.pcm[stelle(von)..stelle(von + dauer)]
            .iter()
            .step_by(2)
            .map(|&v| f32::from(v) / 32768.0 * gain)
            .collect()
    }

    fn sprung(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    struct Ergebnis {
        /// Versatz je Schlag in ms, auf den eigenen und auf fremden Schlagzeiten.
        eigen: Vec<f64>,
        fremd: Vec<f64>,
        loch: f64,
        spitze: f32,
        sprung: f32,
    }

    fn messen(alt: &Titel, neu: &Titel, p: Mischplan) -> Option<Ergebnis> {
        let m = p.ab - 1.5;
        let mut x = alt.pcm.clone();
        marke(&mut x, alt.rate, m);
        let (mix, spitze) = rendern(alt, neu, p, &x, &neu.pcm);
        let anfang = |v: &[f32]| marke_finden(v).map(|i| i + (1.5 * HZ) as usize);
        let im = anfang(&mix)?;
        let laenge = (p.dauer * HZ) as usize;

        let spuren = |a: &[f64], b: &[f64]| -> Option<Vec<f64>> {
            let mut x = klickspur(alt.pcm.len(), alt.rate, a);
            marke(&mut x, alt.rate, m);
            let mut still = vec![0i16; alt.pcm.len()];
            marke(&mut still, alt.rate, m);
            let y = klickspur(neu.pcm.len(), neu.rate, b);
            let leer = vec![0i16; neu.pcm.len()];
            let (nur_alt, _) = rendern(alt, neu, p, &x, &leer);
            let (nur_neu, _) = rendern(alt, neu, p, &still, &y);
            let (ia, inn) = (anfang(&nur_alt)?, anfang(&nur_neu)?);
            // Die ersten und letzten 8 % sind kaum zu hören.
            let (von, bis) = (laenge * 8 / 100, laenge * 92 / 100);
            let ka: Vec<usize> = klicks(&nur_alt, ia, ia + laenge)
                .iter()
                .map(|k| k - ia)
                .collect();
            let kn: Vec<usize> = klicks(&nur_neu, inn, inn + laenge)
                .iter()
                .map(|k| k - inn)
                .collect();
            let mitte = |k: Vec<usize>| -> Vec<usize> {
                k.into_iter().filter(|k| (von..bis).contains(k)).collect()
            };
            Some(versatz(&mitte(ka), &mitte(kn)))
        };
        let zeiten = |a: &Analyse| a.schlaege.iter().map(|&t| f64::from(t)).collect::<Vec<_>>();
        let (mut eigen, mut fremd) = (Vec::new(), Vec::new());
        if p.art == Mischart::Taktgenau {
            eigen = spuren(&zeiten(&alt.a), &zeiten(&neu.a))?;
            if !alt.fremd.is_empty() && !neu.fremd.is_empty() {
                fremd = spuren(&alt.fremd, &neu.fremd)?;
            }
        }

        // Pegel: nie mehr als so viel unter dem leiseren der beiden Titel an dieser Stelle.
        let block = (0.4 * HZ) as usize;
        let mut loch = 0.0f64;
        let mut t = 0.0;
        while t + 0.4 <= p.dauer {
            let i = im + (t * HZ) as usize;
            if i + block > mix.len() {
                break;
            }
            // Ungefähre Stelle in den Titeln.
            let q = p.tempo_alt.1;
            let weg = t + (q - 1.0) * t * t / (2.0 * p.dauer);
            let weg_neu = t * p.tempo_neu.0 + (1.0 - p.tempo_neu.0) * t * t / (2.0 * p.dauer);
            // Die Stelle ist nur ungefähr bekannt: kurze Pausen im Titel nicht als Loch zählen.
            let dort = |t: &Titel, stelle: f64| {
                [-0.15, 0.0, 0.15]
                    .map(|d| rms(&vorlage(t, stelle + d, 0.4)))
                    .into_iter()
                    .fold(f64::MAX, f64::min)
            };
            let leise = dort(alt, p.ab + weg).min(dort(neu, p.einstieg + weg_neu));
            let hier = rms(&mix[i..i + block]);
            if leise > 0.01 {
                loch = loch.max(20.0 * (leise / hier.max(1e-6)).log10());
            }
            t += 0.1;
        }
        let ende = (im + laenge + 24_000).min(mix.len());
        let vorher = sprung(&vorlage(alt, p.ab - 0.5, p.dauer * 1.2 + 1.0)).max(sprung(&vorlage(
            neu,
            p.einstieg,
            p.dauer * 1.2 + 1.0,
        )));
        Some(Ergebnis {
            eigen,
            fremd,
            loch,
            spitze,
            sprung: sprung(&mix[im - 4_800..ende]) / vorher.max(1e-3),
        })
    }

    /// (alt, neu, sofort ab dieser Stelle)
    type Paar = (usize, usize, Option<f64>);

    fn planen(a: &Analyse, b: &Analyse, sofort: Option<f64>) -> Mischplan {
        Mischplan::berechnen(
            Some(a),
            Some(b),
            sofort.unwrap_or(0.0),
            a.dauer,
            10.0,
            sofort.is_some(),
        )
    }

    /// Zu jedem Titel ein taktgenau mischbarer Partner, dazu Paare ohne Rücksicht darauf.
    fn auswahl(a: &[Analyse]) -> Vec<Paar> {
        let n = a.len();
        let mut paare = Vec::new();
        for i in 0..n {
            let sofort = (i % 4 == 3).then_some(a[i].dauer * 0.4);
            let partner = (0..n)
                .map(|k| (i + 7 + k) % n)
                .find(|&j| j != i && planen(&a[i], &a[j], sofort).art == Mischart::Taktgenau);
            if let Some(j) = partner {
                paare.push((i, j, sofort));
            }
            if i % 3 == 0 {
                paare.push((i, (i + 1) % n, None));
            }
        }
        paare
    }

    /// Aus `PRUEFEN_SCHLAEGE/<erste zwei Zeichen des Namens>.txt`, eine Zeit je Zeile.
    fn fremde_schlaege(pfad: &Path) -> Vec<f64> {
        std::env::var("PRUEFEN_SCHLAEGE")
            .ok()
            .and_then(|o| {
                let kurz: String = name(pfad).chars().take(2).collect();
                fs::read_to_string(Path::new(&o).join(format!("{kurz}.txt"))).ok()
            })
            .map_or_else(Vec::new, |t| {
                t.lines().filter_map(|z| z.trim().parse().ok()).collect()
            })
    }

    pub fn mischen(liste: &[PathBuf], wahl: &[String]) {
        let analysen: Vec<Analyse> = alle_untersuchen(liste).into_iter().map(|e| e.0).collect();
        let paare: Vec<Paar> = if wahl.is_empty() {
            auswahl(&analysen)
        } else {
            wahl.iter()
                .filter_map(|w| {
                    let (a, b) = w.split_once(':')?;
                    Some((
                        a.parse::<usize>().ok()? - 1,
                        b.parse::<usize>().ok()? - 1,
                        None,
                    ))
                })
                .collect()
        };
        println!(
            "{:>5} {:>7} {:>6} {:>6} {:>5} {:>5} {:>13} {:>13} {:>5} {:>6} {:>6}",
            "Paar",
            "Art",
            "ab",
            "Dauer",
            "bpmA",
            "bpmN",
            "eigen Med/Max",
            "fremd Med/Max",
            "Loch",
            "Spitze",
            "Sprung"
        );
        let naechster = AtomicUsize::new(0);
        let zeilen: Vec<Mutex<String>> = paare.iter().map(|_| Mutex::default()).collect();
        let alle: Mutex<(Vec<f64>, Vec<f64>)> = Mutex::default();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    loop {
                        let z = naechster.fetch_add(1, Ordering::Relaxed);
                        let Some(&(i, j, sofort)) = paare.get(z) else {
                            break;
                        };
                        let laden = |k: usize| {
                            let (pcm, rate) = dekodieren(&liste[k]);
                            Titel {
                                pcm,
                                rate,
                                a: Arc::new(analysen[k].clone()),
                                fremd: fremde_schlaege(&liste[k]),
                            }
                        };
                        let (alt, neu) = (laden(i), laden(j));
                        let p = planen(&alt.a, &neu.a, sofort);
                        let kopf = format!(
                            "{:>2}:{:<2} {:>6}{} {:6.1} {:6.2} {:5.1} {:5.1}",
                            i + 1,
                            j + 1,
                            match p.art {
                                Mischart::Taktgenau => "Takt",
                                Mischart::Weich => "Weich",
                                Mischart::Schnitt => "Schnitt",
                            },
                            if sofort.is_some() { "*" } else { " " },
                            p.ab,
                            p.dauer,
                            alt.a.bpm,
                            neu.a.bpm,
                        );
                        if p.ab < 2.0 {
                            *zeilen[z].lock().unwrap() = format!("{kopf} (zu früh zum Messen)");
                            continue;
                        }
                        let zeile = match messen(&alt, &neu, p) {
                            Some(mut e) => {
                                let zahlen = |v: &mut Vec<f64>| {
                                    v.sort_by(f64::total_cmp);
                                    match v.last() {
                                        Some(max) => {
                                            format!("{:5.1} / {max:5.1}", v[v.len() / 2])
                                        }
                                        None => format!("{:>13}", "-"),
                                    }
                                };
                                let (eigen, fremd) = (zahlen(&mut e.eigen), zahlen(&mut e.fremd));
                                let mut alle = alle.lock().unwrap();
                                alle.0.extend(&e.eigen);
                                alle.1.extend(&e.fremd);
                                format!(
                                    "{kopf} {eigen} {fremd} {:5.1} {:6.3} {:6.2}",
                                    e.loch, e.spitze, e.sprung
                                )
                            }
                            None => format!("{kopf} Marke nicht gefunden"),
                        };
                        *zeilen[z].lock().unwrap() = zeile;
                    }
                });
            }
        });
        for z in zeilen {
            println!("{}", z.into_inner().unwrap());
        }
        let (eigen, fremd) = alle.into_inner().unwrap();
        for (wer, mut v) in [("eigene", eigen), ("fremde", fremd)] {
            if v.is_empty() {
                continue;
            }
            v.sort_by(f64::total_cmp);
            let bei = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
            let gut = v.iter().filter(|&&d| d <= 20.0).count();
            println!(
                "{wer} Schlagzeiten, {} Schläge: Versatz Median {:.1} ms, 90 % {:.1} ms, 99 % {:.1} ms; {:.1} % bis 20 ms",
                v.len(),
                bei(0.5),
                bei(0.9),
                bei(0.99),
                100.0 * gut as f64 / v.len() as f64
            );
        }
    }
}

fn schreiben(ziel: &Path, pfad: &Path, a: &Analyse) {
    let mut f = File::create(ziel.join(format!("{}.txt", &name(pfad)[..2]))).expect("Datei");
    writeln!(f, "{} {} {}", a.bpm, a.sicherheit, a.takt_versatz).expect("schreiben");
    for (t, h) in a.schlaege.iter().zip(&a.halt) {
        writeln!(f, "{t} {h}").expect("schreiben");
    }
}
