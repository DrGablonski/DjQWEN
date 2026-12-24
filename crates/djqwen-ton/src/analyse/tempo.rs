//! Tempo und Schläge.
//!
//! Erst eine Tempokurve aus der Selbstähnlichkeit kurzer Abschnitte, dann Schläge per
//! dynamischer Programmierung entlang dieser Kurve (nach Ellis). Jeder Schlag wird im
//! Zeitsignal nachgemessen und über seine Nachbarn geglättet; so folgt die Liste auch einem
//! Schlagzeuger, der nicht auf den Klick spielt.

use super::RATE;
use super::spektrum::{Anschlaege, FENSTER, SCHRITT, je_sekunde, spektren};

pub(crate) struct Raster {
    pub bpm: f64,
    /// Wie fest das globale Raster ist (0..1).
    pub sicherheit: f64,
    /// Schlagzeiten in Sekunden, aufsteigend, über den ganzen hörbaren Bereich.
    pub schlaege: Vec<f64>,
    /// Wie gut der Klang die Umgebung jedes Schlags belegt, 0..=255.
    pub halt: Vec<u8>,
}

/// Kleinstes und größtes Tempo der Suche.
const TEMPO_VON: f64 = 50.0;
const TEMPO_BIS: f64 = 220.0;
const STUFEN: usize = 341;
/// Länge und Abstand der Abschnitte für die Tempokurve (Sekunden).
const ABSCHNITT: f64 = 8.0;
const ABSTAND: f64 = 1.0;

fn stufe_bpm(i: usize) -> f64 {
    TEMPO_VON + i as f64 * (TEMPO_BIS - TEMPO_VON) / (STUFEN - 1) as f64
}

/// Periode in Werten der Anschlagstärke.
fn bpm_periode(bpm: f64) -> f64 {
    60.0 / bpm * je_sekunde()
}

/// Wie stark ein Abschnitt je Tempo-Stufe periodisch ist (Kamm über vier Vielfache).
struct Tempogramm {
    abschnitte: Vec<Vec<f32>>,
    /// Gewicht jedes Abschnitts: wie viel dort überhaupt passiert.
    gewicht: Vec<f32>,
}

fn tempogramm(o: &[f32]) -> Tempogramm {
    let fps = je_sekunde();
    let weit = (ABSCHNITT * fps) as usize;
    let schritt = (ABSTAND * fps) as usize;
    let groesste = ((4.0 * bpm_periode(TEMPO_VON)) as usize + 2).min(weit * 3 / 4);
    let zahl = o.len().saturating_sub(weit) / schritt + 1;
    let mut abschnitte = Vec::with_capacity(zahl);
    let mut gewicht = Vec::with_capacity(zahl);
    for k in 0..zahl {
        let teil = &o[k * schritt..(k * schritt + weit).min(o.len())];
        let mittel = teil.iter().sum::<f32>() / teil.len().max(1) as f32;
        let z: Vec<f32> = teil.iter().map(|x| x - mittel).collect();
        let selbst: Vec<f32> = (0..=groesste.min(z.len().saturating_sub(1)))
            .map(|l| {
                let s: f32 = z.iter().zip(&z[l..]).map(|(a, b)| a * b).sum();
                s / (z.len() - l) as f32
            })
            .collect();
        let null = selbst.first().copied().unwrap_or(0.0);
        gewicht.push(null.max(0.0).sqrt());
        let bei = |l: f64| {
            let i = l as usize;
            (i + 1 < selbst.len())
                .then(|| selbst[i] + (selbst[i + 1] - selbst[i]) * (l - i as f64) as f32)
        };
        abschnitte.push(
            (0..STUFEN)
                .map(|i| {
                    if null <= 1e-9 {
                        return 0.0;
                    }
                    let p = bpm_periode(stufe_bpm(i));
                    let (mut s, mut n) = (0.0f32, 0);
                    for k in 1..=4 {
                        // Ein leichtes Zittern des Schlagzeugers verbreitert die Spitzen.
                        let l = p * f64::from(k);
                        if let (Some(a), Some(b), Some(c)) = (bei(l - 1.0), bei(l), bei(l + 1.0)) {
                            s += a.max(b).max(c);
                            n += 1;
                        }
                    }
                    if n > 0 { s / n as f32 / null } else { 0.0 }
                })
                .collect(),
        );
    }
    Tempogramm {
        abschnitte,
        gewicht,
    }
}

