//! Der DJ-Bär am Pult: Clips als HEVC-Film mit Alpha und die lebendige Anzeige davor.
//!
//! Die Logik unter [`logik`] läuft überall; Dekodieren, Kodieren und Zeichnen gibt es nur
//! auf dem Mac.

pub mod logik;
#[cfg(target_os = "macos")]
mod mac;

pub use logik::clip::{BILDER, Clip};
pub use logik::masse::{INHALT, Inhalt, Masse, VOLL_BREITE, VOLL_HOEHE};
pub use logik::pult::{BAENDER, Farbe};
#[cfg(target_os = "macos")]
pub use mac::anzeige::{Anzeigestand, Cover, Pultanzeige};
#[cfg(target_os = "macos")]
pub use mac::film::{Bild, Film, Zahlen};
#[cfg(target_os = "macos")]
pub use mac::kodieren::{Guete, Schreiber};
