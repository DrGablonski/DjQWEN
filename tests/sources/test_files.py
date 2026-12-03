"""FileSource: lokales Durchsuchen, Track-Mapping, Materialisierung."""

from __future__ import annotations

import pytest

from djqwen.model import MediaError, SourceKind, Track, TrackRef
from djqwen.sources.files import FileSource, FileSourceSettings


@pytest.fixture
def music(tmp_path):
    root = tmp_path / "Musik"
    (root / "Alben").mkdir(parents=True)
    (root / ".cache").mkdir()
    files = [
        root / "Daft Punk - Get Lucky.mp3",
        root / "Alben" / "Daft Punk - Instant Crush.flac",
        root / "Fremd - Lied.mp3",
        root / "Noten.txt",
        root / ".cache" / "Daft Punk - Versteckt.mp3",
    ]
    for f in files:
        f.write_bytes(b"x" * 10)
    return root


def source(root) -> FileSource:
    return FileSource(FileSourceSettings(roots=(str(root),)))


async def test_available(music):
    assert await source(music).available() is True
    assert await FileSource(FileSourceSettings(roots=("/gibt/es/nicht",))
                            ).available() is False
    assert await FileSource().available() is False


async def test_search_score_und_ausblendungen(music):
    src = source(music)
    hits = await src.search("daft punk lucky", limit=10)
    paths = [t.extra["path"] for t in hits]
    assert not any("Versteckt" in p for p in paths)  # Punktordner
    assert not any("Noten" in p for p in paths)  # falsche Endung
    assert hits[0].title == "Get Lucky"  # bester Score zuerst
    assert hits[0].artist == "Daft Punk"
    assert hits[0].extra["score"] >= hits[-1].extra["score"]
    assert hits[0].extra["ext"] == ".mp3" and hits[0].extra["size"] == 10
    assert all(t.ref.source is SourceKind.FILE for t in hits)
    assert await src.search("the", limit=5) == []  # nur Fuellwort -> Score 0


async def test_search_max_depth_und_limit(music):
    deep = music / "a" / "b" / "c" / "d" / "e" / "f"
    deep.mkdir(parents=True)
    (deep / "Daft Punk - Tief.mp3").write_bytes(b"x")
    src = source(music)
    hits = await src.search("tief")
    assert [t.title for t in hits] == ["Tief"]  # Tiefe 6 = max_depth erlaubt
    src_deep = FileSource(FileSourceSettings(roots=(str(music),), max_depth=2))
    assert await src_deep.search("tief") == []
    assert len(await src.search("daft punk", limit=1)) == 1


async def test_get_materialize_fehtlt(music):
    src = source(music)
    song = music / "Daft Punk - Get Lucky.mp3"
    track = await src.get(TrackRef(SourceKind.FILE, str(song)))
    assert track is not None and track.ref.id == str(song.resolve())
    assert await src.get(TrackRef(SourceKind.JELLYFIN, str(song))) is None
    assert await src.get(TrackRef(SourceKind.FILE, str(music / "fehlt.mp3"))) is None

    p = await src.materialize(track)
    assert p.is_local and p.location == str(song.resolve())
    gone = Track(ref=track.ref, title="t",
                           extra={"path": str(music / "weg.mp3")})
    with pytest.raises(MediaError, match="Datei nicht gefunden"):
        await src.materialize(gone)
    with pytest.raises(MediaError, match="Kein lokaler"):
        await src.materialize(Track(ref=TrackRef(SourceKind.YOUTUBE, "x"),
                                    title="t"))


async def test_similar_gleicher_kuenstler(music):
    src = source(music)
    hits = await src.search("get lucky")
    out = await src.similar(hits[0])
    assert {t.title for t in out} == {"Instant Crush"}  # gleicher Interpret
    foreign = await src.similar(Track(ref=TrackRef(SourceKind.YOUTUBE, "x"),
                                      title="t", artist="Daft Punk"))
    assert foreign == []
    nameless = Track(ref=TrackRef(SourceKind.FILE, str(music)), title="t")
    assert await src.similar(nameless) == []


def test_split_konstruktion(music):
    src = source(music)
    t = src._track_for(str(music / "Daft Punk - Get Lucky.mp3"))
    assert (t.artist, t.title) == ("Daft Punk", "Get Lucky")
    t2 = src._track_for(str(music / "Noten.txt"))
    assert t2.artist == "" and t2.title == "Noten"


def test_replaygain_references():
    """ReplayGain 2 (REPLAYGAIN_TRACK_GAIN) bezieht sich auf -18 LUFS, R128_TRACK_GAIN (Opus,
    Q7.8-Festkomma) auf -23 LUFS."""
    from djqwen.sources.files import _read_replaygain
    assert _read_replaygain({"replaygain_track_gain": ["-6.00 dB"]}) == pytest.approx(-12.0)
    assert _read_replaygain({"REPLAYGAIN_TRACK_GAIN": "+2.5 dB"}) == pytest.approx(-20.5)
    assert _read_replaygain({"TXXX:REPLAYGAIN_TRACK_GAIN": ["-3 dB"]}) == pytest.approx(-15.0)
    # R128: -2304/256 = -9 dB -> -23 + 9 = -14 LUFS
    assert _read_replaygain({"R128_TRACK_GAIN": ["-2304"]}) == pytest.approx(-14.0)
    assert _read_replaygain({}) is None
    assert _read_replaygain({"replaygain_track_gain": ["kaputt"]}) is None


async def test_nur_freigegebene_wurzeln(music, tmp_path):
    """Fund 10: get/materialize lesen nur Dateien unter den Wurzeln (realpath, auch Symlinks
    und ``..``); zusaetzlich erlaubte Ordner (Cache) zaehlen mit."""
    outside = tmp_path / "geheim"
    outside.mkdir()
    secret = outside / "Privat - Datei.mp3"
    secret.write_bytes(b"x")
    src = source(music)
    assert await src.get(TrackRef(SourceKind.FILE, str(secret))) is None
    sneaky = str(music / ".." / "geheim" / "Privat - Datei.mp3")
    assert await src.get(TrackRef(SourceKind.FILE, sneaky)) is None
    link = music / "link.mp3"
    link.symlink_to(secret)
    assert await src.get(TrackRef(SourceKind.FILE, str(link))) is None
    with pytest.raises(MediaError, match="freigegeben"):
        await src.materialize(Track(ref=TrackRef(SourceKind.FILE, str(secret)), title="t"))
    with pytest.raises(MediaError, match="freigegeben"):   # auch ueber extra["path"]
        await src.materialize(Track(ref=TrackRef(SourceKind.FILE, str(music / "x.mp3")),
                                    title="t", extra={"path": str(secret)}))
    assert not src.allowed("/etc/passwd")
    # ohne Wurzeln: nichts erlaubt ausser den Zusatz-Ordnern
    none = FileSource(FileSourceSettings(roots=(), extra_allowed=(str(outside),)))
    assert none.allowed(str(secret)) and not none.allowed(str(music / "Fremd - Lied.mp3"))
    assert (await none.materialize(Track(ref=TrackRef(SourceKind.FILE, str(secret)),
                                         title="t"))).location == str(secret.resolve())
