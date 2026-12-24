//! Kleiner HTTP-Server für die Tests, nur aus `std`.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Anfrage {
    pub methode: String,
    pub pfad: String,
    pub parameter: HashMap<String, String>,
    pub koepfe: HashMap<String, String>,
    pub koerper: Vec<u8>,
}

impl Anfrage {
    pub fn p(&self, name: &str) -> &str {
        self.parameter.get(name).map_or("", String::as_str)
    }

    pub fn kopf(&self, name: &str) -> &str {
        self.koepfe.get(name).map_or("", String::as_str)
    }

    /// Anfang eines `Range`-Kopfes.
    pub fn ab(&self) -> Option<usize> {
        self.kopf("range")
            .strip_prefix("bytes=")?
            .split('-')
            .next()?
            .parse()
            .ok()
    }
}

pub struct Antwort {
    pub status: u16,
    pub koepfe: Vec<(String, String)>,
    pub inhalt: Vec<u8>,
    /// Nach so vielen Bytes die Verbindung kappen.
    pub abbruch: Option<usize>,
    /// Stückgröße und Pause davor.
    pub tempo: Option<(usize, Duration)>,
}

impl Antwort {
    pub fn neu(status: u16, typ: &str, inhalt: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            koepfe: vec![("Content-Type".into(), typ.into())],
            inhalt: inhalt.into(),
            abbruch: None,
            tempo: None,
        }
    }

    pub fn json(v: serde_json::Value) -> Self {
        Self::neu(200, "application/json", v.to_string())
    }

    pub fn leer(status: u16) -> Self {
        Self::neu(status, "text/plain", "")
    }

    /// Datei mit Unterstützung für `Range: bytes=n-`.
    pub fn datei(a: &Anfrage, daten: &[u8]) -> Self {
        match a.ab() {
            Some(ab) if ab < daten.len() => {
                let mut r = Self::neu(206, "audio/mpeg", &daten[ab..]);
                r.koepfe.push((
                    "Content-Range".into(),
                    format!("bytes {ab}-{}/{}", daten.len() - 1, daten.len()),
                ));
                r
            }
            _ => Self::neu(200, "audio/mpeg", daten),
        }
    }
}

pub struct Server {
    pub basis: String,
    pub anfragen: Arc<Mutex<Vec<Anfrage>>>,
}

impl Server {
    pub fn start(f: impl Fn(&Anfrage) -> Antwort + Send + Sync + 'static) -> Self {
        let lauscher = TcpListener::bind("127.0.0.1:0").unwrap();
        let basis = format!("http://{}", lauscher.local_addr().unwrap());
        let anfragen = Arc::new(Mutex::new(Vec::new()));
        let (f, merken) = (Arc::new(f), anfragen.clone());
        thread::spawn(move || {
            for s in lauscher.incoming().flatten() {
                let (f, merken) = (f.clone(), merken.clone());
                thread::spawn(move || bedienen(s, &*f, &merken));
            }
        });
        Self { basis, anfragen }
    }

    pub fn gesehen(&self) -> Vec<Anfrage> {
        self.anfragen.lock().unwrap().clone()
    }

    pub fn zahl(&self, pfad: &str) -> usize {
        self.gesehen().iter().filter(|a| a.pfad == pfad).count()
    }
}

fn entziffern(s: &str) -> String {
    let b = s.as_bytes();
    let mut aus = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            aus.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            aus.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&aus).into_owned()
}

fn bedienen(s: TcpStream, f: &dyn Fn(&Anfrage) -> Antwort, merken: &Mutex<Vec<Anfrage>>) {
    let mut leser = BufReader::new(s.try_clone().unwrap());
    let mut zeile = String::new();
    // Ein TLS-Handschlag (https-Versuch) ist keine Zeile: Verbindung schließen.
    let mut erstes = [0; 1];
    if s.peek(&mut erstes).unwrap_or(0) == 0 || !erstes[0].is_ascii_uppercase() {
        return;
    }
    if leser.read_line(&mut zeile).unwrap_or(0) == 0 {
        return;
    }
    let mut teile = zeile.split_whitespace();
    let methode = teile.next().unwrap_or_default().to_owned();
    let ziel = teile.next().unwrap_or_default().to_owned();
    let mut koepfe = HashMap::new();
    loop {
        let mut k = String::new();
        if leser.read_line(&mut k).unwrap_or(0) == 0 || k.trim().is_empty() {
            break;
        }
        if let Some((n, w)) = k.split_once(':') {
            koepfe.insert(n.to_ascii_lowercase(), w.trim().to_owned());
        }
    }
    let laenge = koepfe
        .get("content-length")
        .and_then(|v: &String| v.parse().ok())
        .unwrap_or(0);
    let mut koerper = vec![0; laenge];
    let _ = leser.read_exact(&mut koerper);
    let (pfad, frage) = ziel.split_once('?').unwrap_or((&ziel, ""));
    let parameter = frage
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, w) = p.split_once('=').unwrap_or((p, ""));
            (entziffern(n), entziffern(w))
        })
        .collect();
    let anfrage = Anfrage {
        methode,
        pfad: entziffern(pfad),
        parameter,
        koepfe,
        koerper,
    };
    merken.lock().unwrap().push(anfrage.clone());
    let a = f(&anfrage);
    let mut s = s;
    let mut kopf = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", a.status);
    for (n, w) in &a.koepfe {
        kopf.push_str(&format!("{n}: {w}\r\n"));
    }
    kopf.push_str(&format!("Content-Length: {}\r\n\r\n", a.inhalt.len()));
    if s.write_all(kopf.as_bytes()).is_err() {
        return;
    }
    let ende = a.abbruch.unwrap_or(a.inhalt.len()).min(a.inhalt.len());
    let (stueck, pause) = a.tempo.unwrap_or((usize::MAX, Duration::ZERO));
    for teil in a.inhalt[..ende].chunks(stueck.max(1)) {
        thread::sleep(pause);
        if s.write_all(teil).is_err() {
            return;
        }
    }
    let _ = s.flush();
}
