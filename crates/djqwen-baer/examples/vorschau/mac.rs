use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use djqwen_baer::{
    Anzeigestand, BAENDER, Bild, Clip, Cover, Farbe, Film, Masse, Pultanzeige, VOLL_BREITE,
    VOLL_HOEHE,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColor, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSDictionary, NSString};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin,
    MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};
use objc2_quartz_core::{
    CACurrentMediaTime, CALayer, CARenderer, CATransaction, kCAFilterTrilinear,
    kCARendererColorSpace, kCARendererMetalCommandQueue,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

fn rect(x: f64, y: f64, b: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(b, h))
}

fn srgb() -> CFRetained<CGColorSpace> {
    // SAFETY: Systemkonstante.
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB")
}

/// Selbst gezeichnete Test-Cover.
fn cover(art: usize) -> CFRetained<CGImage> {
    let raum = srgb();
    // SAFETY: CoreGraphics legt den Speicher selbst an.
    let c = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            512,
            512,
            8,
            0,
            Some(&raum),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .expect("Zeichenfläche");
    let farbe = |r: f64, g: f64, b: f64| {
        CGContext::set_rgb_fill_color(Some(&c), r, g, b, 1.0);
    };
    let ganz = rect(0.0, 0.0, 512.0, 512.0);
    let kreis = |x: f64, y: f64, r: f64| {
        CGContext::fill_ellipse_in_rect(Some(&c), rect(x - r, y - r, 2.0 * r, 2.0 * r));
    };
    let flaeche = |r: CGRect| CGContext::fill_rect(Some(&c), r);
    match art {
        0 => {
            farbe(0.93, 0.45, 0.24);
            flaeche(ganz);
            farbe(0.98, 0.86, 0.55);
            kreis(330.0, 220.0, 170.0);
            farbe(0.20, 0.12, 0.16);
            flaeche(rect(0.0, 0.0, 512.0, 130.0));
        }
        1 => {
            farbe(0.10, 0.16, 0.38);
            flaeche(ganz);
            farbe(0.45, 0.70, 0.95);
            for i in 0..5 {
                flaeche(rect(0.0, 70.0 + 80.0 * f64::from(i), 512.0, 30.0));
            }
            farbe(0.97, 0.95, 0.90);
            kreis(150.0, 350.0, 80.0);
        }
        _ => {
            farbe(0.90, 0.89, 0.84);
            flaeche(ganz);
            farbe(0.16, 0.45, 0.34);
            kreis(256.0, 256.0, 180.0);
            farbe(0.90, 0.89, 0.84);
            kreis(256.0, 256.0, 90.0);
        }
    }
    CGBitmapContextCreateImage(Some(&c)).expect("Cover")
}

fn spektrum(t: f64) -> [f32; BAENDER] {
    std::array::from_fn(|i| {
        let x = i as f64 / BAENDER as f64;
        let huelle = 0.86 - 0.5 * x;
        let welle =
            0.62 + 0.24 * (t * 7.0 + i as f64 * 0.9).sin() + 0.14 * (t * 13.0 - x * 21.0).sin();
        (huelle * welle).clamp(0.0, 1.0) as f32
    })
}

struct Leinwand {
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    textur: Retained<ProtocolObject<dyn MTLTexture>>,
    renderer: Retained<CARenderer>,
    wurzel: Retained<CALayer>,
    breite: usize,
    hoehe: usize,
}

