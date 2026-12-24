pub mod anzeige;
pub mod film;
pub mod kodieren;

use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType};

/// CoreFoundation-Verzeichnis aus Paaren.
fn verzeichnis(paare: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let (schluessel, werte): (Vec<_>, Vec<_>) = paare.iter().copied().unzip();
    CFDictionary::from_slices(&schluessel, &werte)
}
