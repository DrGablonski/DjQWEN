use super::*;
use crate::logik::spielwerk::Probelauf;

fn regie() -> Regie {
    Regie::beispiel(
        Arc::new(beispiel::katalog()),
        Box::new(Probelauf::default()),
    )
}

fn id(n: usize) -> Kennung {
    beispiel::titel_id(n)
}

fn laeuft(r: &Regie) -> Kennung {
    r.aktuell().unwrap().id.clone()
}

fn kopf(r: &Regie) -> Kennung {
    r.kommend()[0].titel.id.clone()
}

fn lauf(r: &mut Regie, sekunden: f64) {
    let mut t = 0.0;
    while t < sekunden {
        r.vorruecken(0.05);
        t += 0.05;
    }
}

#[test]
fn beginnt_angehalten_mit_der_bekannten_liste() {
    let r = regie();
    assert_eq!(laeuft(&r), id(0));
    assert!(!r.spielt());
    assert_eq!(r.position(), 42.0);
    assert_eq!(r.lieder(), beispiel::ANFANG.map(id).to_vec());
    assert_eq!(r.stand().naechster, Some(id(5)));
}

#[test]
fn mixen_wechselt_nach_sechs_sekunden() {
    let mut r = regie();
    let ziel = kopf(&r);
    assert!(r.mixen().uebergang);
    assert!(r.spielt() && r.mischt());
    assert!(!r.lieder().contains(&ziel));
    assert_eq!(r.naechster_titel().unwrap().id, ziel);
    lauf(&mut r, 5.5);
    assert_eq!(laeuft(&r), id(0));
    assert!(r.mischung().unwrap().bild.fortschritt() > 0.8);
    lauf(&mut r, 0.7);
    assert_eq!(laeuft(&r), ziel);
    assert_eq!(r.gespielt(), vec![id(0)]);
    assert_eq!(r.kommend().len(), ZIEL);
    // Der neue Kopf liegt schon bereit.
    assert_eq!(r.stand().naechster, Some(kopf(&r)));
}

#[test]
fn abbrechen_stellt_den_titel_wieder_nach_vorn() {
    let mut r = regie();
    let ziel = kopf(&r);
    r.mixen();
    lauf(&mut r, 2.0);
    r.abbrechen();
    lauf(&mut r, 1.0);
    assert!(r.mischung().is_none());
    assert_eq!(laeuft(&r), id(0));
    assert_eq!(kopf(&r), ziel);
}

#[test]
fn nach_dem_abbrechen_mischt_er_denselben_titel_nicht_von_selbst() {
    let mut r = regie();
    r.auto_nach = None;
    r.umschalten();
    r.springen(203.0);
    lauf(&mut r, 1.0);
    assert!(r.mischt());
    r.abbrechen();
    lauf(&mut r, 2.0);
    assert!(r.mischung().is_none());
    // Am Ende folgt er trotzdem.
    let naechster = kopf(&r);
    lauf(&mut r, 12.0);
    assert_eq!(laeuft(&r), naechster);
}

#[test]
fn automatischer_uebergang_nach_etwa_vierzig_sekunden() {
    let mut r = regie();
    r.umschalten();
    lauf(&mut r, 35.0);
    assert!(r.mischung().is_none());
    lauf(&mut r, 5.5);
    assert!(r.mischung().is_some());
}

#[test]
fn echte_musik_mischt_erst_kurz_vor_dem_ende() {
    let mut r = regie();
    r.auto_nach = None;
    r.umschalten();
    lauf(&mut r, 100.0);
    assert!(r.mischung().is_none());
    // 214 Sekunden lang, Ausstieg bei 202.
    r.springen(201.0);
    lauf(&mut r, 2.0);
    assert!(r.mischt());
    assert!(!r.lieder().contains(&r.mischung().unwrap().ziel.id));
}

#[test]
fn ohne_selbstmischen_wird_am_ende_geschnitten() {
    let mut r = regie();
    r.automatisch = false;
    r.auto_nach = None;
    r.umschalten();
    let naechster = kopf(&r);
    r.springen(213.5);
    lauf(&mut r, 1.0);
    assert!(r.mischung().is_none());
    assert_eq!(laeuft(&r), naechster);
    assert!(r.spielt());
}

