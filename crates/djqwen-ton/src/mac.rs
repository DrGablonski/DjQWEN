//! Ausgabe über CoreAudio auf dem Standardgerät.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat};

use crate::ausgabe::{Geraetezugang, Regler, Rueckruf, Strom};

pub(crate) struct Mac {
    regler: Arc<Regler>,
}

impl Mac {
    pub fn neu(regler: Arc<Regler>) -> Self {
        Self { regler }
    }

    fn geraet(&self) -> Result<cpal::Device, String> {
        cpal::default_host()
            .default_output_device()
            .ok_or_else(|| "kein Gerät".into())
    }
}

struct MacStrom {
    _strom: cpal::Stream,
    id: cpal::DeviceId,
    rate: u32,
    weg: Arc<AtomicBool>,
}

impl Strom for MacStrom {
    fn verloren(&self) -> bool {
        // Auch ein stiller Wechsel von Gerät oder Rate zählt: Dann wird neu geöffnet.
        if self.weg.load(Ordering::Relaxed) {
            return true;
        }
        let Some(geraet) = cpal::default_host().default_output_device() else {
            return true;
        };
        geraet.id().ok().is_none_or(|id| id != self.id)
            || geraet
                .default_output_config()
                .is_ok_and(|l| l.sample_rate() != self.rate)
    }
}

impl Geraetezugang for Mac {
    fn standard(&mut self) -> Result<(String, u32), String> {
        let geraet = self.geraet()?;
        let name = geraet
            .description()
            .map_or_else(|_| "Ausgabegerät".into(), |d| d.name().to_owned());
        let lage = geraet
            .default_output_config()
            .map_err(|e| format!("Gerät nicht nutzbar: {e}"))?;
        Ok((name, lage.sample_rate()))
    }

    fn oeffnen(&mut self, mut rueckruf: Rueckruf) -> Result<Box<dyn Strom>, String> {
        let geraet = self.geraet()?;
        let fehler = |e: cpal::Error| format!("Gerät nicht nutzbar: {e}");
        let lage = geraet.default_output_config().map_err(fehler)?;
        if lage.sample_format() != SampleFormat::F32 {
            return Err("Gerät nimmt keine Gleitkommawerte an".into());
        }
        let kanaele = usize::from(lage.channels()).max(1);
        let weg = Arc::new(AtomicBool::new(false));
        let meldet = weg.clone();
        let regler = self.regler.clone();
        // Zwischenpuffer für Geräte, die nicht genau zwei Kanäle haben.
        let mut stereo = vec![0.0f32; 2 * 4096];
        let strom = geraet
            .build_output_stream(
                lage.config(),
                move |ziel: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let zeit = info.timestamp();
                    let latenz = zeit.playback.saturating_duration_since(zeit.callback);
                    regler
                        .latenz
                        .store(latenz.as_nanos() as u64, Ordering::Relaxed);
                    if kanaele == 2 {
                        rueckruf.fuellen(ziel);
                        return;
                    }
                    for teil in ziel.chunks_mut(4096 * kanaele) {
                        let paare = &mut stereo[..2 * (teil.len() / kanaele)];
                        rueckruf.fuellen(paare);
                        teil.fill(0.0);
                        for (r, p) in teil.chunks_exact_mut(kanaele).zip(paare.as_chunks::<2>().0) {
                            if let [einer] = r {
                                *einer = 0.5 * (p[0] + p[1]);
                            } else {
                                r[..2].copy_from_slice(p);
                            }
                        }
                    }
                },
                move |e: cpal::Error| {
                    if !matches!(
                        e.kind(),
                        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
                    ) {
                        meldet.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(fehler)?;
        strom.play().map_err(fehler)?;
        Ok(Box::new(MacStrom {
            _strom: strom,
            id: geraet.id().map_err(fehler)?,
            rate: lage.sample_rate(),
            weg,
        }))
    }
}