impl Tempogramm {
    fn mittel(&self) -> Vec<f64> {
        let mut m = vec![0.0f64; STUFEN];
        let summe: f64 = self.gewicht.iter().map(|&g| f64::from(g)).sum();
        for (a, &g) in self.abschnitte.iter().zip(&self.gewicht) {
            for (z, &x) in m.iter_mut().zip(a) {
                *z += f64::from(x * g);
            }
        }
        m.iter_mut().for_each(|x| *x /= summe.max(1e-12));
        m
    }

    /// Periode je Wert der Anschlagstärke, nahe an `grund` und ohne Sprünge.
    fn kurve(&self, grund: f64, n: usize) -> Vec<f64> {
        let stufen: Vec<usize> = (0..STUFEN)
            .filter(|&i| (stufe_bpm(i) / grund).log2().abs() <= 0.28)
            .collect();
        if stufen.is_empty() || self.abschnitte.is_empty() {
            return vec![bpm_periode(grund); n];
        }
        let lage: Vec<f64> = stufen
            .iter()
            .map(|&i| (stufe_bpm(i) / grund).log2())
            .collect();
        let nutzen =
            |a: &[f32], j: usize| f64::from(a[stufen[j]].max(0.0)) - 0.5 * lage[j] * lage[j];
        let k = stufen.len();
        let mut summe: Vec<f64> = (0..k).map(|j| nutzen(&self.abschnitte[0], j)).collect();
        let mut vorher = vec![vec![0usize; k]; self.abschnitte.len()];
        for (t, a) in self.abschnitte.iter().enumerate().skip(1) {
            let neu: Vec<f64> = (0..k)
                .map(|j| {
                    let (mut bester, mut wert) = (j, f64::MIN);
                    for (i, s) in summe.iter().enumerate() {
                        let d = lage[j] - lage[i];
                        let w = s - 60.0 * d * d;
                        if w > wert {
                            (bester, wert) = (i, w);
                        }
                    }
                    vorher[t][j] = bester;
                    wert + nutzen(a, j)
                })
                .collect();
            summe = neu;
        }
        let mut j = (0..k)
            .max_by(|&a, &b| summe[a].total_cmp(&summe[b]))
            .unwrap_or(0);
        let mut pfad = vec![0.0f64; self.abschnitte.len()];
        for t in (0..self.abschnitte.len()).rev() {
            pfad[t] = bpm_periode(stufe_bpm(stufen[j]));
            j = vorher[t][j];
        }
        // Auf jeden Wert der Anschlagstärke, linear zwischen den Abschnittsmitten.
        let fps = je_sekunde();
        (0..n)
            .map(|f| {
                let t = ((f as f64 - 0.5 * ABSCHNITT * fps) / (ABSTAND * fps))
                    .clamp(0.0, (pfad.len() - 1) as f64);
                let i = t as usize;
                let b = pfad[(i + 1).min(pfad.len() - 1)];
                pfad[i] + (b - pfad[i]) * (t - i as f64)
            })
            .collect()
    }
}

/// Anschlagstärke, an die örtliche Lautstärke angeglichen: Leise Stellen zählen mit.
fn angeglichen(o: &[f32]) -> Vec<f32> {
    let halb = (3.0 * je_sekunde()) as usize;
    let mut summe = vec![0.0f64; o.len() + 1];
    for (i, &v) in o.iter().enumerate() {
        summe[i + 1] = summe[i] + f64::from(v * v);
    }
    let gesamt = (summe[o.len()] / o.len().max(1) as f64).sqrt().max(1e-9);
    o.iter()
        .enumerate()
        .map(|(i, &v)| {
            let (a, b) = (i.saturating_sub(halb), (i + halb + 1).min(o.len()));
            let hier = ((summe[b] - summe[a]) / (b - a) as f64).sqrt();
            v / (hier + 0.3 * gesamt) as f32
        })
        .collect()
}

/// Wie streng die Verfolgung am Tempo festhält.
const STRAFF: f32 = 700.0;

/// Schläge mit Abstand nahe der Kurve, die möglichst auf Anschlägen liegen (nach Ellis).
fn verfolgen(o: &[f32], kurve: &[f64]) -> Vec<usize> {
    let n = o.len();
    let mut summe = vec![0.0f32; n];
    let mut vorher = vec![usize::MAX; n];
    for t in 0..n {
        let p = kurve[t];
        let (kurz, lang) = ((p * 0.6) as usize, (p * 1.6) as usize);
        let mut beste = (0.0f32, usize::MAX);
        for d in kurz.max(1)..=lang.min(t) {
            let x = (d as f64 / p).ln() as f32;
            let w = summe[t - d] - STRAFF * x * x;
            if w > beste.0 {
                beste = (w, t - d);
            }
        }
        summe[t] = o[t] + beste.0;
        vorher[t] = beste.1;
    }
    let ab = n.saturating_sub(2 * kurve.last().copied().unwrap_or(50.0) as usize + 1);
    let mut t = (ab..n)
        .max_by(|&a, &b| summe[a].total_cmp(&summe[b]))
        .unwrap_or(0);
    let mut schlaege = vec![t];
    while vorher[t] != usize::MAX {
        t = vorher[t];
        schlaege.push(t);
    }
    schlaege.reverse();
    schlaege
}