#[test]
fn pause_haelt_den_uebergang_an() {
    let mut r = regie();
    r.mixen();
    r.umschalten();
    lauf(&mut r, 10.0);
    assert_eq!(laeuft(&r), id(0));
}

#[test]
fn verschieben_wie_beim_ziehen() {
    let mut r = regie();
    let l = r.lieder();
    assert!(r.verschieben(0, 3));
    assert_eq!(
        &r.lieder()[..3],
        &[l[1].clone(), l[2].clone(), l[0].clone()]
    );
    assert_eq!(r.stand().naechster, Some(l[1].clone()));
    assert!(!r.verschieben(1, 2));
    assert!(!r.verschieben(20, 0));
}

#[test]
fn zurueck_und_weiter() {
    let mut r = regie();
    r.umschalten();
    let zweiter = kopf(&r);
    r.weiter();
    lauf(&mut r, 2.0);
    assert_eq!(laeuft(&r), zweiter);
    r.zurueck();
    assert_eq!(laeuft(&r), id(0));
    assert_eq!(kopf(&r), zweiter);
}

#[test]
fn schnelles_weiterklicken_landet_beim_richtigen() {
    let mut r = regie();
    r.umschalten();
    let liste = r.lieder();
    r.weiter();
    r.weiter();
    r.weiter();
    lauf(&mut r, 2.0);
    assert_eq!(laeuft(&r), liste[2]);
    assert_eq!(
        r.gespielt(),
        vec![id(0), liste[0].clone(), liste[1].clone()]
    );
}

#[test]
fn album_spielen_und_einreihen() {
    let mut r = regie();
    let album: Vec<Kennung> = (10..15).map(id).collect();
    r.spiele_reihe(&album);
    assert_eq!(&r.lieder()[..4], &album[1..]);
    lauf(&mut r, 2.0);
    assert_eq!(laeuft(&r), album[0]);
    r.als_naechstes(&[id(30), id(30), id(31)]);
    assert_eq!(&r.lieder()[..2], &[id(30), id(31)]);
    r.ans_ende(&[id(32)]);
    // Hinter das eigene, aber vor das Aufgefüllte des DJs.
    let l = r.lieder();
    let stelle = l.iter().position(|x| *x == id(32)).unwrap();
    assert!(r.kommend()[..stelle].iter().all(|e| !e.ersetzbar()));
    assert!(r.kommend()[stelle + 1..].iter().all(|e| e.ersetzbar()));
    // Der laufende Titel kommt nicht noch einmal in die Liste.
    assert_eq!(r.ans_ende(&[album[0].clone()]), Ereignis::default());
}

#[test]
fn angeklickter_titel_kommt_sofort() {
    let mut r = regie();
    r.umschalten();
    let dritter = r.kommend()[2].titel.id.clone();
    r.spiele(&dritter);
    lauf(&mut r, 2.0);
    assert_eq!(laeuft(&r), dritter);
}

#[test]
fn neuer_bestand_behaelt_den_laufenden_titel() {
    let mut r = regie();
    r.umschalten();
    let (b, a) = beispiel::bestand();
    let weniger: Vec<Titel> = b.titel.iter().take(20).map(|t| (**t).clone()).collect();
    let klein = Katalog::neu(
        Arc::new(djqwen_modell::Bestand::neu(weniger, vec![], vec![])),
        a,
    );
    r.katalog_setzen(Arc::new(klein));
    assert_eq!(laeuft(&r), id(0));
    assert!(r.spielt());
    assert!(r.lieder().iter().all(|i| r.katalog().titel(i).is_some()));
    assert_eq!(r.kommend().len(), ZIEL);
    r.katalog_setzen(Arc::new(Katalog::default()));
    assert!(r.aktuell().is_none() && r.kommend().is_empty() && !r.spielt());
    // Und wieder mit Musik: angehalten, aber bereit.
    r.katalog_setzen(Arc::new(beispiel::katalog()));
    assert!(r.aktuell().is_some() && !r.spielt());
    r.vergessen(QuellenArt::Beispiel);
    assert!(r.aktuell().is_none());
}

