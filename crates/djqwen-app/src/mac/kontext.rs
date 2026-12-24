//! Kontextmenüs und das, was sie auslösen: Favoriten und eigene Playlists.

use djqwen_app::logik::protokoll::abfangen;
use std::rc::Rc;
use std::sync::Arc;

use block2::RcBlock;
use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::katalog::{Katalog, kuenstlername};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::text::tausender;
use djqwen_modell::{Bibliothek, Kennung, Playlist, QuellenArt, Titel};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSButton, NSControlStateValueOff, NSControlStateValueOn,
    NSMenu, NSMenuItem, NSResponder, NSTextField,
};

use super::app::App;
use super::hilfen::{Rahmen, ns, punkt, rect, strich};

/// Was ein Menüpunkt mit der App tut.
pub type Tat = Box<dyn Fn(&Rc<App>)>;

/// Beschriftung einer Bibliothek in Häkchenlisten.
pub fn bibliotheksname(b: &Bibliothek) -> String {
    format!("{} ({} Titel)", b.name, tausender(b.anzahl))
}

/// Selbst angelegte Playlists dürfen geändert werden, die der Server nicht.
pub fn eigene_playlist(id: &str) -> bool {
    id.starts_with("app:")
}

impl App {
    /// Eine Zeile „Titel“ samt Aktion; `self` wird nur schwach gehalten.
    fn menuepunkt(
        self: &Rc<Self>,
        menue: &NSMenu,
        titel: &str,
        tun: impl Fn(&Rc<App>) + 'static,
    ) -> Retained<super::hilfen::Punkt> {
        let app = Rc::downgrade(self);
        punkt(self.mtm, menue, titel, move || {
            if let Some(app) = app.upgrade() {
                tun(&app);
            }
        })
    }

    fn untermenue(&self, menue: &NSMenu, titel: &str) -> Retained<NSMenu> {
        let eintrag = NSMenuItem::new(self.mtm);
        eintrag.setTitle(&ns(titel));
        let unter = NSMenu::new(self.mtm);
        eintrag.setSubmenu(Some(&unter));
        menue.addItem(&eintrag);
        unter
    }

    /// Menü für einen oder mehrere Titel. `playlist` ist die gerade angezeigte.
    pub fn titelmenue(
        self: &Rc<Self>,
        menue: &NSMenu,
        ids: Vec<Kennung>,
        playlist: Option<Kennung>,
    ) {
        let katalog = self.katalog();
        let Some(erster) = ids.first().and_then(|i| katalog.titel(i)).cloned() else {
            return;
        };
        let alle: Rc<[Kennung]> = ids.clone().into();
        let l = alle.clone();
        self.menuepunkt(menue, "Abspielen", move |a| a.spiele_reihe(&l));
        let l = alle.clone();
        self.menuepunkt(menue, "Als Nächstes spielen", move |a| a.als_naechstes(&l));
        let l = alle.clone();
        self.menuepunkt(menue, "Ans Ende der Liste", move |a| a.ans_ende(&l));
        strich(self.mtm, menue);
        if let Some(album) = erster
            .album_id
            .clone()
            .filter(|i| katalog.album(i).is_some())
        {
            self.menuepunkt(menue, "Zum Album", move |a| {
                a.zeigen(Ansicht::Album(album.clone()));
            });
        }
        let name = kuenstlername(&erster).to_owned();
        if katalog.interpret(&name).is_some() {
            self.menuepunkt(menue, "Zum Künstler", move |a| {
                a.zeigen(Ansicht::Interpret(name.clone()));
            });
        }
        strich(self.mtm, menue);
        self.playlistmenue(menue, &katalog, alle.clone());
        if let Some(p) = playlist.filter(|p| eigene_playlist(p)) {
            let l = alle.clone();
            self.menuepunkt(menue, "Aus dieser Playlist entfernen", move |a| {
                a.aus_playlist(&p, &l);
            });
        }
        let favorit = erster.favorit;
        let l = alle.clone();
        let p = self.menuepunkt(menue, "Favorit", move |a| {
            for id in l.iter() {
                a.favorit_setzen(id, !favorit);
            }
        });
        if favorit {
            p.setState(NSControlStateValueOn);
        }
        strich(self.mtm, menue);
        let id = erster.id.clone();
        self.menuepunkt(menue, "Infos", move |a| a.infos_zeigen(&id));
    }

