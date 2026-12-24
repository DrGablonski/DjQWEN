//! Gemeinsame Datentypen und Schnittstellen aller DjQwen-Pakete.
//!
//! Dieses Paket ist der Vertrag zwischen Quellen, Ton, DJ und Oberfläche. Es enthält
//! weder Netz- noch Ton- noch Mac-Code. Erweitern ist erlaubt, Umbenennen nicht.

mod analyse;
mod bestand;
mod gast;
mod liedtext;
mod quelle;
mod tonart;

pub use analyse::{Analyse, WELLE_JE_SEKUNDE};
pub use bestand::{Album, Bestand, Kennung, Playlist, QuellenArt, Titel};
pub use gast::hauptkuenstler;
pub use liedtext::{Liedtext, Zeile};
pub use quelle::{
    Bibliothek, Fehler, Fortschritt, Geheimnis, Lieferung, Meldung, Musikquelle, ServerInfo,
    Tonstrom, Zugang,
};
pub use tonart::Tonart;
