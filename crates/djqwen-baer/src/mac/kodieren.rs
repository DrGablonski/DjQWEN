//! Bilder als HEVC mit Alpha schreiben, jedes als Schlüsselbild.

use std::path::Path;
use std::ptr::NonNull;
use std::time::Duration;

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus,
    AVFileTypeQuickTimeMovie, AVMediaTypeVideo, AVVideoAllowFrameReorderingKey,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeHEVCWithAlpha,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoCompressionPropertiesKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey, AVVideoWidthKey,
    AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::{CFRetained, CFString, CFType};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVImageBufferAlphaChannelMode_PremultipliedAlpha,
    kCVImageBufferAlphaChannelModeKey, kCVImageBufferColorPrimaries_ITU_R_709_2,
    kCVImageBufferColorPrimariesKey, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferTransferFunctionKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVImageBufferYCbCrMatrixKey, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_video_toolbox::kVTCompressionPropertyKey_TargetQualityForAlpha;

use super::verzeichnis;

/// Datenrate und Alpha-Qualität. `AVVideoQualityKey` wirkt bei HEVC mit Alpha nicht,
/// deshalb steuert die Rate die Güte.
#[derive(Clone, Copy, Debug)]
pub struct Guete {
    /// Mbit/s bei 30 Bildern/s; 24 sind rund 125 kB je Bild.
    pub mbit: f64,
    /// 0..1.
    pub alpha: f64,
}

impl Default for Guete {
    fn default() -> Self {
        Self {
            mbit: 24.0,
            alpha: 0.95,
        }
    }
}

type Woerterbuch = Retained<NSDictionary<NSString, AnyObject>>;

fn woerterbuch(paare: &[(&NSString, &AnyObject)]) -> Woerterbuch {
    let (schluessel, werte): (Vec<_>, Vec<_>) = paare.iter().copied().unzip();
    NSDictionary::from_slices(&schluessel, &werte)
}

fn als_ns(s: &CFString) -> &NSString {
    // SAFETY: CFString und NSString sind austauschbar.
    unsafe { &*(s as *const CFString).cast::<NSString>() }
}

pub struct Schreiber {
    schreiber: Retained<AVAssetWriter>,
    eingang: Retained<AVAssetWriterInput>,
    adapter: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    breite: usize,
    hoehe: usize,
    anzahl: i64,
}

impl Schreiber {
    pub fn neu(pfad: &Path, breite: u32, hoehe: u32, guete: Guete) -> Result<Self, String> {
        let fehlt = "Konstante fehlt (macOS zu alt)";
        let _ = std::fs::remove_file(pfad);
        let url = NSURL::fileURLWithPath(&NSString::from_str(&pfad.to_string_lossy()));
        // SAFETY: Systemkonstanten und passend getypte Werte.
        unsafe {
            let farbraum = woerterbuch(&[
                (
                    AVVideoColorPrimariesKey.ok_or(fehlt)?,
                    AVVideoColorPrimaries_ITU_R_709_2.ok_or(fehlt)?,
                ),
                (
                    AVVideoTransferFunctionKey.ok_or(fehlt)?,
                    AVVideoTransferFunction_ITU_R_709_2.ok_or(fehlt)?,
                ),
                (
                    AVVideoYCbCrMatrixKey.ok_or(fehlt)?,
                    AVVideoYCbCrMatrix_ITU_R_709_2.ok_or(fehlt)?,
                ),
            ]);
            let pressen = woerterbuch(&[
                (
                    AVVideoAverageBitRateKey.ok_or(fehlt)?,
                    &NSNumber::new_f64(guete.mbit * 1e6),
                ),
                (
                    als_ns(kVTCompressionPropertyKey_TargetQualityForAlpha),
                    &NSNumber::new_f64(guete.alpha),
                ),
                (
                    AVVideoMaxKeyFrameIntervalKey.ok_or(fehlt)?,
                    &NSNumber::new_i32(1),
                ),
                (
                    AVVideoAllowFrameReorderingKey.ok_or(fehlt)?,
                    &NSNumber::new_bool(false),
                ),
            ]);
            let einstellungen = woerterbuch(&[
                (
                    AVVideoCodecKey.ok_or(fehlt)?,
                    AVVideoCodecTypeHEVCWithAlpha.ok_or(fehlt)?,
                ),
                (AVVideoWidthKey.ok_or(fehlt)?, &NSNumber::new_u32(breite)),
                (AVVideoHeightKey.ok_or(fehlt)?, &NSNumber::new_u32(hoehe)),
                (AVVideoColorPropertiesKey.ok_or(fehlt)?, &farbraum),
                (AVVideoCompressionPropertiesKey.ok_or(fehlt)?, &pressen),
            ]);
            let schreiber = AVAssetWriter::initWithURL_fileType_error(
                AVAssetWriter::alloc(),
                &url,
                AVFileTypeQuickTimeMovie.ok_or(fehlt)?,
            )
            .map_err(|e| e.localizedDescription().to_string())?;
            let eingang = AVAssetWriterInput::initWithMediaType_outputSettings(
                AVAssetWriterInput::alloc(),
                AVMediaTypeVideo.ok_or(fehlt)?,
                Some(&einstellungen),
            );
            eingang.setExpectsMediaDataInRealTime(false);
            let adapter = AVAssetWriterInputPixelBufferAdaptor::initWithAssetWriterInput_sourcePixelBufferAttributes(
                AVAssetWriterInputPixelBufferAdaptor::alloc(),
                &eingang,
                None,
            );
            schreiber.addInput(&eingang);
            let dieser = Self {
                schreiber,
                eingang,
                adapter,
                breite: breite as usize,
                hoehe: hoehe as usize,
                anzahl: 0,
            };
            if !dieser.schreiber.startWriting() {
                return Err(dieser.fehler());
            }
            dieser
                .schreiber
                .startSessionAtSourceTime(CMTime::new(0, 30));
            Ok(dieser)
        }
    }

