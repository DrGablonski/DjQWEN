use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use djqwen_baer::logik::masse::{ausschnitt, sichtbar, vereinen};
use djqwen_baer::{BILDER, Bild, Clip, Film, Guete, INHALT, Inhalt, Masse, Schreiber};

/// Obergrenze für alle Filme zusammen.
const HOECHSTENS: u64 = 80_000_000;

/// Ein PNG als vorvervielfachtes BGRA mit Breite und Höhe.
fn png_lesen(pfad: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let fehler = |e: &dyn std::fmt::Display| format!("{}: {e}", pfad.display());
    let datei = std::fs::File::open(pfad).map_err(|e| fehler(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(datei));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut leser = decoder.read_info().map_err(|e| fehler(&e))?;
    let (breite, hoehe) = (leser.info().width, leser.info().height);
    if breite == 0 || hoehe == 0 || breite > 4096 || hoehe > 4096 {
        return Err(fehler(&"unerwartete Größe"));
    }
    let mut roh = vec![0; leser.output_buffer_size()];
    let info = leser.next_frame(&mut roh).map_err(|e| fehler(&e))?;
    if info.color_type != png::ColorType::Rgba {
        return Err(fehler(&"RGBA erwartet"));
    }
    roh.truncate(info.buffer_size());
    for p in roh.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        let mal = |k: u8| ((u16::from(k) * a + 127) / 255) as u8;
        (p[0], p[1], p[2]) = (mal(p[2]), mal(p[1]), mal(p[0]));
    }
    Ok((roh, breite, hoehe))
}

/// Mehrere Bilder gleichzeitig lesen und bearbeiten, Reihenfolge bleibt.
fn parallel<T: Send>(
    dateien: &[PathBuf],
    f: impl Fn(&Path) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    std::thread::scope(|s| {
        let faeden: Vec<_> = dateien
            .iter()
            .map(|d| {
                let f = &f;
                s.spawn(move || f(d))
            })
            .collect();
        faeden
            .into_iter()
            .map(|t| t.join().map_err(|_| "Lesefaden abgestürzt".to_owned())?)
            .collect()
    })
}

fn kerne() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().min(6))
}

/// Die lückenlose Bildfolge eines Clips aus der ersten passenden Quelle.
fn bildfolge(quellen: &[PathBuf], clip: Clip) -> Vec<PathBuf> {
    let Some(ordner) = quellen
        .iter()
        .map(|q| q.join(clip.name()))
        .find(|o| o.join("0000.png").is_file())
    else {
        return Vec::new();
    };
    (0..BILDER)
        .map(|i| ordner.join(format!("{i:04}.png")))
        .take_while(|p| p.is_file())
        .collect()
}

fn packen(ziel: &Path, quellen: &[PathBuf], guete: Guete, teilweise: bool) -> Result<(), String> {
    let mut clips = Vec::new();
    for clip in Clip::ALLE {
        let folge = bildfolge(quellen, clip);
        if folge.len() == BILDER || (teilweise && !folge.is_empty()) {
            clips.push((clip, folge));
        } else {
            println!(
                "{}: {} von {BILDER} Bildern, ausgelassen",
                clip.name(),
                folge.len()
            );
        }
    }
    if clips.is_empty() {
        return Err("keine vollständigen Clips gefunden".into());
    }

    // Erst der gemeinsame Ausschnitt aller Bilder.
    let mut rahmen = None;
    let mut voll = None;
    for (_, folge) in &clips {
        for block in folge.chunks(kerne()) {
            for (r, b, h) in parallel(block, |p| {
                let (pixel, b, h) = png_lesen(p)?;
                Ok((sichtbar(&pixel, b), b, h))
            })? {
                if *voll.get_or_insert((b, h)) != (b, h) {
                    return Err("Bilder sind verschieden groß".into());
                }
                rahmen = vereinen(rahmen, r);
            }
        }
    }
    let (Some(rahmen), Some((vb, vh))) = (rahmen, voll) else {
        return Err("alle Bilder sind durchsichtig".into());
    };
    let masse = ausschnitt(rahmen, vb, vh);
    println!("Ausschnitt {masse:?}");

    std::fs::create_dir_all(ziel).map_err(|e| e.to_string())?;
    let mut inhalt = Inhalt {
        masse,
        clips: Vec::new(),
    };
    let mut gesamt = 0;
    for (clip, folge) in &clips {
        let start = Instant::now();
        let datei = ziel.join(format!("{}.mov", clip.name()));
        let neu = ziel.join(format!("{}.neu.mov", clip.name()));
        let mut schreiber = Schreiber::neu(&neu, masse.breite, masse.hoehe, guete)?;
        for block in folge.chunks(kerne()) {
            for bild in parallel(block, |p| Ok(zuschneiden(&png_lesen(p)?.0, masse)))? {
                schreiber.anhaengen(&bild)?;
            }
        }
        schreiber.fertig()?;
        std::fs::rename(&neu, &datei).map_err(|e| e.to_string())?;
        let groesse = std::fs::metadata(&datei).map_err(|e| e.to_string())?.len();
        gesamt += groesse;
        println!(
            "{}: {} Bilder, {:.1} MB ({} kB je Bild), {:.1} s",
            clip.name(),
            folge.len(),
            groesse as f64 / 1e6,
            groesse / 1000 / folge.len() as u64,
            start.elapsed().as_secs_f64()
        );
        inhalt.clips.push((*clip, folge.len()));
    }
    std::fs::write(ziel.join(INHALT), inhalt.schreiben()).map_err(|e| e.to_string())?;
    println!("zusammen {:.1} MB", gesamt as f64 / 1e6);
    if gesamt > HOECHSTENS {
        return Err("mehr als 80 MB: --mbit senken".into());
    }
    Ok(())
}

