//! Tondatei als Folge von Stereo-Rahmen, ohne Vorlauf und Auffüllung des Encoders.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::OnceLock;

use djqwen_modell::{Fehler, Tonstrom};
use symphonia::core::audio::{Channels, GenericAudioBufferRef, Position};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{MetadataOptions, RawValue};
use symphonia::core::units::{Time, TimeBase};

use crate::mp4;

/// Ein Stereo-Rahmen.
pub(crate) type Rahmen = [f32; 2];

/// So viele kaputte Pakete am Stück gelten als kaputte Datei.
const KAPUTT_HOECHSTENS: u32 = 64;

struct Quelle(Box<dyn Tonstrom>);

impl Read for Quelle {
    fn read(&mut self, ziel: &mut [u8]) -> io::Result<usize> {
        self.0.read(ziel)
    }
}

impl Seek for Quelle {
    fn seek(&mut self, ziel: SeekFrom) -> io::Result<u64> {
        self.0.seek(ziel)
    }
}

impl MediaSource for Quelle {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.0.laenge()
    }
}

fn verzeichnis() -> &'static CodecRegistry {
    static VERZEICHNIS: OnceLock<CodecRegistry> = OnceLock::new();
    VERZEICHNIS.get_or_init(|| {
        let mut r = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut r);
        r.register_audio_decoder::<symphonia_opus::OpusDecoder>();
        r
    })
}

fn unlesbar(e: impl std::fmt::Display) -> Fehler {
    Fehler::Unlesbar(format!("Tondatei nicht lesbar: {e}"))
}

pub(crate) struct Dekoder {
    leser: Box<dyn FormatReader>,
    dekoder: Box<dyn AudioDecoder>,
    spur: u32,
    zeitbasis: Option<TimeBase>,
    pub rate: u32,
    /// Gültige Rahmen insgesamt, falls bekannt.
    pub gesamt: Option<u64>,
    /// Encoder-Vorlauf, den Symphonia nicht selbst abschneidet (MP4).
    vorlauf: u64,
    /// Hinter dieser Stelle kommt nur noch Auffüllung (MP4).
    schluss: Option<u64>,
    /// Stelle des nächsten gelieferten Rahmens; `None` = aus dem nächsten Paket ablesen.
    stelle: Option<u64>,
    verwerfen_bis: u64,
    roh: Vec<f32>,
}