impl Leinwand {
    fn neu(breite: usize, hoehe: usize) -> Self {
        let geraet = MTLCreateSystemDefaultDevice().expect("Metal-Gerät");
        let queue = geraet.newCommandQueue().expect("Warteschlange");
        // SAFETY: Format und Maße sind gültig.
        let angaben = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                breite,
                hoehe,
                false,
            )
        };
        angaben.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        angaben.setStorageMode(MTLStorageMode::Shared);
        let textur = geraet.newTextureWithDescriptor(&angaben).expect("Textur");
        let raum = srgb();
        // SAFETY: Systemkonstanten mit passenden Werten.
        let renderer = unsafe {
            let q: &AnyObject = &*(Retained::as_ptr(&queue).cast::<AnyObject>());
            let f: &AnyObject = &*((&*raum as *const CGColorSpace).cast::<AnyObject>());
            let schluessel: [&NSString; 2] = [kCARendererMetalCommandQueue, kCARendererColorSpace];
            let optionen = NSDictionary::from_slices(&schluessel, &[q, f]);
            CARenderer::rendererWithMTLTexture_options(&textur, Some(optionen.cast_unchecked()))
        };
        let wurzel = CALayer::layer();
        wurzel.setFrame(rect(0.0, 0.0, breite as f64, hoehe as f64));
        wurzel.setGeometryFlipped(true);
        renderer.setLayer(Some(&wurzel));
        renderer.setBounds(rect(0.0, 0.0, breite as f64, hoehe as f64));
        Self {
            queue,
            textur,
            renderer,
            wurzel,
            breite,
            hoehe,
        }
    }

    /// Rendern und als RGB zurücklesen.
    fn aufnehmen(&self) -> Vec<u8> {
        CATransaction::flush();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(30));
            // SAFETY: ohne Zeitstempel erlaubt.
            unsafe {
                self.renderer
                    .beginFrameAtTime_timeStamp(CACurrentMediaTime(), std::ptr::null_mut());
            }
            self.renderer
                .addUpdateRect(rect(0.0, 0.0, self.breite as f64, self.hoehe as f64));
            self.renderer.render();
            self.renderer.endFrame();
        }
        let befehle = self.queue.commandBuffer().expect("Befehlspuffer");
        befehle.commit();
        befehle.waitUntilCompleted();
        let mut bgra = vec![0u8; self.breite * self.hoehe * 4];
        let bereich = MTLRegion {
            origin: MTLOrigin { x: 0, y: 0, z: 0 },
            size: MTLSize {
                width: self.breite,
                height: self.hoehe,
                depth: 1,
            },
        };
        // SAFETY: der Puffer fasst genau den Bereich.
        unsafe {
            self.textur.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                std::ptr::NonNull::new(bgra.as_mut_ptr().cast()).expect("Puffer"),
                self.breite * 4,
                bereich,
                0,
            );
        }
        // Die unterste Ebenenzeile steht zuerst in der Textur.
        bgra.chunks_exact(self.breite * 4)
            .rev()
            .flat_map(|zeile| zeile.as_chunks::<4>().0)
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect()
    }
}

fn speichern(pfad: &Path, rgb: &[u8], breite: usize, hoehe: usize) {
    let datei = std::fs::File::create(pfad).expect("Zieldatei");
    let mut kodierer =
        png::Encoder::new(std::io::BufWriter::new(datei), breite as u32, hoehe as u32);
    kodierer.set_color(png::ColorType::Rgb);
    kodierer.set_depth(png::BitDepth::Eight);
    kodierer.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut schreiber = kodierer.write_header().expect("PNG-Kopf");
    schreiber.write_image_data(rgb).expect("PNG-Daten");
}