/// Genauer Beginn des Anschlags nahe `t` (Sekunden); `None` ohne deutlichen Anstieg.
fn nachmessen(mono: &[f32], t: f64) -> Option<f64> {
    let block = RATE as usize / 500;
    let mitte = (t * f64::from(RATE)) as isize;
    let weite = RATE as isize / 25;
    let von = (mitte - weite - 5 * block as isize).max(1) as usize;
    let bis = ((mitte + weite).max(0) as usize).min(mono.len());
    if bis <= von + 8 * block {
        return None;
    }
    // Leicht angehobene Höhen: Anschläge treten hervor, die Bassdrum bleibt sichtbar.
    let y: Vec<f32> = (von..bis).map(|i| mono[i] - 0.9 * mono[i - 1]).collect();
    let e: Vec<f32> = y
        .chunks_exact(block)
        .map(|b| (b.iter().map(|x| x * x).sum::<f32>() / block as f32).sqrt())
        .collect();
    let (mut bester, mut anstieg) = (0, 0.0f32);
    for i in 5..e.len() {
        let davor = e[i - 5..i].iter().sum::<f32>() / 5.0;
        if e[i] - davor > anstieg {
            (bester, anstieg) = (i, e[i] - davor);
        }
    }
    let davor = e.get(bester.checked_sub(5)?..bester)?.iter().sum::<f32>() / 5.0;
    if anstieg < 0.005 || anstieg < davor {
        return None;
    }
    let ab = (bester - 1) * block;
    let ende = ((bester + 2) * block).min(y.len());
    let gipfel = y[ab..ende].iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let ruhe = y[ab.saturating_sub(4 * block)..ab]
        .iter()
        .fold(0.0f32, |m, x| m.max(x.abs()));
    let schwelle = ruhe + 0.3 * (gipfel - ruhe);
    let i = y[ab..ende].iter().position(|x| x.abs() > schwelle)?;
    Some((von + ab + i) as f64 / f64::from(RATE))
}

