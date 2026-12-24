//! DjQwen Vorschau: die neue Oberfläche für die eigene Musik, mit DJ und Ton.

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    mac::starten();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("DjQwen Vorschau läuft nur unter macOS. Die Logik ist mit `cargo test` prüfbar.");
}