#[test]
fn sitzung_kommt_angehalten_wieder() {
    let mut r = regie();
    r.umschalten();
    lauf(&mut r, 3.0);
    let s = r.sitzung().unwrap();
    let text = serde_json::to_string(&s).unwrap();
    let liste = r.lieder();

    let mut neu = Regie::neu(Arc::default(), Box::new(Probelauf::default()), 9);
    neu.sitzung_vormerken(serde_json::from_str(&text).unwrap());
    neu.katalog_setzen(Arc::new(beispiel::katalog()));
    assert_eq!(laeuft(&neu), id(0));
    assert!(!neu.spielt());
    assert!((neu.position() - 45.0).abs() < 0.2, "{}", neu.position());
    assert_eq!(neu.lieder()[..liste.len()], liste[..]);
}

#[test]
fn vorschlag_uebernehmen_und_widerrufen() {
    let mut r = regie();
    let vorher = r.kommend().to_vec();
    let v = r
        .wunschauftrag("etwas schneller bitte", 0)
        .unwrap()
        .ausfuehren()
        .unwrap();
    let raus = v.raus.expect("ein Vorschlag des DJs weicht");
    let raus = vorher
        .iter()
        .find(|e| e.nummer == raus)
        .unwrap()
        .titel
        .id
        .clone();
    r.uebernehmen(&v);
    assert_eq!(kopf(&r), v.rein[0].titel.id);
    assert_eq!(r.kommend()[1].titel.id, v.rein[1].titel.id);
    assert!(!r.lieder().contains(&raus));
    assert_eq!(r.energie, v.regler.energie);
    let nachher = r.liste_setzen(vorher.clone());
    assert_eq!(r.kommend(), vorher);
    r.liste_setzen(nachher);
    assert_eq!(kopf(&r), v.rein[0].titel.id);
}

#[test]
fn regler_ersetzen_nur_die_vorschlaege_des_djs() {
    let mut r = regie();
    r.ans_ende(&[id(33)]);
    r.regler_setzen(0.95, 0.9);
    assert!(r.lieder().contains(&id(33)));
    assert_eq!(r.kommend().len(), ZIEL);
    assert_eq!(r.stand().naechster, Some(kopf(&r)));
}

#[test]
fn zufall_mischt_die_eigene_liste_und_stellt_sie_wieder_her() {
    let mut r = regie();
    let album: Vec<Kennung> = (10..22).map(id).collect();
    r.als_naechstes(&album);
    let vorher = r.lieder();
    r.zufall_setzen(true);
    assert!(r.zufall());
    assert_ne!(r.lieder(), vorher);
    r.zufall_setzen(false);
    assert_eq!(r.lieder(), vorher);
}

#[test]
fn einen_wiederholen_faengt_denselben_titel_neu_an() {
    let mut r = regie();
    let erster = laeuft(&r);
    r.wiederholen_setzen(Wiederholen::Einen);
    r.springen(r.dauer() - 1.0);
    r.umschalten();
    for _ in 0..100 {
        r.vorruecken(0.03);
    }
    assert_eq!(laeuft(&r), erster);
    assert!(r.spielt() && r.position() < 5.0);
}

#[test]
fn alle_wiederholen_stellt_gespielte_hinten_an() {
    let mut r = regie();
    let erster = laeuft(&r);
    r.wiederholen_setzen(Wiederholen::Alle);
    assert_eq!(r.lieder(), beispiel::ANFANG.map(id).to_vec());
    r.weiter();
    for _ in 0..200 {
        r.vorruecken(0.03);
    }
    assert_ne!(laeuft(&r), erster);
    assert_eq!(r.lieder().last(), Some(&erster));
}

#[test]
fn einschlaftimer_haelt_an() {
    let mut r = regie();
    r.umschalten();
    r.einschlafen_setzen(Some(Einschlafen::Minuten(1)));
    lauf(&mut r, 50.0);
    assert!(r.spielt());
    lauf(&mut r, 11.0);
    assert!(!r.spielt());
    assert_eq!(r.einschlafen(), None);
}

