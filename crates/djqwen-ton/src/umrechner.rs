//! Abtastrate umrechnen, fortlaufend und ohne Versatz.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::dekoder::Rahmen;

const BLOCK: usize = 1024;

pub(crate) struct Umrechner {
    kern: Option<Fft<f32>>,
    von: u32,
    nach: u32,
    offen: Vec<Rahmen>,
    aus: Vec<Rahmen>,
    /// So viele Anfangsrahmen sind nur die Verzögerung des Filters.
    ueberspringen: usize,
    ein_gesamt: u64,
    aus_gesamt: u64,
}

impl Umrechner {
    pub fn neu(von: u32, nach: u32) -> Result<Self, String> {
        let kern = if von == nach {
            None
        } else {
            Some(
                Fft::<f32>::new(von as usize, nach as usize, BLOCK, 2, FixedSync::Input)
                    .map_err(|e| format!("Abtastrate {von} Hz nicht umrechenbar: {e}"))?,
            )
        };
        let ueberspringen = kern.as_ref().map_or(0, Resampler::output_delay);
        let groesse = kern.as_ref().map_or(0, Resampler::output_frames_max);
        Ok(Self {
            kern,
            von,
            nach,
            offen: Vec::new(),
            aus: vec![[0.0; 2]; groesse],
            ueberspringen,
            ein_gesamt: 0,
            aus_gesamt: 0,
        })
    }

    pub fn schieben(&mut self, ein: &[Rahmen], ziel: &mut Vec<Rahmen>) {
        self.ein_gesamt += ein.len() as u64;
        if self.kern.is_none() {
            self.aus_gesamt += ein.len() as u64;
            ziel.extend_from_slice(ein);
            return;
        }
        self.offen.extend_from_slice(ein);
        self.verarbeiten(ziel, u64::MAX);
    }

    fn verarbeiten(&mut self, ziel: &mut Vec<Rahmen>, hoechstens: u64) {
        let Some(kern) = &mut self.kern else { return };
        let mut ab = 0;
        loop {
            let brauche = kern.input_frames_next();
            if self.offen.len() - ab < brauche {
                break;
            }
            let ein = self.offen[ab..ab + brauche].as_flattened();
            let platz = self.aus.len();
            let (Ok(ein), Ok(mut aus)) = (
                InterleavedSlice::new(ein, 2, brauche),
                InterleavedSlice::new_mut(self.aus.as_flattened_mut(), 2, platz),
            ) else {
                break;
            };
            let Ok((gelesen, geschrieben)) = kern.process_into_buffer(&ein, &mut aus, None) else {
                break;
            };
            if gelesen == 0 {
                break;
            }
            ab += gelesen;
            let weg = self.ueberspringen.min(geschrieben);
            self.ueberspringen -= weg;
            let n = ((geschrieben - weg) as u64).min(hoechstens.saturating_sub(self.aus_gesamt));
            ziel.extend_from_slice(&self.aus[weg..weg + n as usize]);
            self.aus_gesamt += n;
        }
        self.offen.drain(..ab);
    }

    /// Rest aus dem Filter holen; die Länge stimmt danach auf den Rahmen.
    pub fn abschliessen(&mut self, ziel: &mut Vec<Rahmen>) {
        if self.kern.is_none() {
            return;
        }
        let soll =
            (u128::from(self.ein_gesamt) * u128::from(self.nach) / u128::from(self.von)) as u64;
        for _ in 0..8 {
            if self.aus_gesamt >= soll {
                break;
            }
            self.offen.resize(self.offen.len() + BLOCK * 2, [0.0; 2]);
            self.verarbeiten(ziel, soll);
        }
    }
}