impl Dekoder {
    pub fn oeffnen(strom: Box<dyn Tonstrom>, format: &str) -> Result<Self, Fehler> {
        let mut strom = crate::flac::ohne_bild(strom);
        let schnitt = mp4::schnittliste(strom.as_mut());
        let mss =
            MediaSourceStream::new(Box::new(Quelle(strom)), MediaSourceStreamOptions::default());
        let mut hinweis = Hint::new();
        let endung = format.trim_start_matches('.').to_ascii_lowercase();
        if !endung.is_empty() {
            hinweis.with_extension(&endung);
        }
        let mut leser = symphonia::default::get_probe()
            .probe(
                &hinweis,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(unlesbar)?;
        let smpb = leser.metadata().current().and_then(|m| {
            m.media.tags.iter().find_map(|t| match &t.raw.value {
                RawValue::String(s) if t.raw.key.contains("iTunSMPB") => itunes_luecke(s),
                _ => None,
            })
        });
        let spur = leser
            .default_track(TrackType::Audio)
            .ok_or_else(|| Fehler::Unlesbar("Keine Tonspur in der Datei.".into()))?;
        let Some(CodecParameters::Audio(angaben)) = &spur.codec_params else {
            return Err(Fehler::Unlesbar("Keine Tonspur in der Datei.".into()));
        };
        let dekoder = verzeichnis()
            .make_audio_decoder(angaben, &AudioDecoderOptions::default())
            .map_err(|e| Fehler::Unlesbar(format!("Format wird nicht unterstützt: {e}")))?;
        let rate = angaben
            .sample_rate
            .filter(|&r| (4_000..=768_000).contains(&r))
            .ok_or_else(|| Fehler::Unlesbar("Abtastrate fehlt oder ist unsinnig.".into()))?;
        // Bei Opus nennt Symphonia den Vorlauf nur, statt ihn in den Paketen zu markieren.
        let pre_skip = if angaben.codec == CODEC_ID_OPUS {
            u64::from(spur.delay.unwrap_or(0))
        } else {
            0
        };
        let (vorlauf, gueltig) = match (schnitt, smpb) {
            (Some(s), _) if s.vorlauf > 0 => {
                let v = (s.vorlauf as f64 * f64::from(rate) / f64::from(s.einheit)).round() as u64;
                let n = (s.laenge * f64::from(rate)).round() as u64;
                (v, (n > 0).then_some(n))
            }
            (_, Some((v, n))) => (v, Some(n)),
            _ => (pre_skip, None),
        };
        Ok(Self {
            spur: spur.id,
            zeitbasis: spur.time_base,
            gesamt: gueltig.or(spur.num_frames.map(|n| n.saturating_sub(pre_skip))),
            dekoder,
            rate,
            vorlauf,
            schluss: gueltig,
            stelle: None,
            verwerfen_bis: 0,
            roh: Vec::new(),
            leser,
        })
    }

    /// Zeitstempel eines Pakets in Rahmen.
    fn rahmen_bei(&self, ts: i64) -> i64 {
        match self.zeitbasis {
            Some(tb) => {
                let z = i128::from(ts) * i128::from(tb.numer.get()) * i128::from(self.rate);
                (z / i128::from(tb.denom.get())) as i64
            }
            None => ts,
        }
    }

    /// Hängt die Rahmen des nächsten Pakets an und liefert die Stelle des ersten.
    /// `None` = Ende der Datei.
    pub fn lesen(&mut self, aus: &mut Vec<Rahmen>) -> Result<Option<u64>, Fehler> {
        let mut kaputt = 0;
        loop {
            let paket = match self.leser.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(Error::ResetRequired) => return Ok(None),
                Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(Error::IoError(e)) => return Err(Fehler::NichtErreichbar(e.to_string())),
                Err(e) => return Err(unlesbar(e)),
            };
            if paket.track_id != self.spur {
                continue;
            }
            let anfang = paket.trim_start.get();
            let ende = paket.trim_end.get();
            let ganz = paket.block_dur().get();
            let ts = self.rahmen_bei(paket.pts.get().saturating_add(anfang as i64));
            let puffer: GenericAudioBufferRef<'_> = match self.dekoder.decode(&paket) {
                Ok(p) => p,
                Err(Error::DecodeError(_) | Error::IoError(_)) => {
                    kaputt += 1;
                    if kaputt > KAPUTT_HOECHSTENS {
                        return Err(Fehler::Unlesbar("Die Datei ist beschädigt.".into()));
                    }
                    continue;
                }
                Err(e) => return Err(unlesbar(e)),
            };
            let n = puffer.frames();
            if n == 0 {
                continue;
            }
            let kanaele = puffer.spec().channels().clone();
            if puffer.spec().rate() != self.rate {
                return Err(Fehler::Unlesbar(
                    "Abtastrate wechselt mitten im Titel.".into(),
                ));
            }
            self.roh.clear();
            puffer.copy_to_vec_interleaved::<f32>(&mut self.roh);
            // Manche Dekoder schneiden Vorlauf und Auffüllung selbst ab, andere nicht.
            let (mut von, mut bis) = (0usize, n);
            if anfang + ende > 0 && n as u64 == ganz && self.zeitbasis_ist_rahmen() {
                von = (anfang as usize).min(n);
                bis = n.saturating_sub(ende as usize).max(von);
            }
            let erste = self.stelle.map_or(ts - self.vorlauf as i64, |s| s as i64);
            // Rahmen vor dem Anfang (Vorlauf) und vor dem Sprungziel fallen weg.
            let zu_frueh = (self.verwerfen_bis as i64 - erste).max(0) as usize;
            von = von.saturating_add(zu_frueh).min(bis);
            let mut erste_gueltige = (erste + zu_frueh as i64).max(0) as u64;
            if let Some(schluss) = self.schluss {
                let rest = schluss.saturating_sub(erste_gueltige) as usize;
                bis = bis.min(von.saturating_add(rest));
                if rest == 0 {
                    return Ok(None);
                }
            }
            if bis == von {
                // Die Zählung läuft auch über verworfene Rahmen weiter.
                self.stelle = (erste >= 0).then_some((erste + bis as i64).max(0) as u64);
                continue;
            }
            erste_gueltige = erste_gueltige.max(self.verwerfen_bis);
            stereo(&self.roh, &kanaele, von..bis, aus);
            self.stelle = Some(erste_gueltige + (bis - von) as u64);
            return Ok(Some(erste_gueltige));
        }
    }

    fn zeitbasis_ist_rahmen(&self) -> bool {
        self.zeitbasis
            .is_none_or(|tb| tb.numer.get() == 1 && tb.denom.get() == self.rate)
    }

    /// Weiter ab diesem Rahmen.
    pub fn springen(&mut self, rahmen: u64) -> Result<(), Fehler> {
        // Etwas früher ansetzen, damit MP3 und AAC sich einschwingen.
        let anlauf = u64::from(self.rate / 10);
        let ziel = (rahmen.saturating_add(self.vorlauf)).saturating_sub(anlauf);
        let zeit = Time::try_from_secs_f64(ziel as f64 / f64::from(self.rate))
            .ok_or_else(|| Fehler::Unlesbar("Sprungziel unsinnig.".into()))?;
        let an = SeekTo::Time {
            time: zeit,
            track_id: Some(self.spur),
        };
        match self.leser.seek(SeekMode::Accurate, an) {
            Ok(_) => {
                self.dekoder.reset();
                self.stelle = None;
                self.verwerfen_bis = rahmen;
                Ok(())
            }
            Err(e) => Err(unlesbar(e)),
        }
    }
}

