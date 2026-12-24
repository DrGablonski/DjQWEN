#!/usr/bin/env python3
"""Nachgestellter Musikserver zum Prüfen der Serverprobe: Jellyfin oder Navidrome.

Zählt jeden schreibenden Aufruf (Gespielt, Läuft gerade, Favorit, Playlist) und
schreibt die Zahl in <zaehlerdatei>. Ohne fremde Pakete.

Aufruf: attrappe.py jellyfin|navidrome <port> <zaehlerdatei>
Zugang: Benutzer „pruefling“, Passwort „attrappen-geheimnis“.
"""

import array
import hashlib
import json
import math
import random
import struct
import sys
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

BENUTZER, PASSWORT, TOKEN = "pruefling", "attrappen-geheimnis", "attrappen-token"
RATE = 22050
SEKUNDEN = 75

KUENSTLER = [
    ("Mira Lenz", "Pop", 104), ("Die Uferwege", "Rock", 128), ("Nachtzug", "Ambient", 72),
    ("Kollektiv Sieben", "Electronic", 122), ("Jonna Kalt", "Jazz", 92),
    ("Glasfront", "Rock", 140), ("Weiche Kante", "Downtempo", 80), ("Sonntagsfahrer", "Folk", 96),
]
WORTE = ["Hafen", "Licht", "Morgen", "Garten", "Fluss", "Regen", "Sommer", "Weg", "Insel", "Wind"]

TITEL, ALBEN = {}, {}
for k, (name, genre, bpm) in enumerate(KUENSTLER):
    for a in range(2):
        aid = f"al{k}{a}"
        ALBEN[aid] = {"name": f"{WORTE[(k + a) % 10]}platte {a + 1}", "kuenstler": name,
                      "genre": genre, "jahr": 2010 + k + a, "titel": []}
        for n in range(1, 6):
            tid = f"t{k}{a}{n}"
            TITEL[tid] = {"name": f"{WORTE[(k + n) % 10]} {a + 1}.{n}", "kuenstler": name,
                          "album": ALBEN[aid]["name"], "aid": aid, "nr": n, "genre": genre,
                          "jahr": ALBEN[aid]["jahr"], "bpm": bpm + n}
            ALBEN[aid]["titel"].append(tid)

TOENE = {}


