//! Gezeichnete Ersatzcover für Alben ohne Bild: flache Motive, stabil je Album.

use block2::RcBlock;
use djqwen_app::logik::beispiel;
use djqwen_app::logik::farbe::{PALETTE, Rgb, TINTE_DUNKEL, TINTE_HELL};
use djqwen_app::logik::protokoll::abfangen;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_app_kit::{NSBezierPath, NSImage};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::cell::RefCell;
use std::collections::HashMap;

use super::hilfen::{farbe, rect};

type Art = (u8, (usize, usize));

thread_local! {
    static LAGER: RefCell<HashMap<Art, Retained<NSImage>>> = RefCell::default();
}

/// Feste Zahl zu einer Kennung, gleich bei jedem Start.
pub fn streuwert(schluessel: &str) -> u64 {
    schluessel.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Das Ersatzcover zu einer Album- oder Titelkennung; jedes Motiv nur einmal angelegt.
pub fn platzhalter(schluessel: &str) -> Retained<NSImage> {
    let art = beispiel::motiv(schluessel).unwrap_or_else(|| {
        let h = streuwert(schluessel);
        let n = PALETTE.len() as u64;
        let grund = (h >> 8) % n;
        let figur = (grund + 1 + (h >> 24) % (n - 1)) % n;
        ((h % 8) as u8, (grund as usize, figur as usize))
    });
    LAGER.with_borrow_mut(|l| l.entry(art).or_insert_with(|| zeichnen(art)).clone())
}

fn zeichnen((motiv, farben): Art) -> Retained<NSImage> {
    let grund = PALETTE[farben.0].hell;
    let figur = PALETTE[farben.1].hell;
    let block = RcBlock::new(move |r: NSRect| -> Bool {
        abfangen("Platzhalter", || {
            malen(r, motiv, grund, figur);
            Bool::YES
        })
        .unwrap_or(Bool::NO)
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(256.0, 256.0), true, &block)
}

fn malen(r: NSRect, motiv: u8, grund: Rgb, figur: Rgb) {
    let s = r.size.width.min(r.size.height);
    let setzen = |f: Rgb| farbe(f, 1.0).set();
    let flaeche = |x: f64, y: f64, b: f64, h: f64, f: Rgb| {
        setzen(f);
        NSBezierPath::fillRect(rect(x * s, y * s, b * s, h * s));
    };
    let kreis = |cx: f64, cy: f64, radius: f64, f: Rgb| {
        setzen(f);
        NSBezierPath::bezierPathWithOvalInRect(rect(
            (cx - radius) * s,
            (cy - radius) * s,
            2.0 * radius * s,
            2.0 * radius * s,
        ))
        .fill();
    };
    let vieleck = |punkte: &[(f64, f64)], f: Rgb| {
        setzen(f);
        let pfad = NSBezierPath::bezierPath();
        for (i, (x, y)) in punkte.iter().enumerate() {
            let p = NSPoint::new(x * s, y * s);
            if i == 0 {
                pfad.moveToPoint(p);
            } else {
                pfad.lineToPoint(p);
            }
        }
        pfad.closePath();
        pfad.fill();
    };
    flaeche(0.0, 0.0, 1.0, 1.0, grund);
    match motiv % 8 {
        // Große Sonne, halb aus dem Bild.
        0 => {
            kreis(0.66, 0.62, 0.42, figur);
            kreis(0.24, 0.24, 0.09, TINTE_DUNKEL);
        }
        // Streifen.
        1 => {
            for i in 0..4 {
                let y = 0.16 + f64::from(i) * 0.19;
                flaeche(0.0, y, 1.0, 0.075 + f64::from(i) * 0.012, figur);
            }
            kreis(0.72, 0.28, 0.14, TINTE_HELL);
        }
        // Dächer.
        2 => {
            vieleck(&[(0.0, 0.72), (0.36, 0.32), (0.72, 0.72)], figur);
            vieleck(&[(0.34, 0.78), (0.66, 0.44), (1.0, 0.78)], TINTE_DUNKEL);
            flaeche(0.0, 0.72, 1.0, 0.28, figur);
        }
        // Beet: Halbkreise in Reihen.
        3 => {
            for i in 0..3 {
                let x = 0.2 + f64::from(i) * 0.3;
                kreis(x, 0.62, 0.15, figur);
            }
            flaeche(0.0, 0.62, 1.0, 0.38, TINTE_DUNKEL);
            kreis(0.5, 0.26, 0.1, TINTE_HELL);
        }
        // Ringe.
        4 => {
            kreis(0.5, 0.5, 0.38, figur);
            kreis(0.5, 0.5, 0.27, grund);
            kreis(0.5, 0.5, 0.16, figur);
            kreis(0.5, 0.5, 0.05, TINTE_DUNKEL);
        }
        // Schräge Teilung.
        5 => {
            vieleck(&[(0.0, 1.0), (1.0, 0.18), (1.0, 1.0)], figur);
            kreis(0.3, 0.3, 0.15, TINTE_HELL);
        }
        // Fenster.
        6 => {
            for (ix, iy) in (0..3).flat_map(|x| (0..3).map(move |y| (x, y))) {
                let f = if (ix + 2 * iy) % 4 == 1 {
                    TINTE_HELL
                } else {
                    figur
                };
                let (x, y) = (0.15 + f64::from(ix) * 0.26, 0.15 + f64::from(iy) * 0.26);
                flaeche(x, y, 0.18, 0.18, f);
            }
        }
        // Umlaufbahn.
        _ => {
            kreis(0.46, 0.54, 0.34, figur);
            kreis(0.46, 0.54, 0.30, grund);
            kreis(0.46, 0.54, 0.17, TINTE_DUNKEL);
            kreis(0.75, 0.33, 0.085, TINTE_HELL);
        }
    }
}
