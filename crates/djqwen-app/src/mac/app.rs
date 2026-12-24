//! Gemeinsamer Zustand der Oberfläche und die Aktionen, die Menü, Leiste und Listen teilen.

use djqwen_app::logik::protokoll::abfangen;
use djqwen_app::logik::regie::Wunschstand;
use djqwen_dj::Vorschlag;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use block2::RcBlock;
use djqwen_app::logik::anschluss::Anschluss;
use djqwen_app::logik::auftrag::{Dienst, Spur};
use djqwen_app::logik::beispiel;
use djqwen_app::logik::farbe::{Buehnenfarbe, ersatz, kandidaten, waehlen};
use djqwen_app::logik::katalog::{Katalog, album_titel, kuenstlername, titelname};
use djqwen_app::logik::navigation::{Ansicht, Verlauf};
use djqwen_app::logik::regie::{Einschlafen, Eintrag, Ereignis, Regie, Sitzung};
use djqwen_app::logik::vorgaben::Vorgaben;
use djqwen_app::logik::welle::Welle;
use djqwen_dj::mixe::{Mix, Mixregler, mixe};
use djqwen_modell::{Analyse, Kennung, Liedtext, Titel};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSSearchToolbarItem, NSSplitViewController, NSSplitViewItem, NSTitlebarSeparatorStyle,
    NSToolbarItem, NSView, NSWindow, NSWindowOcclusionState, NSWorkspace,
};
use objc2_foundation::NSString;

use super::bilder::{Bilder, Farben, KLEIN, MITTEL};
use super::buehne::{Bedienungshilfen, Buehne, BuehnenTitel, Buehnenbild};
use super::einstellungen::Einstellungen;
use super::grosstext::Grosstext;
use super::hilfen::Fueller;
use super::hilfen::{Rahmen, dunkel, ns, rect};
use super::infos::Infos;
use super::inspektor::Inspektor;
use super::leiste::{Leiste, Leistenstand};
use super::mediathek::Mediathek;
use super::quellen::Lage;
use super::seite::Seite;
use super::seitenleiste::Seitenleiste;
use super::start::{self, Start};
use super::verbinden::Verbinden;
use super::wiedergabe::Wiedergabe;
use super::wunschfenster::Wunschfenster;

/// Höhe der schwebenden Leiste und ihr Abstand zum unteren Rand.
pub const LEISTE_HOEHE: f64 = 80.0;
pub const LEISTE_ABSTAND: f64 = 16.0;
/// Platz, den Inhalte unten für die Leiste frei lassen.
pub const UNTEN_FREI: f64 = LEISTE_HOEHE + LEISTE_ABSTAND + 8.0;

#[derive(Default)]
pub struct Optionen {
    /// Ordner für die Selbstaufnahmen; danach beendet sich die App.
    pub schnappschuss: Option<PathBuf>,
    /// Für Messungen: ohne Aktivierung hinter den anderen Fenstern, mit eigenem Takt.
    pub messen: bool,
    /// Zum Messen: Fenster sichtbar obenauf, ohne den Tastaturfokus zu nehmen.
    pub vorn: bool,
    /// Bedienung in der echten App durchspielen, Ergebnis ausgeben, beenden.
    pub selbsttest: bool,
    pub bewegung_reduzieren: bool,
    pub kontrast_erhoehen: bool,
    /// Die eingebauten Beispiele statt der eigenen Musik.
    pub beispiel: bool,
    /// Beispielbestand dieser Größe (zum Messen).
    pub viele: usize,
    /// Eigener Daten- und Zwischenspeicherordner (Pflicht für Tests ohne Beispiele).
    pub daten: Option<PathBuf>,
    /// Musikordner, den Tests über die Verbinden-Seite hinzufügen.
    pub testordner: Option<PathBuf>,
    /// Probelauf gegen einen echten Musikserver, streng nur lesend.
    pub serverprobe: bool,
    /// Keine Cover und Songtexte im Netz suchen (für Läufe gegen Attrappen).
    pub ohne_netzsuche: bool,
}

impl Optionen {
    /// Läuft die App nur, um sich selbst zu prüfen? Dann rührt sie nichts vom Nutzer an.
    pub fn pruefbetrieb(&self) -> bool {
        self.schnappschuss.is_some() || self.selbsttest || self.messen || self.serverprobe
    }
}

pub struct Ui {
    pub fenster: Retained<NSWindow>,
    pub start: Start,
    pub grosstext: Grosstext,
    pub teilung: Retained<NSSplitViewController>,
    pub leisten_spalte: Retained<NSSplitViewItem>,
    pub inspektor_spalte: Retained<NSSplitViewItem>,
    pub inhalt: Retained<Rahmen>,
    pub buehne: Buehne,
    pub leiste: Leiste,
    pub inspektor: Retained<Inspektor>,
    pub seitenleiste: Retained<Seitenleiste>,
    pub mediathek: Retained<Mediathek>,
    pub seite: Retained<Seite>,
    pub verbinden: Retained<Verbinden>,
    pub wunsch: Retained<Wunschfenster>,
    pub einstellungen: Retained<Einstellungen>,
    pub infos: Retained<Infos>,
    /// Entsteht erst, wenn die Symbolleiste ihr Element anfordert.
    pub suche: RefCell<Option<Retained<NSSearchToolbarItem>>>,
    pub zurueck: RefCell<Option<Retained<NSToolbarItem>>>,
    pub vor: RefCell<Option<Retained<NSToolbarItem>>>,
}

