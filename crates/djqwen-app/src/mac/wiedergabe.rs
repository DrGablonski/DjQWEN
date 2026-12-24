//! Was neben der Oberfläche läuft und je Takt nachgeführt wird: Meldungen, Auffüllen,
//! Ansagen, Analyse, Jetzt-läuft-Zentrale und die Sitzung.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use djqwen_app::logik::analysedienst::{ANALYSE_FASSUNG, Analysedienst};
use djqwen_app::logik::ansagen::Ansageauftrag;
use djqwen_app::logik::anschluss::{Anschluss, KONTO_KI, Zulieferer};
use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::melder::Melder;
use djqwen_app::logik::regie::{Ereignis, Sitzung};
use djqwen_app::logik::vorgaben::Vorgaben;
use djqwen_dj::{Llm, LlmZugang, sprechtext};
use djqwen_modell::{Geheimnis, Meldung};

use super::app::{App, SELBST, Schwach};
use super::medien::{Analyseumfeld, Fernbefehl, Laufend, Medien};
use super::stimme::Sprecher;

/// So lange darf der KI-Server für eine Ansage brauchen.
const KI_ANSAGE: Duration = Duration::from_secs(8);
/// So oft wird die Sitzung beim Spielen gespeichert.
const SICHERN: Duration = Duration::from_secs(5);

pub struct Wiedergabe {
    /// Öffnet Titel, sobald die Mediathek da ist.
    pub zulieferer: Arc<Zulieferer>,
    pub medien: Medien,
    sprecher: Sprecher,
    melder: RefCell<Option<Melder>>,
    pub analyse: RefCell<Option<Analysedienst>>,
    gesichert: Cell<Instant>,
    nachgefuehrt: Cell<Instant>,
    /// Die Liste hat sich geändert: Analyse-Vorrang neu setzen.
    vorrang_alt: Cell<bool>,
    /// Neue Ergebnisse, die die Listen noch nicht zeigen.
    listen_alt: Cell<bool>,
    listen_gezeigt: Cell<Instant>,
    /// Der KI-Server hat zuletzt nicht geantwortet.
    pub ki_stumm: Cell<bool>,
}

impl Wiedergabe {
    pub fn neu(zulieferer: Arc<Zulieferer>) -> Self {
        Self {
            zulieferer,
            medien: Medien::default(),
            sprecher: Sprecher::default(),
            melder: RefCell::default(),
            analyse: RefCell::default(),
            gesichert: Cell::new(Instant::now()),
            nachgefuehrt: Cell::new(Instant::now()),
            vorrang_alt: Cell::new(true),
            listen_alt: Cell::new(false),
            listen_gezeigt: Cell::new(Instant::now()),
            ki_stumm: Cell::new(false),
        }
    }
}

/// Der KI-Server aus den Einstellungen, falls er eingeschaltet und vollständig ist.
pub fn ki(anschluss: &Anschluss, v: &Vorgaben, zeitgrenze: Duration) -> Option<Llm> {
    if !v.ki || v.ki_adresse.trim().is_empty() || v.ki_modell.trim().is_empty() {
        return None;
    }
    let schluessel = match anschluss.tresor.holen(KONTO_KI) {
        Ok(Some(s)) => Geheimnis::Schluessel(s),
        _ => Geheimnis::Keins,
    };
    Some(Llm::neu(LlmZugang {
        basis: v.ki_adresse.clone(),
        modell: v.ki_modell.clone(),
        schluessel,
        zeitgrenze,
    }))
}

/// Ton der Stimme ist fertig (kommt auf dem Hauptthread).
fn ansage_fertig(marke: u64, ton: Vec<f32>, rate: u32) {
    if let Some(app) = SELBST.with_borrow(Schwach::upgrade) {
        app.regie.borrow_mut().ansage_bereit(marke, ton, rate);
    }
}

impl App {
    /// Sobald die Mediathek offen ist: Melder, Analyse, Sitzung und Öffner anschließen.
    pub fn wiedergabe_anschliessen(self: &Rc<Self>, anschluss: &Arc<Anschluss>) {
        let w = &self.wiedergabe;
        let _ = w.zulieferer.0.set(anschluss.clone());
        // Nur lesend: es geht nichts an den Server, auch nichts Gesammeltes.
        if !anschluss.nur_lesen() {
            *w.melder.borrow_mut() =
                Some(Melder::neu(anschluss.mediathek.clone(), anschluss.clone()));
        }
        let dienst = Analysedienst::neu(
            w.zulieferer.clone(),
            Arc::new(Analyseumfeld::neu(w.zulieferer.clone())),
        );
        dienst.anhalten(!anschluss.vorgaben().anhoeren);
        *w.analyse.borrow_mut() = Some(dienst);
    }