fn zuschneiden(pixel: &[u8], m: Masse) -> Vec<u8> {
    let zeile = m.voll_breite as usize * 4;
    let mut ziel = Vec::with_capacity(m.breite as usize * m.hoehe as usize * 4);
    for y in m.y..m.y + m.hoehe {
        let start = y as usize * zeile + m.x as usize * 4;
        ziel.extend_from_slice(&pixel[start..start + m.breite as usize * 4]);
    }
    ziel
}

fn warten(film: &Film, clip: Clip, i: usize) -> Option<Bild> {
    let start = Instant::now();
    film.wuenschen(&[(clip, i)]);
    loop {
        if let Some(b) = film.holen((clip, i)) {
            return Some(b);
        }
        if start.elapsed() > Duration::from_secs(5) {
            return None;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// Jedes Bild dekodieren und mit dem PNG vergleichen.
fn pruefen(ziel: &Path, quellen: &[PathBuf]) -> Result<(), String> {
    let film = Film::oeffnen(ziel);
    let masse = film.masse().ok_or("keine Filme im Zielordner")?;
    let mut schlecht = false;
    for clip in Clip::ALLE {
        let n = film.bilder(clip);
        if n == 0 {
            continue;
        }
        let folge = bildfolge(quellen, clip);
        // Summen: deckend je Kanal, alle vorvervielfacht, Alpha.
        let (mut deckend, mut anzahl, mut alle, mut alpha, mut punkte) =
            ([0u64; 3], 0u64, 0u64, 0u64, 0u64);
        let (mut rand, mut randzahl) = (0u64, 0u64);
        for i in (0..n.min(folge.len())).step_by(4) {
            let ist = warten(&film, clip, i)
                .and_then(|b| b.pixel())
                .ok_or_else(|| format!("{} {i}: kein Bild", clip.name()))?;
            let soll = zuschneiden(&png_lesen(&folge[i])?.0, masse);
            for (a, b) in ist.as_chunks::<4>().0.iter().zip(soll.as_chunks::<4>().0) {
                let d: [u64; 4] = std::array::from_fn(|k| u64::from(a[k].abs_diff(b[k])));
                punkte += 1;
                alpha += d[3];
                alle += d[0] + d[1] + d[2];
                if b[3] == 255 {
                    anzahl += 1;
                    for k in 0..3 {
                        deckend[k] += d[k];
                    }
                } else if b[3] > 0 {
                    // Halbdurchsichtige Fellkanten, über Weiß zusammengesetzt.
                    randzahl += 1;
                    for k in 0..3 {
                        let weiss = |p: &[u8]| u16::from(p[k]) + 255 - u16::from(p[3]);
                        rand += u64::from(weiss(a).abs_diff(weiss(b)));
                    }
                }
            }
        }
        let je = |s: u64, n: u64| s as f64 / n.max(1) as f64;
        let [b, g, r] = deckend.map(|s| je(s, anzahl));
        println!(
            "{}: deckend R {r:.2} G {g:.2} B {b:.2} · alle {:.2} · Alpha {:.2} · Kanten auf Weiß {:.2}",
            clip.name(),
            je(alle, punkte * 3),
            je(alpha, punkte),
            je(rand, randzahl * 3),
        );
        schlecht |= r.max(g).max(b) >= 4.0;
    }
    let z = film.zahlen();
    println!(
        "Dekodieren: {} Bilder, im Mittel {:.2} ms, längstes {:.1} ms",
        z.dekodiert,
        z.zeit.as_secs_f64() * 1000.0 / z.dekodiert.max(1) as f64,
        z.laengste.as_secs_f64() * 1000.0
    );
    if schlecht {
        return Err("Farbabweichung zu groß (ab 4/255)".into());
    }
    Ok(())
}

pub fn main() -> ExitCode {
    let mut guete = Guete::default();
    let mut teilweise = false;
    let mut pfade = Vec::new();
    let mut a = std::env::args().skip(1);
    let aufruf =
        "Aufruf: baer-packen [pruefen] <ziel> <quelle>... [--mbit x] [--alpha x] [--teilweise]";
    while let Some(wort) = a.next() {
        let zahl = |w: Option<String>| w.and_then(|w| w.parse::<f64>().ok());
        match wort.as_str() {
            "--teilweise" => teilweise = true,
            "--mbit" => guete.mbit = zahl(a.next()).unwrap_or(guete.mbit),
            "--alpha" => guete.alpha = zahl(a.next()).unwrap_or(guete.alpha),
            _ => pfade.push(PathBuf::from(wort)),
        }
    }
    let ergebnis = match &pfade[..] {
        [befehl, ziel, quellen @ ..] if befehl.as_os_str() == "pruefen" => pruefen(ziel, quellen),
        [ziel, quellen @ ..] if !quellen.is_empty() => packen(ziel, quellen, guete, teilweise),
        _ => Err(aufruf.into()),
    };
    match ergebnis {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