#[test]
fn am_ende_des_titels_steht_der_naechste_still_bereit() {
    let mut r = regie();
    r.umschalten();
    let alt = laeuft(&r);
    let naechster = kopf(&r);
    r.einschlafen_setzen(Some(Einschlafen::TitelEnde));
    let rest = r.dauer() - r.position();
    lauf(&mut r, rest + 1.0);
    assert!(!r.spielt());
    assert_ne!(laeuft(&r), alt);
    assert_eq!(laeuft(&r), naechster);
    assert!(r.position() < 1.0);
}

#[test]
fn gehoert_wird_erst_nach_der_haelfte() {
    let mut r = regie();
    r.auto_nach = None;
    r.umschalten();
    lauf(&mut r, 100.0);
    let m = r.meldungen();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].1, Meldung::Begonnen);
    lauf(&mut r, 10.0);
    let m = r.meldungen();
    assert_eq!(
        m.iter().map(|x| x.1).collect::<Vec<_>>(),
        [Meldung::Gehoert]
    );
    assert_eq!(m[0].0.id, id(0));
    r.weiter();
    lauf(&mut r, 3.0);
    let m = r.meldungen();
    // Gemeldet wird die Stelle im Titel, nicht die gehörte Zeit.
    assert!(
        matches!(m[0].1, Meldung::Beendet { position } if position > 150.0),
        "{m:?}"
    );
    assert_eq!(m[1].1, Meldung::Begonnen);
}

#[test]
fn drei_fehler_in_folge_halten_an() {
    let mut r = regie();
    r.umschalten();
    let fehler = |r: &mut Regie| {
        let id = laeuft(r);
        r.folgen(Spielereignis::Fehler {
            kennung: Some(id),
            text: "kaputt".into(),
            art: Fehlerart::Titel,
        })
    };
    let erster = laeuft(&r);
    fehler(&mut r);
    assert_ne!(laeuft(&r), erster);
    assert!(r.spielt());
    fehler(&mut r);
    assert!(r.spielt());
    fehler(&mut r);
    assert!(!r.spielt());
    assert!(r.fehler.as_deref().unwrap().starts_with("Mehrere"));
    r.umschalten();
    assert!(r.spielt() && r.fehler.is_none());
}

#[test]
fn netzstoerung_ueberspringt_nichts() {
    let mut r = regie();
    r.umschalten();
    let vorher = (laeuft(&r), r.lieder());
    r.folgen(Spielereignis::Fehler {
        kennung: Some(vorher.0.clone()),
        text: "weg".into(),
        art: Fehlerart::Netz,
    });
    lauf(&mut r, 20.0);
    assert_eq!((laeuft(&r), r.lieder()), vorher);
    assert_eq!(r.fehler.as_deref(), Some("weg"));
    r.folgen(Spielereignis::Verbunden);
    assert!(r.fehler.is_none());
    r.folgen(Spielereignis::GeraetWeg);
    assert!(!r.spielt());
}

#[test]
fn ansagen_werden_rechtzeitig_bestellt() {
    let mut r = regie();
    r.auto_nach = None;
    r.ansagen_an = true;
    r.gerede = 1.0;
    r.umschalten();
    lauf(&mut r, 100.0);
    assert!(r.ansage_auftrag().is_none());
    // 30 Sekunden vor dem Ausstieg bei 202.
    r.springen(180.0);
    lauf(&mut r, 1.0);
    let a = r.ansage_auftrag().expect("Ansage bestellt");
    assert_eq!(a.titel.id, kopf(&r));
    assert!(!a.text.is_empty());
    assert!(r.ansage_auftrag().is_none());
    r.ansage_bereit(a.marke, vec![0.0; 8000], 8000);
    lauf(&mut r, 25.0);
    assert!(r.mischt());
    assert!(
        r.ansagen.laenge().is_none(),
        "die Ansage wurde nicht gesprochen"
    );
}

#[test]
fn ohne_ansagen_wird_nichts_bestellt() {
    let mut r = regie();
    r.auto_nach = None;
    r.umschalten();
    r.springen(180.0);
    lauf(&mut r, 1.0);
    assert!(r.ansage_auftrag().is_none());
}