/// Ausgleichsgerade `zeit = a + b * nummer` mit Ausreißern aussortiert.
fn gerade(punkte: &[(i64, f64)]) -> Option<(f64, f64)> {
    let mut benutzt: Vec<bool> = vec![true; punkte.len()];
    let mut ergebnis = None;
    for _ in 0..4 {
        let (mut n, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for (&(k, t), _) in punkte.iter().zip(&benutzt).filter(|(_, b)| **b) {
            n += 1.0;
            sx += k as f64;
            sy += t;
        }
        if n < 4.0 {
            break;
        }
        let (mx, my) = (sx / n, sy / n);
        let (mut zz, mut zn) = (0.0, 0.0);
        for (&(k, t), _) in punkte.iter().zip(&benutzt).filter(|(_, b)| **b) {
            zz += (k as f64 - mx) * (t - my);
            zn += (k as f64 - mx) * (k as f64 - mx);
        }
        if zn <= 0.0 {
            break;
        }
        let b = zz / zn;
        let a = my - b * mx;
        ergebnis = Some((a, b));
        let mut abw: Vec<f64> = punkte
            .iter()
            .map(|&(k, t)| (t - a - b * k as f64).abs())
            .collect();
        let alle = abw.clone();
        abw.sort_by(f64::total_cmp);
        let grenze = (2.5 * abw[abw.len() / 2]).clamp(0.008, 0.05);
        for (u, d) in benutzt.iter_mut().zip(alle) {
            *u = d <= grenze;
        }
    }
    ergebnis
}

/// So viele Nachbarn auf jeder Seite glätten einen Schlag.
const NACHBARN: usize = 8;

/// Örtliche Ausgleichsparabel durch die gemessenen Schläge: folgt dem Schwanken eines
/// Schlagzeugers ohne nachzuhinken, übergeht verfehlte Anschläge. An den Rändern, wo eine
/// Parabel ausbrechen würde, eine Gerade.
fn glaetten(t: &[f64], gewicht: &[f64]) -> Vec<f64> {
    let n = t.len();
    let mut robust = vec![1.0f64; n];
    let mut aus = t.to_vec();
    for _ in 0..4 {
        for i in 0..n {
            let mut weit = NACHBARN;
            loop {
                let (a, b) = (i.saturating_sub(weit), (i + weit + 1).min(n));
                let (mut s, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
                let (mut sx3, mut sx4, mut sxxy) = (0.0, 0.0, 0.0);
                for j in a..b {
                    let x = j as f64 - i as f64;
                    let nah = 1.0 - (x.abs() / (weit + 1) as f64).powi(3);
                    let w = gewicht[j] * robust[j] * nah.powi(3);
                    s += w;
                    sx += w * x;
                    sy += w * (t[j] - t[i]);
                    sxx += w * x * x;
                    sxy += w * x * (t[j] - t[i]);
                    sx3 += w * x * x * x;
                    sx4 += w * x * x * x * x;
                    sxxy += w * x * x * (t[j] - t[i]);
                }
                let nenner = s * sxx - sx * sx;
                // Zu wenig Belege (Pause, Zwischenspiel): weiter ausgreifen.
                if (s < 2.0 || nenner < 1e-9) && weit < n {
                    weit *= 2;
                    continue;
                }
                if nenner >= 1e-9 {
                    aus[i] = t[i] + (sy * sxx - sx * sxy) / nenner;
                }
                // Cramersche Regel für den Achsenabschnitt der Parabel.
                let (u, v, z) = (
                    sxx * sx4 - sx3 * sx3,
                    sx * sx4 - sx3 * sxx,
                    sx * sx3 - sxx * sxx,
                );
                let det = s * u - sx * v + sxx * z;
                let beidseitig = i - a >= NACHBARN / 2 && b - i > NACHBARN / 2;
                if beidseitig && s >= 4.0 && det > 1e-6 * s * sxx * sx4 {
                    aus[i] = t[i]
                        + (sy * u - sx * (sxy * sx4 - sx3 * sxxy) + sxx * (sxy * sx3 - sxx * sxxy))
                            / det;
                }
                break;
            }
        }
        for i in 0..n {
            let r = ((t[i] - aus[i]) / 0.045).abs().min(1.0);
            robust[i] = (1.0 - r * r).powi(2).max(0.01);
        }
    }
    aus
}

/// Höchste Anschlagstärke nahe einer Zeit.
struct Spitzen<'a> {
    o: &'a [f32],
    versatz: f64,
}

impl Spitzen<'_> {
    fn stelle(&self, t: f64) -> usize {
        let f = (t - self.versatz) * f64::from(RATE) - (FENSTER / 2) as f64;
        (f / SCHRITT as f64).round().max(0.0) as usize
    }

    fn um(&self, i: usize) -> f32 {
        let a = i.saturating_sub(2).min(self.o.len());
        self.o[a..(i + 3).min(self.o.len())]
            .iter()
            .fold(0.0f32, |m, &x| m.max(x))
    }

    fn bei(&self, t: f64) -> f32 {
        self.um(self.stelle(t))
    }

    fn ueberall(&self) -> f32 {
        (0..self.o.len()).map(|i| self.um(i)).sum::<f32>() / self.o.len().max(1) as f32
    }
}

