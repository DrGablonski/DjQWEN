#!/usr/bin/env python3
"""Erzeugt einen kleinen Musikordner zum Prüfen: stille WAV-Dateien mit Angaben, Cover und
Songtexten, darunter lange, japanische, kyrillische Namen und Emojis.

Aufruf: testmusik.py <zielordner>   (braucht Pillow)
"""

import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw

RATE = 8000


def stueck(pfad: Path, sekunden: int, angaben: dict[str, str]) -> None:
    ton = bytes(RATE * 2 * sekunden)
    info = b"INFO"
    for schluessel, wert in angaben.items():
        roh = wert.encode() + b"\0"
        info += schluessel.encode() + struct.pack("<I", len(roh)) + roh + b"\0" * (len(roh) % 2)
    teile = (
        b"fmt " + struct.pack("<IHHIIHH", 16, 1, 1, RATE, RATE * 2, 2, 16)
        + b"LIST" + struct.pack("<I", len(info)) + info
        + b"data" + struct.pack("<I", len(ton)) + ton
    )
    pfad.parent.mkdir(parents=True, exist_ok=True)
    pfad.write_bytes(b"RIFF" + struct.pack("<I", len(teile) + 4) + b"WAVE" + teile)


def cover(pfad: Path, grund: tuple, form: tuple) -> None:
    bild = Image.new("RGB", (900, 900), grund)
    stift = ImageDraw.Draw(bild)
    stift.ellipse((170, 140, 730, 700), fill=form)
    stift.rectangle((120, 640, 780, 760), fill=(245, 240, 232))
    pfad.parent.mkdir(parents=True, exist_ok=True)
    bild.save(pfad, quality=90)


ALBEN = [
    ("Mira Lenz", "Küstenlicht", "2021", "Pop", ((28, 92, 120), (240, 170, 70)),
     ["Mit Text", "Ohne Marken", "Ganz ohne Text"]),
    ("Kollektiv Ärger & die sehr langen Namen", "Ein Album mit einem ausgesprochen langen Titel, "
     "der nirgends ganz hineinpasst", "1998", "Rock", ((150, 30, 40), (30, 30, 34)),
     ["Donaudampfschifffahrtsgesellschaftskapitänskajütenschlüsselanhänger", "Kurz"]),
    ("東京の夜", "ネオンの雨", "2019", "City Pop", ((60, 30, 110), (250, 90, 160)),
     ["真夜中のドライブ", "雨上がりの交差点にて"]),
    ("Северный Ветер", "Белые ночи", "2015", "Folk", ((200, 205, 210), (40, 70, 60)),
     ["Долгая дорога домой", "Тишина"]),
    ("DJ 🐻", "Bärenstark 🎧", "2024", "Electronic", ((20, 20, 24), (90, 220, 150)),
     ["Tanz 💃 bis früh", "Pause ☕"]),
    ("Ohne Bild", "Schlichtes Album", "2003", "Jazz", None, ["Erstes", "Zweites"]),
]

LRC = """[00:01.00]Die erste Zeile am Morgen
[00:04.00]und eine zweite gleich danach
[00:09.00]Das Licht liegt auf dem Wasser
[00:14.00]wir bleiben noch ein wenig hier
[00:19.00]bis alle Boote draußen sind
[00:24.00]und keiner mehr nach Hause will
"""

FLIESSTEXT = """Ein Text ohne Zeitmarken
steht ruhig untereinander.

Die zweite Strophe folgt
mit etwas Abstand.
"""


def main(ziel: Path) -> None:
    for kuenstler, album, jahr, genre, farben, titel in ALBEN:
        ordner = ziel / kuenstler[:40] / album[:40]
        for nummer, name in enumerate(titel, 1):
            datei = ordner / f"{nummer:02d} {name[:40]}.wav"
            stueck(datei, 45, {
                "INAM": name, "IART": kuenstler, "IPRD": album,
                "ICRD": jahr, "IGNR": genre, "ITRK": str(nummer),
            })
            if name == "Mit Text":
                datei.with_suffix(".lrc").write_text(LRC, encoding="utf-8")
            if name == "Ohne Marken":
                datei.with_suffix(".txt").write_text(FLIESSTEXT, encoding="utf-8")
        if farben:
            cover(ordner / "cover.jpg", *farben)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
