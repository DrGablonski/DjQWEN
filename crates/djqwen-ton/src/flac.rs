//! FLAC mit großem eingebettetem Cover: Der Dekoder läse es vor dem ersten Ton ganz mit,
//! über eine langsame Leitung Sekunden. Er bekommt die Datei ohne Bild und Füllblöcke.

use std::io::{self, Read, Seek, SeekFrom};

use djqwen_modell::Tonstrom;

/// Weniger lohnt das Überspringen nicht.
const LOHNT: u64 = 64 * 1024;

/// `kopf`, danach die Datei ab `ab`.
struct Gekuerzt {
    strom: Box<dyn Tonstrom>,
    kopf: Vec<u8>,
    ab: u64,
    pos: u64,
}

impl Read for Gekuerzt {
    fn read(&mut self, ziel: &mut [u8]) -> io::Result<usize> {
        let kopf = self.kopf.len() as u64;
        let n = if self.pos < kopf {
            (&self.kopf[self.pos as usize..]).read(ziel)?
        } else {
            self.strom
                .seek(SeekFrom::Start(self.ab + (self.pos - kopf)))?;
            self.strom.read(ziel)?
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Gekuerzt {
    fn seek(&mut self, ziel: SeekFrom) -> io::Result<u64> {
        let neu = match ziel {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.laenge().and_then(|l| l.checked_add_signed(d)),
        };
        self.pos =
            neu.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Ungültige Stelle."))?;
        Ok(self.pos)
    }
}

impl Tonstrom for Gekuerzt {
    fn laenge(&self) -> Option<u64> {
        Some(self.strom.laenge()?.checked_sub(self.ab)? + self.kopf.len() as u64)
    }
}

/// Neuer Kopf und Beginn des Tons; `None` = die Datei bleibt, wie sie ist.
fn kopf(strom: &mut dyn Tonstrom) -> Option<(Vec<u8>, u64)> {
    let mut marke = [0; 4];
    strom.seek(SeekFrom::Start(0)).ok()?;
    strom.read_exact(&mut marke).ok()?;
    if &marke != b"fLaC" {
        return None;
    }
    let mut neu = marke.to_vec();
    let (mut ort, mut gespart, mut letzter) = (4u64, 0, 0);
    for _ in 0..128 {
        let mut k = [0; 4];
        strom.seek(SeekFrom::Start(ort)).ok()?;
        strom.read_exact(&mut k).ok()?;
        let laenge = u32::from_be_bytes([0, k[1], k[2], k[3]]);
        ort += 4 + u64::from(laenge);
        // Füllblock (1) und Bild (6) braucht der Ton nicht.
        if matches!(k[0] & 0x7f, 1 | 6) {
            gespart += u64::from(laenge);
        } else {
            letzter = neu.len();
            neu.extend([k[0] & 0x7f, k[1], k[2], k[3]]);
            let anfang = neu.len();
            neu.resize(anfang + laenge as usize, 0);
            strom.read_exact(&mut neu[anfang..]).ok()?;
        }
        if k[0] & 0x80 != 0 {
            *neu.get_mut(letzter)? |= 0x80;
            return (gespart >= LOHNT && letzter > 0).then_some((neu, ort));
        }
    }
    None
}

pub(crate) fn ohne_bild(mut strom: Box<dyn Tonstrom>) -> Box<dyn Tonstrom> {
    let neu = kopf(strom.as_mut());
    // Der Dekoder beginnt in jedem Fall vorn.
    let _ = strom.seek(SeekFrom::Start(0));
    match neu {
        Some((kopf, ab)) => Box::new(Gekuerzt {
            strom,
            kopf,
            ab,
            pos: 0,
        }),
        None => strom,
    }
}
