//! Die AppKit-Oberfläche. Die Zustandslogik liegt in `djqwen_app::logik`.
//!
//! `unsafe` steht nur dort, wo AppKit es verlangt: Objective-C-Klassen anlegen,
//! Ziel/Aktion setzen und die Fensteraufnahme für die Schnappschüsse.

mod app;
mod bedienhilfen;
mod bilder;
mod buehne;
mod cover;
mod einstellungen;
mod flaechen;
mod grosstext;
mod hilfen;
mod infos;
mod inspektor;
mod kontext;
mod leiste;
mod liedtext;
mod mediathek;
mod medien;
mod menue;
mod quellen;
mod schluessel;
mod schnappschuss;
mod seite;
mod seitenleiste;
mod selbsttest;
mod serverprobe;
mod signale;
mod start;
mod steuerung;
mod stimme;
mod verbinden;
mod wiedergabe;
mod wunschfenster;
mod zellen;

pub use steuerung::starten;
