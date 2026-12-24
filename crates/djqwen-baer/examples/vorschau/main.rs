//! Bühne, Bär und Pult-Anzeige ohne Fenster in PNGs rendern und den Betrieb messen.
//!
//! `vorschau <filme> <ziel> [<quelle>]`: Bilder; mit `quelle` (den PNG-Ordnern) wird auch
//! die Farbtreue des gerenderten Ergebnisses geprüft.
//! `vorschau messen <filme>`: 20 s lang 30 Bilder/s, danach CPU und Speicher.

#[cfg(target_os = "macos")]
mod mac;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    return mac::main();
    #[cfg(not(target_os = "macos"))]
    std::process::ExitCode::FAILURE
}