def ton(tid):
    """Schlag im Takt und ein Dreiklang, je Titel anders; so hat die Analyse etwas zu hören."""
    if tid not in TOENE:
        t = TITEL[tid]
        schlag = int(RATE * 60 / t["bpm"])
        grund = 110 * 2 ** (zlib.crc32(tid.encode()) % 12 / 12)
        takt = array.array("h")
        for i in range(schlag * 4):
            zeit, im = i / RATE, (i % schlag) / RATE
            bass = math.sin(2 * math.pi * 55 * im) * math.exp(-im * 18) * 0.6
            klang = sum(math.sin(2 * math.pi * grund * f * zeit) for f in (1, 1.26, 1.5))
            takt.append(int((bass + klang * 0.08) * 24000))
        roh = takt.tobytes()
        daten = (roh * (SEKUNDEN * RATE * 2 // len(roh) + 1))[: SEKUNDEN * RATE * 2]
        TOENE[tid] = (b"RIFF" + struct.pack("<I", 36 + len(daten)) + b"WAVEfmt "
                      + struct.pack("<IHHIIHH", 16, 1, 1, RATE, RATE * 2, 2, 16)
                      + b"data" + struct.pack("<I", len(daten)) + daten)
    return TOENE[tid]


def bild(schluessel, kante=300):
    z = random.Random(schluessel)
    grund, form = bytes(z.randrange(40, 200) for _ in range(3)), bytes(z.randrange(120, 256) for _ in range(3))
    zeilen = bytearray()
    for y in range(kante):
        zeilen.append(0)
        for x in range(kante):
            innen = (x - kante / 2) ** 2 + (y - kante / 2) ** 2 < (kante / 3) ** 2
            zeilen += form if innen else grund

    def block(art, inhalt):
        return struct.pack(">I", len(inhalt)) + art + inhalt + struct.pack(">I", zlib.crc32(art + inhalt))

    return (b"\x89PNG\r\n\x1a\n" + block(b"IHDR", struct.pack(">IIBBBBB", kante, kante, 8, 2, 0, 0, 0))
            + block(b"IDAT", zlib.compress(bytes(zeilen))) + block(b"IEND", b""))


def mit_text(tid):
    return tid[-1] in "13"


VERSE = ["Die erste Zeile am Morgen", "und eine zweite gleich danach", "das Licht liegt auf dem Wasser",
         "wir bleiben noch ein wenig hier", "bis alle Boote draußen sind", "und keiner mehr nach Hause will"]


class Anfrage(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    art, zaehlerdatei, schreibend = "jellyfin", None, 0

    def log_message(self, *a):
        pass

    def antwort(self, inhalt=b"", status=200, typ="application/json", koepfe=()):
        self.send_response(status)
        self.send_header("Content-Type", typ)
        self.send_header("Content-Length", str(len(inhalt)))
        for k, v in koepfe:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(inhalt)

    def json(self, wert):
        self.antwort(json.dumps(wert).encode())

    def datei(self, inhalt, typ):
        bereich = self.headers.get("Range", "")
        if not bereich.startswith("bytes="):
            return self.antwort(inhalt, typ=typ, koepfe=[("Accept-Ranges", "bytes")])
        von, _, bis = bereich[6:].partition("-")
        von = int(von or 0)
        bis = min(int(bis) if bis else len(inhalt) - 1, len(inhalt) - 1)
        if von > bis:
            return self.antwort(status=416)
        self.antwort(inhalt[von:bis + 1], 206, typ,
                     [("Accept-Ranges", "bytes"), ("Content-Range", f"bytes {von}-{bis}/{len(inhalt)}")])

    def geschrieben(self):
        Anfrage.schreibend += 1
        Anfrage.zaehlerdatei.write_text(f"{Anfrage.schreibend}\n")

    def do_GET(self):
        self.bedienen()

    do_HEAD = do_POST = do_DELETE = do_PUT = do_GET

    def bedienen(self):
        u = urlparse(self.path)
        p = {k: v[0] for k, v in parse_qs(u.query).items()}
        koerper = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        try:
            (self.jellyfin if Anfrage.art == "jellyfin" else self.navidrome)(u.path, p, koerper)
        except (BrokenPipeError, ConnectionResetError):
            pass

    # Jellyfin

    def jellyfin(self, pfad, p, koerper):
        if pfad == "/System/Info/Public":
            return self.json({"Version": "10.11.0", "ProductName": "Jellyfin Server"})
        if pfad == "/Users/AuthenticateByName":
            k = json.loads(koerper or b"{}")
            if k.get("Username") == BENUTZER and k.get("Pw") == PASSWORT:
                return self.json({"AccessToken": TOKEN, "User": {"Id": "u1"}})
            return self.antwort(status=401)
        if f'Token="{TOKEN}"' not in self.headers.get("Authorization", ""):
            return self.antwort(status=401)
        if self.command not in ("GET", "HEAD"):
            self.geschrieben()
            return self.antwort(status=204)
        teile = pfad.strip("/").split("/")
        if pfad == "/System/Info":
            return self.json({"ServerName": "Attrappe", "Version": "10.11.0"})
        if pfad == "/Users/Me":
            return self.json({"Id": "u1"})
        if pfad == "/UserViews":
            return self.json({"Items": [
                {"Id": "m", "Name": "Musik", "CollectionType": "music"},
                {"Id": "h", "Name": "Hörbücher", "CollectionType": "music"}]})
        if pfad == "/Items":
            return self.items(p)
        if teile[0] == "Playlists":
            return self.json({"Items": [{"Id": t, "Type": "Audio"} for t in list(TITEL)[:8]]})
        if teile[0] == "Items" and teile[-1] == "Primary":
            return self.antwort(bild(teile[1]), typ="image/png")
        if teile[0] == "Audio" and teile[-1] == "Lyrics":
            if not mit_text(teile[1]):
                return self.antwort(status=404)
            return self.json({"Lyrics": [{"Start": (2 + 6 * i) * 10_000_000, "Text": z} for i, z in enumerate(VERSE)]})
        if teile[0] == "Audio" and teile[1] in TITEL:
            return self.datei(ton(teile[1]), "audio/wav")
        self.antwort(status=404)

    def items(self, p):
        art, eltern = p.get("IncludeItemTypes", ""), p.get("ParentId", "")
        if eltern == "h":
            alle = []
        elif art == "Audio":
            alle = [{"Id": i, "Name": t["name"], "Type": "Audio", "Artists": [t["kuenstler"]],
                     "AlbumArtist": t["kuenstler"], "Album": t["album"], "AlbumId": t["aid"],
                     "IndexNumber": t["nr"], "ProductionYear": t["jahr"], "Genres": [t["genre"]],
                     "RunTimeTicks": SEKUNDEN * 10_000_000, "Container": "wav"} for i, t in TITEL.items()]
        elif art == "MusicAlbum":
            alle = [{"Id": i, "Name": a["name"], "AlbumArtist": a["kuenstler"], "ProductionYear": a["jahr"],
                     "Genres": [a["genre"]], "ImageTags": {"Primary": "x"}} for i, a in ALBEN.items()]
        elif art == "Playlist":
            alle = [{"Id": "p1", "Name": "Lieblinge", "MediaType": "Audio"}]
        else:
            alle = []
        ab, zahl = int(p.get("StartIndex", 0)), int(p.get("Limit", 1000))
        self.json({"Items": alle[ab:ab + zahl], "TotalRecordCount": len(alle)})

    # Navidrome (Subsonic)

    def subsonic(self, inhalt):
        self.json({"subsonic-response": {"status": "ok", "version": "1.16.1", "type": "navidrome",
                                         "serverVersion": "0.58.0", **inhalt}})

    def lied(self, i):
        t = TITEL[i]
        return {"id": i, "title": t["name"], "artist": t["kuenstler"], "album": t["album"], "albumId": t["aid"],
                "track": t["nr"], "duration": SEKUNDEN, "suffix": "wav", "year": t["jahr"], "genre": t["genre"]}

    def navidrome(self, pfad, p, koerper):
        if not pfad.startswith("/rest/"):
            return self.antwort(status=404)
        if koerper:
            p.update({k: v[0] for k, v in parse_qs(koerper.decode()).items()})
        kennzeichen = hashlib.md5((PASSWORT + p.get("s", "")).encode()).hexdigest()
        if p.get("u") != BENUTZER or p.get("t") != kennzeichen:
            return self.json({"subsonic-response": {"status": "failed", "error": {"code": 40}}})
        m = pfad[6:].removesuffix(".view")
        if m == "ping":
            return self.subsonic({})
        if m == "getMusicFolders":
            return self.subsonic({"musicFolders": {"musicFolder": [{"id": 1, "name": "Musik"}]}})
        if m == "getAlbumList2":
            ab, zahl = int(p.get("offset", 0)), int(p.get("size", 500))
            alle = [{"id": i, "name": a["name"], "artist": a["kuenstler"], "songCount": len(a["titel"]),
                     "coverArt": i, "genre": a["genre"], "year": a["jahr"]} for i, a in ALBEN.items()]
            return self.subsonic({"albumList2": {"album": alle[ab:ab + zahl]}})
        if m == "getAlbum":
            return self.subsonic({"album": {"song": [self.lied(i) for i in ALBEN[p["id"]]["titel"]]}})
        if m == "search3":
            ab, zahl = int(p.get("songOffset", 0)), int(p.get("songCount", 500))
            return self.subsonic({"searchResult3": {"song": [self.lied(i) for i in list(TITEL)[ab:ab + zahl]]}})
        if m == "getPlaylists":
            return self.subsonic({"playlists": {"playlist": [{"id": "p1", "name": "Lieblinge"}]}})
        if m == "getPlaylist":
            return self.subsonic({"playlist": {"entry": [self.lied(i) for i in list(TITEL)[:8]]}})
        if m == "stream" and p.get("id") in TITEL:
            return self.datei(ton(p["id"]), "audio/wav")
        if m == "getCoverArt":
            return self.antwort(bild(p.get("id", "")), typ="image/png")
        if m == "getLyricsBySongId":
            if not mit_text(p.get("id", "")):
                return self.subsonic({"lyricsList": {}})
            return self.subsonic({"lyricsList": {"structuredLyrics": [{"synced": True, "line": [
                {"start": 2000 + 6000 * i, "value": z} for i, z in enumerate(VERSE)]}]}})
        if m == "getLyrics":
            return self.subsonic({"lyrics": {}})
        # Alles Übrige schreibt (scrobble, star, unstar, Playlists …).
        self.geschrieben()
        self.subsonic({})


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("jellyfin", "navidrome"):
        sys.exit(__doc__)
    Anfrage.art, Anfrage.zaehlerdatei = sys.argv[1], Path(sys.argv[3])
    Anfrage.zaehlerdatei.write_text("0\n")
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2])), Anfrage).serve_forever()
