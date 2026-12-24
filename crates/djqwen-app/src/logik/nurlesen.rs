//! Eine Quelle, die dem Server nichts schreibt: weder Gehörtes noch Favoriten. Für den
//! Probelauf gegen den Server eines Nutzers.

use std::sync::Arc;

use djqwen_modell::{
    Album, Bibliothek, Fehler, Fortschritt, Liedtext, Lieferung, Meldung, Musikquelle, QuellenArt,
    ServerInfo, Titel, Tonstrom,
};

pub struct NurLesen(pub Arc<dyn Musikquelle>);

impl Musikquelle for NurLesen {
    fn art(&self) -> QuellenArt {
        self.0.art()
    }

    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        self.0.pruefen()
    }

    fn alles_laden(&self, weiter: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        self.0.alles_laden(weiter)
    }

    fn oeffnen(&self, titel: &Titel) -> Result<Box<dyn Tonstrom>, Fehler> {
        self.0.oeffnen(titel)
    }

    fn cover(&self, album: &Album, kante: u32) -> Result<Option<Vec<u8>>, Fehler> {
        self.0.cover(album, kante)
    }

    fn liedtext(&self, titel: &Titel) -> Result<Option<Liedtext>, Fehler> {
        self.0.liedtext(titel)
    }

    fn melden(&self, _titel: &Titel, _meldung: Meldung) -> Result<(), Fehler> {
        Ok(())
    }

    fn favorit(&self, _titel: &Titel, _an: bool) -> Result<(), Fehler> {
        Ok(())
    }

    fn bibliotheken(&self) -> Result<Vec<Bibliothek>, Fehler> {
        self.0.bibliotheken()
    }

    fn bibliotheken_waehlen(&self, auswahl: Option<&[String]>) {
        self.0.bibliotheken_waehlen(auswahl);
    }

    fn stromformat(&self, titel: &Titel) -> String {
        self.0.stromformat(titel)
    }
}
