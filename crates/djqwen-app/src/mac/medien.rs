//! Was macOS von der Musik weiß und was DjQwen von macOS erfragt: Jetzt-läuft-Zentrale und
//! Medientasten, Ruhezustand, Ausgabegeräte, Strom und Stromsparmodus.
//!
//! `unsafe` steht hier nur für die Aufrufe der Systemschnittstellen.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use block2::RcBlock;
use djqwen_app::logik::analysedienst::{Umfeld, am_netzteil, strom_erlaubt};
use djqwen_app::logik::anschluss::Zulieferer;
use djqwen_app::logik::katalog::{albumname, kuenstlername, titelname};
use djqwen_modell::{Analyse, Kennung, Titel};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AllocAnyThread, Message};
use objc2_app_kit::NSImage;
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, kAudioHardwarePropertyDevices, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString, CGSize};
use objc2_foundation::{
    NSActivityOptions, NSMutableDictionary, NSNumber, NSObjectProtocol, NSProcessInfo, NSString,
};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPMediaItemArtwork, MPMediaItemPropertyAlbumTitle,
    MPMediaItemPropertyArtist, MPMediaItemPropertyArtwork, MPMediaItemPropertyPlaybackDuration,
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingInfoPropertyElapsedPlaybackTime,
    MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};

/// Ein Befehl von Medientasten, Kopfhörern oder der Jetzt-läuft-Zentrale.
#[derive(Clone, Copy, Debug)]
pub enum Fernbefehl {
    Spielen,
    Anhalten,
    Umschalten,
    Weiter,
    Zurueck,
    Springen(f64),
}

/// Stand, wie ihn die Jetzt-läuft-Zentrale zeigt.
pub struct Laufend<'a> {
    pub titel: &'a Titel,
    pub position: f64,
    pub dauer: f64,
    pub spielt: bool,
    pub cover: Retained<NSImage>,
}

struct Gezeigt {
    id: Kennung,
    spielt: bool,
    dauer: f64,
    position: f64,
    wann: Instant,
    /// Adresse des Bildes: ein nachgeladenes Cover wird nachgereicht.
    cover: usize,
}

#[derive(Default)]
pub struct Medien {
    gezeigt: RefCell<Option<Gezeigt>>,
    /// Solange vorhanden, schläft der Mac nicht von selbst ein.
    wach: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
    angemeldet: Cell<bool>,
}

impl Medien {
    /// Die Befehle der Medientasten annehmen; `tun` läuft auf dem Hauptthread.
    pub fn anmelden(&self, tun: impl Fn(Fernbefehl) + Clone + 'static) {
        if self.angemeldet.replace(true) {
            return;
        }
        // SAFETY: die Befehlszentrale lebt so lange wie das Programm; die Blöcke werden
        // von ihr gehalten und auf dem Hauptthread gerufen.
        unsafe {
            let z = MPRemoteCommandCenter::sharedCommandCenter();
            let an = |befehl: Retained<MPRemoteCommand>, was: Fernbefehl| {
                let tun = tun.clone();
                let block = RcBlock::new(move |_: NonNull<MPRemoteCommandEvent>| {
                    abfangen("Medientaste", || {
                        tun(was);
                        MPRemoteCommandHandlerStatus::Success
                    })
                    .unwrap_or(MPRemoteCommandHandlerStatus::CommandFailed)
                });
                befehl.setEnabled(true);
                befehl.addTargetWithHandler(&block);
            };
            an(z.playCommand(), Fernbefehl::Spielen);
            an(z.pauseCommand(), Fernbefehl::Anhalten);
            an(z.togglePlayPauseCommand(), Fernbefehl::Umschalten);
            an(z.nextTrackCommand(), Fernbefehl::Weiter);
            an(z.previousTrackCommand(), Fernbefehl::Zurueck);
            let tun = tun.clone();
            let block = RcBlock::new(move |e: NonNull<MPRemoteCommandEvent>| {
                abfangen("Medientaste", || {
                    let e: &AnyObject = e.as_ref();
                    match e.downcast_ref::<MPChangePlaybackPositionCommandEvent>() {
                        Some(e) => {
                            tun(Fernbefehl::Springen(e.positionTime()));
                            MPRemoteCommandHandlerStatus::Success
                        }
                        None => MPRemoteCommandHandlerStatus::CommandFailed,
                    }
                })
                .unwrap_or(MPRemoteCommandHandlerStatus::CommandFailed)
            });
            let springen = z.changePlaybackPositionCommand();
            springen.setEnabled(true);
            springen.addTargetWithHandler(&block);
        }
    }