    /// Befehle von Medientasten, Dock und Jetzt-läuft-Zentrale.
    pub fn fernbedienen(&self, b: Fernbefehl) {
        let spielt = self.regie.borrow().spielt();
        match b {
            Fernbefehl::Spielen if !spielt => self.umschalten(),
            Fernbefehl::Anhalten if spielt => self.umschalten(),
            Fernbefehl::Spielen | Fernbefehl::Anhalten => {}
            Fernbefehl::Umschalten => self.umschalten(),
            Fernbefehl::Weiter => self.weiter(),
            Fernbefehl::Zurueck => self.zurueck_titel(),
            Fernbefehl::Springen(zeit) => self.springen_zu(zeit),
        }
    }

    pub fn medientasten_anmelden(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.wiedergabe.medien.anmelden(move |b| {
            if let Some(app) = app.upgrade() {
                app.fernbedienen(b);
            }
        });
    }

    /// Neuer Bestand: was ist schon angehört?
    pub fn analyse_bestand(&self) {
        let katalog = self.katalog();
        let w = &self.wiedergabe;
        if let Some(d) = w.analyse.borrow().as_ref() {
            let fertig: HashSet<_> = katalog
                .bestand
                .titel
                .iter()
                .filter(|t| {
                    katalog
                        .analyse(&t.id)
                        .is_some_and(|a| a.fassung >= ANALYSE_FASSUNG)
                })
                .map(|t| t.id.clone())
                .collect();
            d.bestand(&katalog.bestand.titel, fertig);
        }
        w.vorrang_alt.set(true);
    }

    /// Je Takt und nach jeder Aktion.
    pub fn wiedergabe_pflegen(self: &Rc<Self>, geaendert: Ereignis) {
        let w = &self.wiedergabe;
        if geaendert.irgendwas() {
            w.vorrang_alt.set(true);
        }
        self.meldungen_zustellen();
        loop {
            let auftrag = self.regie.borrow_mut().nachschub_holen();
            let Some(a) = auftrag else { break };
            let app = Rc::downgrade(self);
            self.dienst.auftrag(
                Spur::Dj,
                move || a.ausfuehren(),
                move |n| {
                    if let (Some(app), Some(n)) = (app.upgrade(), n) {
                        let e = app.regie.borrow_mut().nachschub(n);
                        app.nach(e);
                    }
                },
            );
        }
        let ansage = self.regie.borrow_mut().ansage_auftrag();
        if let Some(a) = ansage {
            self.ansagen(a);
        }
        if w.nachgefuehrt.get().elapsed() < Duration::from_millis(200) && !geaendert.irgendwas() {
            return;
        }
        w.nachgefuehrt.set(Instant::now());
        self.analyse_pflegen();
        self.medien_pflegen();
        let spielt = self.regie.borrow().spielt();
        w.medien.wach_halten(spielt);
        if (geaendert.irgendwas() && w.gesichert.get().elapsed() > Duration::from_secs(1))
            || (spielt && w.gesichert.get().elapsed() > SICHERN)
        {
            self.sitzung_sichern();
        }
    }

    fn meldungen_zustellen(&self) {
        let meldungen = self.regie.borrow_mut().meldungen();
        for (titel, meldung) in meldungen {
            if meldung == Meldung::Gehoert
                && let Some(anschluss) = self.anschluss().cloned()
            {
                self.verlauf_alt
                    .borrow_mut()
                    .insert(0, (titel.id.clone(), super::start::jetzt()));
                let id = titel.id.clone();
                self.dienst.auftrag(
                    Spur::Schreiben,
                    move || anschluss.mediathek.verlauf_eintragen(&id),
                    |_| {},
                );
            }
            if let Some(m) = self.wiedergabe.melder.borrow().as_ref() {
                m.melden(titel, meldung);
            }
        }
    }

    fn ansagen(self: &Rc<Self>, a: Ansageauftrag) {
        let v = self.vorgaben.borrow().clone();
        let Some(anschluss) = self.anschluss().cloned().filter(|_| v.ki) else {
            self.wiedergabe.sprecher.sprechen(
                &sprechtext(&a.text),
                &v.stimme,
                ansage_fertig,
                a.marke,
            );
            return;
        };
        let app = Rc::downgrade(self);
        let stimme = v.stimme.clone();
        let marke = a.marke;
        let ersatz = a.text.clone();
        self.dienst.auftrag(
            Spur::Dj,
            move || ki(&anschluss, &v, KI_ANSAGE).map(|k| k.ansage(&a.lage())),
            move |antwort| {
                let Some(app) = app.upgrade() else { return };
                let antwort = antwort.flatten();
                app.wiedergabe
                    .ki_stumm
                    .set(antwort.as_ref().is_some_and(Option::is_none));
                let text = antwort.flatten().unwrap_or(ersatz);
                app.wiedergabe
                    .sprecher
                    .sprechen(&sprechtext(&text), &stimme, ansage_fertig, marke);
            },
        );
    }

