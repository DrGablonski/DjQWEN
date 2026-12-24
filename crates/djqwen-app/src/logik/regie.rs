//! Die Regie: hält die Warteschlange, die Mischung, die Regler und den Takt des Bären. Sie
//! nimmt alle Befehle entgegen und steuert das [`Spielwerk`]. Ohne AppKit.
//!
//! Die Liste führt `djqwen_dj::Schlange`. Während eines Übergangs bleibt das Ziel an ihrer
//! Spitze; nach außen gehört es zur Mischung und nicht mehr zu „Als Nächstes“.

use std::collections::HashSet;
use std::sync::Arc;

use djqwen_dj::schlange::{Schlange, Wiederholen as Art, ZIEL, Zustand};
pub use djqwen_dj::{Eintrag, Herkunft};
use djqwen_dj::{Filter, Regler, Vorschlag, begruendung};
use djqwen_modell::{Analyse, Kennung, Meldung, QuellenArt, Titel};
use serde::{Deserialize, Serialize};

use super::ansagen::{self, Ansageauftrag, Ansagen};
use super::beispiel;
use super::katalog::{Katalog, OHNE_ALBUM, OHNE_KUENSTLER};
use super::nachschub::{Nachschub, Nachschubauftrag, Wunschauftrag};
use super::spielwerk::{Fehlerart, Mischwunsch, Spielereignis, Spielstand, Spielwerk, Stueck};
use super::takt::{Musik, Taktgeber};
use super::uebergang::{DAUER_MIX, DAUER_SPRUNG, Stand, Uebergang};

/// So oft mischt die Vorschau mit Beispielen von selbst, damit man es sieht.
pub const BEISPIEL_AUTO_NACH: f64 = 40.0;
/// Mehr wird auf einmal nicht in die Liste genommen.
const HOECHSTENS: usize = 500;
/// Ab dieser Dauer einer Mischung greift der Bär an den Regler.
const MIXGRIFF_AB: f64 = 2.0;
/// Nach so vielen gescheiterten Titeln in Folge wird angehalten.
const FEHLER_HOECHSTENS: u32 = 3;
/// So lange bleibt die Meldung zu einem einzelnen Titel stehen (Sekunden).
const MELDUNG: f64 = 8.0;
/// Gehört ist ein Titel nach der Hälfte, spätestens nach vier Minuten.
const GEHOERT_SPAETESTENS: f64 = 240.0;
const GEWUENSCHT: &str = "Von dir ausgesucht";

/// Was nach dem Ende eines Titels noch einmal kommt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wiederholen {
    #[default]
    Aus,
    /// Gespielte Titel stellen sich hinten wieder an.
    Alle,
    /// Derselbe Titel beginnt von vorn.
    Einen,
}

/// Wann die Musik von selbst anhält.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Einschlafen {
    Minuten(u32),
    TitelEnde,
}

/// So lange blendet der Einschlaftimer am Ende aus (Sekunden).
const AUSBLENDEN_MINUTEN: f64 = 20.0;
const AUSBLENDEN_TITEL: f64 = 8.0;

/// Was sich geändert hat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ereignis {
    pub song: bool,
    pub liste: bool,
    pub uebergang: bool,
}

impl Ereignis {
    pub const ALLES: Self = Self {
        song: true,
        liste: true,
        uebergang: true,
    };
    pub const SONG: Self = Self {
        song: true,
        liste: false,
        uebergang: false,
    };
    pub const LISTE: Self = Self {
        song: false,
        liste: true,
        uebergang: false,
    };

    pub fn irgendwas(self) -> bool {
        self.song || self.liste || self.uebergang
    }

    fn dazu(&mut self, e: Self) {
        self.song |= e.song;
        self.liste |= e.liste;
        self.uebergang |= e.uebergang;
    }
}

/// Eine laufende Mischung, wie die Bühne sie zeigt.
#[derive(Clone, Debug)]
pub struct Mischung {
    pub ziel: Arc<Titel>,
    pub bild: Uebergang,
}

/// Was ein Wunsch außer der Liste verstellt.
#[derive(Clone, Debug, PartialEq)]
pub struct Wunschstand {
    energie: f64,
    neugier: f64,
    filter: Filter,
}

/// Was von einer Sitzung zur nächsten bleibt. Regler und Lautstärke stehen in den
/// Vorgaben.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sitzung {
    pub schlange: Zustand,
    pub position: f64,
    pub filter: Filter,
}

#[derive(Default)]
struct Auffuellen {
    faellig: bool,
    ersetzen: bool,
    unterwegs: bool,
    marke: u64,
}

pub struct Regie {
    katalog: Arc<Katalog>,
    werk: Box<dyn Spielwerk>,
    schlange: Schlange,
    mischung: Option<Mischung>,
    pub takt: Taktgeber,
    pub seit_wechsel: f64,
    /// Am Ende von selbst in den nächsten Titel mischen.
    pub automatisch: bool,
    /// Zusätzlich alle so viele Sekunden mischen (nur für die Beispiele).
    pub auto_nach: Option<f64>,
    pub dauer_mix: f64,
    lautstaerke: f64,
    pub energie: f64,
    pub neugier: f64,
    pub gerede: f64,
    pub ansagen_an: bool,
    /// Ortszeit für die Ansagen.
    pub stunde: Option<u8>,
    /// Die App holt Aufträge ab und rechnet sie im Hintergrund; sonst gleich.
    pub hintergrund: bool,
    filter: Filter,
    /// Was beim Spielwerk bereitliegt, samt Einstieg.
    vorbereitet: Option<(Kennung, f64)>,
    saat: u64,
    nach: Auffuellen,
    /// Die Liste war leer, als weitergeschaltet werden sollte.
    weiter_wenn_da: bool,
    /// Nach „Abbrechen“ wird dieser Eintrag nicht noch einmal von selbst gemischt.
    kein_automix: Option<u64>,
    /// Einschlaftimer samt verbleibender Sekunden.
    schlaf: Option<(Einschlafen, f64)>,
    /// Letzte Störung der Wiedergabe.
    pub fehler: Option<String>,
    fehler_rest: f64,
    fehler_folge: u32,
    /// So lange war der laufende Titel wirklich zu hören.
    gehoert: f64,
    /// Zuletzt gesehene Stelle im laufenden Titel.
    stelle: f64,
    begonnen: bool,
    gezaehlt: bool,
    meldungen: Vec<(Arc<Titel>, Meldung)>,
    ansagen: Ansagen,
    /// Wartezeit auf eine Mischung, die nicht beginnt.
    wartet: f64,
    vorgemerkt: Option<Sitzung>,
}

/// Platzhalter wie „Unbekannter Künstler“ werden nicht angesagt.
fn ohne_platzhalter(t: &Arc<Titel>) -> Arc<Titel> {
    let unbekannt =
        |s: &str| s.eq_ignore_ascii_case(OHNE_KUENSTLER) || s.eq_ignore_ascii_case(OHNE_ALBUM);
    if !unbekannt(&t.kuenstler) && !unbekannt(&t.album) {
        return t.clone();
    }
    let mut neu = Titel::clone(t);
    if unbekannt(&neu.kuenstler) {
        neu.kuenstler.clear();
    }
    if unbekannt(&neu.album) {
        neu.album.clear();
    }
    Arc::new(neu)
}