pub struct App {
    pub mtm: MainThreadMarker,
    pub regie: RefCell<Regie>,
    pub dienst: Dienst,
    pub anschluss: OnceCell<Arc<Anschluss>>,
    pub vorgaben: RefCell<Vorgaben>,
    pub verlauf: RefCell<Verlauf>,
    pub suchtext: RefCell<String>,
    pub bilder: Bilder,
    /// Liedtexte je Titel; `None` = es gibt keinen.
    pub lieder: RefCell<HashMap<Kennung, Option<Liedtext>>>,
    pub lieder_unterwegs: RefCell<Vec<Kennung>>,
    /// Bühnenfarbe je Titel und ob sie endgültig ist.
    farben: RefCell<HashMap<Kennung, (Buehnenfarbe, bool)>>,
    /// Aus der Mediathek geholte Wellenformen.
    wellen: RefCell<HashMap<Kennung, Option<Arc<Analyse>>>>,
    /// Fertig aufbereitete Bühnentitel.
    buehnentitel: RefCell<HashMap<Kennung, Rc<BuehnenTitel>>>,
    /// Was Abgleich und Verbinden gerade tun.
    pub lage: Lage,
    /// Die Verbinden-Seite ist absichtlich offen.
    pub verbinden_offen: Cell<bool>,
    /// „Jetzt läuft“ zeigt den Songtext groß.
    pub grosser_text: Cell<bool>,
    /// Gespeicherter Verlauf, neuestes zuerst.
    pub verlauf_alt: RefCell<Vec<(Kennung, i64)>>,
    /// Neu dazugekommene Alben.
    pub neue: RefCell<Vec<Kennung>>,
    /// Die Reihe „Für dich“.
    pub mixe: RefCell<Rc<Vec<Mix>>>,
    /// Füller der Kontextmenüs auf der Startseite (Menüs halten sie nicht selbst).
    pub menues: RefCell<Vec<Retained<Fueller>>>,
    pub optionen: Optionen,
    /// Ton, Medientasten, Analyse und Sitzung.
    pub wiedergabe: Wiedergabe,
    pub ui: OnceCell<Ui>,
    /// Objekt, an dem Widerrufen-Schritte hängen.
    pub undo_ziel: OnceCell<Retained<AnyObject>>,
}

pub type Schwach = Weak<App>;

impl App {
    pub fn neu(
        mtm: MainThreadMarker,
        regie: Regie,
        dienst: Dienst,
        optionen: Optionen,
        wiedergabe: Wiedergabe,
    ) -> Self {
        Self {
            mtm,
            regie: RefCell::new(regie),
            dienst,
            anschluss: OnceCell::new(),
            vorgaben: RefCell::default(),
            verlauf: RefCell::default(),
            suchtext: RefCell::default(),
            bilder: Bilder::default(),
            lieder: RefCell::default(),
            lieder_unterwegs: RefCell::default(),
            farben: RefCell::default(),
            wellen: RefCell::default(),
            buehnentitel: RefCell::default(),
            lage: Lage::default(),
            verbinden_offen: Cell::new(false),
            grosser_text: Cell::new(false),
            verlauf_alt: RefCell::default(),
            neue: RefCell::default(),
            mixe: RefCell::default(),
            menues: RefCell::default(),
            optionen,
            wiedergabe,
            ui: OnceCell::new(),
            undo_ziel: OnceCell::new(),
        }
    }

    pub fn ui(&self) -> Option<&Ui> {
        self.ui.get()
    }

    pub fn anschluss(&self) -> Option<&Arc<Anschluss>> {
        self.anschluss.get()
    }

    pub fn katalog(&self) -> Arc<Katalog> {
        self.regie.borrow().katalog().clone()
    }

    pub fn ansicht(&self) -> Ansicht {
        self.verlauf.borrow().aktuell().clone()
    }

    pub fn aktuell(&self) -> Option<Arc<Titel>> {
        self.regie.borrow().aktuell().cloned()
    }

    /// Steht statt allem anderen die Verbinden-Seite da?
    pub fn zeigt_verbinden(&self) -> bool {
        self.verbinden_offen.get() || (!self.optionen.beispiel && self.katalog().ist_leer())
    }

    pub fn hilfen(&self) -> Bedienungshilfen {
        let ws = NSWorkspace::sharedWorkspace();
        Bedienungshilfen {
            ruhig: self.optionen.bewegung_reduzieren || ws.accessibilityDisplayShouldReduceMotion(),
            kontrast: self.optionen.kontrast_erhoehen
                || ws.accessibilityDisplayShouldIncreaseContrast(),
        }
    }

    /// Bühnenfarbe eines Titels: aus dem Cover, sonst aus der Palette, möglichst anders als
    /// die vorige.
    pub fn farbe(self: &Rc<Self>, t: &Titel, vorige: Option<Buehnenfarbe>) -> Buehnenfarbe {
        if let Some(&(f, true)) = self.farben.borrow().get(&t.id) {
            return f;
        }
        let nummer = beispiel::farbnummer(&t.id).unwrap_or_else(|| {
            let schluessel = t.album_id.as_deref().unwrap_or(&t.id);
            (super::cover::streuwert(schluessel) % 6) as usize
        });
        let (farbe, fest) = match &t.album_id {
            Some(album) if self.anschluss().is_some() => match self.bilder.farben(album) {
                Farben::Bekannt(f) => (
                    waehlen(&kandidaten(&f), vorige).unwrap_or_else(|| ersatz(nummer, vorige)),
                    true,
                ),
                Farben::KeinCover => (ersatz(nummer, vorige), true),
                Farben::Unbekannt => {
                    self.cover_laden(album.clone(), MITTEL);
                    (ersatz(nummer, vorige), false)
                }
            },
            _ => (ersatz(nummer, vorige), true),
        };
        let mut lager = self.farben.borrow_mut();
        if lager.len() > 200 {
            lager.clear();
        }
        lager.insert(t.id.clone(), (farbe, fest));
        farbe
    }