    pub fn albummenue(self: &Rc<Self>, menue: &NSMenu, album: &Kennung) {
        let katalog = self.katalog();
        let Some(a) = katalog.album(album).cloned() else {
            return;
        };
        let titel: Rc<[Kennung]> = katalog.kennungen(&katalog.titel_von_album(album)).into();
        let l = titel.clone();
        self.menuepunkt(menue, "Abspielen", move |a| a.spiele_reihe(&l));
        let l = titel.clone();
        self.menuepunkt(menue, "Zufällig abspielen", move |a| a.zufaellig(&l));
        let l = titel.clone();
        self.menuepunkt(menue, "Als Nächstes spielen", move |a| a.als_naechstes(&l));
        let l = titel.clone();
        self.menuepunkt(menue, "Ans Ende der Liste", move |a| a.ans_ende(&l));
        strich(self.mtm, menue);
        if self.ansicht() != Ansicht::Album(a.id.clone()) {
            let id = a.id.clone();
            self.menuepunkt(menue, "Album zeigen", move |app| {
                app.zeigen(Ansicht::Album(id.clone()));
            });
        }
        if katalog.interpret(&a.kuenstler).is_some() {
            let name = a.kuenstler.clone();
            self.menuepunkt(menue, "Zum Künstler", move |app| {
                app.zeigen(Ansicht::Interpret(name.clone()));
            });
        }
        strich(self.mtm, menue);
        self.playlistmenue(menue, &katalog, titel);
    }

    fn playlistmenue(self: &Rc<Self>, menue: &NSMenu, katalog: &Katalog, ids: Rc<[Kennung]>) {
        let unter = self.untermenue(menue, "Zu Playlist hinzufügen");
        let l = ids.clone();
        self.menuepunkt(&unter, "Neue Playlist …", move |a| {
            a.neue_playlist(l.to_vec())
        });
        let eigene: Vec<(Kennung, String)> = katalog
            .bestand
            .playlists
            .iter()
            .filter(|p| eigene_playlist(&p.id))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        if !eigene.is_empty() {
            strich(self.mtm, &unter);
        }
        for (id, name) in eigene {
            let l = ids.clone();
            self.menuepunkt(&unter, &name, move |a| a.zur_playlist(&id, &l));
        }
    }

    pub fn infos_zeigen(self: &Rc<Self>, id: &Kennung) {
        if let Some(ui) = self.ui() {
            ui.infos.zeigen(id);
        }
    }