    fn analyse_pflegen(self: &Rc<Self>) {
        let w = &self.wiedergabe;
        let Some(dienst) = &*w.analyse.borrow() else {
            return;
        };
        if w.vorrang_alt.replace(false) {
            let (sofort, liste) = {
                let r = self.regie.borrow();
                let sofort: Vec<_> = r
                    .aktuell()
                    .cloned()
                    .into_iter()
                    .chain(r.naechster_titel())
                    .collect();
                let liste = r
                    .kommend()
                    .iter()
                    .take(20)
                    .map(|e| e.titel.clone())
                    .collect();
                (sofort, liste)
            };
            dienst.vorrang(sofort, liste);
        }
        dienst.vorsicht(self.regie.borrow().laedt());
        let ergebnisse = dienst.ergebnisse();
        let stand = dienst.stand();
        if let Some(ui) = self.ui() {
            ui.einstellungen.hoerstand_zeigen(stand);
        }
        if !ergebnisse.is_empty() {
            let laufend = self.aktuell().map(|t| t.id.clone());
            let mut sichtbar = false;
            for (id, analyse) in ergebnisse {
                sichtbar |= laufend.as_ref() == Some(&id);
                self.analyse_vergessen(&id);
                self.regie.borrow_mut().analyse_neu(&id, analyse);
            }
            w.listen_alt.set(true);
            if sichtbar {
                self.darstellen();
            }
        }
        if w.listen_alt.get() && w.listen_gezeigt.get().elapsed() > Duration::from_secs(5) {
            w.listen_alt.set(false);
            w.listen_gezeigt.set(Instant::now());
            if let Some(ui) = self.ui() {
                ui.mediathek.markierung_auffrischen();
                ui.seite.markierung_auffrischen();
                ui.infos.auffrischen();
            }
        }
    }

    fn medien_pflegen(self: &Rc<Self>) {
        // Beispiele und Prüfläufe lassen die Zentrale des Nutzers in Ruhe.
        if self.optionen.beispiel || self.optionen.pruefbetrieb() {
            return;
        }
        let stand = {
            let r = self.regie.borrow();
            r.aktuell()
                .cloned()
                .map(|t| (t, r.position(), r.dauer(), r.spielt() && !r.laedt()))
        };
        let laufend = stand.as_ref().map(|(t, position, dauer, spielt)| Laufend {
            titel: t,
            position: *position,
            dauer: *dauer,
            spielt: *spielt,
            cover: self.pultcover(t),
        });
        self.wiedergabe.medien.zeigen(laufend);
    }

    /// Schlange, Stelle und Filter merken.
    pub fn sitzung_sichern(&self) {
        self.wiedergabe.gesichert.set(Instant::now());
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        let Some(sitzung) = self.regie.borrow().sitzung() else {
            return;
        };
        self.dienst.auftrag(
            Spur::Schreiben,
            move || sitzung_schreiben(&anschluss, &sitzung),
            |_| {},
        );
    }

    /// Beim Beenden: alles gleich speichern, nichts hängen lassen.
    pub fn aufraeumen(&self) {
        let meldungen = self.regie.borrow_mut().verabschieden();
        if let Some(anschluss) = self.anschluss() {
            if let Some(s) = self.regie.borrow().sitzung() {
                sitzung_schreiben(anschluss, &s);
            }
            // Vorgaben noch einmal, falls die Schreibspur nicht fertig wurde.
            let _ = anschluss.vorgaben_speichern(&self.vorgaben.borrow());
        }
        if let Some(mut m) = self.wiedergabe.melder.borrow_mut().take() {
            for (titel, meldung) in meldungen {
                m.melden(titel, meldung);
            }
            m.beenden(Duration::from_secs(2));
        }
        self.wiedergabe.analyse.borrow_mut().take();
        self.wiedergabe.medien.zeigen(None);
        self.wiedergabe.medien.wach_halten(false);
    }
}

fn sitzung_schreiben(anschluss: &Anschluss, sitzung: &Sitzung) {
    if let Ok(v) = serde_json::to_value(sitzung) {
        // Scheitert das Speichern, gilt beim nächsten Start der vorige Stand.
        let _ = anschluss.mediathek.warteschlange_speichern(&v);
    }
}