    /// Die Jetzt-läuft-Zentrale nachführen; nur bei Änderungen, die sie nicht selbst
    /// weiterrechnen kann.
    pub fn zeigen(&self, l: Option<Laufend>) {
        // SAFETY: die Zentrale darf vom Hauptthread beschrieben werden.
        let zentrale = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
        let Some(l) = l else {
            if self.gezeigt.borrow_mut().take().is_some() {
                // SAFETY: nil leert die Anzeige.
                unsafe {
                    zentrale.setNowPlayingInfo(None);
                    zentrale.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                }
            }
            return;
        };
        let cover = Retained::as_ptr(&l.cover) as usize;
        let gleich = self.gezeigt.borrow().as_ref().is_some_and(|g| {
            let erwartet = if g.spielt {
                g.position + g.wann.elapsed().as_secs_f64()
            } else {
                g.position
            };
            g.id == l.titel.id
                && g.spielt == l.spielt
                && g.cover == cover
                && (g.dauer - l.dauer).abs() < 0.5
                && (erwartet - l.position).abs() < 1.5
        });
        if gleich {
            return;
        }
        let angaben = NSMutableDictionary::<NSString, AnyObject>::new();
        let setzen = |schluessel: &NSString, wert: &AnyObject| {
            angaben.insert(schluessel, wert);
        };
        // SAFETY: Systemkonstanten mit den dokumentierten Werttypen.
        unsafe {
            setzen(
                MPMediaItemPropertyTitle,
                &NSString::from_str(titelname(l.titel)),
            );
            setzen(
                MPMediaItemPropertyArtist,
                &NSString::from_str(kuenstlername(l.titel)),
            );
            setzen(
                MPMediaItemPropertyAlbumTitle,
                &NSString::from_str(albumname(l.titel)),
            );
            setzen(
                MPMediaItemPropertyPlaybackDuration,
                &NSNumber::new_f64(l.dauer),
            );
            setzen(
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
                &NSNumber::new_f64(l.position),
            );
            setzen(
                MPNowPlayingInfoPropertyPlaybackRate,
                &NSNumber::new_f64(if l.spielt { 1.0 } else { 0.0 }),
            );
            let bild = l.cover.retain();
            let groesse = bild.size();
            let block = RcBlock::new(move |_: CGSize| NonNull::from(&*bild));
            let grafik = MPMediaItemArtwork::initWithBoundsSize_requestHandler(
                MPMediaItemArtwork::alloc(),
                groesse,
                &block,
            );
            setzen(MPMediaItemPropertyArtwork, &grafik);
            zentrale.setNowPlayingInfo(Some(&angaben));
            zentrale.setPlaybackState(if l.spielt {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
        *self.gezeigt.borrow_mut() = Some(Gezeigt {
            id: l.titel.id.clone(),
            spielt: l.spielt,
            dauer: l.dauer,
            position: l.position,
            wann: Instant::now(),
            cover,
        });
    }

    /// Bei laufender Musik den Leerlauf-Schlaf des Systems (nicht des Bildschirms)
    /// verhindern und App Nap fernhalten.
    pub fn wach_halten(&self, an: bool) {
        let mut wach = self.wach.borrow_mut();
        let info = NSProcessInfo::processInfo();
        match (an, wach.is_some()) {
            (true, false) => {
                *wach = Some(info.beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiated,
                    &NSString::from_str("Musik läuft"),
                ));
            }
            (false, true) => {
                if let Some(a) = wach.take() {
                    // SAFETY: das Zeichen stammt aus `beginActivity`.
                    unsafe { info.endActivity(&a) };
                }
            }
            _ => {}
        }
    }
}

/// Die Namen aller angeschlossenen Audiogeräte.
fn geraetenamen() -> Option<Vec<String>> {
    let adresse = |selektor| AudioObjectPropertyAddress {
        mSelector: selektor,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut frage = adresse(kAudioHardwarePropertyDevices);
    let system = kAudioObjectSystemObject as AudioObjectID;
    let mut groesse = 0u32;
    // SAFETY: Größe der Liste erfragen; alle Zeiger zeigen auf lebende Werte.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            system,
            NonNull::from(&mut frage),
            0,
            std::ptr::null(),
            NonNull::from(&mut groesse),
        )
    };
    if status != 0 {
        return None;
    }
    let mut ids = vec![0 as AudioObjectID; groesse as usize / size_of::<AudioObjectID>()];
    let ziel = NonNull::new(ids.as_mut_ptr())?.cast::<c_void>();
    // SAFETY: `ids` hat genau `groesse` Byte.
    let status = unsafe {
        AudioObjectGetPropertyData(
            system,
            NonNull::from(&mut frage),
            0,
            std::ptr::null(),
            NonNull::from(&mut groesse),
            ziel,
        )
    };
    if status != 0 {
        return None;
    }
    ids.truncate(groesse as usize / size_of::<AudioObjectID>());
    let mut namen = Vec::new();
    for id in ids {
        let mut frage = adresse(kAudioObjectPropertyName);
        let mut name: *mut CFString = std::ptr::null_mut();
        let mut groesse = size_of::<*mut CFString>() as u32;
        // SAFETY: die Eigenschaft liefert einen CFString, den wir freigeben müssen.
        let status = unsafe {
            AudioObjectGetPropertyData(
                id,
                NonNull::from(&mut frage),
                0,
                std::ptr::null(),
                NonNull::from(&mut groesse),
                NonNull::from(&mut name).cast(),
            )
        };
        if status == 0
            && let Some(n) = NonNull::new(name)
        {
            // SAFETY: Rückgabe mit +1.
            namen.push(unsafe { CFRetained::from_raw(n) }.to_string());
        }
    }
    Some(namen)
}

/// Gibt es das Ausgabegerät noch? Im Zweifel ja.
pub fn geraet_angeschlossen(name: &str) -> bool {
    geraetenamen().is_none_or(|n| n.iter().any(|x| x == name))
}

/// Die Umgebung des Analyse-Fadens: Strom, Rang und Ablage.
pub struct Analyseumfeld {
    zulieferer: std::sync::Arc<Zulieferer>,
    /// Letzte Antwort zum Strom und wann sie kam.
    strom: Mutex<Option<(Instant, (bool, bool))>>,
}

impl Analyseumfeld {
    pub fn neu(zulieferer: std::sync::Arc<Zulieferer>) -> Self {
        Self {
            zulieferer,
            strom: Mutex::default(),
        }
    }
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(klasse: u32, rang: i32) -> i32;
}

/// `QOS_CLASS_UTILITY` und `QOS_CLASS_BACKGROUND` aus `<sys/qos.h>`.
const QOS_HILFE: u32 = 0x11;
const QOS_HINTERGRUND: u32 = 0x09;

impl Analyseumfeld {
    /// (Mediathek erlaubt, am Netzteil); `pmset` nur einmal je Minute.
    fn lage(&self) -> (bool, bool) {
        let mut merk = self.strom.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((wann, lage)) = *merk
            && wann.elapsed() < Duration::from_secs(60)
        {
            return lage;
        }
        let pmset = std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let sparen = NSProcessInfo::processInfo().isLowPowerModeEnabled();
        let lage = (strom_erlaubt(&pmset, sparen), am_netzteil(&pmset, sparen));
        *merk = Some((Instant::now(), lage));
        lage
    }
}

impl Umfeld for Analyseumfeld {
    fn bibliothek_erlaubt(&self) -> bool {
        self.lage().0
    }

    fn am_netz(&self) -> bool {
        self.lage().1
    }

    fn rang(&self, zuegig: bool) {
        // Hintergrundrang drosselt auch das Laden; er gilt nur auf Akku.
        let klasse = if zuegig { QOS_HILFE } else { QOS_HINTERGRUND };
        // SAFETY: ändert nur den Rang des rufenden Fadens.
        unsafe { pthread_set_qos_class_self_np(klasse, 0) };
    }

    fn speichern(&self, id: &str, analyse: &Analyse) {
        if let Some(a) = self.zulieferer.0.get() {
            // Lässt sie sich nicht speichern, wird sie beim nächsten Start neu erstellt.
            let _ = a.mediathek.analyse_speichern(id, analyse);
        }
    }
}