/// Schläge des hörbaren Bereichs `von..bis`; `None` ohne Puls.
pub(crate) fn bestimmen(
    mono: &[f32],
    a: &Anschlaege,
    merkmale: &Merkmale,
    von: f64,
    bis: f64,
) -> Option<Raster> {
    let fps = je_sekunde();
    let rahmen = |t: f64| ((t * fps) as usize).min(a.alle.len());
    let (erstes, letztes) = (rahmen((von - 0.3).max(0.0)), rahmen(bis + 0.1));
    if (letztes.saturating_sub(erstes) as f64) < 6.0 * fps {
        return None;
    }
    let o = angeglichen(&a.alle[erstes..letztes]);
    let tg = tempogramm(&o);
    let mittel = tg.mittel();
    let (mut grund, halbierbar) = grundtempo(&mittel)?;
    let folgen = |bpm: f64| {
        let kurve = tg.kurve(bpm, o.len());
        let zeiten: Vec<f64> = verfolgen(&o, &kurve)
            .into_iter()
            .map(|f| ((f + erstes) * SCHRITT + FENSTER / 2) as f64 / f64::from(RATE))
            .collect();
        (kurve, zeiten)
    };
    let (mut kurve, mut grob) = folgen(grund);
    if halbierbar && merkmale.wechselt(&grob) {
        grund *= 0.5;
        (kurve, grob) = folgen(grund);
    }
    if grob.len() < 8 {
        return None;
    }
    // Die Verfolgung rastet gelegentlich auf der Snare oder zwischen den Schlägen ein.
    if merkmale.halb_daneben(&grob) {
        grob = grob.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
    }
    let fein: Vec<Option<f64>> = grob.iter().map(|&t| nachmessen(mono, t)).collect();
    // Der Versatz des Fensters, gemessen an den deutlichen Anschlägen.
    let mut versatz: Vec<f64> = grob
        .iter()
        .zip(&fein)
        .filter_map(|(g, f)| f.map(|f| f - g))
        .collect();
    versatz.sort_by(f64::total_cmp);
    let versatz = versatz.get(versatz.len() / 2).copied().unwrap_or(0.0);
    let spitzen = Spitzen {
        o: &a.alle,
        versatz,
    };
    let mut staerken: Vec<f32> = grob.iter().map(|&t| spitzen.bei(t + versatz)).collect();
    staerken.sort_by(f32::total_cmp);
    let ueblich = staerken[staerken.len() / 2].max(1e-6);
    let gemessen: Vec<f64> = grob
        .iter()
        .zip(&fein)
        .map(|(&g, f)| f.unwrap_or(g + versatz))
        .collect();
    let gewicht: Vec<f64> = gemessen
        .iter()
        .zip(&fein)
        .map(|(&t, f)| {
            let s = f64::from(spitzen.bei(t) / ueblich).min(1.5);
            let w = (s * s).max(0.02);
            if f.is_some() { w } else { 0.2 * w }
        })
        .collect();
    let glatt = glaetten(&gemessen, &gewicht);

    // Das globale Raster.
    let mut nummer = 0i64;
    let mut punkte = Vec::with_capacity(glatt.len());
    for (i, &t) in gemessen.iter().enumerate() {
        if i > 0 {
            let p = kurve[(rahmen(t).saturating_sub(erstes)).min(kurve.len() - 1)] / fps;
            nummer += ((glatt[i] - glatt[i - 1]) / p).round().max(1.0) as i64;
        }
        punkte.push((nummer, t));
    }
    let (erster, abstand) = gerade(&punkte)?;
    let belegt: Vec<bool> = gewicht
        .iter()
        .zip(&fein)
        .map(|(&w, f)| f.is_some() && w >= 0.2)
        .collect();
    let zahl = belegt.iter().filter(|b| **b).count().max(1);
    // Wie viele belegte Schläge liegen wirklich auf der Geraden?
    let treffer = punkte
        .iter()
        .zip(&belegt)
        .filter(|((k, t), b)| **b && (t - erster - abstand * *k as f64).abs() < 0.025)
        .count() as f64
        / zahl as f64;
    // Und stehen auf den Schlägen mehr Anschläge als irgendwo sonst?
    let ueberall = spitzen.ueberall().max(1e-6);
    let klar = |summe: f32, n: usize| {
        f64::from((summe / n.max(1) as f32 / ueberall - 1.15) / 0.8).clamp(0.0, 1.0)
    };
    let oertlich: Vec<f32> = glatt.iter().map(|&t| spitzen.bei(t)).collect();
    let klarheit = klar(oertlich.iter().sum(), oertlich.len());
    let puls = mittel
        .iter()
        .enumerate()
        .filter(|&(i, _)| (stufe_bpm(i) / grund).log2().abs() < 0.15)
        .fold(0.0f64, |m, (_, &x)| m.max(x));
    // Rauschen hat keine Anschläge, die sich nachmessen ließen.
    let gemessene = fein.iter().filter(|f| f.is_some()).count() as f64 / fein.len().max(1) as f64;
    if puls < 0.04 || klarheit <= 0.0 || gemessene < 0.04 {
        return None;
    }
    let sicherheit = (treffer * treffer * klarheit).clamp(0.0, 1.0);

    let fest = treffer >= 0.85 && sicherheit >= 0.4;
    let (schlaege, bpm) = if fest {
        let erste = ((von - 0.03 - erster) / abstand).ceil() as i64;
        let letzte = ((bis - erster) / abstand).floor() as i64;
        let s: Vec<f64> = (erste..=letzte)
            .map(|k| (erster + abstand * k as f64).max(0.0))
            .collect();
        (s, 60.0 / abstand)
    } else {
        let s = lueckenlos(&glatt, von, bis);
        let mut d: Vec<f64> = s.windows(2).map(|w| w[1] - w[0]).collect();
        d.sort_by(f64::total_cmp);
        let d = d.get(d.len() / 2).copied()?;
        (s, 60.0 / d)
    };
    if schlaege.len() < 8 || !(40.0..=260.0).contains(&bpm) {
        return None;
    }
    let halt = halt(&schlaege, &spitzen, ueberall, mono);
    Some(Raster {
        bpm,
        sicherheit,
        schlaege,
        halt,
    })
}

