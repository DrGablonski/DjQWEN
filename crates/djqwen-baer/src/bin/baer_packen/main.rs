//! Kodiert die gerenderten Clips als HEVC mit Alpha (läuft auf dem Mac).
//!
//! `baer-packen <ziel> <quelle>... [--mbit 24] [--alpha 0.95] [--teilweise]`
//! `baer-packen pruefen <ziel> <quelle>...`
//!
//! Je Clip gilt die erste `quelle`, die `<quelle>/<clip>/0000.png` hat. Alle Clips
//! bekommen denselben Ausschnitt, deshalb immer alle zusammen packen.

#[cfg(target_os = "macos")]
mod packer;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    return packer::main();
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("baer-packen braucht VideoToolbox und läuft nur auf dem Mac.");
        std::process::ExitCode::FAILURE
    }
}