    /// Ein Cover ist angekommen (oder fehlt endgültig): vorläufige Farben neu bestimmen.
    pub fn farben_geaendert(&self, album: &Kennung) {
        let katalog = self.katalog();
        let mut geaendert = false;
        self.farben.borrow_mut().retain(|id, (_, fest)| {
            let betroffen = !*fest
                && katalog
                    .titel(id)
                    .is_some_and(|t| t.album_id.as_ref() == Some(album));
            geaendert |= betroffen;
            !betroffen
        });
        if geaendert {
            self.buehnentitel.borrow_mut().clear();
            self.darstellen();
        }
    }

    fn buehnentitel(
        self: &Rc<Self>,
        t: &Arc<Titel>,
        vorige: Option<Buehnenfarbe>,
    ) -> Rc<BuehnenTitel> {
        if let Some(b) = self.buehnentitel.borrow().get(&t.id) {
            return b.clone();
        }
        let katalog = self.katalog();
        let farbe = self.farbe(t, vorige);
        let gemessen = self.analyse_mit_welle(t);
        let mut meta = Vec::new();
        if let Some(bpm) = katalog.bpm(t) {
            meta.push(format!("{bpm:.0} BPM"));
        }
        if let Some(k) = katalog.tonart(t) {
            meta.push(k.name().to_owned());
        }
        if let Some(q) = t.quelle() {
            meta.push(q.name().to_owned());
        }
        let b = Rc::new(BuehnenTitel::neu(
            titelname(t),
            kuenstlername(t),
            &meta.join("  ·  "),
            farbe,
            Welle::neu(gemessen.as_deref(), t.dauer),
        ));
        let mut lager = self.buehnentitel.borrow_mut();
        if lager.len() > 24 {
            lager.clear();
        }
        lager.insert(t.id.clone(), b.clone());
        b
    }

    /// Die Analyse samt Wellenform: bei den Beispielen im Katalog, sonst aus der
    /// Mediathek (im Hintergrund, die Bühne zeigt bis dahin die ruhige Form).
    fn analyse_mit_welle(self: &Rc<Self>, t: &Arc<Titel>) -> Option<Arc<Analyse>> {
        if let Some(a) = self.katalog().analyse(&t.id)
            && !a.welle.is_empty()
        {
            return Some(a.clone());
        }
        if let Some(a) = self.wellen.borrow().get(&t.id) {
            return a.clone();
        }
        let anschluss = self.anschluss()?.clone();
        let id = t.id.clone();
        let mut wellen = self.wellen.borrow_mut();
        if wellen.len() > 32 {
            wellen.clear();
        }
        wellen.insert(id.clone(), None);
        drop(wellen);
        let app = Rc::downgrade(self);
        let gesucht = id.clone();
        self.dienst.auftrag(
            Spur::Neben,
            move || anschluss.mediathek.analyse(&gesucht).map(Arc::new),
            move |a| {
                if let (Some(app), Some(Some(a))) = (app.upgrade(), a) {
                    app.wellen.borrow_mut().insert(id.clone(), Some(a));
                    app.buehnentitel.borrow_mut().remove(&id);
                    app.darstellen();
                }
            },
        );
        None
    }

    /// Was die Bühne gerade zeigt.
    fn buehnenbild(self: &Rc<Self>) -> Option<Buehnenbild> {
        let (aktuell, mischung, vorher) = {
            let r = self.regie.borrow();
            let vorher = r.voriger().cloned();
            (
                r.aktuell()?.clone(),
                r.mischung().map(|m| (m.ziel.clone(), m.bild)),
                vorher,
            )
        };
        let vorige = vorher.and_then(|id| self.farben.borrow().get(&id).map(|f| f.0));
        let a = self.buehnentitel(&aktuell, vorige);
        let kommend = mischung.map(|(z, u)| (self.buehnentitel(&z, Some(a.farbe)), u));
        let folgt = self.regie.borrow().naechster_titel();
        let naechster = folgt.map(|t| {
            let titel = match &kommend {
                Some((b, _)) => b.clone(),
                None => self.buehnentitel(&t, Some(a.farbe)),
            };
            (self.pultcover(&t), titel)
        });
        let cover = self.pultcover(&aktuell);
        // Die Prüfläufe zeichnen auch verdeckt.
        let sichtbar = self.optionen.pruefbetrieb()
            || self.ui().is_some_and(|ui| {
                ui.fenster
                    .occlusionState()
                    .contains(NSWindowOcclusionState::Visible)
            });
        let r = self.regie.borrow();
        Some(Buehnenbild {
            cover,
            naechster,
            baender: r.baender(),
            sichtbar,
            aktuell: a,
            kommend,
            position: r.position(),
            position_ziel: r.position_ziel(),
            spielt: r.spielt(),
            takt: r.takt,
        })
    }