    /// Favorit in der Mediathek und, wenn möglich, beim Server setzen.
    pub fn favorit_setzen(self: &Rc<Self>, id: &Kennung, an: bool) {
        let katalog = self.katalog();
        let Some(t) = katalog.titel(id).cloned() else {
            return;
        };
        let Some(anschluss) = self.anschluss().cloned() else {
            self.katalog_setzen(Arc::new(katalog.mit_favorit(id, an)));
            return;
        };
        let a = anschluss.clone();
        let id = id.clone();
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Schreiben,
            move || {
                a.mediathek
                    .favorit_setzen(&id, an)
                    .is_ok()
                    .then(|| a.katalog())
            },
            move |k| {
                if let (Some(app), Some(Some(k))) = (app.upgrade(), k) {
                    app.katalog_setzen(Arc::new(k));
                }
            },
        );
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                // Auch die Server der ausgeblendeten Doppelgänger sollen es wissen.
                let mut ergebnis = Ok(());
                for kennung in
                    std::iter::once(t.id.clone()).chain(anschluss.mediathek.zwillinge(&t.id))
                {
                    let Some((art, _)) = QuellenArt::zerlegen(&kennung) else {
                        continue;
                    };
                    if art == QuellenArt::Ordner {
                        continue;
                    }
                    let mut doppel = Titel::clone(&t);
                    doppel.id = kennung;
                    let angenommen = anschluss
                        .wiederherstellen(art)
                        .and_then(|q| q.favorit(&doppel, an));
                    // Ab jetzt gilt für den Titel wieder, was der Server sagt. Nur lesend
                    // wurde nichts gesendet.
                    if angenommen.is_ok() && !anschluss.nur_lesen() {
                        let _ = anschluss.mediathek.favorit_bestaetigt(&doppel.id, an);
                    }
                    ergebnis = ergebnis.and(angenommen);
                }
                ergebnis
            },
            move |e| {
                if let (Some(app), Some(Err(e))) = (app.upgrade(), e) {
                    app.hinweis(
                        "Der Server hat den Favoriten nicht angenommen",
                        &e.to_string(),
                    );
                }
            },
        );
    }

    /// Nach dem Anmelden: welche Bibliotheken des Servers sollen geladen werden?
    pub fn bibliotheken_fragen(self: &Rc<Self>, art: QuellenArt) {
        let Some(ui) = self.ui() else { return };
        let Some((alle, gewaehlt)) = self.lage.bibliotheken.borrow().get(&art).cloned() else {
            return;
        };
        let a = NSAlert::new(self.mtm);
        a.setMessageText(&ns("Was soll geladen werden?"));
        a.setInformativeText(&ns(
            "Dein Server hat mehrere Bibliotheken. Du kannst das später in den \
             Einstellungen ändern.",
        ));
        a.addButtonWithTitle(&ns("Musik laden"));
        let kasten = Rahmen::neu(self.mtm);
        kasten.setFrame(rect(0.0, 0.0, 260.0, alle.len() as f64 * 24.0));
        let haken: Vec<_> = alle
            .iter()
            .enumerate()
            .map(|(i, b)| {
                // SAFETY: ohne Ziel und Aktion; nur der Zustand wird gelesen.
                let k = unsafe {
                    NSButton::checkboxWithTitle_target_action(
                        &ns(&bibliotheksname(b)),
                        None,
                        None,
                        self.mtm,
                    )
                };
                k.setState(if gewaehlt.contains(&b.id) {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                k.setFrame(rect(0.0, i as f64 * 24.0, 260.0, 20.0));
                kasten.addSubview(&k);
                (b.id.clone(), k)
            })
            .collect();
        a.setAccessoryView(Some(&kasten));
        let app = Rc::downgrade(self);
        let block = RcBlock::new(move |_| {
            abfangen("Blatt", || {
                let Some(app) = app.upgrade() else { return };
                let ids: Vec<String> = haken
                    .iter()
                    .filter(|(_, k)| k.state() == NSControlStateValueOn)
                    .map(|(id, _)| id.clone())
                    .collect();
                app.bibliotheken_setzen(art, (!ids.is_empty()).then_some(ids));
            });
        });
        a.beginSheetModalForWindow_completionHandler(&ui.fenster, Some(&block));
    }

    /// Eine Änderung an den eigenen Playlists, mit oder ohne Datenbank.
    fn playlists_aendern(
        self: &Rc<Self>,
        beispiel: impl FnOnce(&mut Vec<Playlist>),
        echt: impl FnOnce(&djqwen_app::logik::anschluss::Anschluss) + Send + 'static,
    ) {
        let Some(anschluss) = self.anschluss().cloned() else {
            let katalog = self.katalog();
            let mut liste = katalog.playlisten();
            beispiel(&mut liste);
            self.katalog_setzen(Arc::new(katalog.mit_playlists(liste)));
            return;
        };
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Schreiben,
            move || {
                echt(&anschluss);
                anschluss.katalog()
            },
            move |k| {
                if let (Some(app), Some(k)) = (app.upgrade(), k) {
                    app.katalog_setzen(Arc::new(k));
                }
            },
        );
    }

    pub fn zur_playlist(self: &Rc<Self>, playlist: &Kennung, ids: &[Kennung]) {
        let katalog = self.katalog();
        let Some(p) = katalog.playlist(playlist) else {
            return;
        };
        let mut liste = p.titel_ids.clone();
        liste.extend(ids.iter().filter(|i| !p.titel_ids.contains(i)).cloned());
        self.playlist_titel(playlist.clone(), liste);
    }

    pub fn aus_playlist(self: &Rc<Self>, playlist: &Kennung, ids: &[Kennung]) {
        let katalog = self.katalog();
        let Some(p) = katalog.playlist(playlist) else {
            return;
        };
        let liste = p
            .titel_ids
            .iter()
            .filter(|i| !ids.contains(i))
            .cloned()
            .collect();
        self.playlist_titel(playlist.clone(), liste);
    }

    fn playlist_titel(self: &Rc<Self>, id: Kennung, titel: Vec<Kennung>) {
        let (i, t) = (id.clone(), titel.clone());
        self.playlists_aendern(
            move |l| {
                if let Some(p) = l.iter_mut().find(|p| p.id == i) {
                    p.titel_ids = t;
                }
            },
            move |a| {
                let _ = a.mediathek.playlist_titel_setzen(&id, &titel);
            },
        );
    }

    pub fn neue_playlist(self: &Rc<Self>, ids: Vec<Kennung>) {
        self.name_erfragen("Neue Playlist", "Anlegen", "", move |app, name| {
            let (n, t) = (name.clone(), ids.clone());
            let ids = ids.clone();
            app.playlists_aendern(
                move |l| {
                    let nummer = (1..)
                        .find(|i| !l.iter().any(|p| *p.id == *format!("app:{i}")))
                        .unwrap_or(0);
                    l.push(Playlist {
                        id: format!("app:{nummer}").into(),
                        name: n,
                        titel_ids: t,
                    });
                },
                move |a| {
                    let _ = a.mediathek.playlist_anlegen(&name, &ids);
                },
            );
        });
    }

    pub fn playlist_umbenennen(self: &Rc<Self>, id: Kennung) {
        let katalog = self.katalog();
        let Some(alt) = katalog.playlist(&id).map(|p| p.name.clone()) else {
            return;
        };
        self.name_erfragen(
            "Playlist umbenennen",
            "Umbenennen",
            &alt,
            move |app, name| {
                let (i, n) = (id.clone(), name.clone());
                let id = id.clone();
                app.playlists_aendern(
                    move |l| {
                        if let Some(p) = l.iter_mut().find(|p| p.id == i) {
                            p.name = n;
                        }
                    },
                    move |a| {
                        let _ = a.mediathek.playlist_umbenennen(&id, &name);
                    },
                );
            },
        );
    }

    pub fn playlist_loeschen(self: &Rc<Self>, id: Kennung) {
        let katalog = self.katalog();
        let (Some(name), Some(ui)) = (katalog.playlist(&id).map(|p| p.name.clone()), self.ui())
        else {
            return;
        };
        let frage = NSAlert::new(self.mtm);
        frage.setMessageText(&ns(&format!("Playlist „{name}“ löschen?")));
        frage.setInformativeText(&ns("Die Musik selbst bleibt, wo sie ist."));
        frage
            .addButtonWithTitle(&ns("Löschen"))
            .setHasDestructiveAction(true);
        frage.addButtonWithTitle(&ns("Abbrechen"));
        let app = Rc::downgrade(self);
        let block = RcBlock::new(move |antwort| {
            abfangen("Blatt", || {
                let Some(app) = app.upgrade() else { return };
                if antwort != NSAlertFirstButtonReturn {
                    return;
                }
                let (i, id) = (id.clone(), id.clone());
                app.playlists_aendern(
                    move |l| l.retain(|p| p.id != i),
                    move |a| {
                        let _ = a.mediathek.playlist_loeschen(&id);
                    },
                );
            });
        });
        frage.beginSheetModalForWindow_completionHandler(&ui.fenster, Some(&block));
    }

    /// Kurze Meldung als Blatt am Fenster.
    pub fn hinweis(&self, titel: &str, text: &str) {
        let Some(ui) = self.ui() else { return };
        let a = NSAlert::new(self.mtm);
        a.setMessageText(&ns(titel));
        a.setInformativeText(&ns(text));
        a.beginSheetModalForWindow_completionHandler(&ui.fenster, None);
    }

    fn name_erfragen(
        self: &Rc<Self>,
        titel: &str,
        knopf: &str,
        vorschlag: &str,
        dann: impl Fn(&Rc<App>, String) + 'static,
    ) {
        let Some(ui) = self.ui() else { return };
        let a = NSAlert::new(self.mtm);
        a.setMessageText(&ns(titel));
        a.addButtonWithTitle(&ns(knopf));
        a.addButtonWithTitle(&ns("Abbrechen"));
        let feld = NSTextField::textFieldWithString(&ns(vorschlag), self.mtm);
        feld.setFrame(rect(0.0, 0.0, 260.0, 24.0));
        feld.setPlaceholderString(Some(&ns("Name")));
        a.setAccessoryView(Some(&feld));
        let app = Rc::downgrade(self);
        let block = RcBlock::new(move |antwort| {
            abfangen("Blatt", || {
                let name = feld.stringValue().to_string().trim().to_owned();
                if antwort == NSAlertFirstButtonReturn
                    && !name.is_empty()
                    && let Some(app) = app.upgrade()
                {
                    dann(&app, name);
                }
            });
        });
        a.beginSheetModalForWindow_completionHandler(&ui.fenster, Some(&block));
        // Gleich tippen können.
        let feld = a.accessoryView();
        a.window()
            .makeFirstResponder(feld.as_deref().map(|v| -> &NSResponder { v }));
    }
}
