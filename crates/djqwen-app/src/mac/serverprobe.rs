//! `--serverprobe`: ein Probelauf gegen einen echten Musikserver, streng nur lesend.
//!
//! Zugang kommt als JSON-Zeile über die Standardeingabe, der Tresor liegt nur im
//! Speicher. Jede Ausgabe läuft durch den Schwärzer; Liedtitel werden nie ausgegeben.
//! Alles läuft über dieselben Wege wie bei einem Menschen am Gerät.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use djqwen_app::logik::katalog::kuenstlername;
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::probe::{Schwaerzer, Zugangszeile};
use djqwen_app::logik::regie::Eintrag;
use djqwen_modell::{Fehler, Kennung, QuellenArt, Titel};
use objc2_app_kit::{NSAlertFirstButtonReturn, NSApplication};

use super::app::{App, Ui};
use super::bilder::{Farben, MITTEL};
use super::schnappschuss::Schnappschuss;
use super::steuerung::Steuerung;

/// Spätestens dann ist Schluss, samt Bildern.
const ZEITGRENZE: Duration = Duration::from_secs(390);
/// So oft wird beim Messen nachgesehen.
const TAKT: f64 = 0.05;

static FEHLER: AtomicUsize = AtomicUsize::new(0);
static HAENGER_MS: AtomicU64 = AtomicU64::new(0);
static SCHRITT: Mutex<&str> = Mutex::new("");
static HAENGER_BEI: Mutex<&str> = Mutex::new("");
static MESSEN: AtomicBool = AtomicBool::new(false);

/// Wie viele Prüfungen gescheitert sind.
pub fn fehlerzahl() -> usize {
    FEHLER.load(Ordering::Relaxed)
}

/// Ohne `println!`: ein abgerissenes SSH darf nichts in Panik versetzen.
fn roh(text: &str) {
    let mut aus = std::io::stdout();
    let _ = writeln!(aus, "{text}");
    let _ = aus.flush();
}

unsafe extern "C" {
    fn clock() -> u64;
}

/// Verbrauchte Prozessorzeit in Sekunden.
fn prozessorzeit() -> f64 {
    // SAFETY: ohne Argumente und Nebenwirkungen.
    unsafe { clock() as f64 / 1e6 }
}