/// `iTunSMPB`: Vorlauf und gültige Länge als Hexzahlen.
fn itunes_luecke(text: &str) -> Option<(u64, u64)> {
    let mut teile = text.split_ascii_whitespace().skip(1);
    let vorlauf = u64::from_str_radix(teile.next()?, 16).ok()?;
    let _auffuellung = teile.next()?;
    let laenge = u64::from_str_radix(teile.next()?, 16).ok()?;
    (laenge > 0 && vorlauf < 1 << 16).then_some((vorlauf, laenge))
}

/// Gewichte (links, rechts) je Kanal in Reihenfolge der Datei.
fn gewichte(kanaele: &Channels) -> Vec<(f32, f32)> {
    const HALB: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let n = kanaele.count();
    let mut g: Vec<(f32, f32)> = match kanaele {
        Channels::Positioned(lagen) => lagen
            .iter()
            .map(|p| {
                let links = Position::FRONT_LEFT
                    | Position::REAR_LEFT
                    | Position::SIDE_LEFT
                    | Position::FRONT_LEFT_CENTER;
                let rechts = Position::FRONT_RIGHT
                    | Position::REAR_RIGHT
                    | Position::SIDE_RIGHT
                    | Position::FRONT_RIGHT_CENTER;
                if p == Position::FRONT_LEFT {
                    (1.0, 0.0)
                } else if p == Position::FRONT_RIGHT {
                    (0.0, 1.0)
                } else if links.contains(p) {
                    (HALB, 0.0)
                } else if rechts.contains(p) {
                    (0.0, HALB)
                } else if p == Position::LFE1 || p == Position::LFE2 {
                    (0.0, 0.0)
                } else {
                    (HALB, HALB)
                }
            })
            .collect(),
        _ => (0..n)
            .map(|i| match i {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                _ => (0.0, 0.0),
            })
            .collect(),
    };
    g.resize(n, (0.0, 0.0));
    if n == 1 {
        g[0] = (1.0, 1.0);
    }
    // Nie lauter als die Vorlage.
    let (l, r) = g.iter().fold((0.0, 0.0), |(l, r), x| (l + x.0, r + x.1));
    let teiler = f32::max(l, r).max(1.0);
    for x in &mut g {
        *x = (x.0 / teiler, x.1 / teiler);
    }
    g
}

fn stereo(roh: &[f32], kanaele: &Channels, bereich: std::ops::Range<usize>, aus: &mut Vec<Rahmen>) {
    let n = kanaele.count().max(1);
    let roh = &roh[bereich.start * n..bereich.end * n];
    // Kaputte Dateien liefern gern NaN; das würde die Filter dauerhaft verseuchen.
    let sauber = |x: f32| {
        if x.is_finite() {
            x.clamp(-8.0, 8.0)
        } else {
            0.0
        }
    };
    match n {
        1 => aus.extend(roh.iter().map(|&x| [sauber(x); 2])),
        2 => aus.extend(
            roh.as_chunks::<2>()
                .0
                .iter()
                .map(|p| [sauber(p[0]), sauber(p[1])]),
        ),
        _ => {
            let g = gewichte(kanaele);
            aus.extend(roh.chunks_exact(n).map(|p| {
                let mut s = [0.0; 2];
                for (&x, &(l, r)) in p.iter().zip(&g) {
                    let x = sauber(x);
                    s[0] += x * l;
                    s[1] += x * r;
                }
                s
            }));
        }
    }
}

