//! Langsame Leitung (1,5 MB/s, 80 ms): Öffnen und Springen in einer FLAC ohne
//! Sprungtabelle, mit großem Cover im Kopf.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use djqwen_quellen::{Netzstrom, Stromlager, Stromschluessel};

use super::Dekoder;

fn crc(daten: &[u8], vieleck: u32, breite: u32) -> u32 {
    let oben = 1 << (breite - 1);
    daten.iter().fold(0, |mut c, &b| {
        c ^= u32::from(b) << (breite - 8);
        for _ in 0..8 {
            c = if c & oben != 0 {
                (c << 1) ^ vieleck
            } else {
                c << 1
            };
        }
        c & ((oben << 1) - 1)
    })
}

/// Stereo, 16 Bit, unverdichtet: etwa 176 kB je Sekunde; `bild` Bytes Cover davor.
fn flac(sekunden: u64, bild: usize) -> Vec<u8> {
    const BLOCK: u64 = 4096;
    let bloecke = sekunden * 44_100 / BLOCK;
    let mut f = b"fLaC".to_vec();
    f.extend([0, 0, 0, 34]);
    // Kleinste und größte Blockgröße.
    f.extend([BLOCK as u16; 2].map(u16::to_be_bytes).concat());
    f.extend([0; 6]);
    let angaben = (44_100u64 << 44) | (1 << 41) | (15 << 36) | (bloecke * BLOCK);
    f.extend(angaben.to_be_bytes());
    f.extend([0; 16]);
    // PICTURE (Typ 6), letzter Block.
    let kopf = [3u32, 9].map(u32::to_be_bytes).concat();
    let mut b = kopf;
    b.extend(b"image/png");
    b.extend([0; 20]);
    b.extend((bild as u32).to_be_bytes());
    b.resize(b.len() + bild, 7);
    f.push(0x86);
    f.extend(&(b.len() as u32).to_be_bytes()[1..]);
    f.extend(b);
    let mut zufall = 1u32;
    for nr in 0..bloecke {
        let start = f.len();
        f.extend([0xff, 0xf8, 0xc9, 0x18]);
        let mut utf = [0; 4];
        f.extend(
            char::from_u32(nr as u32)
                .unwrap()
                .encode_utf8(&mut utf)
                .bytes(),
        );
        f.push(crc(&f[start..], 0x07, 8) as u8);
        for _ in 0..2 {
            // Unverdichteter Teilrahmen.
            f.extend([0x02]);
            for _ in 0..BLOCK {
                zufall = zufall.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                f.extend(((zufall >> 16) as u16).to_be_bytes());
            }
        }
        let c = crc(&f[start..], 0x8005, 16) as u16;
        f.extend(c.to_be_bytes());
    }
    f
}

/// Liefert `datei` mit `Range`; zählt die Anfragen.
fn server(datei: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let lauscher = TcpListener::bind("127.0.0.1:0").unwrap();
    let adresse = format!("http://{}/ton", lauscher.local_addr().unwrap());
    let zahl = Arc::new(AtomicUsize::new(0));
    let (datei, z) = (Arc::new(datei), zahl.clone());
    std::thread::spawn(move || {
        for mut s in lauscher.incoming().flatten() {
            let datei = datei.clone();
            z.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut ab = 0;
                for zeile in BufReader::new(&s).lines() {
                    let zeile = zeile.unwrap_or_default().to_ascii_lowercase();
                    if let Some(r) = zeile.strip_prefix("range: bytes=") {
                        ab = r.trim_end_matches('-').parse().unwrap_or(0);
                    }
                    if zeile.is_empty() {
                        break;
                    }
                }
                sleep(Duration::from_millis(80));
                let n = datei.len();
                let _ = write!(
                    s,
                    "HTTP/1.1 206 X\r\nConnection: close\r\nContent-Type: audio/flac\r\n\
                     Content-Range: bytes {ab}-{}/{n}\r\nContent-Length: {}\r\n\r\n",
                    n - 1,
                    n - ab
                );
                for teil in datei[ab..].chunks(15_000) {
                    sleep(Duration::from_millis(10));
                    if s.write_all(teil).is_err() {
                        break;
                    }
                }
            });
        }
    });
    (adresse, zahl)
}

#[test]
fn oeffnen_und_springen_bleiben_kurz() {
    let (adresse, zahl) = server(flac(240, 2_000_000));
    let ordner = std::env::temp_dir().join(format!("djq-langsam-{}", std::process::id()));
    let beginn = Instant::now();
    let strom = Netzstrom::oeffnen(
        &Stromlager::neu(&ordner, 1 << 30),
        Stromschluessel {
            quelle: "test",
            id: "lang",
            format: "flac",
        },
        adresse,
        Vec::new(),
    )
    .unwrap();
    let mut d = Dekoder::oeffnen(Box::new(strom), "flac").unwrap();
    let mut ton = Vec::new();
    d.lesen(&mut ton).unwrap().unwrap();
    let offen = beginn.elapsed();
    println!(
        "Öffnen: {offen:?}, {} Zugriffe",
        zahl.load(Ordering::SeqCst)
    );
    // Ohne das Überspringen des Covers allein 1,3 s.
    assert!(offen < Duration::from_millis(1200), "{offen:?}");
    for sekunde in [120, 200, 40] {
        let (beginn, vorher) = (Instant::now(), zahl.load(Ordering::SeqCst));
        let ziel = sekunde * 44_100;
        d.springen(ziel).unwrap();
        ton.clear();
        assert_eq!(d.lesen(&mut ton).unwrap(), Some(ziel));
        // Eine Sekunde Ton, damit es wirklich weiterlaufen kann.
        while ton.len() < 44_100 {
            d.lesen(&mut ton).unwrap().unwrap();
        }
        let dauer = beginn.elapsed();
        let zugriffe = zahl.load(Ordering::SeqCst) - vorher;
        println!("Sprung auf {sekunde} s: {dauer:?}, {zugriffe} Zugriffe");
        assert!(dauer < Duration::from_secs(3), "{dauer:?}");
    }
    drop(d);
    let _ = std::fs::remove_dir_all(ordner);
}