    fn fehler(&self) -> String {
        // SAFETY: reine Abfrage.
        unsafe { self.schreiber.error() }.map_or_else(
            || "Kodieren gescheitert".into(),
            |e| e.localizedDescription().to_string(),
        )
    }

    fn puffer(&self, bgra: &[u8]) -> Option<CFRetained<CVPixelBuffer>> {
        let leer = verzeichnis(&[]);
        // SAFETY: Systemkonstante.
        let angaben =
            unsafe { verzeichnis(&[(kCVPixelBufferIOSurfacePropertiesKey, leer.as_opaque())]) };
        let mut roh: *mut CVPixelBuffer = std::ptr::null_mut();
        // SAFETY: gültige Ausgabestelle; zwischen lock und unlock gehört der Speicher uns,
        // jede Zeile liegt innerhalb des Puffers.
        unsafe {
            if CVPixelBufferCreate(
                None,
                self.breite,
                self.hoehe,
                kCVPixelFormatType_32BGRA,
                Some(angaben.as_opaque()),
                NonNull::from(&mut roh),
            ) != 0
            {
                return None;
            }
            let puffer = CFRetained::from_raw(NonNull::new(roh)?);
            CVPixelBufferLockBaseAddress(&puffer, CVPixelBufferLockFlags(0));
            let ziel = CVPixelBufferGetBaseAddress(&puffer).cast::<u8>();
            let schritt = CVPixelBufferGetBytesPerRow(&puffer);
            for (y, zeile) in bgra.chunks_exact(self.breite * 4).enumerate() {
                std::ptr::copy_nonoverlapping(zeile.as_ptr(), ziel.add(y * schritt), zeile.len());
            }
            CVPixelBufferUnlockBaseAddress(&puffer, CVPixelBufferLockFlags(0));
            // Dieselben Angaben wie in der Ausgabe: so wird nichts umgerechnet.
            let marken: [(&CFString, &CFString); 4] = [
                (
                    kCVImageBufferColorPrimariesKey,
                    kCVImageBufferColorPrimaries_ITU_R_709_2,
                ),
                (
                    kCVImageBufferTransferFunctionKey,
                    kCVImageBufferTransferFunction_ITU_R_709_2,
                ),
                (
                    kCVImageBufferYCbCrMatrixKey,
                    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                ),
                (
                    kCVImageBufferAlphaChannelModeKey,
                    kCVImageBufferAlphaChannelMode_PremultipliedAlpha,
                ),
            ];
            for (k, w) in marken {
                let wert: &CFType = w;
                puffer.set_attachment(k, wert, CVAttachmentMode::ShouldPropagate);
            }
            Some(puffer)
        }
    }

    /// Ein vorvervielfachtes BGRA-Bild in voller Ausschnittgröße anhängen.
    pub fn anhaengen(&mut self, bgra: &[u8]) -> Result<(), String> {
        if bgra.len() != self.breite * self.hoehe * 4 {
            return Err("Bild hat die falsche Größe".into());
        }
        let puffer = self.puffer(bgra).ok_or("kein Pixelpuffer")?;
        // SAFETY: Abfragen und Anhängen auf demselben Thread, Zeiten steigen.
        unsafe {
            while !self.eingang.isReadyForMoreMediaData() {
                if self.schreiber.status() != AVAssetWriterStatus::Writing {
                    return Err(self.fehler());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if !self
                .adapter
                .appendPixelBuffer_withPresentationTime(&puffer, CMTime::new(self.anzahl, 30))
            {
                return Err(self.fehler());
            }
        }
        self.anzahl += 1;
        Ok(())
    }

    pub fn fertig(self) -> Result<(), String> {
        // SAFETY: nach dem Markieren wird nichts mehr angehängt.
        unsafe {
            self.eingang.markAsFinished();
            self.schreiber
                .endSessionAtSourceTime(CMTime::new(self.anzahl, 30));
            let (melden, warten) = std::sync::mpsc::channel();
            let block = block2::RcBlock::new(move || {
                let _ = melden.send(());
            });
            self.schreiber.finishWritingWithCompletionHandler(&block);
            if warten.recv().is_err() || self.schreiber.status() != AVAssetWriterStatus::Completed {
                return Err(self.fehler());
            }
        }
        Ok(())
    }
}