#[cfg(test)]
#[path = "langsam.rs"]
mod langsam;

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn alles(d: &mut Dekoder) -> (u64, Vec<Rahmen>) {
        let mut x = Vec::new();
        let anfang = d.lesen(&mut x).unwrap().unwrap();
        while d.lesen(&mut x).unwrap().is_some() {}
        (anfang, x)
    }

    fn pruefe(datei: &str, daten: &'static [u8], rate: u32, spiel: usize) {
        let endung = datei.rsplit('.').next().unwrap();
        let oeffnen = || Dekoder::oeffnen(Box::new(Cursor::new(daten)), endung).unwrap();
        let mut d = oeffnen();
        assert_eq!(d.rate, rate, "{datei}");
        let (anfang, x) = alles(&mut d);
        assert_eq!(anfang, 0, "{datei}");
        let n = rate as usize;
        // Lückenlos: ohne Vorlauf und Auffüllung genau eine Sekunde.
        assert!(
            x.len().abs_diff(n) <= spiel,
            "{datei}: {} statt {n}",
            x.len()
        );
        for stelle in [n / 4, 3 * n / 4] {
            let mitte = stelle + n / 1000;
            let gipfel = (mitte - n / 20..mitte + n / 20)
                .max_by(|&a, &b| x[a][0].abs().total_cmp(&x[b][0].abs()))
                .unwrap();
            assert!(
                gipfel.abs_diff(mitte) <= n / 500,
                "{datei}: Klick bei {gipfel} statt {mitte}"
            );
        }
        // Springen trifft auf den Rahmen.
        let ziel = n as u64 * 6 / 10;
        let mut d = oeffnen();
        d.springen(ziel).unwrap();
        let (ab, rest) = alles(&mut d);
        assert_eq!(ab, ziel, "{datei}");
        let rest_soll = x.len() - ziel as usize;
        assert!(
            rest.len().abs_diff(rest_soll) <= spiel,
            "{datei}: {}",
            rest.len()
        );
        let abweichung = rest
            .iter()
            .zip(&x[ziel as usize..])
            .take(n / 5)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(abweichung < 0.05, "{datei}: {abweichung}");
    }

    macro_rules! datei {
        ($name:literal) => {
            (
                $name,
                include_bytes!(concat!("../tests/daten/", $name)).as_slice(),
            )
        };
    }

    #[test]
    fn alle_formate_lueckenlos_und_genau() {
        for ((name, daten), rate, spiel) in [
            (datei!("klick.wav"), 22_050, 0),
            (datei!("klick.aiff"), 22_050, 0),
            (datei!("klick.flac"), 22_050, 0),
            (datei!("klick_alac.m4a"), 22_050, 0),
            (datei!("klick.mp3"), 44_100, 0),
            // Die MP4-Schnittliste kennt die Länge nur auf Millisekunden.
            (datei!("klick.m4a"), 44_100, 64),
            // Der Prüfkodierer schreibt kein Ende mitten im Block (FFmpeg liest es auch so).
            (datei!("klick.ogg"), 44_100, 64),
            (datei!("klick.opus"), 48_000, 0),
        ] {
            pruefe(name, daten, rate, spiel);
        }
    }

    #[test]
    fn rohes_aac_und_sechs_kanaele() {
        // ADTS trägt keine Angaben zum Vorlauf.
        let (name, daten) = datei!("klick.aac");
        let mut d = Dekoder::oeffnen(Box::new(Cursor::new(daten)), "aac").unwrap();
        let (_, x) = alles(&mut d);
        assert!(x.len() >= 44_100 && x.len() < 48_000, "{name}: {}", x.len());
        let (name, daten) = datei!("sechs.flac");
        let mut d = Dekoder::oeffnen(Box::new(Cursor::new(daten)), "").unwrap();
        let (_, x) = alles(&mut d);
        assert_eq!(x.len(), 8000, "{name}");
        assert!(x.iter().all(|r| r[0].abs() <= 1.0 && r[1].abs() <= 1.0));
        assert!(
            x.iter().any(|r| (r[0] - r[1]).abs() > 0.05),
            "links = rechts"
        );
    }
}