#[test]
fn im_hintergrund_wartet_die_liste_auf_den_auftrag() {
    let mut r = Regie::neu(Arc::default(), Box::new(Probelauf::default()), 3);
    r.hintergrund = true;
    r.katalog_setzen(Arc::new(beispiel::katalog()));
    r.umschalten();
    assert!(r.kommend().is_empty());
    let a = r.nachschub_holen().expect("Auftrag");
    assert!(r.nachschub_holen().is_none());
    // Überholt durch neue Regler: gleich noch einmal.
    r.regler_setzen(0.9, 0.1);
    r.nachschub(a.ausfuehren());
    assert!(r.kommend().is_empty());
    let a = r.nachschub_holen().expect("neu gerechnet");
    r.nachschub(a.ausfuehren());
    assert_eq!(r.kommend().len(), ZIEL);
    assert_eq!(r.stand().naechster, Some(kopf(&r)));
}

#[test]
fn einschraenkung_aus_einem_wunsch_laesst_sich_aufheben() {
    let mut r = regie();
    assert!(!r.eingeschraenkt());
    let v = r
        .wunschauftrag("nur noch Rock bitte", 0)
        .unwrap()
        .ausfuehren()
        .unwrap();
    r.uebernehmen(&v);
    assert!(r.eingeschraenkt(), "{:?}", v.filter);
    let rock = |r: &Regie| {
        r.kommend()
            .iter()
            .filter(|e| e.ersetzbar())
            .all(|e| e.titel.genres.iter().any(|g| g.contains("Rock")))
    };
    assert!(rock(&r));
    assert!(r.einschraenkung_aufheben().liste);
    assert!(!r.eingeschraenkt() && !rock(&r));
}

#[test]
fn zufall_ordnet_auch_die_vorschlaege_des_djs_neu() {
    let mut r = regie();
    let vorher = r.lieder();
    assert!(vorher.len() > 1 && r.kommend().iter().all(Eintrag::ersetzbar));
    r.zufall_setzen(true);
    assert_ne!(r.lieder(), vorher);
    r.zufall_setzen(false);
    assert_eq!(r.lieder(), vorher);
}

#[test]
fn widerrufen_stellt_regler_und_einschraenkung_wieder_her() {
    let mut r = regie();
    let liste = r.kommend().to_vec();
    let stand = r.wunschstand();
    let auftrag = r.wunschauftrag("nur noch Rock, etwas ruhiger", 0).unwrap();
    let v = auftrag.ausfuehren().unwrap();
    r.uebernehmen(&v);
    assert!(r.eingeschraenkt() && r.wunschstand() != stand);
    let nachher = r.wunschstand();
    assert_eq!(r.wunschstand_setzen(stand.clone()), nachher);
    r.liste_setzen(liste.clone());
    assert!(!r.eingeschraenkt());
    assert_eq!(r.wunschstand(), stand);
    assert_eq!(r.kommend(), liste);
}

#[test]
fn eigene_wahl_beendet_das_warten_auf_nachschub() {
    for wahl in 0..4 {
        let mut r = regie();
        r.liste_setzen(Vec::new());
        // Nichts mehr da: „Weiter“ merkt sich, dass gleich weitergeschaltet werden soll.
        r.weiter();
        match wahl {
            0 => r.spiele(&id(7)),
            1 => r.spiele_reihe(&[id(7)]),
            2 => r.zurueck(),
            _ => r.umschalten(),
        };
        lauf(&mut r, 10.0);
        let erwartet = if wahl < 2 { id(7) } else { id(0) };
        assert_eq!(laeuft(&r), erwartet, "Weg {wahl}");
    }
}

#[test]
fn die_eintragsnummer_ueberlebt_den_titelwechsel() {
    let mut r = regie();
    let (zweiter, dritter) = (r.kommend()[1].clone(), r.kommend()[2].clone());
    r.weiter();
    lauf(&mut r, 3.0);
    // Der Kopf ist jetzt der laufende Titel: alles ist eine Zeile höher gerückt.
    assert_eq!(r.stelle(zweiter.nummer), Some(0));
    assert!(r.entfernen(r.stelle(dritter.nummer).unwrap()));
    assert_eq!(r.stelle(dritter.nummer), None);
    assert_eq!(r.stelle(zweiter.nummer), Some(0));
}