    fn leistenstand(&self) -> Leistenstand {
        let r = self.regie.borrow();
        Leistenstand {
            titel: r.aktuell().cloned(),
            spielt: r.spielt(),
            mischt: r.mischt(),
            position: r.position(),
            dauer: r.dauer(),
            lautstaerke: r.lautstaerke(),
            zufall: r.zufall(),
            wiederholen: r.wiederholen(),
            favorit: r
                .aktuell()
                .is_some_and(|t| r.katalog().titel(&t.id).is_some_and(|t| t.favorit)),
            songtext: false,
            warteschlange: false,
            meldung: r
                .fehler
                .clone()
                .or_else(|| (r.spielt() && r.laedt()).then(|| "Lädt …".into())),
        }
    }

    /// Bühne, Leiste und Songtext auf den Stand bringen (läuft je Bild).
    pub fn darstellen(&self) {
        let Some(ui) = self.ui() else { return };
        let Some(app) = self.selbst() else { return };
        let verbinden = self.zeigt_verbinden();
        let ansicht = self.ansicht();
        let buehne = ansicht == Ansicht::Buehne && !verbinden;
        let gross = buehne && self.grosser_text.get();
        ui.grosstext.ansicht.setHidden(!gross);
        ui.buehne.nur_grund(gross);
        if buehne && let Some(bild) = app.buehnenbild() {
            ui.buehne.zeigen(
                &bild,
                self.hilfen(),
                dunkel(ui.buehne.als_ansicht()),
                UNTEN_FREI,
            );
        }
        let mut stand = self.leistenstand();
        let inspektor_offen = !ui.inspektor_spalte.isCollapsed();
        let im_inspektor = ui.inspektor.zeigt_songtext() && inspektor_offen;
        stand.songtext = if buehne { gross } else { im_inspektor };
        stand.warteschlange = !ui.inspektor.zeigt_songtext() && inspektor_offen;
        ui.leiste.aktualisieren(&app, &stand);
        // Über Listen braucht die Leiste mehr Deckung, damit sie lesbar bleibt.
        let ueber_liste = ansicht != Ansicht::Buehne;
        ui.leiste.decken(ueber_liste.then(|| dunkel(&ui.inhalt)));
        ui.leiste.glas.setHidden(verbinden);
        if im_inspektor {
            ui.inspektor.liedstand(stand.position);
        }
        if gross {
            ui.grosstext.stand(&app, stand.position);
        }
    }

    fn selbst(&self) -> Option<Rc<App>> {
        SELBST.with_borrow(Weak::upgrade)
    }

    /// Nach einer Aktion alles nachziehen, was sich geändert hat.
    pub fn nach(&self, e: Ereignis) {
        let Some(ui) = self.ui() else { return };
        if e.irgendwas() {
            ui.inspektor.neu_laden();
            ui.mediathek.markierung_auffrischen();
            ui.seite.markierung_auffrischen();
            ui.infos.auffrischen();
            // Cover und Songtext des nächsten Titels vorab holen.
            let naechster = self
                .regie
                .borrow()
                .kommend()
                .first()
                .map(|e| e.titel.clone());
            if let (Some(t), Some(app)) = (naechster, self.selbst()) {
                if let Some(album) = &t.album_id {
                    app.cover_laden(album.clone(), MITTEL);
                    app.cover_laden(album.clone(), KLEIN);
                }
                let _ = app.liedtext(&t);
            }
        }
        if let Some(app) = self.selbst() {
            app.wiedergabe_pflegen(e);
        }
        self.darstellen();
    }

    fn aktion(&self, f: impl FnOnce(&mut Regie) -> Ereignis) {
        let e = f(&mut self.regie.borrow_mut());
        self.nach(e);
    }

    pub fn einschlafen(&self, art: Option<Einschlafen>) {
        self.aktion(|r| r.einschlafen_setzen(art));
    }

    pub fn umschalten(&self) {
        self.aktion(Regie::umschalten);
    }

    pub fn weiter(&self) {
        self.aktion(Regie::weiter);
    }

    pub fn zurueck_titel(&self) {
        self.aktion(Regie::zurueck);
    }

    pub fn mixen_oder_abbrechen(&self) {
        let laeuft = self.regie.borrow().mischt();
        if laeuft {
            self.aktion(Regie::abbrechen);
        } else {
            self.aktion(Regie::mixen);
        }
    }

    pub fn abbrechen(&self) {
        self.aktion(Regie::abbrechen);
    }

    pub fn spiele(&self, id: &str) {
        self.aktion(|r| r.spiele(id));
    }

    pub fn spiele_reihe(&self, ids: &[Kennung]) {
        self.aktion(|r| r.spiele_reihe(ids));
    }

    pub fn zufaellig(&self, ids: &[Kennung]) {
        let mut ids = ids.to_vec();
        let mut saat = super::cover::streuwert(&format!("{:?}", std::time::Instant::now())) | 1;
        for i in (1..ids.len()).rev() {
            saat ^= saat << 13;
            saat ^= saat >> 7;
            saat ^= saat << 17;
            ids.swap(i, (saat % (i as u64 + 1)) as usize);
        }
        self.spiele_reihe(&ids);
    }

    pub fn als_naechstes(self: &Rc<Self>, ids: &[Kennung]) {
        self.liste_aendern("Als Nächstes spielen", |r| {
            r.als_naechstes(ids).irgendwas()
        });
    }

