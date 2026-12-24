//! Kopf des KI-DJs: nächster Titel, Warteschlange, Wünsche, Suche und Ansagen.
//!
//! Reine Logik ohne Uhr, Ton und Threads; nur [`llm`] spricht (blockierend) mit dem Netz.

pub mod ansage;
pub mod auswahl;
pub mod index;
pub mod llm;
pub mod mixe;
pub mod schlange;
mod suche;
pub mod text;
pub mod wunsch;

use std::sync::Arc;

use djqwen_modell::Analyse;

pub use ansage::{Ansagelage, Ansager, sprechtext};
pub use auswahl::{Filter, Lage, Regler, begruendung};
pub use index::Index;
pub use llm::{Llm, LlmZugang};
pub use schlange::{Eintrag, Herkunft, Schlange, Wiederholen, Zustand};
pub use suche::{Treffer, suchen};
pub use wunsch::{Vorschlag, Wunsch, deuten, ist_wunsch, vorschlagen};

/// Nachschlagen der Klanganalyse zu einer Titelkennung.
pub type Analysen<'a> = &'a dyn Fn(&str) -> Option<Arc<Analyse>>;

#[cfg(test)]
mod testbestand;