fn warten(film: &Film, clip: Clip, index: usize) -> Option<Bild> {
    let start = Instant::now();
    film.wuenschen(&[(clip, index)]);
    while start.elapsed() < Duration::from_secs(5) {
        if let Some(b) = film.holen((clip, index)) {
            return Some(b);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn baer_ebene(masse: Masse, voll: (f64, f64, f64, f64), bild: &Bild) -> Retained<CALayer> {
    let e = CALayer::layer();
    let (x, y, b, h) = masse.im_rahmen(voll);
    e.setFrame(rect(x, y, b, h));
    // SAFETY: Systemkonstante; die Ebene hält die Fläche fest.
    unsafe {
        e.setMinificationFilter(kCAFilterTrilinear);
        e.setContents(Some(bild.inhalt()));
    }
    e
}

struct Szene {
    name: &'static str,
    groesse: (usize, usize),
    /// Rahmen des vollen Bärenbildes; `None`: eingepasst wie auf der Bühne.
    voll: Option<(f64, f64, f64, f64)>,
    dunkel: bool,
    spielt: bool,
    ruhig: bool,
    mischung: Option<f32>,
    cover: bool,
}

const HELL: Farbe = [0.96, 0.80, 0.36];
const HELL_2: Farbe = [0.62, 0.82, 0.93];
const DUNKEL: Farbe = [0.16, 0.20, 0.46];
const DUNKEL_2: Farbe = [0.36, 0.11, 0.18];

fn szenen() -> Vec<Szene> {
    let s = |name, dunkel, spielt, mischung| Szene {
        name,
        groesse: (1280, 800),
        voll: None,
        dunkel,
        spielt,
        ruhig: false,
        mischung,
        cover: true,
    };
    let mut alle = vec![
        s("hell-musik", false, true, None),
        s("dunkel-musik", true, true, None),
        s("hell-pause", false, false, None),
        s("dunkel-pause", true, false, None),
        s("hell-mix00", false, true, Some(0.0)),
        s("hell-mix30", false, true, Some(0.3)),
        s("hell-mix70", false, true, Some(0.7)),
        s("dunkel-mix30", true, true, Some(0.3)),
        s("dunkel-mix70", true, true, Some(0.7)),
        Szene {
            ruhig: true,
            ..s("ruhig-mix50", false, true, Some(0.5))
        },
        Szene {
            cover: false,
            ..s("dunkel-ohne-cover", true, true, None)
        },
    ];
    for (name, dunkel, mischung) in [
        ("klein-hell", false, None),
        ("klein-dunkel-mix50", true, Some(0.5)),
    ] {
        alle.push(Szene {
            groesse: (900, 600),
            ..s(name, dunkel, true, mischung)
        });
    }
    // Nahaufnahme des Feldes in Retina-Auflösung.
    for (name, dunkel, mischung) in [
        ("nah-hell", false, None),
        ("nah-dunkel", true, None),
        ("nah-mix30", false, Some(0.3)),
        ("nah-mix70", true, Some(0.7)),
    ] {
        alle.push(Szene {
            groesse: (1280, 300),
            voll: Some((-290.0, -1281.0, 1860.0, 1650.0)),
            ..s(name, dunkel, true, mischung)
        });
    }
    alle
}

fn rendern(film: &Film, ziel: &Path) -> Result<(), String> {
    let masse = film.masse().ok_or("keine Filme")?;
    let clip = film.ersatz(Clip::Groove).ok_or("kein Clip")?;
    let bild = warten(film, clip, 0).ok_or("kein Bild")?;
    let covers = [cover(0), cover(1), cover(2)];
    std::fs::create_dir_all(ziel).map_err(|e| e.to_string())?;
    for s in szenen() {
        let (b, h) = s.groesse;
        let leinwand = Leinwand::neu(b, h);
        let voll = s.voll.unwrap_or_else(|| {
            let hoehe = (h as f64 * 0.86).round();
            let breite = (hoehe * f64::from(VOLL_BREITE) / f64::from(VOLL_HOEHE)).round();
            (
                (b as f64 - breite) / 2.0,
                h as f64 - hoehe - 4.0,
                breite,
                hoehe,
            )
        });
        let (farbe, naechste) = if s.dunkel {
            (DUNKEL, DUNKEL_2)
        } else {
            (HELL, HELL_2)
        };
        let t = djqwen_baer::logik::pult::weich(f64::from(s.mischung.unwrap_or(0.0)));
        let g = djqwen_baer::logik::pult::mischen(farbe, naechste, t);
        leinwand
            .wurzel
            .setBackgroundColor(Some(&CGColor::new_srgb(g[0], g[1], g[2], 1.0)));
        leinwand.wurzel.addSublayer(&baer_ebene(masse, voll, &bild));
        let anzeige = Pultanzeige::neu();
        leinwand.wurzel.addSublayer(anzeige.ebene());
        // Einige Takte, damit Pegel und Spitzenpunkte stehen.
        for i in 0..40 {
            let pegel = spektrum(f64::from(i) / 30.0);
            anzeige.aktualisieren(&Anzeigestand {
                rahmen: voll,
                laufend: s.cover.then(|| Cover::Cg(&covers[0])),
                naechster: s.cover.then(|| Cover::Cg(&covers[1])),
                farbe,
                farbe_naechste: naechste,
                pegel: &pegel,
                spielt: s.spielt,
                mischung: s.mischung,
                ruhig: s.ruhig,
                dt: 1.0 / 30.0,
            });
        }
        let pfad = ziel.join(format!("{}.png", s.name));
        speichern(&pfad, &leinwand.aufnehmen(), b, h);
        println!("{}", pfad.display());
    }
    // Ungültige Sitzungen müssen sich von selbst erneuern.
    film.wuenschen(&[]);
    film.stoeren();
    let wieder = warten(film, clip, film.bilder(clip) - 1).is_some();
    println!(
        "nach Störung dekodiert: {wieder}, Neuaufbauten {}",
        film.zahlen().neuaufbauten
    );
    if !wieder {
        return Err("kein Bild nach ungültiger Sitzung".into());
    }
    Ok(())
}

/// Das fertig zusammengesetzte Bild gegen das PNG halten: stimmt die Farbkennzeichnung?
fn farbtreue(film: &Film, quelle: &Path) -> Result<(), String> {
    let masse = film.masse().ok_or("keine Filme")?;
    let clip = film.ersatz(Clip::Groove).ok_or("kein Clip")?;
    let bild = warten(film, clip, 0).ok_or("kein Bild")?;
    let (b, h) = (VOLL_BREITE as usize, VOLL_HOEHE as usize);
    let leinwand = Leinwand::neu(b, h);
    leinwand
        .wurzel
        .setBackgroundColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 1.0)));
    leinwand
        .wurzel
        .addSublayer(&baer_ebene(masse, (0.0, 0.0, b as f64, h as f64), &bild));
    let ist = leinwand.aufnehmen();
    let datei = std::fs::File::open(quelle.join(clip.name()).join("0000.png"))
        .map_err(|e| e.to_string())?;
    let mut leser = png::Decoder::new(std::io::BufReader::new(datei))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut soll = vec![0; leser.output_buffer_size()];
    leser.next_frame(&mut soll).map_err(|e| e.to_string())?;
    let (mut summe, mut n) = ([0u64; 3], 0u64);
    for (a, s) in ist.as_chunks::<3>().0.iter().zip(soll.as_chunks::<4>().0) {
        if s[3] == 255 {
            n += 1;
            for k in 0..3 {
                summe[k] += u64::from(a[k].abs_diff(s[k]));
            }
        }
    }
    let [r, g, b] = summe.map(|s| s as f64 / n.max(1) as f64);
    println!("gerendert gegen PNG (deckend): R {r:.2} G {g:.2} B {b:.2}");
    Ok(())
}

