//! Die echte Wiedergabe: [`Tonwerk`] setzt [`Spielwerk`] über dem Ton-Kern um.
//!
//! Titel werden in eigenen Fäden geöffnet, veraltete Öffnungen verworfen. Das Ausgabegerät
//! wird erst beim Spielen geöffnet und nach einer Weile Pause wieder freigegeben, damit
//! der Rechner schlafen kann.

use std::io::{Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use djqwen_modell::{Analyse, Fehler, Kennung, QuellenArt, Titel, Tonstrom};
use djqwen_ton::{Ausgabe, Ereignis, Ladung, Mischart, Mischplan, Spieler};

use super::spielwerk::{
    Fehlerart, Mischwunsch, OHNE_DAUER, Spielereignis, Spielstand, Spielwerk, Stueck,
};
use super::text::kurz_titel;

/// Öffnet Titel bei ihrer Quelle. Blockiert; wird aus eigenen Fäden gerufen.
pub trait Oeffner: Send + Sync {
    /// Datenstrom und dessen Format. `erneut`: nach einer Störung neu verbinden.
    fn oeffnen(&self, titel: &Titel, erneut: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler>;
}

/// So viele Stücke merkt sich das Werk für den Rückweg.
const BEKANNT: usize = 8;
/// So lange bleibt das Gerät nach einer Pause offen (Sekunden).
const RUHE: f64 = 20.0;
/// Wartezeiten, bis bei einer Netzstörung neu versucht wird.
const NETZPAUSEN: [f64; 5] = [2.0, 4.0, 8.0, 15.0, 30.0];
/// Bis zu dieser Länge ist es ein Sprung: kurz blenden statt im Takt mischen.
const SPRUNG: f64 = 2.0;
/// So lange gilt nach einem Sprung das Ziel, bis der Mischer dort ist.
const SPRUNGZEIT: Duration = Duration::from_millis(400);

type Geoeffnet = (Box<dyn Tonstrom>, String);
type Antwort = (u64, Result<Geoeffnet, Fehler>);

enum Zustand {
    /// Noch nicht angefordert.
    Zu,
    Oeffnet,
    Offen(Geoeffnet),
    /// Liegt beim Mischer.
    Geladen,
    /// Server weg: in so vielen Sekunden noch einmal.
    Wartet(f64),
    /// Geht nicht; die Regie legt etwas anderes auf.
    Kaputt,
}

struct Deck {
    stueck: Stueck,
    marke: u64,
    zustand: Zustand,
    versuche: usize,
    /// Format des geöffneten Stroms.
    format: String,
}

impl Deck {
    fn id(&self) -> &Kennung {
        &self.stueck.titel.id
    }

    fn dauer(&self) -> f64 {
        if self.stueck.titel.dauer > 0.0 {
            return self.stueck.titel.dauer;
        }
        self.stueck
            .analyse
            .as_ref()
            .map(|a| a.dauer)
            .filter(|d| *d > 0.0)
            .unwrap_or(OHNE_DAUER)
    }

    fn ladung(&self, (strom, format): Geoeffnet, ab: f64) -> Ladung {
        Ladung {
            kennung: self.id().clone(),
            strom,
            format,
            dauer: self.stueck.titel.dauer,
            analyse: self.stueck.analyse.clone(),
            lufs: self.stueck.titel.lufs,
            ab,
        }
    }

    /// Den offenen Strom entnehmen; das Deck gilt dann als geladen.
    fn entnehmen(&mut self) -> Option<Geoeffnet> {
        match std::mem::replace(&mut self.zustand, Zustand::Geladen) {
            Zustand::Offen(g) => {
                self.format.clone_from(&g.1);
                Some(g)
            }
            z => {
                self.zustand = z;
                None
            }
        }
    }
}

/// Öffnet erst beim ersten Lesen: Übernimmt der Mischer sein geladenes Deck, geschieht
/// das nie.
struct Spaeter {
    oeffner: Arc<dyn Oeffner>,
    titel: Arc<Titel>,
    strom: Option<Box<dyn Tonstrom>>,
}

impl Spaeter {
    fn strom(&mut self) -> std::io::Result<&mut Box<dyn Tonstrom>> {
        if self.strom.is_none() {
            let (s, _) = self
                .oeffner
                .oeffnen(&self.titel, false)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            self.strom = Some(s);
        }
        self.strom
            .as_mut()
            .ok_or_else(|| std::io::ErrorKind::NotConnected.into())
    }
}

impl Read for Spaeter {
    fn read(&mut self, puffer: &mut [u8]) -> std::io::Result<usize> {
        self.strom()?.read(puffer)
    }
}

impl Seek for Spaeter {
    fn seek(&mut self, ziel: SeekFrom) -> std::io::Result<u64> {
        self.strom()?.seek(ziel)
    }
}

impl Tonstrom for Spaeter {
    fn laenge(&self) -> Option<u64> {
        self.strom.as_ref().and_then(|s| s.laenge())
    }
}

type Bauer = Box<dyn Fn() -> Spieler>;

pub struct Tonwerk {
    oeffner: Arc<dyn Oeffner>,
    bauer: Bauer,
    /// Die zuletzt aufgelegten Stücke: falls der Mischer bei einem davon bleibt.
    bekannt: Vec<Stueck>,
    /// Gibt es das Ausgabegerät dieses Namens noch?
    geraet_da: Box<dyn Fn(&str) -> bool>,
    spieler: Option<Spieler>,
    a: Option<Deck>,
    b: Option<Deck>,
    /// Vorheriger Nachfolger, falls der Mischer ihn noch nimmt.
    b_davor: Option<Stueck>,
    /// Der Mischer spielt `a` wirklich.
    laeuft: bool,
    will_spielen: bool,
    position: f64,
    lautstaerke: f64,
    /// Von selbst mischen mit dieser Länge.
    plan_dauer: Option<f64>,
    /// Was dem Mischer aufgetragen ist, und ob der Nutzer es wollte.
    plan: Option<(Mischplan, bool)>,
    wunsch: Option<Mischwunsch>,
    sprung: Option<(f64, Instant)>,
    ruhe: f64,
    ruhe_nach: f64,
    marke: u64,
    antworten: (Sender<Antwort>, Receiver<Antwort>),
    ereignisse: Vec<Spielereignis>,
    geraet: String,
    netz_weg: bool,
}

impl Tonwerk {
    pub fn neu(oeffner: Arc<dyn Oeffner>, ausgabe: Ausgabe) -> Self {
        Self::mit_bauer(oeffner, Box::new(move || Spieler::neu(ausgabe)))
    }

    /// Mit eigenem Bau des Spielers (Tests).
    pub fn mit_bauer(oeffner: Arc<dyn Oeffner>, bauer: Bauer) -> Self {
        Self {
            oeffner,
            bauer,
            geraet_da: Box::new(|_| true),
            spieler: None,
            a: None,
            b: None,
            b_davor: None,
            laeuft: false,
            will_spielen: false,
            bekannt: Vec::new(),
            position: 0.0,
            lautstaerke: 0.7,
            plan_dauer: None,
            plan: None,
            wunsch: None,
            sprung: None,
            ruhe: 0.0,
            ruhe_nach: RUHE,
            marke: 0,
            antworten: channel(),
            ereignisse: Vec::new(),
            geraet: String::new(),
            netz_weg: false,
        }
    }

    /// Womit sich prüfen lässt, ob ein Ausgabegerät noch angeschlossen ist.
    pub fn geraetepruefung(mut self, da: impl Fn(&str) -> bool + 'static) -> Self {
        self.geraet_da = Box::new(da);
        self
    }

    pub fn ruhe_nach(mut self, sekunden: f64) -> Self {
        self.ruhe_nach = sekunden;
        self
    }

    /// Ist das Ausgabegerät gerade geöffnet?
    pub fn geraet_offen(&self) -> bool {
        self.spieler.is_some()
    }

    fn neues_deck(&mut self, stueck: Stueck) -> Deck {
        self.bekannt.retain(|s| s.titel.id != stueck.titel.id);
        self.bekannt.push(stueck.clone());
        if self.bekannt.len() > BEKANNT {
            self.bekannt.remove(0);
        }
        self.marke += 1;
        Deck {
            stueck,
            marke: self.marke,
            zustand: Zustand::Zu,
            format: String::new(),
            versuche: 0,
        }
    }

    fn anfordern(&self, deck: &mut Deck, erneut: bool) {
        let (oeffner, tx) = (self.oeffner.clone(), self.antworten.0.clone());
        let (marke, titel) = (deck.marke, deck.stueck.titel.clone());
        let faden = std::thread::Builder::new()
            .name("djqwen-oeffnen".into())
            .spawn(move || {
                let r = catch_unwind(AssertUnwindSafe(|| oeffner.oeffnen(&titel, erneut)))
                    .unwrap_or_else(|_| {
                        Err(Fehler::Unlesbar("Das Öffnen ist gescheitert.".into()))
                    });
                // Niemand wartet mehr: der Strom wird einfach fallen gelassen.
                let _ = tx.send((marke, r));
            });
        deck.zustand = match faden {
            Ok(_) => Zustand::Oeffnet,
            // Gleich noch einmal versuchen.
            Err(_) => Zustand::Wartet(1.0),
        };
    }

    fn spieler_holen(&mut self) -> &Spieler {
        let lautstaerke = self.lautstaerke;
        self.spieler.get_or_insert_with(|| {
            let s = (self.bauer)();
            s.lautstaerke(lautstaerke);
            s
        })
    }

    /// Alles Nötige anstoßen: öffnen, dem Mischer geben, planen.
    fn versorgen(&mut self) {
        let aktiv = self.will_spielen || self.spieler.is_some();
        if !aktiv {
            return;
        }
        for welches in [false, true] {
            let deck = if welches { &mut self.b } else { &mut self.a };
            if let Some(mut d) = deck.take() {
                if matches!(d.zustand, Zustand::Zu) {
                    self.anfordern(&mut d, false);
                }
                if welches {
                    self.b = Some(d);
                } else {
                    self.a = Some(d);
                }
            }
        }
        if let Some(a) = &mut self.a
            && let Some(g) = a.entnehmen()
        {
            let ladung = a.ladung(g, self.position);
            let pause = !self.will_spielen;
            let s = self.spieler_holen();
            s.spielen(ladung);
            if pause {
                s.pause(true);
            }
        }
        if self.laeuft
            && let Some(s) = &self.spieler
            && let Some(b) = &mut self.b
            && let Some(g) = b.entnehmen()
        {
            s.vorbereiten(b.ladung(g, b.stueck.ab));
            self.plan = None;
        }
        self.planen_senden();
    }

    fn planen_senden(&mut self) {
        let (Some(s), Some(a), Some(b)) = (&self.spieler, &self.a, &self.b) else {
            return;
        };
        if !self.laeuft || !matches!(b.zustand, Zustand::Geladen) || s.stand().mischung.is_some() {
            return;
        }
        let jetzt = self.position_jetzt();
        let berechnen = |wunsch: f64, sofort: bool| {
            Mischplan::berechnen(
                a.stueck.analyse.as_deref(),
                b.stueck.analyse.as_deref(),
                jetzt,
                a.dauer(),
                wunsch,
                sofort,
            )
        };
        if let Some(w) = self.wunsch.take() {
            let p = if w.dauer <= SPRUNG {
                Mischplan {
                    ab: jetzt + 0.1,
                    einstieg: b.stueck.ab,
                    dauer: w.dauer,
                    art: Mischart::Weich,
                    tempo_alt: (1.0, 1.0),
                    tempo_neu: (1.0, 1.0),
                }
            } else {
                berechnen(w.dauer, w.sofort)
            };
            s.mischen(p);
            self.plan = Some((p, true));
            return;
        }
        match (self.plan_dauer, self.plan) {
            (Some(d), None) => {
                let p = berechnen(d, false);
                s.mischen(p);
                self.plan = Some((p, false));
            }
            (None, Some((_, false))) => {
                s.mischen_abbrechen();
                self.plan = None;
            }
            _ => {}
        }
    }

    fn position_jetzt(&self) -> f64 {
        if let Some((ziel, wann)) = self.sprung
            && wann.elapsed() < SPRUNGZEIT
        {
            return ziel;
        }
        if self.laeuft
            && let (Some(s), Some(a)) = (&self.spieler, &self.a)
        {
            let e = s.stand();
            if e.aktuell.as_ref() == Some(a.id()) {
                return e.position;
            }
        }
        self.position
    }

    /// Das Ausgabegerät freigeben; die Titel bleiben gemerkt.
    fn ruhen(&mut self) {
        self.position = self.position_jetzt();
        self.spieler = None;
        for d in [&mut self.a, &mut self.b].into_iter().flatten() {
            if matches!(d.zustand, Zustand::Geladen) {
                d.zustand = Zustand::Zu;
            }
        }
        self.laeuft = false;
        self.plan = None;
        self.wunsch = None;
        self.sprung = None;
        self.ruhe = 0.0;
        self.b_davor = None;
        self.geraet.clear();
    }

    /// Wird gerade schon in genau diesen Titel gemischt, behält der Mischer dessen Deck
    /// und blendet nur zügig fertig; nichts wird neu geöffnet.
    fn mischziel_uebernehmen(&mut self, stueck: &Stueck) -> bool {
        let Some(s) = &self.spieler else {
            return false;
        };
        let stand = s.stand();
        let Some(mut deck) = self.b.take_if(|b| {
            stand.mischung.is_some()
                && *b.id() == stueck.titel.id
                && matches!(b.zustand, Zustand::Geladen)
        }) else {
            return false;
        };
        deck.stueck = stueck.clone();
        let ladung = Ladung {
            kennung: deck.id().clone(),
            strom: Box::new(Spaeter {
                oeffner: self.oeffner.clone(),
                titel: deck.stueck.titel.clone(),
                strom: None,
            }),
            format: deck.format.clone(),
            dauer: deck.stueck.titel.dauer,
            analyse: deck.stueck.analyse.clone(),
            lufs: deck.stueck.titel.lufs,
            ab: stueck.ab,
        };
        s.spielen(ladung);
        self.a = Some(deck);
        self.position = stueck.ab.max(0.0);
        self.b_davor = None;
        self.laeuft = false;
        self.will_spielen = true;
        self.plan = None;
        self.wunsch = None;
        self.sprung = None;
        self.ruhe = 0.0;
        true
    }

    /// Der neue Titel lieferte nie etwas und der Mischer spielt noch den alten: der bleibt,
    /// statt dass etwas anderes aufgelegt oder „gestoppt“ gezeigt wird.
    fn beim_alten_bleiben(&mut self, id: &Kennung, text: &str) -> bool {
        if self.laeuft || !self.will_spielen || self.a.as_ref().is_none_or(|a| a.id() != id) {
            return false;
        }
        let Some(stand) = self.spieler.as_ref().map(Spieler::stand) else {
            return false;
        };
        let Some(stueck) = stand
            .aktuell
            .filter(|alt| alt != id && stand.spielt)
            .and_then(|alt| self.bekannt.iter().find(|s| s.titel.id == alt).cloned())
        else {
            return false;
        };
        let titel = self.a.as_ref().map(|a| a.stueck.titel.clone());
        let laeuft = stueck.titel.id.clone();
        let mut deck = self.neues_deck(stueck);
        deck.zustand = Zustand::Geladen;
        self.a = Some(deck);
        self.b = None;
        self.b_davor = None;
        self.laeuft = true;
        self.plan = None;
        self.wunsch = None;
        self.position = stand.position;
        let name = titel.map(|t| kurz_titel(&t)).unwrap_or_default();
        self.ereignisse.push(Spielereignis::Behalten {
            gescheitert: id.clone(),
            laeuft,
            text: format!("„{name}“: {text} Die bisherige Musik läuft weiter."),
        });
        true
    }

    /// Ein Deck, das aufgegeben wurde (Anmeldung, Fehlerserie), noch einmal öffnen:
    /// wer wieder auf Wiedergabe drückt, soll nicht ewig „Lädt …“ sehen.
    fn neuer_versuch(&mut self) {
        if let Some(a) = self.a.take_if(|a| matches!(a.zustand, Zustand::Kaputt)) {
            let mut stueck = a.stueck;
            stueck.ab = self.position;
            let deck = self.neues_deck(stueck);
            self.a = Some(deck);
            self.laeuft = false;
        }
        if let Some(b) = self.b.take_if(|b| matches!(b.zustand, Zustand::Kaputt)) {
            let deck = self.neues_deck(b.stueck);
            self.b = Some(deck);
        }
    }

    /// Der Nachfolger ist jetzt der laufende Titel.
    fn aufruecken(&mut self, neu: Deck) {
        let id = neu.id().clone();
        self.position = neu.stueck.ab;
        self.a = Some(neu);
        self.plan = None;
        self.wunsch = None;
        self.sprung = None;
        self.ereignisse.push(Spielereignis::Gewechselt(id));
    }

    fn fehler(&mut self, titel: Option<&Titel>, text: String, art: Fehlerart) {
        self.ereignisse.push(Spielereignis::Fehler {
            kennung: titel.map(|t| t.id.clone()),
            text,
            art,
        });
    }

    fn antworten_holen(&mut self) {
        while let Ok((marke, ergebnis)) = self.antworten.1.try_recv() {
            let ist_a = self.a.as_ref().is_some_and(|d| d.marke == marke);
            let deck = if ist_a {
                &mut self.a
            } else if self.b.as_ref().is_some_and(|d| d.marke == marke) {
                &mut self.b
            } else {
                // Überholt: inzwischen ist etwas anderes gewählt.
                continue;
            };
            let Some(d) = deck else { continue };
            let titel = d.stueck.titel.clone();
            match ergebnis {
                Ok(g) => {
                    d.zustand = Zustand::Offen(g);
                    d.versuche = 0;
                    if std::mem::take(&mut self.netz_weg) {
                        self.ereignisse.push(Spielereignis::Verbunden);
                    }
                }
                // Bei einem Ordner heißt das nur, dass die Datei fehlt.
                Err(Fehler::NichtErreichbar(_)) if titel.quelle() != Some(QuellenArt::Ordner) => {
                    let pause = NETZPAUSEN[d.versuche.min(NETZPAUSEN.len() - 1)];
                    d.zustand = Zustand::Wartet(pause);
                    d.versuche += 1;
                    if !std::mem::replace(&mut self.netz_weg, true) {
                        self.fehler(
                            Some(&titel),
                            "Der Server ist nicht erreichbar. Ich versuche es weiter.".into(),
                            Fehlerart::Netz,
                        );
                    }
                }
                Err(Fehler::Abgelehnt) => {
                    d.zustand = Zustand::Kaputt;
                    if ist_a {
                        self.will_spielen = false;
                    }
                    self.fehler(
                        Some(&titel),
                        "Der Server lehnt die Anmeldung ab. Bitte neu verbinden.".into(),
                        Fehlerart::Zugang,
                    );
                }
                Err(_) => {
                    d.zustand = Zustand::Kaputt;
                    if !ist_a {
                        self.b = None;
                    }
                    self.fehler(
                        Some(&titel),
                        format!("„{}“ ließ sich nicht öffnen.", kurz_titel(&titel)),
                        Fehlerart::Titel,
                    );
                }
            }
        }
    }

    fn ereignisse_holen(&mut self) {
        while let Some(e) = self.spieler.as_ref().and_then(Spieler::ereignis) {
            match e {
                Ereignis::Begonnen(id) => {
                    if self
                        .a
                        .as_ref()
                        .is_some_and(|a| *a.id() == id && matches!(a.zustand, Zustand::Geladen))
                    {
                        self.laeuft = true;
                    }
                }
                Ereignis::Gewechselt { nach, .. } => {
                    let neu = if self.b.as_ref().is_some_and(|b| *b.id() == nach) {
                        self.b.take()
                    } else {
                        // Der Mischer war schneller als das neue Vorbereiten.
                        self.b_davor
                            .take()
                            .filter(|s| s.titel.id == nach)
                            .map(|s| self.neues_deck(s))
                    };
                    if let Some(mut neu) = neu {
                        neu.zustand = Zustand::Geladen;
                        self.laeuft = true;
                        self.aufruecken(neu);
                        self.position = self.spieler.as_ref().map_or(0.0, |s| s.stand().position);
                    }
                }
                Ereignis::Beendet(id) => {
                    if self.a.as_ref().is_none_or(|a| *a.id() != id) {
                        continue;
                    }
                    self.laeuft = false;
                    if let Some(mut b) = self.b.take() {
                        // Der Nachfolger wurde nicht rechtzeitig fertig.
                        if matches!(b.zustand, Zustand::Geladen) {
                            b.zustand = Zustand::Zu;
                        }
                        self.aufruecken(b);
                    } else if let Some(a) = &mut self.a {
                        self.position = a.dauer();
                        a.zustand = Zustand::Zu;
                        self.will_spielen = false;
                        self.plan = None;
                        self.ereignisse.push(Spielereignis::Beendet(id));
                    }
                }
                Ereignis::Fehler {
                    kennung: Some(id),
                    text,
                } => {
                    if self.beim_alten_bleiben(&id, &text) {
                        continue;
                    }
                    let titel = if let Some(a) = &mut self.a
                        && *a.id() == id
                    {
                        if !self.laeuft {
                            a.zustand = Zustand::Kaputt;
                        }
                        a.stueck.titel.clone()
                    } else if self.b.as_ref().is_some_and(|b| *b.id() == id) {
                        let Some(b) = self.b.take() else { continue };
                        self.plan = None;
                        b.stueck.titel
                    } else {
                        continue;
                    };
                    let text = format!("„{}“: {text}", kurz_titel(&titel));
                    self.fehler(Some(&titel), text, Fehlerart::Titel);
                }
                // Der Mischer hat nach einem eigenen Fehler alles fallen gelassen. Andere
                // Meldungen ohne Titel sind harmlos.
                Ereignis::Fehler {
                    kennung: None,
                    text,
                } if text.starts_with("Interner Fehler") => {
                    self.ruhen();
                    self.will_spielen = false;
                    self.fehler(None, text, Fehlerart::Titel);
                }
                Ereignis::GeraetWeg if self.will_spielen => {
                    self.ereignisse.push(Spielereignis::GeraetWeg);
                }
                _ => {}
            }
        }
    }

    /// Verschwindet das bisherige Gerät (Kopfhörer abgezogen), wird angehalten. Ein neu
    /// dazugekommenes übernimmt die Musik dagegen einfach.
    fn geraet_pruefen(&mut self) {
        let Some(s) = &self.spieler else { return };
        let Ok(name) = s.stand().geraet else { return };
        if name == self.geraet {
            return;
        }
        if !self.geraet.is_empty() && self.will_spielen && !(self.geraet_da)(&self.geraet) {
            self.ereignisse.push(Spielereignis::GeraetWeg);
        }
        self.geraet = name;
    }

    fn netz_versuchen(&mut self, dt: f64) {
        if !self.will_spielen && self.spieler.is_none() {
            return;
        }
        for welches in [false, true] {
            let deck = if welches { &mut self.b } else { &mut self.a };
            let Some(mut d) = deck.take() else { continue };
            if let Zustand::Wartet(rest) = &mut d.zustand {
                *rest -= dt;
                if *rest <= 0.0 {
                    self.anfordern(&mut d, true);
                }
            }
            if welches {
                self.b = Some(d);
            } else {
                self.a = Some(d);
            }
        }
    }

    /// Nach längerer Pause das Gerät freigeben.
    fn ruhe_pruefen(&mut self, dt: f64) {
        if self.will_spielen || self.spieler.is_none() {
            self.ruhe = 0.0;
            return;
        }
        self.ruhe += dt;
        if self.ruhe < self.ruhe_nach {
            return;
        }
        // Mitten im Übergang angehalten: er gilt als vollzogen.
        let stand = self.spieler.as_ref().map(Spieler::stand);
        if let Some(e) = stand.filter(|e| e.mischung.is_some())
            && let Some(b) = self.b.take()
        {
            self.laeuft = false;
            self.aufruecken(b);
            self.position = e.naechste_position;
            if let Some(a) = &mut self.a {
                a.zustand = Zustand::Zu;
            }
            self.spieler = None;
            self.ruhe = 0.0;
            return;
        }
        self.ruhen();
    }
}

impl Spielwerk for Tonwerk {
    fn spielen(&mut self, stueck: Stueck) {
        if self.mischziel_uebernehmen(&stueck) {
            return;
        }
        // Den Nachfolger beim Mischer gleich verwerfen, sonst folgte er dem alten Titel.
        if let Some(s) = &self.spieler {
            s.verwerfen();
        }
        self.position = stueck.ab.max(0.0);
        let deck = match self.b.take() {
            // Schon als Nachfolger angefordert: die Öffnung weiterverwenden.
            Some(mut d)
                if *d.id() == stueck.titel.id
                    && matches!(d.zustand, Zustand::Oeffnet | Zustand::Offen(_)) =>
            {
                d.stueck = stueck;
                d
            }
            _ => self.neues_deck(stueck),
        };
        self.a = Some(deck);
        self.b_davor = None;
        self.laeuft = false;
        self.will_spielen = true;
        self.plan = None;
        self.wunsch = None;
        self.sprung = None;
        self.ruhe = 0.0;
        self.versorgen();
    }

    fn bereitlegen(&mut self, stueck: Stueck) {
        self.ruhen();
        self.position = stueck.ab.max(0.0);
        let deck = self.neues_deck(stueck);
        self.a = Some(deck);
        self.b = None;
        self.will_spielen = false;
    }

    fn vorbereiten(&mut self, stueck: Option<Stueck>) {
        let Some(stueck) = stueck else {
            if self.b.take().is_some()
                && let Some(s) = &self.spieler
            {
                s.verwerfen();
                self.plan = None;
            }
            self.wunsch = None;
            return;
        };
        if let Some(b) = &mut self.b
            && *b.id() == stueck.titel.id
            && !matches!(b.zustand, Zustand::Kaputt)
        {
            b.stueck = stueck;
            return;
        }
        if let Some(alt) = self.b.take()
            && matches!(alt.zustand, Zustand::Geladen)
        {
            if let Some(s) = &self.spieler {
                s.verwerfen();
            }
            self.b_davor = Some(alt.stueck);
        }
        self.plan = None;
        let deck = self.neues_deck(stueck);
        self.b = Some(deck);
        self.versorgen();
    }

    fn mischen(&mut self, wunsch: Mischwunsch) {
        if self.b.is_none() {
            return;
        }
        self.neuer_versuch();
        self.will_spielen = true;
        if !self.laeuft {
            // Der laufende Titel ist noch gar nicht da: direkt wechseln.
            if let Some(b) = self.b.take() {
                if let Some(s) = &self.spieler {
                    s.verwerfen();
                }
                self.aufruecken(b);
            }
        } else {
            self.wunsch = Some(wunsch);
        }
        self.versorgen();
    }

    fn planen(&mut self, dauer: Option<f64>) {
        if self.plan_dauer == dauer {
            return;
        }
        self.plan_dauer = dauer;
        if dauer.is_some() && self.plan.is_some_and(|(_, hand)| !hand) {
            self.plan = None;
        }
        self.planen_senden();
    }

    fn abbrechen(&mut self) {
        self.wunsch = None;
        if let Some(s) = &self.spieler {
            s.mischen_abbrechen();
        }
        self.plan = None;
        self.plan_dauer = None;
    }

    fn leeren(&mut self) {
        if let Some(s) = &self.spieler {
            s.pause(true);
        }
        self.ruhen();
        self.a = None;
        self.b = None;
        self.will_spielen = false;
        self.position = 0.0;
        self.netz_weg = false;
    }

    fn analyse(&mut self, id: &str, analyse: Arc<Analyse>) {
        let mut betroffen = false;
        for d in [&mut self.a, &mut self.b].into_iter().flatten() {
            if &**d.id() == id {
                d.stueck.analyse = Some(analyse.clone());
                betroffen = true;
            }
        }
        // Mit der neuen Kenntnis neu planen, solange noch nichts mischt.
        if betroffen && self.plan.is_some_and(|(_, hand)| !hand) {
            self.plan = None;
            self.planen_senden();
        }
    }

    fn aufwachen(&mut self) {
        if self.spieler.is_some() {
            self.ruhen();
            self.versorgen();
        }
    }

    fn pause(&mut self, an: bool) {
        self.will_spielen = !an && self.a.is_some();
        if let Some(s) = &self.spieler {
            s.pause(an);
        }
        if !an {
            self.ruhe = 0.0;
            self.neuer_versuch();
            self.versorgen();
        }
    }

    fn springen(&mut self, zeit: f64) {
        let Some(a) = &self.a else { return };
        if !zeit.is_finite() {
            return;
        }
        self.position = zeit.clamp(0.0, a.dauer());
        if self.laeuft
            && let Some(s) = &self.spieler
        {
            s.springen(self.position);
            self.sprung = Some((self.position, Instant::now()));
            self.plan = None;
            self.wunsch = None;
            self.planen_senden();
        }
    }

    fn lautstaerke(&mut self, wert: f64) {
        self.lautstaerke = wert;
        if let Some(s) = &self.spieler {
            s.lautstaerke(wert);
        }
    }

    fn ansage(&mut self, mono: Vec<f32>, rate: u32) {
        if self.will_spielen
            && let Some(s) = &self.spieler
        {
            s.ansage(mono, rate);
        }
    }

    fn stand(&self) -> Spielstand {
        let Some(a) = &self.a else {
            return Spielstand {
                tempo: 1.0,
                ..Spielstand::default()
            };
        };
        let mut stand = Spielstand {
            aktuell: Some(a.id().clone()),
            position: self.position,
            dauer: a.dauer(),
            naechster: self.b.as_ref().map(|b| b.id().clone()),
            naechster_bereit: false,
            naechste_position: self.b.as_ref().map_or(0.0, |b| b.stueck.ab),
            mischung: None,
            spielt: self.will_spielen,
            laedt: self.will_spielen && !self.laeuft,
            tempo: 1.0,
            ansage: false,
            baender: [0.0; 24],
            mischt_ab: None,
            mischdauer: self.plan_dauer.unwrap_or(0.0),
        };
        if let Some(s) = &self.spieler {
            let e = s.stand();
            stand.ansage = e.ansage;
            stand.baender = e.baender;
            if self.laeuft && e.aktuell.as_ref() == Some(a.id()) {
                stand.position = match self.sprung {
                    Some((ziel, wann))
                        if wann.elapsed() < SPRUNGZEIT && (e.position - ziel).abs() > 1.0 =>
                    {
                        ziel
                    }
                    _ => e.position,
                };
                if e.dauer > 0.0 {
                    stand.dauer = e.dauer;
                }
                stand.tempo = e.tempo;
                stand.laedt = e.laedt && self.will_spielen;
                stand.mischung = e.mischung;
                if let Some(b) = &self.b
                    && e.naechster.as_ref() == Some(b.id())
                {
                    stand.naechster_bereit = e.naechster_bereit;
                    stand.naechste_position = e.naechste_position;
                }
            }
        }
        if let Some((p, _)) = self.plan {
            stand.mischt_ab = stand.mischung.is_none().then_some(p.ab);
            stand.mischdauer = p.dauer;
        }
        stand
    }

    fn vorruecken(&mut self, dt: f64) -> Vec<Spielereignis> {
        self.antworten_holen();
        self.ereignisse_holen();
        self.geraet_pruefen();
        self.position = self.position_jetzt();
        self.netz_versuchen(dt);
        self.ruhe_pruefen(dt);
        self.versorgen();
        std::mem::take(&mut self.ereignisse)
    }
}

#[cfg(test)]
#[path = "tonwerk_tests.rs"]
mod tests;