    pub fn ans_ende(self: &Rc<Self>, ids: &[Kennung]) {
        self.liste_aendern("Ans Ende", |r| r.ans_ende(ids).irgendwas());
    }

    pub fn einschraenkung_aufheben(&self) {
        self.aktion(Regie::einschraenkung_aufheben);
    }

    pub fn zufall_umschalten(&self) {
        self.aktion(|r| r.zufall_setzen(!r.zufall()));
    }

    pub fn wiederholen_weiter(&self) {
        self.aktion(Regie::wiederholen_weiter);
    }

    pub fn favorit_umschalten(self: &Rc<Self>) {
        let Some(t) = self.aktuell() else { return };
        if let Some(t) = self.katalog().titel(&t.id) {
            self.favorit_setzen(&t.id, !t.favorit);
        }
    }

    /// „Als Nächstes“ im Inspektor zeigen oder ihn wieder schließen.
    pub fn warteschlange_umschalten(&self) {
        let Some(ui) = self.ui() else { return };
        let offen = !ui.inspektor_spalte.isCollapsed();
        if offen && !ui.inspektor.zeigt_songtext() {
            ui.inspektor_spalte.setCollapsed(true);
        } else {
            ui.inspektor_spalte.setCollapsed(false);
            ui.inspektor.seite_waehlen(false);
        }
        self.darstellen();
    }

    pub fn lautstaerke(&self, wert: f64) {
        self.regie.borrow_mut().lautstaerke_setzen(wert);
        self.vorgaben_aendern(|v| v.lautstaerke = wert.clamp(0.0, 1.0));
        self.darstellen();
    }

    pub fn springen(&self, anteil: f64) {
        {
            let mut r = self.regie.borrow_mut();
            let zeit = anteil.clamp(0.0, 1.0) * r.dauer();
            r.springen(zeit);
        }
        self.darstellen();
    }

    pub fn springen_zu(&self, zeit: f64) {
        self.regie.borrow_mut().springen(zeit);
        self.darstellen();
    }

    /// Einstellung ändern, in die Regie übernehmen und speichern.
    pub fn vorgaben_aendern(&self, f: impl FnOnce(&mut Vorgaben)) {
        f(&mut self.vorgaben.borrow_mut());
        let v = self.vorgaben.borrow().clone();
        self.vorgaben_anwenden(&v);
        if let Some(a) = self.anschluss().cloned() {
            self.dienst
                .auftrag(Spur::Schreiben, move || a.vorgaben_speichern(&v), |_| {});
        }
    }

    pub fn vorgaben_anwenden(&self, v: &Vorgaben) {
        if let Some(d) = self.wiedergabe.analyse.borrow().as_ref() {
            d.anhalten(!v.anhoeren);
        }
        let mut r = self.regie.borrow_mut();
        r.automatisch = v.automatisch;
        r.dauer_mix = v.dauer_mix;
        r.gerede = v.gerede;
        r.ansagen_an = v.ansagen;
        r.stunde = Some(start::stunde() as u8);
        r.regler_setzen(v.energie, v.neugier);
        if (r.lautstaerke() - v.lautstaerke).abs() > 0.001 {
            r.lautstaerke_setzen(v.lautstaerke);
        }
    }

    /// Scrollstand der sichtbaren Liste.
    fn rollstand(&self) -> f64 {
        let Some(ui) = self.ui() else { return 0.0 };
        match self.ansicht() {
            Ansicht::Titel | Ansicht::Playlist(_) | Ansicht::Alben | Ansicht::Kuenstler => {
                ui.mediathek.rollstand(&self.ansicht())
            }
            Ansicht::Start => ui.start.rollstand(),
            Ansicht::Album(_) | Ansicht::Interpret(_) | Ansicht::Suche | Ansicht::Mix(_) => {
                ui.seite.rollstand()
            }
            Ansicht::Buehne => 0.0,
        }
    }

    pub fn zeigen(&self, a: Ansicht) {
        // Menübefehle bei geschlossenem Fenster holen es zurück.
        if !self.optionen.pruefbetrieb()
            && let Some(ui) = self.ui()
            && !ui.fenster.isVisible()
        {
            ui.fenster.makeKeyAndOrderFront(None);
        }
        self.verbinden_offen.set(false);
        // Auch von einem Gast aus landet man beim Hauptkünstler.
        let a = match a {
            Ansicht::Interpret(n) => {
                let k = self.katalog();
                Ansicht::Interpret(k.interpret(&n).map_or(n, |i| i.name.clone()))
            }
            a => a,
        };
        let stand = self.rollstand();
        self.verlauf.borrow_mut().gehen(a, stand);
        self.anzeigen(0.0);
    }

    pub fn zurueck(&self) {
        let stand = self.rollstand();
        let ziel = self.verlauf.borrow_mut().zurueck(stand);
        if let Some(z) = ziel {
            self.verbinden_offen.set(false);
            self.anzeigen(z);
        }
    }

    pub fn vorwaerts(&self) {
        let stand = self.rollstand();
        let ziel = self.verlauf.borrow_mut().vor(stand);
        if let Some(z) = ziel {
            self.verbinden_offen.set(false);
            self.anzeigen(z);
        }
    }

