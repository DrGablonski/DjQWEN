//! Liedtexte, mit oder ohne Zeitmarken.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zeile {
    /// Beginn in Sekunden; `None` bei Texten ohne Zeitmarken.
    pub ab: Option<f64>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Liedtext {
    pub zeilen: Vec<Zeile>,
    /// Wo der Text herkommt, etwa „Navidrome“ oder „LRCLIB“.
    pub herkunft: String,
    pub instrumental: bool,
}

impl Liedtext {
    pub fn mitlaufend(&self) -> bool {
        self.zeilen.iter().any(|z| z.ab.is_some())
    }

    /// Die Zeile, die zu dieser Zeit gesungen wird.
    pub fn zeile_bei(&self, zeit: f64) -> Option<usize> {
        self.zeilen
            .iter()
            .rposition(|z| z.ab.is_some_and(|ab| ab <= zeit))
    }
}