/// Ebnet Lücken und Doppelschläge aus und setzt die Liste bis an beide Ränder fort.
fn lueckenlos(glatt: &[f64], von: f64, bis: f64) -> Vec<f64> {
    let abstand_um = |i: usize| {
        let a = i.saturating_sub(8);
        let b = (i + 8).min(glatt.len() - 1);
        let mut d: Vec<f64> = glatt[a..=b].windows(2).map(|w| w[1] - w[0]).collect();
        d.sort_by(f64::total_cmp);
        d.get(d.len() / 2).copied().unwrap_or(0.5).max(0.2)
    };
    let mut s: Vec<f64> = Vec::with_capacity(glatt.len() + 16);
    for (i, &t) in glatt.iter().enumerate() {
        let p = abstand_um(i);
        match s.last().copied() {
            Some(v) if t - v < 0.6 * p => continue,
            Some(v) => {
                let teile = ((t - v) / p).round().max(1.0) as usize;
                for k in 1..teile {
                    s.push(v + (t - v) * k as f64 / teile as f64);
                }
                s.push(t);
            }
            None => s.push(t),
        }
    }
    s.retain(|&t| t >= von - 0.05 && t <= bis + 0.05);
    if s.len() < 2 {
        return s;
    }
    let rand = |s: &[f64]| (s[s.len() - 1] - s[0]) / (s.len() - 1) as f64;
    let vorn = rand(&s[..s.len().min(9)]);
    let hinten = rand(&s[s.len().saturating_sub(9)..]);
    let mut davor = Vec::new();
    let mut t = s[0] - vorn;
    while t >= von - 0.05 && vorn > 0.1 {
        davor.push(t.max(0.0));
        t -= vorn;
    }
    davor.reverse();
    let mut t = s[s.len() - 1] + hinten;
    while t <= bis && hinten > 0.1 {
        s.push(t);
        t += hinten;
    }
    davor.extend(s.into_iter().map(|t| t.max(0.0)));
    davor.dedup_by(|b, a| *b - *a < 0.05);
    davor
}

/// Je Schlag: Anteil der Nachbarn, auf denen wirklich ein Anschlag sitzt.
fn halt(schlaege: &[f64], spitzen: &Spitzen, ueberall: f32, mono: &[f32]) -> Vec<u8> {
    let da: Vec<f32> = schlaege
        .iter()
        .map(|&t| {
            let genau = nachmessen(mono, t).is_some_and(|f| (f - t).abs() < 0.025);
            let stark = spitzen.bei(t) > 1.3 * ueberall;
            match (genau, stark) {
                (true, true) => 1.0,
                (true, false) | (false, true) => 0.6,
                _ => 0.0,
            }
        })
        .collect();
    (0..da.len())
        .map(|i| {
            let teil = &da[i.saturating_sub(8)..(i + 9).min(da.len())];
            (teil.iter().sum::<f32>() / teil.len() as f32 * 255.0).round() as u8
        })
        .collect()
}

/// Das Tempo des ganzen Titels aus dem gemittelten Tempogramm, dazu, ob auch die Hälfte
/// davon als Tempo trägt.
fn grundtempo(mittel: &[f64]) -> Option<(f64, bool)> {
    let wert = |i: usize| {
        let bpm = stufe_bpm(i);
        // Menschen hören Tempi um 120 am ehesten; außerhalb 70–180 selten.
        let oktaven = (bpm / 122.0).log2() / 0.9;
        let w = mittel[i] * (-0.5 * oktaven * oktaven).exp();
        if (70.0..=180.0).contains(&bpm) {
            w
        } else {
            0.5 * w
        }
    };
    let beste = (0..STUFEN).max_by(|&a, &b| wert(a).total_cmp(&wert(b)))?;
    if wert(beste) <= 0.0 {
        return None;
    }
    // Höchste Spitze nahe `bpm` (±3 %).
    let nahe = |bpm: f64| {
        (0..STUFEN)
            .filter(|&i| (stufe_bpm(i) / bpm - 1.0).abs() < 0.03)
            .max_by(|&a, &b| mittel[a].total_cmp(&mittel[b]))
            .map_or((bpm, 0.0), |i| (stufe_bpm(i), mittel[i]))
    };
    let (mut bpm, mut hoehe) = (stufe_bpm(beste), mittel[beste]);
    // Dreiertäuschung: Trägt das Anderthalbfache deutlich mehr, war es der Takt.
    let (schneller, h) = nahe(1.5 * bpm);
    if h > 1.35 * hoehe {
        (bpm, hoehe) = (schneller, h);
    }
    // Eine Ebene für alle: möglichst 70 bis 150. Das Doppelte nur, wenn die Hälfte nicht
    // trägt oder alle Schläge gleich klingen.
    if bpm < 68.0 {
        bpm *= 2.0;
    }
    let (_, h) = nahe(0.5 * bpm);
    Some((bpm, bpm > 148.0 && h > 0.65 * hoehe))
}

