//! Die Ansagen sprechen: eine Systemstimme schreibt in Puffer, der Ton-Kern legt sie über
//! die Musik.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use djqwen_app::logik::ansagen::aussteuern;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_avf_audio::{
    AVAudioBuffer, AVAudioPCMBuffer, AVSpeechSynthesisVoice, AVSpeechSynthesisVoiceQuality,
    AVSpeechSynthesizer, AVSpeechUtterance,
};
use objc2_foundation::NSString;

/// Länger wird keine Ansage (Sekunden).
const HOECHSTENS: f64 = 20.0;

/// Eine installierte deutsche Stimme.
#[derive(Clone, Debug)]
pub struct Stimmwahl {
    pub kennung: String,
    pub name: String,
}

struct Rang {
    guete: isize,
    echt: bool,
    deutsch: bool,
}

/// Deutsche Stimmen, die beste zuerst.
pub fn stimmen() -> Vec<Stimmwahl> {
    // SAFETY: reine Abfragen der installierten Stimmen.
    let alle = unsafe { AVSpeechSynthesisVoice::speechVoices() };
    let mut liste: Vec<(Rang, Stimmwahl)> = alle
        .iter()
        .filter_map(|v| {
            // SAFETY: Eigenschaften einer Stimme.
            let (sprache, kennung, name, guete) = unsafe {
                (
                    v.language().to_string(),
                    v.identifier().to_string(),
                    v.name().to_string(),
                    v.quality(),
                )
            };
            if !sprache.starts_with("de") {
                return None;
            }
            let zusatz = match guete {
                AVSpeechSynthesisVoiceQuality::Premium if !name.contains('(') => " (Premium)",
                AVSpeechSynthesisVoiceQuality::Enhanced if !name.contains('(') => " (Erweitert)",
                _ => "",
            };
            let rang = Rang {
                guete: guete.0,
                // Die Eloquence- und Effektstimmen klingen nach Maschine.
                echt: kennung.starts_with("com.apple.voice."),
                deutsch: sprache == "de-DE",
            };
            Some((
                rang,
                Stimmwahl {
                    kennung,
                    name: format!("{name}{zusatz}"),
                },
            ))
        })
        .collect();
    liste.sort_by(|(a, x), (b, y)| {
        (b.echt, b.guete, b.deutsch)
            .cmp(&(a.echt, a.guete, a.deutsch))
            .then_with(|| x.name.cmp(&y.name))
    });
    liste.into_iter().map(|(_, s)| s).collect()
}

/// Gewählte Stimme, sonst die beste installierte.
fn stimme(wunsch: &str) -> Option<Retained<AVSpeechSynthesisVoice>> {
    let liste = stimmen();
    let wahl = liste
        .iter()
        .find(|s| s.kennung == wunsch || s.name == wunsch)
        .or_else(|| liste.first())?;
    // SAFETY: Kennung aus der Liste der Stimmen.
    unsafe { AVSpeechSynthesisVoice::voiceWithIdentifier(&NSString::from_str(&wahl.kennung)) }
}

/// So lange ohne neuen Puffer gilt die Ansage als fertig: nicht jedes macOS schickt den
/// leeren Abschlusspuffer.
const STILL: Duration = Duration::from_millis(600);

#[derive(Default)]
struct Puffer {
    daten: Vec<f32>,
    rate: u32,
    fertig: bool,
    /// Wann zuletzt etwas kam.
    zuletzt: Option<Instant>,
}

/// Den Ton einmal weitergeben.
fn abliefern(p: &mut Puffer, fertig: fn(u64, Vec<f32>, u32), marke: u64) {
    if std::mem::replace(&mut p.fertig, true) {
        return;
    }
    let mut ton = std::mem::take(&mut p.daten);
    let rate = p.rate;
    aussteuern(&mut ton);
    DispatchQueue::main().exec_async(move || {
        abfangen("Ansage fertig", || fertig(marke, ton, rate));
    });
}

fn sperren(m: &Mutex<Puffer>) -> MutexGuard<'_, Puffer> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Einen Puffer anhängen; `true`, wenn die Ansage zu Ende ist.
fn anhaengen(puffer: &mut Puffer, b: &AVAudioBuffer) -> bool {
    let objekt: &AnyObject = b;
    let Some(pcm) = objekt.downcast_ref::<AVAudioPCMBuffer>() else {
        return false;
    };
    // SAFETY: Format und Kanäle gehören zum Puffer; gelesen wird nur bis `frameLength`.
    unsafe {
        let n = pcm.frameLength() as usize;
        if n == 0 {
            return true;
        }
        let rate = pcm.format().sampleRate();
        let schritt = pcm.stride();
        puffer.rate = rate as u32;
        if puffer.daten.len() as f64 > HOECHSTENS * rate {
            return false;
        }
        let fliess = pcm.floatChannelData();
        let ganz = pcm.int16ChannelData();
        if !fliess.is_null() {
            let kanal = (*fliess).as_ptr();
            puffer.daten.extend((0..n).map(|i| *kanal.add(i * schritt)));
        } else if !ganz.is_null() {
            let kanal = (*ganz).as_ptr();
            puffer
                .daten
                .extend((0..n).map(|i| f32::from(*kanal.add(i * schritt)) / 32768.0));
        }
    }
    false
}

type Block = RcBlock<dyn Fn(std::ptr::NonNull<AVAudioBuffer>)>;

#[derive(Default)]
pub struct Sprecher {
    synth: RefCell<Option<Retained<AVSpeechSynthesizer>>>,
    /// Der laufende Auftrag; der Block muss so lange leben.
    block: RefCell<Option<Block>>,
}

impl Sprecher {
    /// Den Text sprechen lassen. `fertig` kommt auf dem Hauptthread mit Ton und Rate; ohne
    /// deutsche Stimme passiert nichts und die Musik läuft ohne Ansage weiter.
    pub fn sprechen(&self, text: &str, wunsch: &str, fertig: fn(u64, Vec<f32>, u32), marke: u64) {
        let Some(stimme) = stimme(wunsch) else { return };
        let puffer = Arc::new(Mutex::new(Puffer::default()));
        let block: Block = RcBlock::new(move |b: std::ptr::NonNull<AVAudioBuffer>| {
            abfangen("Stimme", || {
                let mut p = sperren(&puffer);
                // SAFETY: der Puffer lebt während des Rückrufs.
                if anhaengen(&mut p, unsafe { b.as_ref() }) {
                    abliefern(&mut p, fertig, marke);
                } else if p.zuletzt.replace(Instant::now()).is_none() {
                    let puffer = puffer.clone();
                    // Ohne Wächter fehlt nur diese Ansage.
                    let _ = std::thread::Builder::new()
                        .name("djqwen-stimme".into())
                        .spawn(move || {
                            loop {
                                std::thread::sleep(STILL / 4);
                                let mut p = sperren(&puffer);
                                if p.fertig || p.zuletzt.is_some_and(|z| z.elapsed() >= STILL) {
                                    return abliefern(&mut p, fertig, marke);
                                }
                            }
                        });
                }
            });
        });
        let mut synth = self.synth.borrow_mut();
        // SAFETY: Synthesizer und Äußerung werden auf dem Hauptthread benutzt; der Block
        // bleibt in `self` erhalten, solange geschrieben wird.
        unsafe {
            let synth = synth.get_or_insert_with(|| AVSpeechSynthesizer::new());
            let aeusserung =
                AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text));
            aeusserung.setVoice(Some(&stimme));
            synth.writeUtterance_toBufferCallback(&aeusserung, RcBlock::as_ptr(&block));
        }
        *self.block.borrow_mut() = Some(block);
    }
}
