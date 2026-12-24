//! Aus dem, was jemand eintippt, eine brauchbare Serveradresse machen.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use djqwen_modell::{Fehler, QuellenArt};

use crate::netz;

fn ungueltig() -> Fehler {
    Fehler::NichtErreichbar("Die Adresse ist ungültig.".into())
}

/// Ziel im eigenen Netz: nur dorthin darf ohne ausdrückliches `http://`
/// unverschlüsselt angemeldet werden. `ziel` ist `host[:port]`.
fn privat(ziel: &str) -> bool {
    let host = match ziel.strip_prefix('[') {
        Some(r) => r.split(']').next().unwrap_or_default(),
        None if ziel.matches(':').count() > 1 => ziel,
        None => ziel.split(':').next().unwrap_or_default(),
    };
    let host = host.trim_end_matches('.');
    if let Ok(a) = host.parse::<Ipv4Addr>() {
        let o = a.octets();
        return a.is_private()
            || a.is_loopback()
            || a.is_link_local()
            || (o[0] == 100 && (64..128).contains(&o[1]));
    }
    if let Ok(a) = host.parse::<Ipv6Addr>() {
        let erstes = a.segments()[0];
        return a.is_loopback() || erstes & 0xfe00 == 0xfc00 || erstes & 0xffc0 == 0xfe80;
    }
    // Ein Name ohne Punkt; reine Zahlen und `0x…` wären verkappte IP-Adressen.
    let kurz = !host.contains('.')
        && !host.starts_with("0x")
        && host.chars().any(|c| c.is_ascii_alphabetic());
    kurz || host == "localhost"
        || [".local", ".lan", ".home.arpa", ".internal", ".localhost"]
            .iter()
            .any(|e| host.ends_with(e))
}

/// Ohne sichere Verbindung: sagen, wie es doch geht.
fn hinweis(eingabe: &str, fehler: Fehler) -> Fehler {
    let ohne_schema = !eingabe.contains("://");
    match fehler {
        Fehler::NichtErreichbar(t) if ohne_schema => Fehler::NichtErreichbar(format!(
            "{t} Über https kam keine Verbindung zustande; wer wirklich unverschlüsselt \
             verbinden will, schreibt http:// vor die Adresse."
        )),
        f => f,
    }
}

/// Mögliche Adressen in der Reihenfolge, in der sie probiert werden. Ohne
/// Angabe von `http://` oder `https://` kommt zuerst https, im eigenen Netz
/// danach auch http.
pub fn adressen(eingabe: &str) -> Result<Vec<String>, Fehler> {
    let s: String = eingabe.trim().replace('\\', "/");
    let s = s.split(['?', '#']).next().unwrap_or_default();
    let (schema, rest) = match s.split_once("://") {
        Some((v, r)) => {
            let v = v.to_ascii_lowercase();
            if v != "http" && v != "https" {
                return Err(ungueltig());
            }
            (Some(v), r)
        }
        None => (None, s),
    };
    let mut teile = rest.trim_start_matches('/').split('/');
    // Zugangsdaten in der Adresse werden verworfen, sie gehören in die Felder.
    let host = teile.next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ungueltig());
    }
    let mut pfad: Vec<&str> = teile.filter(|t| !t.is_empty()).collect();
    // Aus der Adresszeile des Browsers kopierte Pfade der Weboberflächen.
    if pfad.last() == Some(&"index.html") {
        pfad.pop();
    }
    if matches!(pfad.last(), Some(&("web" | "app" | "rest"))) {
        pfad.pop();
    }
    let mut ziel = host.to_ascii_lowercase();
    // IPv6 ohne Klammern.
    if ziel.parse::<Ipv6Addr>().is_ok() {
        ziel = format!("[{ziel}]");
    }
    let daheim = privat(&ziel);
    for t in pfad {
        ziel.push('/');
        ziel.push_str(&t.replace(' ', "%20"));
    }
    Ok(match schema {
        Some(v) => vec![format!("{v}://{ziel}")],
        None if daheim => vec![format!("https://{ziel}"), format!("http://{ziel}")],
        None => vec![format!("https://{ziel}")],
    })
}

/// Nach einem Fehlschlag unter `basis` die nächste Adresse probieren? Von https wird nur
/// auf http gewechselt, wenn https dort gar nicht angeboten wird.
fn weiter(basis: &str, kein_https: bool) -> bool {
    kein_https || !basis.starts_with("https://")
}

/// Antwortet unter `basis` ein Server dieser Art? Kommt ohne Anmeldung aus. Im Fehlerfall
/// sagt der zweite Wert, ob dort kein https angeboten wird.
fn probe(basis: &str, art: QuellenArt) -> Result<bool, (Fehler, bool)> {
    let url = match art {
        QuellenArt::Jellyfin => format!("{basis}/System/Info/Public"),
        _ => format!("{basis}/rest/ping.view?f=json&v=1.16.1&c=DjQwen"),
    };
    let r = netz::agent(Some(Duration::from_secs(12)))
        .get(&url)
        .call()
        .map_err(|e| (netz::netzfehler(&e), netz::kein_https(&e)))?;
    let Ok(j) = netz::json(r) else {
        return Ok(false);
    };
    Ok(match art {
        QuellenArt::Jellyfin => j.get("Version").is_some(),
        _ => j.get("subsonic-response").is_some(),
    })
}