/// Was auf und um einen Schlag klingt; hilft zu entscheiden, welcher betont ist.
pub(crate) struct Merkmale<'a> {
    mono: &'a [f32],
    a: &'a Anschlaege,
    toene: Vec<[f32; 12]>,
    mittel: [f32; 3],
}

const WEIT: usize = 4096;
const SPRUNG: usize = 1024;
/// Merkmale: Tonwechsel, Harmoniewechsel über vier Schläge, Lautstärkesprung, Bass, Snare,
/// Becken.
const ZAHL: usize = 6;
/// Gewichte je Merkmal, an echter Musik geeicht: Töne wechseln und der Bass schlägt auf der
/// Eins, die Snare auf 2 und 4.
const GEWICHT: [f32; ZAHL] = [1.6, 1.0, 0.35, 1.0, -0.4, 0.0];

impl<'a> Merkmale<'a> {
    pub fn neu(mono: &'a [f32], a: &'a Anschlaege) -> Self {
        let mut toene: Vec<[f32; 12]> = Vec::new();
        spektren(mono, WEIT, SPRUNG, |b| {
            let mut c = [0.0f32; 12];
            for (i, &x) in b.iter().enumerate().skip(1) {
                let hz = i as f32 * RATE as f32 / WEIT as f32;
                if (55.0..1500.0).contains(&hz) {
                    let ton = (12.0 * (hz / 440.0).log2()).round() as i32;
                    c[ton.rem_euclid(12) as usize] += x;
                }
            }
            toene.push(c);
        });
        let mittel = |x: &[f32]| x.iter().sum::<f32>() / x.len().max(1) as f32 + 1e-6;
        Self {
            mono,
            a,
            toene,
            mittel: [mittel(&a.tief), mittel(&a.mitte), mittel(&a.hoch)],
        }
    }

    fn mittel_toene(&self, von: f64, bis: f64) -> [f32; 12] {
        let mut c = [0.0f32; 12];
        let index = |t: f64| {
            ((t * f64::from(RATE) / SPRUNG as f64).max(0.0) as usize).min(self.toene.len())
        };
        // Nur Fenster, die ganz im Abschnitt liegen.
        let ende = index(bis - WEIT as f64 / f64::from(RATE)).max(index(von) + 1);
        for t in self.toene.iter().take(ende).skip(index(von)) {
            for (z, x) in c.iter_mut().zip(t) {
                *z += x;
            }
        }
        c
    }

    fn lautheit(&self, von: f64, bis: f64) -> f32 {
        let i = |t: f64| ((t.max(0.0) * f64::from(RATE)) as usize).min(self.mono.len());
        let teil = &self.mono[i(von)..i(bis).max(i(von))];
        (teil.iter().map(|x| x * x).sum::<f32>() / teil.len().max(1) as f32 + 1e-5).ln()
    }

    /// Merkmale des Schlags `k`.
    fn schlag(&self, schlaege: &[f64], k: usize) -> [f32; ZAHL] {
        let t = schlaege[k];
        let zeit = |k: usize| schlaege[k.min(schlaege.len() - 1)];
        let hoechstes = |x: &[f32]| {
            let f =
                ((t * f64::from(RATE) - (FENSTER / 2) as f64) / SCHRITT as f64).max(0.0) as usize;
            x[f.saturating_sub(3).min(x.len())..(f + 4).min(x.len())]
                .iter()
                .fold(0.0f32, |m, &x| m.max(x))
        };
        let davor = if k > 0 { schlaege[k - 1] } else { t - 0.5 };
        let danach = schlaege.get(k + 1).copied().unwrap_or(t + 0.5);
        let wechsel = unterschied(self.mittel_toene(davor, t), self.mittel_toene(t, danach));
        // Abschnitte beginnen auf der Eins: die vier Schläge danach gegen die davor.
        let (vor, nach) = (zeit(k.saturating_sub(4)), zeit(k + 4));
        let harmonie = unterschied(self.mittel_toene(vor, t), self.mittel_toene(t, nach));
        let wucht = (self.lautheit(t, nach) - self.lautheit(vor, t))
            .abs()
            .min(3.0);
        [
            wechsel,
            harmonie,
            wucht,
            hoechstes(&self.a.tief) / self.mittel[0],
            hoechstes(&self.a.mitte) / self.mittel[1],
            hoechstes(&self.a.hoch) / self.mittel[2],
        ]
    }