fn wuerfeln(saat: u64, text: &str) -> u64 {
    text.bytes().fold(saat ^ 0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Regie {
    pub fn neu(katalog: Arc<Katalog>, werk: Box<dyn Spielwerk>, saat: u64) -> Self {
        let mut r = Self {
            katalog,
            werk,
            schlange: Schlange::neu(saat),
            mischung: None,
            takt: Taktgeber::default(),
            seit_wechsel: 0.0,
            automatisch: true,
            auto_nach: None,
            dauer_mix: DAUER_MIX,
            lautstaerke: 0.7,
            energie: 0.5,
            neugier: 0.35,
            gerede: 0.25,
            ansagen_an: false,
            stunde: None,
            hintergrund: false,
            filter: Filter::default(),
            vorbereitet: None,
            saat,
            nach: Auffuellen::default(),
            weiter_wenn_da: false,
            kein_automix: None,
            schlaf: None,
            fehler: None,
            fehler_rest: 0.0,
            fehler_folge: 0,
            gehoert: 0.0,
            stelle: 0.0,
            begonnen: false,
            gezaehlt: false,
            meldungen: Vec::new(),
            ansagen: Ansagen::neu(saat),
            wartet: 0.0,
            vorgemerkt: None,
        };
        r.werk.lautstaerke(r.lautstaerke);
        r
    }

    /// Der feste Anfang der Vorschau mit Beispieldaten, angehalten bei 42 Sekunden.
    pub fn beispiel(katalog: Arc<Katalog>, werk: Box<dyn Spielwerk>) -> Self {
        let mut r = Self::neu(katalog, werk, 1);
        r.auto_nach = Some(BEISPIEL_AUTO_NACH);
        r.anfang_setzen();
        r
    }

    fn anfang_setzen(&mut self) {
        let Some(erster) = self.katalog.titel(&beispiel::titel_id(0)).cloned() else {
            self.starten(false);
            return;
        };
        self.schlange.spielen(erster.clone(), Herkunft::Dj, "");
        self.werk.spielen(self.stueck(&erster, 42.0));
        self.werk.pause(true);
        let mut basis = erster;
        for n in beispiel::ANFANG {
            if let Some(t) = self.katalog.titel(&beispiel::titel_id(n)).cloned() {
                let grund = self.grund(&basis, &t);
                self.schlange.einreihen([t.clone()], Herkunft::Dj, &grund);
                basis = t;
            }
        }
        self.vorbereiten_pruefen();
    }

    // --- Stand ------------------------------------------------------------------------

    pub fn katalog(&self) -> &Arc<Katalog> {
        &self.katalog
    }

    pub fn aktuell(&self) -> Option<&Arc<Titel>> {
        self.schlange.aktuell().map(|e| &e.titel)
    }

    /// So viele Einträge an der Spitze gehören schon zur Mischung.
    fn versatz(&self) -> usize {
        usize::from(self.mischt() && !self.schlange.kommend().is_empty())
    }

    /// Was als Nächstes kommt, der Reihe nach.
    pub fn kommend(&self) -> &[Eintrag] {
        &self.schlange.kommend()[self.versatz()..]
    }

    pub fn lieder(&self) -> Vec<Kennung> {
        self.kommend().iter().map(|e| e.titel.id.clone()).collect()
    }

    /// Alles Gespielte, ältestes zuerst.
    pub fn gespielt(&self) -> Vec<Kennung> {
        self.schlange
            .verlauf()
            .map(|e| e.titel.id.clone())
            .collect()
    }

    /// Der zuletzt gespielte Titel.
    pub fn voriger(&self) -> Option<&Kennung> {
        self.schlange.verlauf().next_back().map(|e| &e.titel.id)
    }

    /// Gilt gerade eine Einschränkung aus einem Wunsch („nur noch …“)?
    pub fn eingeschraenkt(&self) -> bool {
        self.filter != Filter::default()
    }

    pub fn mischung(&self) -> Option<&Mischung> {
        self.mischung.as_ref()
    }

    pub fn mischt(&self) -> bool {
        self.mischung
            .as_ref()
            .is_some_and(|m| !m.bild.wird_abgebrochen())
    }

    pub fn stand(&self) -> Spielstand {
        self.werk.stand()
    }

    pub fn spielt(&self) -> bool {
        self.werk.stand().spielt
    }

    /// Wird gerade geladen (Server, Datei)?
    pub fn laedt(&self) -> bool {
        self.werk.stand().laedt
    }

    /// 24 Frequenzbänder des gerade Hörbaren.
    pub fn baender(&self) -> [f32; 24] {
        self.werk.stand().baender
    }

    pub fn ansage_laeuft(&self) -> bool {
        self.werk.stand().ansage
    }

    /// Abspieltempo des laufenden Titels, 1,0 = normal.
    pub fn tempo(&self) -> f64 {
        self.werk.stand().tempo
    }

    /// Der Titel, der als Nächstes kommt bzw. gerade hereingemischt wird.
    pub fn naechster_titel(&self) -> Option<Arc<Titel>> {
        if let Some(m) = &self.mischung {
            return Some(m.ziel.clone());
        }
        self.schlange.kommend().first().map(|e| e.titel.clone())
    }

    pub fn position(&self) -> f64 {
        self.werk.stand().position
    }

    /// Position im kommenden Titel.
    pub fn position_ziel(&self) -> f64 {
        self.werk.stand().naechste_position
    }

    pub fn dauer(&self) -> f64 {
        self.werk.stand().dauer
    }

    pub fn lautstaerke(&self) -> f64 {
        self.lautstaerke
    }

    pub fn lautstaerke_setzen(&mut self, wert: f64) {
        self.lautstaerke = wert.clamp(0.0, 1.0);
        self.werk.lautstaerke(self.lautstaerke);
    }

    // --- Kleine Helfer ----------------------------------------------------------------

    fn stueck(&self, t: &Arc<Titel>, ab: f64) -> Stueck {
        Stueck {
            analyse: self.katalog.analyse(&t.id),
            titel: t.clone(),
            ab,
        }
    }

    fn einstieg(&self, t: &Titel) -> f64 {
        self.katalog.analyse(&t.id).map_or(0.0, |a| a.einstieg)
    }

    fn grund(&self, vorher: &Titel, t: &Titel) -> String {
        let analysen = |id: &str| self.katalog.analyse(id);
        begruendung(vorher, t, &analysen)
    }

    fn regler(&self) -> Regler {
        Regler {
            energie: self.energie,
            neugier: self.neugier,
        }
    }

    fn bis_titelende(&self) -> bool {
        matches!(self.schlaf, Some((Einschlafen::TitelEnde, _)))
    }

    fn melden(&mut self, text: impl Into<String>, dauer: f64) {
        self.fehler = Some(text.into());
        self.fehler_rest = dauer;
    }

    fn meldung_loeschen(&mut self) {
        self.fehler = None;
        self.fehler_folge = 0;
    }

    /// Die Schlange ändern, ohne das Ziel der Mischung an ihrer Spitze anzutasten.
    fn ohne_ziel<R>(&mut self, f: impl FnOnce(&mut Schlange) -> R) -> R {
        let ziel = (self.versatz() > 0).then(|| self.schlange.kommend()[0].clone());
        if ziel.is_some() {
            self.schlange.entfernen(0);
        }
        let r = f(&mut self.schlange);
        if let Some(z) = ziel {
            self.schlange.einfuegen(0, [z.titel], z.herkunft, &z.grund);
        }
        r
    }

    // --- Liste füllen und vorbereiten -------------------------------------------------

    fn nachfuellen(&mut self) {
        if self.aktuell().is_none() {
            return;
        }
        let genug = self.schlange.kommend().len() >= ZIEL + self.versatz()
            || self.schlange.wiederholung() == Art::Alles;
        if genug && !self.nach.ersetzen {
            return;
        }
        self.nach.faellig = true;
        if !self.hintergrund
            && let Some(a) = self.nachschub_holen()
        {
            self.nachschub(a.ausfuehren());
        }
    }

    /// Der nächste Auftrag zum Auffüllen, falls einer ansteht.
    pub fn nachschub_holen(&mut self) -> Option<Nachschubauftrag> {
        if !self.nach.faellig || self.nach.unterwegs {
            return None;
        }
        self.nach.faellig = false;
        self.nach.unterwegs = true;
        Some(Nachschubauftrag {
            schlange: self.schlange.clone(),
            katalog: self.katalog.clone(),
            regler: self.regler(),
            filter: self.filter.clone(),
            ziel: ZIEL + self.versatz(),
            ersetzen: std::mem::take(&mut self.nach.ersetzen),
            marke: self.nach.marke,
        })
    }

    pub fn nachschub(&mut self, n: Nachschub) -> Ereignis {
        self.nach.unterwegs = false;
        if n.marke != self.nach.marke {
            // Inzwischen gelten andere Regler: neu rechnen.
            self.nach.faellig = true;
            self.nach.ersetzen |= n.ersetzen;
            return Ereignis::default();
        }
        if n.ersetzen {
            let von = self.versatz();
            for i in (von..self.schlange.kommend().len()).rev() {
                if self.schlange.kommend()[i].ersetzbar() {
                    self.schlange.entfernen(i);
                }
            }
        }
        let ziel = ZIEL + self.versatz();
        for (titel, grund) in n.neu {
            let da = self
                .schlange
                .aktuell()
                .into_iter()
                .chain(self.schlange.kommend())
                .any(|e| e.titel.id == titel.id);
            if self.schlange.kommend().len() >= ziel {
                break;
            }
            if !da && let Some(t) = self.katalog.titel(&titel.id).cloned() {
                self.schlange.einreihen([t], Herkunft::Dj, &grund);
            }
        }
        self.vorbereiten_pruefen();
        if std::mem::take(&mut self.weiter_wenn_da) && !self.kommend().is_empty() {
            let mut e = self.weiter();
            e.liste = true;
            return e;
        }
        Ereignis::LISTE
    }

    /// Dem Spielwerk den Kopf der Liste als Nachfolger geben.
    fn vorbereiten_pruefen(&mut self) {
        if self.mischt() || self.aktuell().is_none() {
            return;
        }
        let kopf = self
            .schlange
            .kommend()
            .first()
            .filter(|_| self.schlange.wiederholung() != Art::Eins && !self.bis_titelende())
            .map(|e| e.titel.clone());
        let soll = kopf.as_ref().map(|t| (t.id.clone(), self.einstieg(t)));
        if soll != self.vorbereitet {
            let stueck = kopf.map(|t| {
                let ab = self.einstieg(&t);
                self.stueck(&t, ab)
            });
            self.werk.vorbereiten(stueck);
            self.vorbereitet = soll;
        }
        let nummer = self.schlange.aktuell().map(|e| e.nummer);
        let auto = self.automatisch
            && self.schlange.wiederholung() != Art::Eins
            && !self.bis_titelende()
            && self.kein_automix != nummer;
        self.werk.planen(auto.then_some(self.dauer_mix));
    }

    fn fertig(&mut self) {
        self.nachfuellen();
        self.vorbereiten_pruefen();
    }

    // --- Titelwechsel -----------------------------------------------------------------

    /// Zählung für den neuen Titel beginnen.
    fn neuer_titel(&mut self) {
        self.seit_wechsel = 0.0;
        self.gehoert = 0.0;
        self.stelle = 0.0;
        self.begonnen = false;
        self.gezaehlt = false;
        self.kein_automix = None;
        self.wartet = 0.0;
        self.ansagen.sofort = false;
    }

    /// Dem Server sagen, wo der bisherige Titel stehen blieb.
    fn abgeloest(&mut self) {
        if self.begonnen
            && let Some(t) = self.aktuell().cloned()
        {
            // Der Ton ist vielleicht schon beim neuen Titel: die gemerkte Stelle gilt.
            let position = self.stelle;
            self.meldungen.push((t, Meldung::Beendet { position }));
            self.begonnen = false;
        }
    }

    /// Zum Kopf der Liste weiterschalten.
    fn auf_kopf(&mut self) {
        self.abgeloest();
        self.schlange.weiter(false);
        self.neuer_titel();
    }

    /// Der Ton spielt jetzt diesen Titel.
    fn wechseln_zu(&mut self, id: &Kennung) {
        if self.aktuell().is_some_and(|t| t.id == *id) {
            return;
        }
        let stelle = self
            .schlange
            .kommend()
            .iter()
            .position(|e| e.titel.id == *id);
        match stelle {
            Some(i) => {
                if i > 0 {
                    self.schlange.verschieben(i, 0);
                }
                self.auf_kopf();
            }
            None => {
                if let Some(t) = self.katalog.titel(id).cloned() {
                    self.abgeloest();
                    self.schlange.spielen(t, Herkunft::Dj, "");
                    self.neuer_titel();
                }
            }
        }
    }

    /// Den laufenden Eintrag ohne Übergang auflegen.
    fn auflegen(&mut self, ab: f64, spielt: bool) {
        let Some(t) = self.aktuell().cloned() else {
            return;
        };
        let stueck = self.stueck(&t, ab);
        if spielt {
            self.werk.spielen(stueck);
        } else {
            self.werk.bereitlegen(stueck);
        }
        self.vorbereitet = None;
    }

    /// In den Kopf der Liste mischen.
    fn beginnen(&mut self, ab: f64, dauer: f64) -> Ereignis {
        let Some(ziel) = self.schlange.kommend().first().map(|e| e.titel.clone()) else {
            return Ereignis::default();
        };
        let soll = Some((ziel.id.clone(), ab));
        if self.vorbereitet != soll {
            self.werk.vorbereiten(Some(self.stueck(&ziel, ab)));
            self.vorbereitet = soll;
        }
        self.werk.mischen(Mischwunsch {
            dauer,
            sofort: true,
        });
        self.werk.pause(false);
        self.kein_automix = None;
        self.wartet = 0.0;
        self.mischung = Some(Mischung {
            ziel,
            bild: Uebergang::neu(dauer),
        });
        self.nachfuellen();
        Ereignis {
            uebergang: true,
            liste: true,
            song: false,
        }
    }

    /// „Jetzt mixen“: in den nächsten Titel überblenden.
    pub fn mixen(&mut self) -> Ereignis {
        if self.mischung.is_some() || self.aktuell().is_none() {
            return Ereignis::default();
        }
        let Some(ziel) = self.schlange.kommend().first().map(|e| e.titel.clone()) else {
            return Ereignis::default();
        };
        let ab = self.einstieg(&ziel);
        self.beginnen(ab, self.dauer_mix)
    }

    fn zuruecknehmen(&mut self) -> bool {
        if !self.mischt() {
            return false;
        }
        if let Some(m) = &mut self.mischung {
            m.bild.abbrechen();
        }
        self.werk.abbrechen();
        true
    }

    /// Die laufende Mischung zurücknehmen; der Titel kommt wieder nach vorn.
    pub fn abbrechen(&mut self) -> Ereignis {
        if !self.zuruecknehmen() {
            return Ereignis::default();
        }
        self.kein_automix = self.schlange.aktuell().map(|e| e.nummer);
        self.vorbereiten_pruefen();
        Ereignis {
            uebergang: true,
            liste: true,
            song: false,
        }
    }

    /// Einen laufenden Übergang sofort zu Ende führen.
    fn abschliessen(&mut self) {
        let Some(m) = self.mischung.take() else {
            return;
        };
        self.vorbereitet = None;
        if m.bild.wird_abgebrochen() {
            return;
        }
        let stand = self.werk.stand();
        self.wechseln_zu(&m.ziel.id);
        self.auflegen(stand.naechste_position, stand.spielt);
    }

    /// Diesen Titel an die Spitze der Liste holen.
    fn nach_vorn(&mut self, t: Arc<Titel>) {
        match self
            .schlange
            .kommend()
            .iter()
            .position(|e| e.titel.id == t.id)
        {
            Some(0) => {}
            Some(i) => {
                self.schlange.verschieben(i, 0);
            }
            None => {
                self.schlange
                    .als_naechstes([t], Herkunft::Nutzer, GEWUENSCHT);
            }
        }
    }

    /// Einen bestimmten Titel spielen.
    pub fn spiele(&mut self, id: &str) -> Ereignis {
        let Some(t) = self.katalog.titel(id).cloned() else {
            return Ereignis::default();
        };
        self.meldung_loeschen();
        self.weiter_wenn_da = false;
        self.abschliessen();
        let e = match self.aktuell() {
            Some(a) if a.id == t.id => {
                self.werk.pause(false);
                Ereignis::SONG
            }
            Some(_) => {
                self.nach_vorn(t);
                self.beginnen(0.0, DAUER_SPRUNG)
            }
            None => {
                self.schlange.spielen(t, Herkunft::Nutzer, GEWUENSCHT);
                self.neuer_titel();
                self.auflegen(0.0, true);
                self.fertig();
                Ereignis::ALLES
            }
        };
        self.vorbereiten_pruefen();
        e
    }

    /// Den ersten Titel spielen, die übrigen direkt danach.
    pub fn spiele_reihe(&mut self, ids: &[Kennung]) -> Ereignis {
        let Some((erster, rest)) = ids.split_first() else {
            return Ereignis::default();
        };
        let mut e = self.spiele(erster);
        if !rest.is_empty() {
            e.dazu(self.einreihen(rest, true));
        }
        e
    }

    fn einreihen(&mut self, ids: &[Kennung], vorn: bool) -> Ereignis {
        let laeuft = self.aktuell().map(|t| t.id.clone());
        let ziel = self
            .mischung
            .as_ref()
            .filter(|_| self.mischt())
            .map(|m| m.ziel.id.clone());
        let mut gesehen = HashSet::new();
        let neu: Vec<Arc<Titel>> = ids
            .iter()
            .filter(|i| laeuft.as_ref() != Some(i) && ziel.as_ref() != Some(i))
            .filter_map(|i| self.katalog.titel(i).cloned())
            .filter(|t| gesehen.insert(t.id.clone()))
            .take(HOECHSTENS)
            .collect();
        if neu.is_empty() {
            return Ereignis::default();
        }
        // Als „Album“ eingereiht, damit „Alle wiederholen“ die ganze Folge kennt.
        let herkunft = if neu.len() > 1 {
            Herkunft::Album
        } else {
            Herkunft::Nutzer
        };
        self.ohne_ziel(|s| {
            let weg: Vec<u64> = s
                .kommend()
                .iter()
                .filter(|e| gesehen.contains(&e.titel.id))
                .map(|e| e.nummer)
                .collect();
            for n in weg {
                s.entfernen_nummer(n);
            }
            if vorn {
                s.einfuegen(0, neu, herkunft, GEWUENSCHT);
            } else {
                s.einreihen(neu, herkunft, GEWUENSCHT);
            }
        });
        self.vorbereiten_pruefen();
        Ereignis::LISTE
    }

    /// Gleich nach dem laufenden Titel.
    pub fn als_naechstes(&mut self, ids: &[Kennung]) -> Ereignis {
        if self.aktuell().is_none() {
            return self.spiele_reihe(ids);
        }
        self.einreihen(ids, true)
    }

    pub fn ans_ende(&mut self, ids: &[Kennung]) -> Ereignis {
        if self.aktuell().is_none() {
            return self.spiele_reihe(ids);
        }
        self.einreihen(ids, false)
    }

    pub fn weiter(&mut self) -> Ereignis {
        self.abschliessen();
        if self.aktuell().is_none() {
            return Ereignis::default();
        }
        if self.schlange.kommend().is_empty() {
            if self.schlange.wiederholung() == Art::Alles {
                self.auflegen(0.0, true);
                return Ereignis::SONG;
            }
            self.weiter_wenn_da = true;
            self.nachfuellen();
            return Ereignis::default();
        }
        let e = self.beginnen(0.0, DAUER_SPRUNG);
        self.vorbereiten_pruefen();
        e
    }

    /// Zurück: erst an den Anfang, dann zum vorigen Titel.
    pub fn zurueck(&mut self) -> Ereignis {
        self.weiter_wenn_da = false;
        self.abschliessen();
        if self.position() > 4.0 || self.voriger().is_none() {
            self.springen(0.0);
            return Ereignis::SONG;
        }
        let spielt = self.spielt();
        self.abgeloest();
        self.schlange.zurueck();
        self.neuer_titel();
        self.auflegen(0.0, spielt);
        self.vorbereiten_pruefen();
        Ereignis {
            song: true,
            liste: true,
            uebergang: false,
        }
    }

    /// Wiedergabe oder Pause.
    pub fn umschalten(&mut self) -> Ereignis {
        self.weiter_wenn_da = false;
        if self.aktuell().is_none() {
            self.starten(true);
            return Ereignis::ALLES;
        }
        let stand = self.werk.stand();
        if !stand.spielt {
            self.meldung_loeschen();
            if stand.dauer > 0.0 && stand.position >= stand.dauer - 0.1 {
                self.werk.springen(0.0);
            }
        }
        self.werk.pause(stand.spielt);
        Ereignis::SONG
    }

    pub fn springen(&mut self, zeit: f64) {
        // Wer springt, will keinen Übergang mehr; später darf er wieder kommen.
        self.zuruecknehmen();
        self.kein_automix = None;
        self.werk.springen(zeit);
    }

    /// Wenn noch nichts läuft: einen Titel auflegen und die Liste füllen.
    pub fn starten(&mut self, spielt: bool) {
        if self.aktuell().is_some() || self.katalog.ist_leer() {
            return;
        }
        if self.schlange.kommend().is_empty() {
            let n = self.katalog.anzahl() as u64;
            let stelle = (wuerfeln(self.saat, "anfang") % n) as u32;
            let t = self.katalog.titel_an(stelle).clone();
            self.schlange.spielen(t, Herkunft::Dj, "Zum Start");
        } else {
            self.schlange.weiter(false);
        }
        self.neuer_titel();
        self.auflegen(0.0, spielt);
        self.ansagen.sofort = spielt;
        self.fertig();
    }

    // --- Bestand und Sitzung ----------------------------------------------------------

    /// Ein neuer Bestand (nach dem Abgleich): Verschwundenes fliegt aus der Liste, der
    /// laufende Titel spielt weiter.
    pub fn katalog_setzen(&mut self, katalog: Arc<Katalog>) -> Ereignis {
        if katalog.ist_leer() {
            self.katalog = katalog;
            self.leeren();
            return Ereignis::ALLES;
        }
        let laufend = self.schlange.aktuell().cloned();
        let zustand = self.schlange.sichern();
        self.katalog = katalog;
        self.saat = self.saat.wrapping_add(1);
        self.schlange = Schlange::laden(&zustand, &self.katalog.bestand, self.saat);
        if self.schlange.aktuell().is_none()
            && let Some(a) = laufend
        {
            self.schlange.spielen(a.titel, a.herkunft, &a.grund);
        }
        if self.mischung.as_ref().is_some_and(|m| {
            self.schlange
                .kommend()
                .first()
                .is_none_or(|e| e.titel.id != m.ziel.id)
        }) {
            self.zuruecknehmen();
        }
        self.nach.marke += 1;
        if self.aktuell().is_none() {
            let gemerkt = self.vorgemerkt.take();
            if !gemerkt.is_some_and(|s| self.sitzung_laden(&s)) {
                self.starten(false);
            }
        } else {
            self.fertig();
        }
        Ereignis::ALLES
    }

    /// Der Stand zum Speichern.
    pub fn sitzung(&self) -> Option<Sitzung> {
        self.aktuell()?;
        Some(Sitzung {
            schlange: self.schlange.sichern(),
            position: self.position(),
            filter: self.filter.clone(),
        })
    }

    /// Wird beim nächsten Bestand geladen, falls dann noch nichts läuft.
    pub fn sitzung_vormerken(&mut self, sitzung: Sitzung) {
        self.vorgemerkt = Some(sitzung);
    }

    /// Angehalten an der gemerkten Stelle bereitlegen.
    fn sitzung_laden(&mut self, s: &Sitzung) -> bool {
        let schlange = Schlange::laden(&s.schlange, &self.katalog.bestand, self.saat);
        let Some(titel) = schlange.aktuell().map(|e| e.titel.clone()) else {
            return false;
        };
        self.schlange = schlange;
        self.filter = s.filter.clone();
        self.neuer_titel();
        let ganz = titel.dauer > 0.0 && s.position > titel.dauer - 5.0;
        let ab = if ganz || !s.position.is_finite() {
            0.0
        } else {
            s.position.max(0.0)
        };
        self.auflegen(ab, false);
        self.fertig();
        true
    }

    fn leeren(&mut self) {
        self.werk.leeren();
        let (zufall, art) = (self.schlange.ist_zufall(), self.schlange.wiederholung());
        self.schlange = Schlange::neu(self.saat);
        self.schlange.zufall(zufall);
        self.schlange.wiederholen(art);
        self.mischung = None;
        self.vorbereitet = None;
        self.weiter_wenn_da = false;
        self.nach.marke += 1;
        self.nach.faellig = false;
        self.ansagen.verwerfen();
        self.neuer_titel();
    }

    /// Eine Quelle wurde entfernt: ihre Titel verschwinden, auch der laufende.
    pub fn vergessen(&mut self, art: QuellenArt) {
        let weg = |t: &Titel| t.quelle() == Some(art);
        if self.aktuell().is_some_and(|t| weg(t))
            || self.mischung.as_ref().is_some_and(|m| weg(&m.ziel))
        {
            self.leeren();
        }
    }

    /// Ein neues Analyseergebnis: Anzeige und Mischplan sollen es kennen.
    pub fn analyse_neu(&mut self, id: &Kennung, analyse: Analyse) {
        self.katalog.analyse_setzen(id, analyse);
        if let Some(a) = self.katalog.analyse(id) {
            self.werk.analyse(id, a);
        }
        self.vorbereiten_pruefen();
    }

    /// Nach dem Ruhezustand des Rechners.
    pub fn aufwachen(&mut self) {
        self.werk.aufwachen();
    }

    /// Was an Server und Verlauf zu melden ist.
    pub fn meldungen(&mut self) -> Vec<(Arc<Titel>, Meldung)> {
        std::mem::take(&mut self.meldungen)
    }

    /// Beim Beenden: den laufenden Titel abmelden.
    pub fn verabschieden(&mut self) -> Vec<(Arc<Titel>, Meldung)> {
        self.abgeloest();
        self.meldungen()
    }

    // --- Ereignisse -------------------------------------------------------------------

    fn folgen(&mut self, ereignis: Spielereignis) -> Ereignis {
        match ereignis {
            Spielereignis::Gewechselt(id) => {
                if self.aktuell().is_some_and(|t| t.id == id) {
                    return Ereignis::default();
                }
                self.mischung = None;
                self.vorbereitet = None;
                self.wechseln_zu(&id);
                self.takt.uebergang_fertig();
                self.fertig();
                Ereignis::ALLES
            }
            Spielereignis::Beendet(id) => {
                if self.aktuell().is_none_or(|t| t.id != id) {
                    return Ereignis::default();
                }
                self.zu_ende()
            }
            Spielereignis::Fehler { kennung, text, art } => self.gescheitert(kennung, text, art),
            Spielereignis::Behalten {
                gescheitert,
                laeuft,
                text,
            } => {
                self.mischung = None;
                self.vorbereitet = None;
                if self.voriger() == Some(&laeuft) {
                    self.schlange.zurueck();
                    self.neuer_titel();
                } else {
                    self.wechseln_zu(&laeuft);
                }
                // Nicht gleich noch einmal in denselben Titel mischen.
                let weg: Vec<u64> = self
                    .kommend()
                    .iter()
                    .filter(|e| e.titel.id == gescheitert)
                    .map(|e| e.nummer)
                    .collect();
                for n in weg {
                    self.schlange.entfernen_nummer(n);
                }
                // Der Titel läuft schon länger: nicht noch einmal als begonnen melden.
                self.begonnen = true;
                self.melden(&text, MELDUNG);
                self.fertig();
                Ereignis::ALLES
            }
            Spielereignis::Verbunden => {
                self.fehler = None;
                Ereignis::SONG
            }
            Spielereignis::GeraetWeg => {
                self.werk.pause(true);
                self.melden("Ausgabegerät entfernt, angehalten.", MELDUNG);
                Ereignis::SONG
            }
        }
    }

    /// Der Titel ist aus und nichts folgte von selbst.
    fn zu_ende(&mut self) -> Ereignis {
        self.mischung = None;
        self.vorbereitet = None;
        if self.bis_titelende() {
            // Der nächste Titel liegt angehalten bereit.
            self.schlaf = None;
            if self.schlange.kommend().is_empty() {
                self.werk.pause(true);
            } else {
                self.auf_kopf();
                self.auflegen(0.0, false);
                self.fertig();
            }
            self.werk.lautstaerke(self.lautstaerke);
            return Ereignis::ALLES;
        }
        let art = self.schlange.wiederholung();
        if art == Art::Eins || (art == Art::Alles && self.schlange.kommend().is_empty()) {
            self.abgeloest();
            self.neuer_titel();
            self.auflegen(0.0, true);
            Ereignis::SONG
        } else if self.schlange.kommend().is_empty() {
            self.abgeloest();
            self.weiter_wenn_da = true;
            self.nachfuellen();
            Ereignis::SONG
        } else {
            self.auf_kopf();
            self.auflegen(0.0, true);
            self.fertig();
            Ereignis::ALLES
        }
    }

    fn gescheitert(&mut self, kennung: Option<Kennung>, text: String, art: Fehlerart) -> Ereignis {
        match art {
            Fehlerart::Netz => {
                self.melden(text, f64::INFINITY);
                return Ereignis::SONG;
            }
            Fehlerart::Zugang => {
                self.werk.pause(true);
                self.melden(text, f64::INFINITY);
                return Ereignis::SONG;
            }
            Fehlerart::Titel => {}
        }
        self.fehler_folge += 1;
        self.melden(text, MELDUNG);
        if self.fehler_folge >= FEHLER_HOECHSTENS {
            self.zuruecknehmen();
            self.werk.pause(true);
            self.melden(
                "Mehrere Titel ließen sich nicht abspielen. Ich halte an.",
                f64::INFINITY,
            );
            self.fehler_folge = 0;
            return Ereignis::ALLES;
        }
        let Some(id) = kennung else {
            return Ereignis::SONG;
        };
        if self.aktuell().is_some_and(|t| t.id == id) {
            let spielt = self.spielt();
            self.mischung = None;
            if self.schlange.kommend().is_empty() {
                self.werk.pause(true);
                self.weiter_wenn_da = spielt;
                self.nachfuellen();
                return Ereignis::SONG;
            }
            self.auf_kopf();
            self.auflegen(0.0, spielt);
            self.fertig();
            return Ereignis::ALLES;
        }
        if self.mischung.as_ref().is_some_and(|m| m.ziel.id == id) {
            self.werk.abbrechen();
            self.mischung = None;
        }
        let weg: Vec<u64> = self
            .schlange
            .kommend()
            .iter()
            .filter(|e| e.titel.id == id)
            .map(|e| e.nummer)
            .collect();
        for n in weg {
            self.schlange.entfernen_nummer(n);
        }
        self.vorbereitet = None;
        self.fertig();
        Ereignis {
            song: true,
            liste: true,
            uebergang: true,
        }
    }

    // --- Zeit -------------------------------------------------------------------------

    /// Gehörtes zählen und melden.
    fn zaehlen(&mut self, dt: f64) {
        self.gehoert += dt;
        let Some(t) = self.aktuell().cloned() else {
            return;
        };
        if self.gehoert > 3.0 {
            self.fehler_folge = 0;
        }
        if !self.begonnen && self.gehoert > 0.5 {
            self.begonnen = true;
            self.meldungen.push((t.clone(), Meldung::Begonnen));
        }
        let dauer = self.dauer();
        if !self.gezaehlt && dauer > 0.0 && self.gehoert >= (dauer / 2.0).min(GEHOERT_SPAETESTENS) {
            self.gezaehlt = true;
            self.meldungen.push((t, Meldung::Gehoert));
        }
    }

    /// Was der Bär zum Tanzen wissen muss.
    fn taktmusik(&self) -> Musik {
        let stand = self.werk.stand();
        // Ab der Mitte der Mischung gilt das Raster des neuen Titels.
        let (titel, position) = match &self.mischung {
            Some(m) if m.bild.kante() < 0.5 => (Some(&m.ziel), stand.naechste_position),
            _ => (self.aktuell(), stand.position),
        };
        let analyse = titel.and_then(|t| self.katalog.analyse(&t.id));
        let tempo = if stand.tempo > 0.0 { stand.tempo } else { 1.0 };
        Musik {
            bpm: titel
                .and_then(|t| self.katalog.bpm(t))
                // Ohne Angabe zählt der Abstand der ersten Schläge (handgespielt).
                .or_else(|| {
                    let a = analyse.as_ref().filter(|a| a.schlaege.len() > 1)?;
                    Some(60.0 / (a.zeit(1.0) - a.zeit(0.0)).max(0.2))
                })
                .map(|b| b * tempo),
            schlag: analyse
                .as_ref()
                .filter(|a| !a.schlaege.is_empty() || a.taktfest())
                .map(|a| a.schlag(position)),
            spielt: stand.spielt && !stand.laedt,
            // Ein kurzer Schnitt ist vorbei, ehe der Griff zum Regler zu sehen wäre.
            mischt: self.mischt()
                && self
                    .mischung
                    .as_ref()
                    .is_some_and(|m| m.bild.dauer >= MIXGRIFF_AB),
            ansage: stand.ansage,
            energie: analyse.map_or(0.0, |a| a.energie),
        }
    }

    /// Zeit weiterzählen.
    pub fn vorruecken(&mut self, dt: f64) -> Ereignis {
        let mut e = Ereignis::default();
        let stand = self.werk.stand();
        let spielt = stand.spielt;
        let musik = self.taktmusik();
        let neue_schleife = self.takt.vorruecken(dt, &musik);
        if spielt && !stand.laedt {
            self.seit_wechsel += dt;
            if stand.aktuell.as_ref() == self.aktuell().map(|t| &t.id) {
                self.stelle = stand.position;
            }
            self.zaehlen(dt);
        }
        // Vor der Uhr: ein abgeschaltetes Mischen darf nicht noch einmal auslösen.
        self.vorbereiten_pruefen();
        for ereignis in self.werk.vorruecken(dt) {
            e.dazu(self.folgen(ereignis));
        }
        e.dazu(self.schlafen(dt));
        self.mischung_fuehren(dt, &mut e);
        // Nur die Beispiele: möglichst auf den Schleifenanfang.
        let faellig = self.auto_nach.is_some_and(|s| {
            self.seit_wechsel >= s - 4.0 && (neue_schleife || self.seit_wechsel >= s)
        });
        if faellig
            && self.spielt()
            && self.automatisch
            && self.schlange.wiederholung() != Art::Eins
            && !self.bis_titelende()
            && self.mischung.is_none()
        {
            e.dazu(self.mixen());
        }
        self.vorbereiten_pruefen();
        self.ansagen_fuehren();
        if self.fehler.is_some() {
            self.fehler_rest -= dt;
            if self.fehler_rest <= 0.0 {
                self.fehler = None;
                e.song = true;
            }
        }
        e
    }

    /// Das Bild der Mischung dem Ton nachführen.
    fn mischung_fuehren(&mut self, dt: f64, e: &mut Ereignis) {
        let stand = self.werk.stand();
        match &mut self.mischung {
            // Der Ton hat von selbst zu mischen begonnen.
            None => {
                // Nach „Abbrechen“ blendet der Ton noch kurz zurück: keine neue Mischung.
                if stand.mischung.is_some()
                    && self.kein_automix != self.schlange.aktuell().map(|e| e.nummer)
                    && let Some(kopf) = self.schlange.kommend().first()
                    && stand.naechster.as_ref() == Some(&kopf.titel.id)
                {
                    let dauer = if stand.mischdauer > 0.0 {
                        stand.mischdauer
                    } else {
                        self.dauer_mix
                    };
                    self.mischung = Some(Mischung {
                        ziel: kopf.titel.clone(),
                        bild: Uebergang::neu(dauer),
                    });
                    self.wartet = 0.0;
                    e.uebergang = true;
                    e.liste = true;
                    self.nachfuellen();
                }
            }
            Some(m) if m.bild.wird_abgebrochen() => {
                // Das Zurückfahren läuft auch bei Pause.
                if m.bild.vorruecken(dt) == Stand::Verworfen {
                    self.mischung = None;
                    self.seit_wechsel = 0.0;
                    self.vorbereiten_pruefen();
                    e.uebergang = true;
                }
            }
            Some(m) => {
                if let Some(p) = stand.mischung {
                    m.bild.setzen(p);
                    self.wartet = 0.0;
                } else if stand.spielt && !stand.laedt {
                    // Ein Befehl ging verloren (Ausgabe neu geöffnet): noch einmal.
                    self.wartet += dt;
                    if self.wartet > 15.0 {
                        self.wartet = 0.0;
                        let dauer = m.bild.dauer;
                        self.werk.mischen(Mischwunsch {
                            dauer,
                            sofort: true,
                        });
                    }
                }
            }
        }
    }

    /// Den Einschlaftimer weiterzählen und am Ende sanft ausblenden.
    fn schlafen(&mut self, dt: f64) -> Ereignis {
        let Some((art, rest)) = self.schlaf else {
            return Ereignis::default();
        };
        let stand = self.werk.stand();
        let (rest, blende) = match art {
            Einschlafen::Minuten(_) => {
                self.schlaf = Some((art, rest - dt));
                (rest - dt, AUSBLENDEN_MINUTEN)
            }
            // Das Ende selbst meldet das Spielwerk.
            Einschlafen::TitelEnde => ((stand.dauer - stand.position).max(0.1), AUSBLENDEN_TITEL),
        };
        if rest <= 0.0 {
            self.werk.pause(true);
            self.schlaf = None;
            self.werk.lautstaerke(self.lautstaerke);
            return Ereignis::SONG;
        }
        if stand.spielt && rest < blende {
            self.werk.lautstaerke(self.lautstaerke * rest / blende);
        }
        Ereignis::default()
    }

    // --- Ansagen ----------------------------------------------------------------------

    fn ansage_lage(&self, vorher: Option<Arc<Titel>>, e: &Eintrag) -> Ansageauftrag {
        let tempo = vorher
            .as_ref()
            .and_then(|v| self.katalog.bpm(v))
            .zip(self.katalog.bpm(&e.titel));
        Ansageauftrag {
            marke: 0,
            text: String::new(),
            titel: ohne_platzhalter(&e.titel),
            vorher: vorher.map(|v| ohne_platzhalter(&v)),
            wunsch: e.grund == "Gewünscht",
            tempo,
            stunde: self.stunde,
        }
    }

    /// Ansage rechtzeitig bestellen und im richtigen Augenblick sprechen.
    fn ansagen_fuehren(&mut self) {
        if !self.ansagen_an || self.gerede <= 0.0 {
            self.ansagen.verwerfen();
            return;
        }
        let stand = self.werk.stand();
        if !stand.spielt || stand.laedt {
            return;
        }
        if self.ansagen.sofort {
            self.erste_ansage(&stand);
            return;
        }
        let Some(kopf) = self.schlange.kommend().first().cloned() else {
            return;
        };
        let (ab, dauer) = match stand.mischt_ab {
            Some(ab) => (ab, stand.mischdauer),
            None => (stand.dauer, 0.0),
        };
        if !self.ansagen.entschieden(kopf.nummer) {
            if self.mischung.is_none() && ab > 0.0 && ab - stand.position < ansagen::VORLAUF {
                let lage = self.ansage_lage(self.aktuell().cloned(), &kopf);
                self.ansagen.planen(kopf.nummer, lage, self.gerede);
            }
            return;
        }
        let Some(laenge) = self.ansagen.laenge() else {
            return;
        };
        let jetzt = match (stand.mischung, &self.mischung) {
            // Kurz nach Beginn der Mischung passt sie noch.
            (Some(p), _) => p < 0.3,
            (None, Some(_)) => false,
            (None, None) => stand.position >= ansagen::beginn(ab, dauer, laenge),
        };
        if jetzt && let Some((pcm, rate)) = self.ansagen.nehmen() {
            self.werk.ansage(pcm, rate);
        }
    }

    /// Zum Start spricht der DJ über das Vorspiel, falls es lang genug ist.
    fn erste_ansage(&mut self, stand: &Spielstand) {
        let Some(e) = self.schlange.aktuell().cloned() else {
            return;
        };
        if stand.position > 8.0 || self.mischung.is_some() {
            self.ansagen.sofort = false;
            return;
        }
        if !self.ansagen.entschieden(e.nummer) {
            let lage = self.ansage_lage(None, &e);
            self.ansagen.planen(e.nummer, lage, self.gerede);
            self.ansagen.sofort = true;
            return;
        }
        let Some(laenge) = self.ansagen.laenge() else {
            return;
        };
        let gesang = self.katalog.analyse(&e.titel.id).map(|a| a.einstieg);
        if let Some((pcm, rate)) = self.ansagen.nehmen()
            && gesang.is_none_or(|g| g + 1.0 >= stand.position + laenge)
        {
            self.werk.ansage(pcm, rate);
        }
    }

    pub fn ansage_auftrag(&mut self) -> Option<Ansageauftrag> {
        self.ansagen.auftrag()
    }

    pub fn ansage_bereit(&mut self, marke: u64, pcm: Vec<f32>, rate: u32) {
        self.ansagen.bereit(marke, pcm, rate);
    }

    // --- Regler, Zufall, Wiederholen, Schlaf -------------------------------------------

    /// Energie und „Vertraut bis Neu“ wirken sofort auf die Vorschläge des DJs.
    pub fn regler_setzen(&mut self, energie: f64, neugier: f64) {
        if (self.energie - energie).abs() < 1e-3 && (self.neugier - neugier).abs() < 1e-3 {
            return;
        }
        self.energie = energie;
        self.neugier = neugier;
        self.nach.marke += 1;
        self.nach.ersetzen = true;
        self.nachfuellen();
    }

    pub fn zufall(&self) -> bool {
        self.schlange.ist_zufall()
    }

    /// „Als Nächstes“ mischen oder die Reihenfolge von vorher herstellen.
    pub fn zufall_setzen(&mut self, an: bool) -> Ereignis {
        if an == self.zufall() {
            return Ereignis::default();
        }
        let katalog = self.katalog.clone();
        self.ohne_ziel(|s| {
            s.zufall(an);
            s.neu_begruenden(&|id| katalog.analyse(id));
        });
        self.vorbereiten_pruefen();
        Ereignis::LISTE
    }

    pub fn wiederholen(&self) -> Wiederholen {
        match self.schlange.wiederholung() {
            Art::Aus => Wiederholen::Aus,
            Art::Alles => Wiederholen::Alle,
            Art::Eins => Wiederholen::Einen,
        }
    }

    pub fn wiederholen_setzen(&mut self, art: Wiederholen) -> Ereignis {
        let neu = match art {
            Wiederholen::Aus => Art::Aus,
            Wiederholen::Alle => Art::Alles,
            Wiederholen::Einen => Art::Eins,
        };
        self.ohne_ziel(|s| {
            // Ohne eigene Auswahl wird die Liste des DJs wiederholt, statt zu verschwinden.
            let eigenes = s.kommend().iter().any(|e| !e.ersetzbar())
                || s.verlauf()
                    .any(|e| matches!(e.herkunft, Herkunft::Album | Herkunft::Playlist));
            if neu == Art::Alles && !eigenes {
                let mut liste = s.kommend().to_vec();
                liste.iter_mut().for_each(|e| e.fest = true);
                s.kommend_setzen(liste);
            }
            s.wiederholen(neu);
        });
        self.fertig();
        Ereignis::LISTE
    }

    /// Aus → alle → einen → aus.
    pub fn wiederholen_weiter(&mut self) -> Ereignis {
        self.wiederholen_setzen(match self.wiederholen() {
            Wiederholen::Aus => Wiederholen::Alle,
            Wiederholen::Alle => Wiederholen::Einen,
            Wiederholen::Einen => Wiederholen::Aus,
        })
    }

    pub fn einschlafen(&self) -> Option<Einschlafen> {
        self.schlaf.map(|(art, _)| art)
    }

    pub fn einschlafen_setzen(&mut self, art: Option<Einschlafen>) -> Ereignis {
        self.schlaf = art.map(|a| match a {
            Einschlafen::Minuten(m) => (a, f64::from(m) * 60.0),
            Einschlafen::TitelEnde => (a, 0.0),
        });
        self.werk.lautstaerke(self.lautstaerke);
        self.vorbereiten_pruefen();
        Ereignis::LISTE
    }

    // --- Liste bearbeiten -------------------------------------------------------------

    /// Wie beim Ziehen: `nach` zählt vor dem Herausnehmen.
    pub fn verschieben(&mut self, von: usize, nach: usize) -> bool {
        let k = self.versatz();
        if von >= self.kommend().len() || nach > self.kommend().len() {
            return false;
        }
        let ok = self.schlange.verschieben(von + k, nach + k);
        self.vorbereiten_pruefen();
        ok
    }

    /// Wo der Eintrag mit dieser Nummer jetzt steht. Menüs und Ziehen merken sich die
    /// Nummer: die Zeilen verschieben sich mit jedem Titelwechsel.
    pub fn stelle(&self, nummer: u64) -> Option<usize> {
        self.kommend().iter().position(|e| e.nummer == nummer)
    }

    pub fn entfernen(&mut self, i: usize) -> bool {
        let k = self.versatz();
        let ok = self.schlange.entfernen(i + k);
        self.vorbereiten_pruefen();
        ok
    }

    /// Ein Wunsch in Worten, zum Rechnen im Hintergrund.
    pub fn wunschauftrag(&self, text: &str, variante: usize) -> Option<Wunschauftrag> {
        self.aktuell()?;
        Some(Wunschauftrag {
            text: text.to_owned(),
            variante,
            schlange: self.schlange.clone(),
            katalog: self.katalog.clone(),
            regler: self.regler(),
            filter: self.filter.clone(),
            saat: wuerfeln(self.saat, text),
        })
    }

    /// Die Einschränkungen aus Wünschen aufheben; der DJ wählt neu.
    pub fn einschraenkung_aufheben(&mut self) -> Ereignis {
        if !self.eingeschraenkt() {
            return Ereignis::default();
        }
        self.filter = Filter::default();
        self.nach.marke += 1;
        self.nach.ersetzen = true;
        self.nachfuellen();
        Ereignis::LISTE
    }

    /// Einen Vorschlag übernehmen: ggf. einer raus, die neuen an den Anfang.
    pub fn uebernehmen(&mut self, v: &Vorschlag) {
        self.ohne_ziel(|s| s.uebernehmen(v));
        self.energie = v.regler.energie;
        self.neugier = v.regler.neugier;
        if self.filter != v.filter {
            // Was nicht mehr passt, wählt der DJ neu.
            self.filter = v.filter.clone();
            self.nach.marke += 1;
            self.nach.ersetzen = true;
        }
        self.fertig();
    }

    /// Regler und Einschränkung, wie sie vor einem Wunsch galten.
    pub fn wunschstand(&self) -> Wunschstand {
        Wunschstand {
            energie: self.energie,
            neugier: self.neugier,
            filter: self.filter.clone(),
        }
    }

    /// Widerrufen eines Wunsches: ohne neu zu wählen, die Liste kommt gleich mit zurück.
    /// Liefert den bisherigen Stand für „Wiederholen“.
    pub fn wunschstand_setzen(&mut self, stand: Wunschstand) -> Wunschstand {
        let alt = self.wunschstand();
        if alt != stand {
            self.energie = stand.energie;
            self.neugier = stand.neugier;
            self.filter = stand.filter;
            // Ein laufender Auftrag rechnet noch mit dem alten Stand.
            self.nach.marke += 1;
            self.nach.ersetzen = false;
        }
        alt
    }

    /// Liste zurücksetzen (Widerrufen); liefert die ersetzte Liste für „Wiederholen“.
    pub fn liste_setzen(&mut self, neu: Vec<Eintrag>) -> Vec<Eintrag> {
        let alt = self.kommend().to_vec();
        let katalog = self.katalog.clone();
        self.ohne_ziel(|s| {
            let neu = neu
                .into_iter()
                .filter(|e| katalog.titel(&e.titel.id).is_some())
                .collect();
            s.kommend_setzen(neu);
        });
        self.vorbereiten_pruefen();
        alt
    }
}

#[cfg(test)]
#[path = "regie_tests.rs"]
mod tests;