    pub fn fenstertitel(&self, a: &Ansicht) -> String {
        if self.zeigt_verbinden() {
            return "Musik verbinden".into();
        }
        let k = self.katalog();
        match a {
            Ansicht::Start => "Start".into(),
            Ansicht::Buehne => "Jetzt läuft".into(),
            Ansicht::Mix(s) => self
                .mixe
                .borrow()
                .iter()
                .find(|m| m.schluessel == *s)
                .map_or("Mix".into(), |m| m.name.clone()),
            Ansicht::Titel => "Titel".into(),
            Ansicht::Alben => "Alben".into(),
            Ansicht::Kuenstler => "Künstler".into(),
            Ansicht::Playlist(id) => k.playlist(id).map_or("Playlist".into(), |p| p.name.clone()),
            Ansicht::Album(id) => k
                .album(id)
                .map_or("Album".into(), |a| album_titel(a).into()),
            Ansicht::Interpret(n) => n.clone(),
            Ansicht::Suche => "Suche".into(),
        }
    }

    /// Die aktuelle Seite (neu) aufbauen, an dieser Rollposition.
    pub fn anzeigen(&self, rollstand: f64) {
        let Some(ui) = self.ui() else { return };
        let verbinden = self.zeigt_verbinden();
        let a = self.ansicht();
        if a != Ansicht::Suche && !self.suchtext.borrow().is_empty() {
            self.suchtext.borrow_mut().clear();
            if let Some(s) = ui.suche.borrow().as_ref() {
                s.searchField().setStringValue(&ns(""));
            }
        }
        ui.fenster.setTitle(&ns(&self.fenstertitel(&a)));
        // Auf der Bühne läuft die Songfarbe bis unter die Symbolleiste.
        let buehne = a == Ansicht::Buehne && !verbinden;
        ui.fenster.setTitlebarAppearsTransparent(buehne);
        ui.fenster.setTitlebarSeparatorStyle(if buehne {
            NSTitlebarSeparatorStyle::None
        } else {
            NSTitlebarSeparatorStyle::Automatic
        });
        ui.seitenleiste.markieren(&a);
        ui.buehne.ansicht.setHidden(!buehne);
        ui.verbinden.ansicht().setHidden(!verbinden);
        ui.start.zeigen(!verbinden && a == Ansicht::Start);
        ui.mediathek.zeigen((!verbinden).then_some(&a));
        ui.seite.zeigen((!verbinden).then_some(&a));
        if verbinden {
            ui.verbinden.auffrischen();
        }
        ui.inhalt.setNeedsLayout(true);
        ui.inhalt.layoutSubtreeIfNeeded();
        match a {
            Ansicht::Buehne => {}
            Ansicht::Start => ui.start.rollen_zu(rollstand),
            Ansicht::Album(_) | Ansicht::Interpret(_) | Ansicht::Suche | Ansicht::Mix(_) => {
                ui.seite.rollen_zu(rollstand);
            }
            _ => ui.mediathek.rollen_zu(&a, rollstand),
        }
        self.pfeile_pruefen();
        self.darstellen();
    }

    pub fn pfeile_pruefen(&self) {
        let Some(ui) = self.ui() else { return };
        let v = self.verlauf.borrow();
        for (knopf, an) in [(&ui.zurueck, v.kann_zurueck()), (&ui.vor, v.kann_vor())] {
            if let Some(k) = knopf.borrow().as_ref() {
                k.setEnabled(an);
            }
        }
    }

    /// Alle Teile im Inhaltsbereich anordnen.
    pub fn inhalt_ordnen(&self) {
        let Some(ui) = self.ui() else { return };
        let b = ui.inhalt.bounds().size;
        let r = ui.inhalt.safeAreaInsets();
        ui.buehne
            .ansicht
            .setFrame(rect(0.0, 0.0, b.width, b.height));
        let sicht = (b.width - r.left - r.right).max(100.0);
        ui.grosstext
            .ordnen(rect(r.left, r.top, sicht, b.height - r.top - UNTEN_FREI));
        let innen = rect(r.left, 0.0, sicht, b.height);
        ui.mediathek.ordnen(innen, r.top, UNTEN_FREI);
        ui.seite.ordnen(innen, r.top, UNTEN_FREI);
        ui.start.ordnen(innen, r.top, UNTEN_FREI);
        ui.verbinden
            .ansicht()
            .setFrame(rect(r.left, r.top, sicht, b.height - r.top));
        let breite = (sicht - 32.0).min(1040.0);
        ui.leiste.glas.setFrame(rect(
            (r.left + (sicht - breite) / 2.0).round(),
            b.height - LEISTE_HOEHE - LEISTE_ABSTAND,
            breite,
            LEISTE_HOEHE,
        ));
        ui.leiste.ordnen(breite);
        self.darstellen();
    }

    /// Ein neuer Bestand: alles neu aufbauen, Auswahl und Rollposition bleiben.
    pub fn katalog_setzen(&self, katalog: Arc<Katalog>) {
        let Some(ui) = self.ui() else { return };
        let stand = self.rollstand();
        let auswahl = ui.mediathek.gewaehlte();
        let e = self.regie.borrow_mut().katalog_setzen(katalog.clone());
        self.analyse_bestand();
        self.index_bauen();
        self.buehnentitel.borrow_mut().clear();
        self.wellen.borrow_mut().clear();
        self.farben.borrow_mut().retain(|_, f| f.1);
        self.verlauf.borrow_mut().behalten(|a| match a {
            Ansicht::Playlist(id) => katalog.playlist(id).is_some(),
            Ansicht::Album(id) => katalog.album(id).is_some(),
            Ansicht::Interpret(n) => katalog.interpret(n).is_some(),
            _ => true,
        });
        ui.seitenleiste.neu_aufbauen(&katalog);
        ui.wunsch.schliessen();
        ui.mediathek.bestand_neu();
        ui.seite.bestand_neu();
        self.menues.borrow_mut().clear();
        ui.start.bestand_neu();
        self.anzeigen(stand);
        ui.mediathek.waehlen(&auswahl);
        self.nach(e);
    }

