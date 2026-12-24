//! Die Menüleiste in der üblichen Reihenfolge.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};

use super::hilfen::{appname, ns};

const CMD: NSEventModifierFlags = NSEventModifierFlags::Command;
/// Kennzeichen im Menü „Einschlaftimer“ neben den Minuten.
pub const SCHLAF_TITELENDE: isize = 0;
pub const SCHLAF_AUS: isize = -1;

/// Alle eigenen Aktionen gehen an `ziel`, Systemaktionen die Antwortkette hinauf.
pub fn aufbauen(mtm: MainThreadMarker, app: &NSApplication, ziel: &AnyObject) {
    let option = CMD | NSEventModifierFlags::Option;
    let umschalt = CMD | NSEventModifierFlags::Shift;
    let strg = CMD | NSEventModifierFlags::Control;
    let ohne = NSEventModifierFlags::empty();
    let haupt = NSMenu::new(mtm);

    let punkt = |menue: &NSMenu,
                 titel: &str,
                 aktion: Sel,
                 taste: &str,
                 zusatz: NSEventModifierFlags,
                 eigen: bool|
     -> Retained<NSMenuItem> {
        // SAFETY: Aktion und Ziel passen zusammen; nil-Ziel geht an die Antwortkette.
        unsafe {
            let p = NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &ns(titel),
                Some(aktion),
                &ns(taste),
            );
            p.setKeyEquivalentModifierMask(zusatz);
            if eigen {
                p.setTarget(Some(ziel));
            }
            menue.addItem(&p);
            p
        }
    };
    let strich = |m: &NSMenu| m.addItem(&NSMenuItem::separatorItem(mtm));
    let menue = |titel: &str| {
        let m = NSMenu::initWithTitle(mtm.alloc(), &ns(titel));
        let halter = NSMenuItem::new(mtm);
        halter.setSubmenu(Some(&m));
        haupt.addItem(&halter);
        m
    };

    // Programm
    let name = appname();
    let m = menue(&name);
    punkt(
        &m,
        &format!("Über {name}"),
        sel!(orderFrontStandardAboutPanel:),
        "",
        CMD,
        false,
    );
    strich(&m);
    punkt(&m, "Einstellungen …", sel!(einstellungen:), ",", CMD, true);
    strich(&m);
    let dienste = NSMenu::initWithTitle(mtm.alloc(), &ns("Dienste"));
    let halter = punkt(&m, "Dienste", sel!(submenuAction:), "", CMD, false);
    halter.setSubmenu(Some(&dienste));
    app.setServicesMenu(Some(&dienste));
    strich(&m);
    punkt(
        &m,
        &format!("{name} ausblenden"),
        sel!(hide:),
        "h",
        CMD,
        false,
    );
    punkt(
        &m,
        "Andere ausblenden",
        sel!(hideOtherApplications:),
        "h",
        option,
        false,
    );
    punkt(
        &m,
        "Alle einblenden",
        sel!(unhideAllApplications:),
        "",
        CMD,
        false,
    );
    strich(&m);
    punkt(
        &m,
        &format!("{name} beenden"),
        sel!(terminate:),
        "q",
        CMD,
        false,
    );

    let m = menue("Ablage");
    punkt(&m, "Titel spielen", sel!(spieleAuswahl:), "\r", CMD, true);
    punkt(&m, "Infos", sel!(infos:), "i", CMD, true);
    strich(&m);
    punkt(
        &m,
        "Musik verbinden …",
        sel!(musikVerbinden:),
        "",
        CMD,
        true,
    );
    punkt(&m, "Neu abgleichen", sel!(abgleichen:), "r", CMD, true);
    strich(&m);
    punkt(
        &m,
        "Fenster schließen",
        sel!(performClose:),
        "w",
        CMD,
        false,
    );

    let m = menue("Bearbeiten");
    punkt(&m, "Widerrufen", sel!(undo:), "z", CMD, false);
    punkt(&m, "Wiederholen", sel!(redo:), "z", umschalt, false);
    strich(&m);
    punkt(&m, "Ausschneiden", sel!(cut:), "x", CMD, false);
    punkt(&m, "Kopieren", sel!(copy:), "c", CMD, false);
    punkt(&m, "Einsetzen", sel!(paste:), "v", CMD, false);
    punkt(&m, "Alles auswählen", sel!(selectAll:), "a", CMD, false);
    strich(&m);
    punkt(
        &m,
        "Aus „Als Nächstes“ entfernen",
        sel!(ausListe:),
        "\u{8}",
        ohne,
        true,
    );
    strich(&m);
    punkt(&m, "Suchen oder wünschen", sel!(suchen:), "f", CMD, true);

    let m = menue("Darstellung");
    punkt(&m, "Zurück", sel!(zurueckSeite:), "[", CMD, true);
    punkt(&m, "Vorwärts", sel!(vorSeite:), "]", CMD, true);
    strich(&m);
    punkt(&m, "Start", sel!(zeigeStart:), "0", CMD, true);
    punkt(&m, "Jetzt läuft", sel!(zeigeBuehne:), "1", CMD, true);
    punkt(&m, "Titel", sel!(zeigeTitel:), "2", CMD, true);
    punkt(&m, "Alben", sel!(zeigeAlben:), "3", CMD, true);
    punkt(&m, "Künstler", sel!(zeigeKuenstler:), "4", CMD, true);
    strich(&m);
    punkt(
        &m,
        "Seitenleiste ausblenden",
        sel!(seitenleiste:),
        "s",
        strg,
        true,
    );
    punkt(
        &m,
        "Inspektor ausblenden",
        sel!(inspektor:),
        "i",
        option,
        true,
    );
    punkt(
        &m,
        "Songtext einblenden",
        sel!(songtextZeigen:),
        "u",
        CMD,
        true,
    );
    punkt(
        &m,
        "Als Nächstes",
        sel!(warteschlangeZeigen:),
        "u",
        option,
        true,
    );
    punkt(
        &m,
        "Symbolleiste ausblenden",
        sel!(toggleToolbarShown:),
        "t",
        option,
        false,
    );
    punkt(
        &m,
        "Symbolleiste anpassen …",
        sel!(runToolbarCustomizationPalette:),
        "",
        CMD,
        false,
    );
    strich(&m);
    punkt(&m, "Vollbild", sel!(toggleFullScreen:), "f", strg, false);

    let m = menue("Steuerung");
    punkt(&m, "Wiedergabe", sel!(wiedergabe:), " ", ohne, true);
    punkt(
        &m,
        "Nächster Titel",
        sel!(naechster:),
        "\u{F703}",
        CMD,
        true,
    );
    punkt(
        &m,
        "Vorheriger Titel",
        sel!(vorheriger:),
        "\u{F702}",
        CMD,
        true,
    );
    strich(&m);
    punkt(&m, "Jetzt mixen", sel!(mixen:), "m", umschalt, true);
    punkt(&m, "Übergang abbrechen", sel!(abbrechen:), ".", CMD, true);
    strich(&m);
    punkt(&m, "Favorit", sel!(favorit:), "d", CMD, true);
    punkt(
        &m,
        "Wunsch-Einschränkung aufheben",
        sel!(einschraenkungAufheben:),
        "",
        CMD,
        true,
    );
    punkt(&m, "Zufall", sel!(zufall:), "s", option, true);
    punkt(
        &m,
        "Wiederholen: aus",
        sel!(wiederholen:),
        "r",
        option,
        true,
    );
    strich(&m);
    let schlaf = NSMenu::initWithTitle(mtm.alloc(), &ns("Einschlaftimer"));
    for (titel, minuten) in [
        ("15 Minuten", 15),
        ("30 Minuten", 30),
        ("45 Minuten", 45),
        ("60 Minuten", 60),
        ("Am Ende des Titels", SCHLAF_TITELENDE),
        ("Aus", SCHLAF_AUS),
    ] {
        if minuten == SCHLAF_AUS {
            strich(&schlaf);
        }
        punkt(&schlaf, titel, sel!(schlafen:), "", ohne, true).setTag(minuten);
    }
    let halter = punkt(&m, "Einschlaftimer", sel!(submenuAction:), "", CMD, false);
    halter.setSubmenu(Some(&schlaf));
    strich(&m);
    punkt(&m, "Lauter", sel!(lauter:), "\u{F700}", CMD, true);
    punkt(&m, "Leiser", sel!(leiser:), "\u{F701}", CMD, true);

    let m = menue("Fenster");
    punkt(
        &m,
        "Im Dock ablegen",
        sel!(performMiniaturize:),
        "m",
        CMD,
        false,
    );
    punkt(&m, "Zoomen", sel!(performZoom:), "", CMD, false);
    strich(&m);
    punkt(&m, "DjQwen zeigen", sel!(fensterZeigen:), "", CMD, true);
    punkt(
        &m,
        "Alle nach vorne bringen",
        sel!(arrangeInFront:),
        "",
        CMD,
        false,
    );
    app.setWindowsMenu(Some(&m));

    let m = menue("Hilfe");
    punkt(&m, "Was kann DjQwen?", sel!(hilfe:), "?", CMD, true);
    app.setHelpMenu(Some(&m));

    app.setMainMenu(Some(&haupt));
}