fn kommando(name: &str, argumente: &[&str]) -> String {
    std::process::Command::new(name)
        .args(argumente)
        .output()
        .map(|a| String::from_utf8_lossy(&a.stdout).into_owned())
        .unwrap_or_default()
}

/// Rechenzeit des Prozesses in Sekunden (`ps`: `m:ss.cc`).
fn cpu_sekunden() -> f64 {
    let t = kommando(
        "ps",
        &["-o", "cputime=", "-p", &std::process::id().to_string()],
    );
    t.trim().split(':').fold(0.0, |s, teil| {
        s * 60.0 + teil.replace(',', ".").parse().unwrap_or(0.0)
    })
}

fn messen(film: &Film) -> Result<(), String> {
    let masse = film.masse().ok_or("keine Filme")?;
    let clips: Vec<Clip> = Clip::ALLE
        .into_iter()
        .filter(|&c| film.bilder(c) > 0)
        .collect();
    let covers = [cover(0), cover(1)];
    let wurzel = CALayer::layer();
    let baer = CALayer::layer();
    let voll = (0.0, 0.0, 806.0, 715.0);
    let (x, y, b, h) = masse.im_rahmen(voll);
    baer.setFrame(rect(x, y, b, h));
    wurzel.addSublayer(&baer);
    let anzeige = Pultanzeige::neu();
    wurzel.addSublayer(anzeige.ebene());

    const TAKTE: usize = 600;
    let (mut fehlend, mut aendern) = (0, Duration::ZERO);
    let cpu = cpu_sekunden();
    let start = Instant::now();
    for takt in 0..TAKTE {
        // Alle vier Sekunden der nächste Clip, mit Vorausfenster wie in der App.
        let folge = |i: usize| {
            let t = takt + i;
            let clip = clips[t / 120 % clips.len()];
            (clip, t % 120 * film.bilder(clip) / 120)
        };
        let wunsch: Vec<_> = (0..8).map(folge).collect();
        film.wuenschen(&wunsch);
        let t0 = Instant::now();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        match film.holen(folge(0)) {
            // SAFETY: die Ebene hält die Fläche fest.
            Some(bild) => unsafe { baer.setContents(Some(bild.inhalt())) },
            None => fehlend += 1,
        }
        let pegel = spektrum(takt as f64 / 30.0);
        anzeige.aktualisieren(&Anzeigestand {
            rahmen: voll,
            laufend: Some(Cover::Cg(&covers[0])),
            naechster: Some(Cover::Cg(&covers[1])),
            farbe: HELL,
            farbe_naechste: HELL_2,
            pegel: &pegel,
            spielt: true,
            mischung: None,
            ruhig: false,
            dt: 1.0 / 30.0,
        });
        CATransaction::commit();
        CATransaction::flush();
        aendern += t0.elapsed();
        let faellig = Duration::from_secs_f64((takt + 1) as f64 / 30.0);
        std::thread::sleep(faellig.saturating_sub(start.elapsed()));
    }
    let dauer = start.elapsed().as_secs_f64();
    let cpu = cpu_sekunden() - cpu;
    let z = film.zahlen();
    println!(
        "{TAKTE} Takte in {dauer:.1} s, {fehlend} ohne Bild, CPU {:.1} % eines Kerns",
        cpu / dauer * 100.0
    );
    println!(
        "Hauptthread je Takt {:.3} ms; Dekodieren im Mittel {:.2} ms, längstes {:.1} ms ({} Bilder)",
        aendern.as_secs_f64() * 1000.0 / TAKTE as f64,
        z.zeit.as_secs_f64() * 1000.0 / z.dekodiert.max(1) as f64,
        z.laengste.as_secs_f64() * 1000.0,
        z.dekodiert
    );
    let pid = std::process::id().to_string();
    println!(
        "RSS {} kB",
        kommando("ps", &["-o", "rss=", "-p", &pid]).trim()
    );
    for zeile in kommando("footprint", &[&pid]).lines() {
        if zeile.contains("Footprint") || zeile.contains("IOSurface") || zeile.contains("TOTAL") {
            println!("{}", zeile.trim());
        }
    }
    Ok(())
}

pub fn main() -> ExitCode {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let ergebnis = match &a[..] {
        [befehl, filme] if befehl.as_os_str() == "messen" => messen(&Film::oeffnen(filme)),
        [filme, ziel, rest @ ..] => {
            let film = Film::oeffnen(filme);
            rendern(&film, ziel).and_then(|()| rest.first().map_or(Ok(()), |q| farbtreue(&film, q)))
        }
        _ => Err("Aufruf: vorschau <filme> <ziel> [<quelle>] | vorschau messen <filme>".into()),
    };
    match ergebnis {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