    /// Gehörtes, neuestes zuerst. Ohne Mediathek (Beispiele) zählt diese Sitzung.
    pub fn gehoert(&self) -> Vec<(Kennung, i64)> {
        if self.anschluss().is_some() {
            return self.verlauf_alt.borrow().clone();
        }
        let jetzt = start::jetzt();
        let r = self.regie.borrow();
        r.gespielt()
            .iter()
            .rev()
            .map(|id| (id.clone(), jetzt))
            .chain(self.verlauf_alt.borrow().iter().cloned())
            .collect()
    }

    /// Einen Analyse-Stand neu holen (Welle, Tempo, Tonart).
    pub fn analyse_vergessen(&self, id: &Kennung) {
        self.wellen.borrow_mut().remove(id);
        self.buehnentitel.borrow_mut().remove(id);
    }

    /// Die gemerkte Sitzung wird mit dem ersten Bestand geladen.
    pub fn sitzung_vormerken(&self, sitzung: Sitzung) {
        self.regie.borrow_mut().sitzung_vormerken(sitzung);
    }

    /// Suchverzeichnis, Verlauf, neue Alben und Mixe zum Bestand im Hintergrund holen.
    pub fn index_bauen(&self) {
        let k = self.katalog();
        let anschluss = self.anschluss().cloned();
        let jetzt = start::jetzt();
        let stunde = start::stunde();
        let schwach = self.selbst().as_ref().map(Rc::downgrade);
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                k.index_bauen();
                let (verlauf, neue) = anschluss.map_or_else(Default::default, |a| {
                    (a.mediathek.verlauf(5000), a.neue_alben())
                });
                let analysen = |id: &str| k.analyse(id);
                let mixe = k.index().map_or_else(Vec::new, |index| {
                    mixe(
                        index,
                        &verlauf,
                        jetzt,
                        stunde,
                        (jetzt / 86_400) as u64,
                        &Mixregler::default(),
                        &analysen,
                    )
                });
                (verlauf, neue, mixe)
            },
            move |e| {
                if let (Some(app), Some((verlauf, neue, mixe))) =
                    (schwach.and_then(|s| s.upgrade()), e)
                {
                    *app.verlauf_alt.borrow_mut() = verlauf;
                    *app.neue.borrow_mut() = neue;
                    *app.mixe.borrow_mut() = Rc::new(mixe);
                    if let Some(ui) = app.ui() {
                        ui.start.bestand_neu();
                        ui.seite.bestand_neu();
                    }
                }
            },
        );
    }

    /// „Als Nächstes“ ändern, mit Widerrufen.
    pub fn liste_aendern(self: &Rc<Self>, name: &str, f: impl FnOnce(&mut Regie) -> bool) -> bool {
        self.aendern(name, None, f)
    }

    /// Einen Vorschlag übernehmen; Widerrufen stellt auch Regler und Einschränkung her.
    pub fn wunsch_uebernehmen(self: &Rc<Self>, v: &Vorschlag) {
        let davor = self.regie.borrow().wunschstand();
        self.aendern("Vorschlag übernehmen", Some(davor), |r| {
            r.uebernehmen(v);
            true
        });
        self.regler_merken();
    }

    /// Stellt ein Wunsch die Regler um, sollen Einstellungen und Inspektor es zeigen.
    fn regler_merken(&self) {
        let (energie, neugier) = {
            let r = self.regie.borrow();
            (r.energie, r.neugier)
        };
        self.vorgaben_aendern(|x| {
            x.energie = energie;
            x.neugier = neugier;
        });
        if let Some(ui) = self.ui() {
            ui.inspektor.neu_laden();
        }
    }

    fn aendern(
        self: &Rc<Self>,
        name: &str,
        wunsch: Option<Wunschstand>,
        f: impl FnOnce(&mut Regie) -> bool,
    ) -> bool {
        let (vorher, laeuft) = {
            let r = self.regie.borrow();
            (r.kommend().to_vec(), r.aktuell().is_some())
        };
        let geaendert = f(&mut self.regie.borrow_mut());
        if geaendert {
            if laeuft {
                self.widerrufbar(name, vorher, wunsch);
            }
            self.nach(Ereignis::LISTE);
        }
        geaendert
    }

    fn widerrufbar(self: &Rc<Self>, name: &str, stand: Vec<Eintrag>, wunsch: Option<Wunschstand>) {
        let Some(ui) = self.ui() else { return };
        let Some(ziel) = self.undo_ziel.get() else {
            return;
        };
        let Some(um) = ui.fenster.undoManager() else {
            return;
        };
        let app = Rc::downgrade(self);
        let titel = name.to_owned();
        let block = RcBlock::new(move |_: std::ptr::NonNull<AnyObject>| {
            abfangen("Widerrufen", || {
                if let Some(app) = app.upgrade() {
                    let ersetzt = app.regie.borrow_mut().liste_setzen(stand.clone());
                    let anders = wunsch
                        .clone()
                        .map(|w| app.regie.borrow_mut().wunschstand_setzen(w));
                    if anders.is_some() {
                        app.regler_merken();
                    }
                    // Während des Widerrufens registriert, landet der Schritt bei „Wiederholen“.
                    app.widerrufbar(&titel, ersetzt, anders);
                    app.nach(Ereignis::LISTE);
                }
            });
        });
        // SAFETY: das Ziel lebt so lange wie die App, der Block hält nur schwache Verweise.
        unsafe {
            um.registerUndoWithTarget_handler(ziel, &block);
        }
        um.setActionName(&NSString::from_str(name));
    }

    /// Eingabe im Suchfeld: beim Tippen Treffer zeigen, beim Abschicken ggf. ein Wunsch.
    pub fn suchen(&self, text: &str, abgeschickt: bool) {
        let Some(ui) = self.ui() else { return };
        let text = text.trim();
        if self.zeigt_verbinden() {
            return;
        }
        if abgeschickt && self.ist_wunsch(text) {
            self.wuenschen(text);
            return;
        }
        let war_suche = self.ansicht() == Ansicht::Suche;
        if text.is_empty() {
            self.suchtext.borrow_mut().clear();
            if war_suche {
                self.zurueck();
                if self.ansicht() == Ansicht::Suche {
                    self.zeigen(Ansicht::Buehne);
                }
            }
            return;
        }
        if *self.suchtext.borrow() == text && war_suche {
            return;
        }
        *self.suchtext.borrow_mut() = text.to_owned();
        if war_suche {
            ui.seite.bestand_neu();
            ui.seite.rollen_zu(0.0);
        } else {
            self.zeigen(Ansicht::Suche);
        }
    }

    /// Ein ganzer Satz statt einer Titelsuche?
    fn ist_wunsch(&self, text: &str) -> bool {
        // Das Verzeichnis entsteht im Hintergrund; bis dahin wird nur gesucht.
        self.katalog()
            .index()
            .is_some_and(|i| djqwen_dj::ist_wunsch(i, text))
    }

    pub fn wuenschen(&self, text: &str) {
        let Some(ui) = self.ui() else { return };
        // Die Trefferseite wieder verlassen: der Wunsch gilt der Warteschlange.
        if self.ansicht() == Ansicht::Suche {
            self.suchtext.borrow_mut().clear();
            self.zurueck();
        }
        if let Some(s) = ui.suche.borrow().as_ref() {
            s.searchField().setStringValue(&ns(text));
        }
        let anker = ui.suche.borrow().as_ref().map(|s| s.searchField());
        ui.wunsch
            .oeffnen(text, anker.as_deref().map(|f| -> &NSView { f }));
    }

    pub fn suche_beginnen(&self) {
        if let Some(ui) = self.ui()
            && let Some(s) = ui.suche.borrow().as_ref()
        {
            s.beginSearchInteraction();
        }
    }

    /// Auf „Jetzt läuft“ den großen Songtext, sonst den im Inspektor zeigen oder schließen.
    pub fn songtext_umschalten(&self) {
        let Some(ui) = self.ui() else { return };
        if self.ansicht() == Ansicht::Buehne && !self.zeigt_verbinden() {
            self.grosser_text.set(!self.grosser_text.get());
            ui.grosstext.lied.vergessen();
            self.inhalt_ordnen();
            return;
        }
        let offen = !ui.inspektor_spalte.isCollapsed();
        if offen && ui.inspektor.zeigt_songtext() {
            ui.inspektor.seite_waehlen(false);
        } else {
            if !offen {
                ui.inspektor_spalte.setCollapsed(false);
            }
            ui.inspektor.seite_waehlen(true);
        }
        self.darstellen();
    }

    /// Der Liedtext zum Titel: `None` = noch unterwegs, `Some(None)` = es gibt keinen.
    pub fn liedtext(self: &Rc<Self>, t: &Arc<Titel>) -> Option<Option<Liedtext>> {
        if let Some(l) = self.lieder.borrow().get(&t.id) {
            return Some(l.clone());
        }
        let Some(anschluss) = self.anschluss().cloned() else {
            let l = beispiel::liedtext(&t.id);
            self.lieder.borrow_mut().insert(t.id.clone(), l.clone());
            return Some(l);
        };
        if self.lieder_unterwegs.borrow().contains(&t.id) {
            return None;
        }
        self.lieder_unterwegs.borrow_mut().push(t.id.clone());
        let titel = t.clone();
        let id = t.id.clone();
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                let quelle = titel
                    .quelle()
                    .and_then(|q| anschluss.wiederherstellen(q).ok());
                anschluss.texte.holen(quelle.as_deref(), &titel)
            },
            move |l| {
                if let Some(app) = app.upgrade() {
                    app.lieder_unterwegs.borrow_mut().retain(|i| *i != id);
                    let mut lieder = app.lieder.borrow_mut();
                    if lieder.len() > 100 {
                        lieder.clear();
                    }
                    lieder.insert(id.clone(), l.flatten());
                    drop(lieder);
                    let laeuft = app.regie.borrow().aktuell().is_some_and(|t| t.id == id);
                    if let Some(ui) = app.ui()
                        && laeuft
                    {
                        ui.inspektor.neu_laden();
                        ui.grosstext.lied.vergessen();
                    }
                    app.darstellen();
                }
            },
        );
        None
    }
}

thread_local! {
    /// Die eine App dieses Programms, für Rückrufe auf dem Hauptthread.
    pub static SELBST: RefCell<Schwach> = RefCell::default();
}
