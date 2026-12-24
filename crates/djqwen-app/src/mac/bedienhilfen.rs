//! Für den Selbsttest: den Bedienungshilfen-Baum der eigenen Fenster ablaufen und melden,
//! was VoiceOver nicht benennen könnte.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSString};

/// Was man bedienen kann und deshalb einen Namen braucht.
const BEDIENBAR: [&str; 8] = [
    "AXButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXPopUpButton",
    "AXMenuButton",
    "AXSlider",
    "AXTextField",
    "AXComboBox",
];

fn kann(o: &AnyObject, s: Sel) -> bool {
    // SAFETY: jedes NSObject beantwortet `respondsToSelector:`.
    unsafe { msg_send![o, respondsToSelector: s] }
}

fn text(o: &AnyObject, s: Sel) -> String {
    if !kann(o, s) {
        return String::new();
    }
    // SAFETY: Methoden ohne Argumente; ob ein Text zurückkommt, wird geprüft.
    let wert: Option<Retained<AnyObject>> = unsafe { msg_send![o, performSelector: s] };
    wert.and_then(|w| w.downcast::<NSString>().ok())
        .map(|w| w.to_string().trim().to_owned())
        .unwrap_or_default()
}

fn kinder(o: &AnyObject) -> Vec<Retained<AnyObject>> {
    if !kann(o, sel!(accessibilityChildren)) {
        return Vec::new();
    }
    // SAFETY: liefert ein Feld oder nil.
    let feld: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![o, accessibilityChildren] };
    feld.map(|f| f.to_vec()).unwrap_or_default()
}

fn hat_namen(o: &AnyObject) -> bool {
    if !text(o, sel!(accessibilityLabel)).is_empty()
        || !text(o, sel!(accessibilityTitle)).is_empty()
    {
        return true;
    }
    // Die Beschriftung kann ein eigenes Element daneben sein.
    if !kann(o, sel!(accessibilityTitleUIElement)) {
        return false;
    }
    // SAFETY: liefert ein Objekt oder nil.
    let daneben: Option<Retained<AnyObject>> = unsafe { msg_send![o, accessibilityTitleUIElement] };
    daneben.is_some()
}

/// Steht irgendwo darunter lesbarer Text?
fn hat_text(o: &AnyObject, tiefe: usize) -> bool {
    hat_namen(o)
        || !text(o, sel!(accessibilityValue)).is_empty()
        || (tiefe < 8 && kinder(o).iter().any(|k| hat_text(k, tiefe + 1)))
}

/// Das Steuerelement zu einer Zelle.
fn element(o: &AnyObject) -> Option<Retained<AnyObject>> {
    if !kann(o, sel!(controlView)) {
        return None;
    }
    // SAFETY: liefert die Ansicht der Zelle oder nil.
    unsafe { msg_send![o, controlView] }
}

/// Woran man das stumme Element im Code findet, ohne Inhalte auszugeben.
fn herkunft(o: &AnyObject) -> String {
    let klasse = o.class().name().to_string_lossy().into_owned();
    let aktion = if kann(o, sel!(action)) {
        // SAFETY: NSControl liefert die Aktion oder null.
        let a: Option<Sel> = unsafe { msg_send![o, action] };
        a.map(|a| a.name().to_string_lossy().into_owned())
    } else {
        None
    };
    let oben = if kann(o, sel!(superview)) {
        // SAFETY: liefert die übergeordnete Ansicht oder nil.
        let s: Option<Retained<AnyObject>> = unsafe { msg_send![o, superview] };
        s.map(|s| s.class().name().to_string_lossy().into_owned())
    } else {
        None
    };
    format!(
        "{klasse} in {} → {}",
        oben.unwrap_or_default(),
        aktion.unwrap_or_default()
    )
}

fn laufen(o: &AnyObject, tiefe: usize, zahl: &mut usize, stumm: &mut Vec<String>) {
    if tiefe > 40 {
        return;
    }
    let rolle = text(o, sel!(accessibilityRole));
    // Die Teile eines Rollbalkens benennt das System.
    if rolle == "AXScrollBar" {
        return;
    }
    let bedienbar = BEDIENBAR.contains(&rolle.as_str());
    let zeile = rolle == "AXRow" || rolle == "AXCell";
    if bedienbar || zeile {
        *zahl += 1;
        // Fensterknöpfe und Ähnliches benennt das System über die Unterrolle.
        let system = !text(o, sel!(accessibilitySubrole)).is_empty() && rolle == "AXButton";
        let gut = if zeile {
            hat_text(o, 0)
        } else {
            hat_namen(o) || system
        };
        // Bei AppKit-Steuerelementen meldet sich die Zelle; der Name hängt am Element.
        let element = element(o);
        if !gut && !element.as_deref().is_some_and(hat_namen) {
            stumm.push(format!(
                "{rolle} {}",
                herkunft(element.as_deref().unwrap_or(o))
            ));
        }
    }
    for k in kinder(o) {
        laufen(&k, tiefe + 1, zahl, stumm);
    }
}

/// Alle sichtbaren Fenster: wie viele Elemente geprüft wurden und welche stumm sind.
pub fn pruefen(mtm: MainThreadMarker) -> (usize, Vec<String>) {
    let (mut zahl, mut stumm) = (0, Vec::new());
    for f in NSApplication::sharedApplication(mtm).windows() {
        if f.isVisible() {
            let o: &AnyObject = &f;
            laufen(o, 0, &mut zahl, &mut stumm);
        }
    }
    stumm.sort();
    stumm.dedup();
    (zahl, stumm)
}