fn speicher_mb() -> f64 {
    std::process::Command::new("/bin/ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

/// Misst, wie lange der Hauptthread nicht antwortet, und zieht die Zeitgrenze.
fn waechter() {
    std::thread::spawn(|| {
        std::thread::sleep(ZEITGRENZE);
        FEHLER.fetch_add(1, Ordering::Relaxed);
        roh("FEHLER Zeit abgelaufen");
        roh(&format!("Fehler: {}", fehlerzahl()));
        std::process::exit(1);
    });
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if !MESSEN.load(Ordering::Relaxed) {
                continue;
            }
            let t = Instant::now();
            let (ja, nein) = mpsc::channel();
            DispatchQueue::main().exec_async(move || {
                let _ = ja.send(());
            });
            if nein.recv_timeout(Duration::from_secs(20)).is_ok() {
                let ms = t.elapsed().as_millis() as u64;
                if HAENGER_MS.fetch_max(ms, Ordering::Relaxed) < ms
                    && let (Ok(jetzt), Ok(mut bei)) = (SCHRITT.lock(), HAENGER_BEI.lock())
                {
                    *bei = *jetzt;
                }
            }
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Schritt {
    Oeffnen,
    Anmelden,
    Laden,
    Cover,
    Texte,
    Verzeichnis,
    Spielen,
    Springen,
    Analyse,
    MixStart,
    MixEnde,
    AutoPlan,
    AutoStart,
    AutoEnde,
    Ansage,
    Klicks,
    Wunsch,
    Suche,
    Hintergrund,
    Bilanz,
}

impl Schritt {
    fn name(self) -> &'static str {
        const NAMEN: [&str; 20] = [
            "Öffnen",
            "Anmelden",
            "Laden",
            "Cover",
            "Texte",
            "Verzeichnis",
            "Spielen",
            "Springen",
            "Analyse",
            "MixStart",
            "MixEnde",
            "AutoPlan",
            "AutoStart",
            "AutoEnde",
            "Ansage",
            "Klicks",
            "Wunsch",
            "Suche",
            "Hintergrund",
            "Bilanz",
        ];
        NAMEN[self as usize]
    }
}

struct Lauf {
    schritt: Schritt,
    /// Seit wann der Schritt (oder sein Teil) läuft.
    seit: Instant,
    /// Wievielter Teil eines Schritts.
    teil: usize,
    begonnen: bool,
    beginn: Instant,
    art: QuellenArt,
    titel: Vec<Arc>,
    alben: Vec<Kennung>,
    mit_text: Option<Kennung>,
    merk: Option<Kennung>,
    liste: Vec<Eintrag>,
    zahl: usize,
    laengste: f64,
    cpu: f64,
    speicher: f64,
    stockt: bool,
    stocken: usize,
    unterlaeufe: u64,
}

type Arc = std::sync::Arc<Titel>;

pub struct Serverprobe {
    zugang: Zugangszeile,
    schwaerzer: Schwaerzer,
    lauf: RefCell<Option<Lauf>>,
}

impl Serverprobe {
    /// Die Zugangszeile von der Standardeingabe holen.
    pub fn lesen() -> Result<Self, &'static str> {
        let mut zeile = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut zeile)
            .map_err(|_| "Die Standardeingabe ließ sich nicht lesen.")?;
        let mut zugang = Zugangszeile::lesen(&zeile)?;
        // Erst nachsehen, was dort läuft: das Passwort geht nur an die passende Schnittstelle.
        if zugang.art.is_none() {
            zugang.art = djqwen_quellen::art_erkennen(&zugang.adresse).ok();
        }
        Ok(Self {
            schwaerzer: zugang.schwaerzer(),
            zugang,
            lauf: RefCell::new(None),
        })
    }

    fn zeile(&self, text: &str) {
        roh(&self.schwaerzer.schwaerzen(text));
    }

    fn fehler(&self, text: &str) {
        FEHLER.fetch_add(1, Ordering::Relaxed);
        self.zeile(&format!("FEHLER {text}"));
    }

    fn pruefe(&self, ok: bool, text: &str) {
        if ok {
            self.zeile(&format!("ok     {text}"));
        } else {
            self.fehler(text);
        }
    }

    pub fn weiter(&self, app: &Rc<App>, steuerung: &Steuerung) {
        let Some(ui) = app.ui() else { return };
        let mut zelle = self.lauf.borrow_mut();
        let l = zelle.get_or_insert_with(|| {
            waechter();
            self.zeile("Serverprobe: nur lesend, Zugang nur im Speicher.");
            Lauf {
                schritt: Schritt::Oeffnen,
                seit: Instant::now(),
                teil: 0,
                begonnen: false,
                beginn: Instant::now(),
                art: self.zugang.art.unwrap_or(QuellenArt::Jellyfin),
                titel: Vec::new(),
                alben: Vec::new(),
                mit_text: None,
                merk: None,
                liste: Vec::new(),
                zahl: 0,
                laengste: 0.0,
                cpu: 0.0,
                speicher: 0.0,
                stockt: false,
                stocken: 0,
                unterlaeufe: 0,
            }
        });
        // Stocken: gewollt gespielt, aber es wird nachgeladen.
        if MESSEN.load(Ordering::Relaxed) {
            let s = app.regie.borrow().stand();
            let stockt = s.spielt && s.laedt && s.position > 1.0;
            if stockt && !l.stockt {
                l.stocken += 1;
            }
            l.stockt = stockt;
        }
        let vorher = (l.schritt, l.teil);
        if let Ok(mut s) = SCHRITT.lock() {
            *s = l.schritt.name();
        }
        let lief = l.begonnen;
        let pause = self.schritt(app, ui, steuerung, l);
        // Gemessen wird ab dem Anstoß, nicht ab der Pause davor.
        if !lief && l.begonnen {
            l.seit = Instant::now();
        }
        if (l.schritt, l.teil) != vorher {
            l.seit = Instant::now();
            l.begonnen = false;
            l.speicher = l.speicher.max(speicher_mb());
        }
        drop(zelle);
        if let Some(p) = pause {
            steuerung.pruefen_in(p);
        }
    }

    fn abbrechen(&self, app: &App) -> Option<f64> {
        self.zeile(&format!("Fehler: {}", fehlerzahl()));
        NSApplication::sharedApplication(app.mtm).terminate(None);
        None
    }

    /// Ein Schritt; liefert, wann wieder nachgesehen wird.
    fn schritt(&self, app: &Rc<App>, ui: &Ui, steuerung: &Steuerung, l: &mut Lauf) -> Option<f64> {
        let seit = l.seit.elapsed().as_secs_f64();
        let ms = l.seit.elapsed().as_millis();
        let stand = app.regie.borrow().stand();
        let aktuell = app.aktuell().map(|t| t.id.clone());
        let mischt = app.regie.borrow().mischung().is_some() || stand.mischung.is_some();
        match l.schritt {
            Schritt::Oeffnen => {
                if app.lage.oeffnet.get() || app.anschluss().is_none() {
                    if seit > 30.0 {
                        self.fehler("Die Mediathek ließ sich nicht öffnen.");
                        return self.abbrechen(app);
                    }
                    return Some(0.2);
                }
                if !app.zeigt_verbinden() {
                    self.fehler("Der Datenordner enthält schon eine Quelle; bitte einen leeren.");
                    return self.abbrechen(app);
                }
                if app.optionen.ohne_netzsuche {
                    app.vorgaben_aendern(|v| v.netzsuche = false);
                }
                l.schritt = Schritt::Anmelden;
                Some(0.2)
            }
            Schritt::Anmelden => {
                if !l.begonnen {
                    l.begonnen = true;
                    ui.verbinden
                        .karte_waehlen(usize::from(l.art == QuellenArt::Navidrome));
                    ui.verbinden.ausfuellen(
                        &self.zugang.adresse,
                        &self.zugang.benutzer,
                        &self.zugang.passwort,
                    );
                    ui.verbinden.druecken_verbinden();
                    return Some(0.1);
                }
                if app.lage.anmelden.get() {
                    if seit > 40.0 {
                        self.fehler("Anmeldung ohne Antwort.");
                        return self.abbrechen(app);
                    }
                    return Some(0.1);
                }
                let meldung = app.lage.meldung.borrow().clone();
                if let Some(e) = meldung {
                    let auch_navidrome = self.zugang.art.is_none()
                        && l.art == QuellenArt::Jellyfin
                        && !matches!(e, Fehler::Abgelehnt);
                    if auch_navidrome {
                        self.zeile("Kein Jellyfin an dieser Adresse, versuche Navidrome.");
                        l.art = QuellenArt::Navidrome;
                        l.begonnen = false;
                        return Some(0.2);
                    }
                    self.fehler(&format!("Anmeldung: {e}"));
                    return self.abbrechen(app);
                }
                // Das Passwort steht nicht länger im Feld als nötig.
                ui.verbinden.ausfuellen("", "", "");
                self.zeile(&format!("ok     Angemeldet bei {} ({ms} ms)", l.art.name()));
                l.schritt = Schritt::Laden;
                Some(0.1)
            }
            Schritt::Laden => {
                if let Some(blatt) = ui.fenster.attachedSheet() {
                    self.zeile("Mehrere Bibliotheken: „Musik laden“ mit dem Vorschlag.");
                    ui.fenster
                        .endSheet_returnCode(&blatt, NSAlertFirstButtonReturn);
                    return Some(0.3);
                }
                let k = app.katalog();
                let fehler = app
                    .lage
                    .eintraege
                    .borrow()
                    .iter()
                    .find(|e| !e.fehler.is_empty())
                    .map(|e| e.fehler.clone());
                if let Some(f) = fehler
                    && app.lage.abgleiche.get() == 0
                {
                    self.fehler(&format!("Abgleich: {f}"));
                    return self.abbrechen(app);
                }
                if k.ist_leer() || app.lage.abgleiche.get() > 0 {
                    if seit > 180.0 {
                        self.fehler("Nach 180 s ist noch keine Musik da.");
                        return self.abbrechen(app);
                    }
                    return Some(0.2);
                }
                let mut namen: Vec<&str> =
                    k.bestand.titel.iter().map(|t| kuenstlername(t)).collect();
                namen.sort_unstable();
                namen.dedup();
                self.zeile(&format!(
                    "ok     Abgleich: {} Titel, {} Alben, {} Künstler in {:.1} s",
                    k.anzahl(),
                    k.bestand.alben.len(),
                    namen.len(),
                    seit
                ));
                l.titel = k.bestand.titel.clone();
                l.alben = k
                    .bestand
                    .alben
                    .iter()
                    .take(60)
                    .map(|a| a.id.clone())
                    .collect();
                MESSEN.store(true, Ordering::Relaxed);
                l.unterlaeufe = djqwen_ton::unterlaeufe();
                app.zeigen(Ansicht::Alben);
                l.schritt = Schritt::Cover;
                Some(0.1)
            }
            Schritt::Cover => {
                if !l.begonnen {
                    l.begonnen = true;
                    for a in &l.alben {
                        app.cover_laden(a.clone(), MITTEL);
                    }
                    return Some(0.2);
                }
                if app.cover_offen() > 0 && seit < 45.0 {
                    return Some(0.1);
                }
                let da = l
                    .alben
                    .iter()
                    .filter(|a| matches!(app.bilder.farben(a), Farben::Bekannt(_)))
                    .count();
                self.zeile(&format!(
                    "ok     Cover: {da} von {} Alben in {:.1} s ({} noch offen)",
                    l.alben.len(),
                    seit,
                    app.cover_offen()
                ));
                l.schritt = Schritt::Texte;
                Some(0.1)
            }
            Schritt::Texte => {
                let zehn = verteilt(&l.titel, 10);
                if !l.begonnen {
                    l.begonnen = true;
                    for t in &zehn {
                        let _ = app.liedtext(t);
                    }
                    return Some(0.2);
                }
                if !app.lieder_unterwegs.borrow().is_empty() && seit < 30.0 {
                    return Some(0.2);
                }
                let lieder = app.lieder.borrow();
                let mut da = 0;
                let mut mitlaufend = 0;
                for t in &zehn {
                    if let Some(Some(text)) = lieder.get(&t.id) {
                        da += 1;
                        if text.mitlaufend() {
                            mitlaufend += 1;
                            l.mit_text = Some(t.id.clone());
                        } else if l.mit_text.is_none() && !text.zeilen.is_empty() {
                            l.mit_text = Some(t.id.clone());
                        }
                    }
                }
                self.zeile(&format!(
                    "ok     Songtexte: {da} von {} ({mitlaufend} mitlaufend) in {:.1} s",
                    zehn.len(),
                    seit
                ));
                l.schritt = Schritt::Verzeichnis;
                Some(0.1)
            }
            Schritt::Verzeichnis => {
                // Wünsche und Suche brauchen das Verzeichnis, es entsteht im Hintergrund.
                if app.katalog().index().is_none() && seit < 30.0 {
                    return Some(0.2);
                }
                app.zeigen(Ansicht::Buehne);
                l.schritt = Schritt::Spielen;
                Some(0.1)
            }
            Schritt::Spielen => {
                let sechs = verteilt(&l.titel, 6);
                let Some(t) = sechs.get(l.teil) else {
                    l.teil = 0;
                    l.schritt = Schritt::Springen;
                    return Some(1.0);
                };
                if !l.begonnen {
                    l.begonnen = true;
                    app.spiele(&t.id);
                    return Some(TAKT);
                }
                let toent = (stand.aktuell.as_ref() == Some(&t.id)
                    && stand.spielt
                    && !stand.laedt
                    && stand.position > 0.02)
                    || (stand.naechster.as_ref() == Some(&t.id)
                        && stand.mischung.is_some_and(|m| m > 0.01));
                if !toent && seit < 25.0 {
                    return Some(TAKT);
                }
                self.pruefe(toent, &format!("Titel {}: {ms} ms bis zum Ton", l.teil + 1));
                l.teil += 1;
                // Etwas hören, bevor der nächste kommt.
                Some(2.0)
            }
            Schritt::Springen => {
                let ziel = stand.dauer * 0.5;
                if !l.begonnen {
                    l.begonnen = true;
                    app.springen_zu(ziel);
                    return Some(TAKT);
                }
                let da = !stand.laedt && stand.position >= ziel - 1.0;
                if !da && seit < 20.0 {
                    return Some(TAKT);
                }
                self.pruefe(da, &format!("Springen in die Mitte: {ms} ms"));
                l.schritt = Schritt::Analyse;
                Some(0.2)
            }
            Schritt::Analyse => {
                let k = app.katalog();
                let naechster = app.regie.borrow().naechster_titel().map(|t| t.id.clone());
                let lauf = aktuell.as_ref().is_some_and(|i| k.analyse(i).is_some());
                let nach = naechster.as_ref().is_some_and(|i| k.analyse(i).is_some());
                if !(lauf && nach) && seit < 60.0 {
                    return Some(0.3);
                }
                self.pruefe(
                    lauf && nach,
                    &format!(
                        "Analyse laufender Titel {} / nächster {} nach {:.1} s",
                        janein(lauf),
                        janein(nach),
                        seit
                    ),
                );
                l.schritt = Schritt::MixStart;
                Some(0.2)
            }
            Schritt::MixStart => {
                if !l.begonnen {
                    l.begonnen = true;
                    l.merk = aktuell;
                    app.mixen_oder_abbrechen();
                    return Some(TAKT);
                }
                if !mischt && seit < 25.0 {
                    return Some(TAKT);
                }
                self.pruefe(
                    mischt,
                    &format!("„Jetzt mixen“: Mischung läuft nach {ms} ms"),
                );
                l.schritt = Schritt::MixEnde;
                Some(0.2)
            }
            Schritt::MixEnde => {
                let fertig = !mischt && aktuell != l.merk;
                if !fertig && seit < 45.0 {
                    return Some(0.2);
                }
                self.pruefe(fertig, &format!("Mischung zu Ende nach {:.1} s", seit));
                l.schritt = Schritt::AutoPlan;
                Some(2.0)
            }
            Schritt::AutoPlan => {
                let Some(ab) = stand.mischt_ab else {
                    if seit < 40.0 {
                        return Some(0.3);
                    }
                    self.fehler("Keine Mischung von selbst geplant.");
                    l.schritt = Schritt::Ansage;
                    return Some(0.1);
                };
                l.merk = aktuell;
                app.springen_zu((ab - 8.0).max(0.0));
                l.schritt = Schritt::AutoStart;
                Some(0.2)
            }
            Schritt::AutoStart => {
                if !mischt && aktuell == l.merk && seit < 30.0 {
                    return Some(0.1);
                }
                self.pruefe(
                    mischt || aktuell != l.merk,
                    &format!("Von selbst gemischt, {:.1} s nach dem Sprung", seit),
                );
                l.schritt = Schritt::AutoEnde;
                Some(0.2)
            }
            Schritt::AutoEnde => {
                if mischt && seit < 45.0 {
                    return Some(0.2);
                }
                l.schritt = Schritt::Ansage;
                Some(2.0)
            }
            Schritt::Ansage => {
                if !l.begonnen {
                    l.begonnen = true;
                    l.merk = aktuell.clone();
                    app.vorgaben_aendern(|v| {
                        v.ansagen = true;
                        v.gerede = 1.0;
                    });
                    app.springen_zu((stand.dauer - 36.0).max(0.0));
                    return Some(0.2);
                }
                let spricht = app.regie.borrow().ansage_laeuft();
                // Kam der Wechsel ohne Ansage, noch einmal vor den nächsten springen.
                if mischt {
                    l.merk = None;
                } else if l.merk.is_none() {
                    l.merk = aktuell.clone();
                } else if !spricht && l.merk != aktuell && seit < 60.0 {
                    l.merk = aktuell.clone();
                    app.springen_zu((stand.dauer - 36.0).max(0.0));
                }
                if !spricht && seit < 75.0 {
                    return Some(0.2);
                }
                self.pruefe(spricht, &format!("Ansage nach {:.1} s", seit));
                l.schritt = Schritt::Klicks;
                Some(3.0)
            }
            Schritt::Klicks => {
                if l.teil == 0 {
                    l.merk = aktuell.clone();
                }
                if l.teil < 5 {
                    app.weiter();
                    l.teil += 1;
                    return Some(0.15);
                }
                if !l.begonnen {
                    l.begonnen = true;
                    return Some(TAKT);
                }
                let toent =
                    stand.spielt && !stand.laedt && stand.position > 0.02 && aktuell != l.merk;
                if !toent && seit < 25.0 {
                    return Some(TAKT);
                }
                self.pruefe(toent, &format!("Fünfmal „Weiter“: {ms} ms bis zum Ton"));
                l.teil = 0;
                l.schritt = Schritt::Wunsch;
                Some(2.0)
            }
            Schritt::Wunsch => {
                let wunsch = match l.teil {
                    0 => "was Ruhiges".to_owned(),
                    1 => "mehr Rock".to_owned(),
                    2 => format!("spiel was von {}", haeufigster(&l.titel)),
                    _ => {
                        l.teil = 0;
                        l.schritt = Schritt::Suche;
                        return Some(0.5);
                    }
                };
                // Den Künstlernamen nicht ausgeben.
                let name = ["was Ruhiges", "mehr Rock", "spiel was von …"][l.teil];
                if !l.begonnen {
                    l.begonnen = true;
                    l.liste = app.regie.borrow().kommend().to_vec();
                    app.suchen(&wunsch, true);
                    return Some(0.3);
                }
                if !ui.wunsch.offen() {
                    self.fehler(&format!("Wunsch „{name}“ wurde nicht als Wunsch erkannt."));
                    app.suchen("", false);
                    l.teil += 1;
                    return Some(0.5);
                }
                let bereit = ui.wunsch.vorschlag_bereit();
                if bereit.is_none() && seit < 20.0 {
                    return Some(0.2);
                }
                match bereit {
                    Some(n) if n > 0 => {
                        ui.wunsch.druecken("Übernehmen");
                        let anders = app.regie.borrow().kommend() != l.liste;
                        self.pruefe(
                            anders,
                            &format!("Wunsch „{name}“: {n} Titel nach {ms} ms übernommen"),
                        );
                    }
                    _ => {
                        self.zeile(&format!("       Wunsch „{name}“: kein Vorschlag"));
                        ui.wunsch.schliessen();
                    }
                }
                l.teil += 1;
                Some(2.0)
            }
            Schritt::Suche => {
                let mut worte = vec!["a".to_owned(), "the".to_owned(), haeufigster(&l.titel)];
                worte.extend(
                    verteilt(&l.titel, 3)
                        .iter()
                        .filter_map(|t| t.titel.split_whitespace().next().map(str::to_owned)),
                );
                // Eine Anfrage je Schritt, wie beim Tippen: so misst der Wächter jede einzeln.
                if let Some(w) = worte.get(l.teil) {
                    let t = Instant::now();
                    app.suchen(w, false);
                    ui.fenster.layoutIfNeeded();
                    l.laengste = l.laengste.max(t.elapsed().as_secs_f64() * 1000.0);
                    l.zahl += app.katalog().suchen(w).titel.len();
                    l.teil += 1;
                    return Some(0.3);
                }
                app.suchen("", false);
                self.pruefe(
                    l.zahl > 0,
                    &format!(
                        "Suche: {} Anfragen, längste {:.0} ms",
                        worte.len(),
                        l.laengste
                    ),
                );
                l.teil = 0;
                l.zahl = 0;
                l.schritt = Schritt::Hintergrund;
                Some(0.5)
            }
            Schritt::Hintergrund => {
                if !l.begonnen {
                    l.begonnen = true;
                    app.zeigen(Ansicht::Buehne);
                    l.zahl = analysiert(app);
                    l.cpu = prozessorzeit();
                    return Some(1.0);
                }
                if seit < 60.0 {
                    return Some(1.0);
                }
                self.zeile(&format!(
                    "ok     Hintergrund 60 s: {} Titel dazu analysiert ({} insgesamt), \
                     Prozessor {:.0} % eines Kerns",
                    analysiert(app).saturating_sub(l.zahl),
                    analysiert(app),
                    (prozessorzeit() - l.cpu) / seit * 100.0
                ));
                l.schritt = Schritt::Bilanz;
                Some(0.1)
            }
            Schritt::Bilanz => {
                MESSEN.store(false, Ordering::Relaxed);
                self.zeile(&format!(
                    "       Prozessorzeit {:.0} s in {:.0} s, Speicher höchstens {:.0} MB",
                    prozessorzeit(),
                    l.beginn.elapsed().as_secs_f64(),
                    l.speicher
                ));
                self.zeile(&format!(
                    "       Hauptthread hing höchstens {} ms (Schritt {}); Ton: {} Unterläufe, \
                     {} mal nachgeladen",
                    HAENGER_MS.load(Ordering::Relaxed),
                    HAENGER_BEI.lock().map(|s| *s).unwrap_or_default(),
                    djqwen_ton::unterlaeufe() - l.unterlaeufe,
                    l.stocken
                ));
                let Some(ordner) = app.optionen.schnappschuss.clone() else {
                    return self.abbrechen(app);
                };
                steuerung.aufnehmen(Schnappschuss::probe(ordner, l.mit_text.clone()));
                None
            }
        }
    }
}

fn janein(b: bool) -> &'static str {
    if b { "da" } else { "fehlt" }
}

/// `n` Titel, gleichmäßig über den Bestand.
fn verteilt(titel: &[Arc], n: usize) -> Vec<Arc> {
    let n = n.min(titel.len());
    (0..n)
        .map(|i| titel[(i * titel.len() + titel.len() / 2) / n].clone())
        .collect()
}

fn haeufigster(titel: &[Arc]) -> String {
    let mut zahl: HashMap<&str, usize> = HashMap::new();
    for t in titel.iter().filter(|t| !t.kuenstler.is_empty()) {
        *zahl.entry(kuenstlername(t)).or_default() += 1;
    }
    zahl.into_iter()
        .max_by_key(|(name, n)| (*n, std::cmp::Reverse(*name)))
        .map(|(name, _)| name.to_owned())
        .unwrap_or_default()
}

fn analysiert(app: &App) -> usize {
    let k = app.katalog();
    k.bestand
        .titel
        .iter()
        .filter(|t| k.analyse(&t.id).is_some())
        .count()
}