/// Öffentliche Kennung des Jellyfin-Servers samt der Adresse, die sie nannte. Kommt ohne
/// Anmeldung aus: damit lässt sich prüfen, ob eine zweite Adresse zum selben Server führt.
pub fn jellyfin_kennung(eingabe: &str) -> Result<(String, String), Fehler> {
    let mut fehler = None;
    for basis in adressen(eingabe)? {
        let mut nur_http = false;
        let antwort = netz::agent(Some(Duration::from_secs(8)))
            .get(format!("{basis}/System/Info/Public"))
            .call()
            .map_err(|e| {
                nur_http = netz::kein_https(&e);
                netz::netzfehler(&e)
            })
            .and_then(netz::json);
        match antwort {
            Ok(j) => match j.get("Id").and_then(|i| i.as_str()) {
                Some(id) if !id.is_empty() => return Ok((basis, id.to_owned())),
                _ => {
                    fehler = Some(Fehler::Unlesbar("Der Server nennt keine Kennung.".into()));
                }
            },
            Err(e) => {
                fehler.get_or_insert(e);
            }
        }
        if !weiter(&basis, nur_http) {
            break;
        }
    }
    Err(fehler.unwrap_or_else(ungueltig))
}

/// Die erste Adresse, unter der ein passender Server antwortet. Ohne Anmeldung.
pub fn finden(eingabe: &str, art: QuellenArt) -> Result<String, Fehler> {
    let mut fehler = None;
    for basis in adressen(eingabe)? {
        let mut nur_http = false;
        match probe(&basis, art) {
            Ok(true) => return Ok(basis),
            Ok(false) => {
                fehler = Some(Fehler::Unlesbar(format!(
                    "Unter dieser Adresse läuft kein {}.",
                    art.name()
                )));
            }
            Err((e, kein)) => {
                nur_http = kein;
                fehler.get_or_insert(e);
            }
        }
        if !weiter(&basis, nur_http) {
            break;
        }
    }
    Err(hinweis(eingabe, fehler.unwrap_or_else(ungueltig)))
}

/// Findet heraus, ob unter der Adresse Jellyfin oder Navidrome läuft.
pub fn art_erkennen(eingabe: &str) -> Result<QuellenArt, Fehler> {
    let mut fehler = None;
    let mut erreicht = false;
    for basis in adressen(eingabe)? {
        let mut nur_http = false;
        for art in [QuellenArt::Jellyfin, QuellenArt::Navidrome] {
            match probe(&basis, art) {
                Ok(true) => return Ok(art),
                Ok(false) => erreicht = true,
                Err((e, kein)) => {
                    nur_http = kein;
                    fehler.get_or_insert(e);
                    break;
                }
            }
        }
        if !weiter(&basis, nur_http) {
            break;
        }
    }
    match fehler {
        Some(e) if !erreicht => Err(hinweis(eingabe, e)),
        _ => Err(Fehler::Unlesbar(
            "Unter dieser Adresse läuft weder Jellyfin noch Navidrome.".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eingaben_werden_gesaeubert() {
        assert_eq!(
            adressen(" Musik.Example.de ").unwrap(),
            ["https://musik.example.de"]
        );
        for daheim in [
            "nas",
            "nas.local",
            "pi.lan",
            "a.home.arpa",
            "b.internal",
            "localhost:8096",
            "10.0.0.2",
            "172.20.1.1",
            "100.64.0.9:4533",
            "[fd00::1]:8096",
            "fd12::3",
        ] {
            assert_eq!(adressen(daheim).unwrap().len(), 2, "{daheim}");
        }
        for fern in [
            "example.com",
            "8.8.8.8",
            "100.128.0.1",
            "172.32.0.1",
            "3232235777",
            "0xc0a80101",
            "[2001:db8::1]",
            "nas.local.example.com",
        ] {
            assert_eq!(adressen(fern).unwrap().len(), 1, "{fern}");
        }
        assert_eq!(
            adressen("192.168.1.5:4533/").unwrap()[1],
            "http://192.168.1.5:4533"
        );
        assert_eq!(
            adressen("HTTP://nas//musik///app/").unwrap(),
            ["http://nas/musik"]
        );
        assert_eq!(
            adressen("https://a:geheim@nas/jellyfin/web/index.html#!/home").unwrap(),
            ["https://nas/jellyfin"]
        );
        assert!(adressen("").is_err());
        assert!(adressen("ftp://x").is_err());
        assert!(adressen("mein server").is_err());
    }
}
