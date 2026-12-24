//! Gemeinsames für alle Netzaufrufe: Zeitgrenzen, Fehlertexte, Kodierung.
//!
//! Fehlertexte sind absichtlich fest: Meldungen von `ureq` oder vom Server
//! könnten die Adresse samt Zugangsdaten enthalten.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use djqwen_modell::Fehler;
use serde_json::Value;
use ureq::config::RedirectAuthHeaders;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body, http::Response};

pub(crate) const KENNUNG: &str = "DjQwen/0.2";

/// Obergrenze für API-Antworten.
const JSON_GRENZE: u64 = 128 * 1024 * 1024;

/// `gesamt` begrenzt den ganzen Aufruf; `None` für Tonströme, dort gilt nur die
/// Grenze je Lesevorgang.
pub(crate) fn agent(gesamt: Option<Duration>) -> Agent {
    agent_mit(gesamt, Duration::from_secs(8))
}

/// `aufbau` begrenzt Verbindungsaufbau samt TLS.
pub(crate) fn agent_mit(gesamt: Option<Duration>, aufbau: Duration) -> Agent {
    // Als veraltet markiert, weil ohne Post-Quanten-Verfahren; die Alternative
    // braucht beim Bauen cmake.
    #[allow(deprecated)]
    let verfahren = Arc::new(rustls::crypto::ring::default_provider());
    Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(KENNUNG)
        .timeout_resolve(Some(Duration::from_secs(8)))
        .timeout_connect(Some(aufbau))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .timeout_per_write(Some(Duration::from_secs(20)))
        .timeout_global(gesamt)
        .redirect_auth_headers(RedirectAuthHeaders::SameHost)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(verfahren)
                .build(),
        )
        .build()
        .into()
}

fn tls_fehler(e: &ureq::Error) -> Option<&rustls::Error> {
    match e {
        ureq::Error::Rustls(r) => Some(r),
        ureq::Error::Io(io) => io.get_ref()?.downcast_ref(),
        _ => None,
    }
}

/// Wird unter der Adresse gar kein https angeboten (Verbindung abgelehnt oder die
/// Gegenseite spricht kein TLS)? Nur dann darf auf http ausgewichen werden; ein
/// Zertifikatsfehler oder eine Zeitüberschreitung zählen ausdrücklich nicht.
pub(crate) fn kein_https(e: &ureq::Error) -> bool {
    use std::io::ErrorKind as Art;
    if let Some(r) = tls_fehler(e) {
        return matches!(r, rustls::Error::InvalidMessage(_));
    }
    match e {
        ureq::Error::Io(io) => matches!(
            io.kind(),
            Art::ConnectionRefused | Art::ConnectionReset | Art::BrokenPipe | Art::UnexpectedEof
        ),
        ureq::Error::ConnectionFailed => true,
        _ => false,
    }
}

/// Fehlen mehr als zwei Prozent des Erwarteten?
pub(crate) fn fehlen_viele(da: usize, erwartet: usize) -> bool {
    erwartet.saturating_sub(da) > erwartet / 50
}

pub(crate) fn netzfehler(e: &ureq::Error) -> Fehler {
    if matches!(tls_fehler(e), Some(rustls::Error::InvalidCertificate(_))) {
        return Fehler::NichtErreichbar(
            "Das Zertifikat des Servers ist nicht gültig (etwa selbst ausgestellt, abgelaufen \
             oder für einen anderen Namen). Im eigenen Heimnetz kannst du bewusst http:// vor \
             die Adresse schreiben."
                .into(),
        );
    }
    let text = match e {
        ureq::Error::Timeout(_) => "Der Server antwortet nicht rechtzeitig.",
        ureq::Error::HostNotFound => "Der Servername ist unbekannt.",
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => {
            "Die verschlüsselte Verbindung ist fehlgeschlagen."
        }
        ureq::Error::BadUri(_) => "Die Adresse ist ungültig.",
        _ => "Die Verbindung zum Server ist fehlgeschlagen.",
    };
    Fehler::NichtErreichbar(text.into())
}

pub(crate) fn statusfehler(status: u16) -> Fehler {
    match status {
        401 | 403 => Fehler::Abgelehnt,
        404 => Fehler::NichtGefunden,
        500..=599 => Fehler::NichtErreichbar(format!("Der Server hat ein Problem ({status}).")),
        _ => Fehler::Unlesbar(format!("Der Server antwortet mit Status {status}.")),
    }
}

pub(crate) fn pruefe_status(r: Response<Body>) -> Result<Response<Body>, Fehler> {
    let s = r.status().as_u16();
    if (200..300).contains(&s) {
        Ok(r)
    } else {
        Err(statusfehler(s))
    }
}

pub(crate) fn bytes(r: Response<Body>, grenze: u64) -> Result<Vec<u8>, Fehler> {
    let mut v = Vec::new();
    r.into_body()
        .into_reader()
        .take(grenze + 1)
        .read_to_end(&mut v)
        .map_err(|_| Fehler::NichtErreichbar("Die Übertragung wurde unterbrochen.".into()))?;
    if v.len() as u64 > grenze {
        return Err(Fehler::Unlesbar("Die Antwort ist zu groß.".into()));
    }
    Ok(v)
}

pub(crate) fn json(r: Response<Body>) -> Result<Value, Fehler> {
    let b = bytes(r, JSON_GRENZE)?;
    serde_json::from_slice(&b)
        .map_err(|_| Fehler::Unlesbar("Die Antwort des Servers ist nicht lesbar.".into()))
}

/// Prozentkodierung für Pfadteile und Parameter.
pub(crate) fn kodieren(s: &str) -> String {
    let mut aus = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            aus.push(char::from(b));
        } else {
            aus.push_str(&format!("%{b:02X}"));
        }
    }
    aus
}

pub(crate) fn md5_hex(daten: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(daten)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Nicht vorhersagbare Zeichenfolge für Salz und Gerätekennung.
pub(crate) fn zufall() -> String {
    use std::hash::{BuildHasher, RandomState};
    let zeit = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:016x}",
        RandomState::new().hash_one((zeit, std::process::id()))
    )
}

/// Zahl aus JSON, auch wenn sie als Text kommt.
pub(crate) fn zahl(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|z| z.is_finite())
}

pub(crate) fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn feld(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Lautheit aus einem ReplayGain-artigen Wert (Bezug −18 LUFS).
pub(crate) fn lufs_aus_gain(gain: f64) -> Option<f64> {
    let l = -18.0 - gain;
    (-60.0..=-1.0).contains(&l).then_some(l)
}

/// Die rohe Id, auch wenn die Kennung mit Vorsilbe übergeben wird.
pub(crate) fn roh(art: djqwen_modell::QuellenArt, id: &str) -> &str {
    id.strip_prefix(art.vorsilbe())
        .and_then(|r| r.strip_prefix(':'))
        .unwrap_or(id)
}