    /// Welcher der vier ersten Schläge die Eins ist.
    pub fn taktanfang(&self, schlaege: &[f64]) -> usize {
        let dauer = self.mono.len() as f64 / f64::from(RATE);
        let mut wert = [[0.0f32; ZAHL]; 4];
        let mut zahl = [0u32; 4];
        for (k, &t) in schlaege.iter().enumerate() {
            if t > dauer {
                continue;
            }
            for (z, x) in wert[k % 4].iter_mut().zip(self.schlag(schlaege, k)) {
                *z += x;
            }
            zahl[k % 4] += 1;
        }
        for (w, n) in wert.iter_mut().zip(zahl) {
            w.iter_mut().for_each(|x| *x /= n.max(1) as f32);
        }
        let mut punkte = [0.0f32; 4];
        for i in 0..ZAHL {
            let schnitt = wert.iter().map(|w| w[i]).sum::<f32>() / 4.0;
            let streuung =
                (wert.iter().map(|w| (w[i] - schnitt).powi(2)).sum::<f32>() / 4.0).sqrt();
            let mass = match i {
                0 | 1 => streuung + 0.02,
                2 => streuung + 0.05,
                _ => schnitt.abs() + 1e-6,
            };
            for (p, w) in punkte.iter_mut().zip(&wert) {
                *p += GEWICHT[i] * (w[i] - schnitt) / mass;
            }
        }
        (0..4)
            .max_by(|&x, &y| punkte[x].total_cmp(&punkte[y]))
            .unwrap_or(0)
    }

    /// Wechseln sich Bassdrum und Snare von Schlag zu Schlag ab? Dann sind es Achtel oder
    /// ein doppelt gezähltes Tempo; gleich klingende Schläge bleiben, wie sie sind.
    fn wechselt(&self, schlaege: &[f64]) -> bool {
        let mut klassen = [[0.0f32; 2]; 4];
        for k in 0..schlaege.len() {
            let m = self.schlag(schlaege, k);
            klassen[k % 4][0] += m[3];
            klassen[k % 4][1] += m[4];
        }
        // Beide Paare müssen sich unterscheiden: Eine bloß betonte Eins zählt nicht.
        [0, 1].into_iter().any(|i| {
            let paar = |a: usize| {
                let (x, y) = (klassen[a][i], klassen[a + 1][i]);
                (x - y).abs() / (x + y).max(1e-6)
            };
            paar(0).min(paar(2)) > 0.08
        })
    }

    /// Liegen die Schläge um einen halben daneben? An echter Musik geeicht: Dann steht
    /// dazwischen deutlich mehr Bass oder kaum weniger Snare, und die Töne wechseln dort.
    fn halb_daneben(&self, schlaege: &[f64]) -> bool {
        let mitten: Vec<f64> = schlaege.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
        let mittel = |z: &[f64]| {
            let mut m = [0.0f32; ZAHL];
            for k in 0..z.len() {
                for (a, x) in m.iter_mut().zip(self.schlag(z, k)) {
                    *a += x / z.len() as f32;
                }
            }
            m
        };
        let (hier, dort) = (mittel(schlaege), mittel(&mitten));
        let rel = |i: usize, sockel: f32| (hier[i] - dort[i]) / (hier[i] + dort[i] + sockel);
        let (wechsel, bass, snare) = (rel(0, 0.02), rel(3, 1e-6), rel(4, 1e-6));
        (bass < -0.15 && wechsel < 0.08) || (bass < 0.0 && snare < 0.08)
    }
}

fn unterschied(x: [f32; 12], y: [f32; 12]) -> f32 {
    let p: f32 = x.iter().zip(&y).map(|(a, b)| a * b).sum();
    let n = (x.iter().map(|a| a * a).sum::<f32>() * y.iter().map(|a| a * a).sum::<f32>()).sqrt();
    if n > 1e-9 { 1.0 - p / n } else { 0.0 }
}
