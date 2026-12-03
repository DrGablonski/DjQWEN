"""Lokale Playlists (B5): Anlegen, Titel pflegen, Reihenfolge, Fehlerfaelle."""

from __future__ import annotations

import pytest

from djqwen.library.playlists import DuplicateName, NotFound, Playlists


@pytest.fixture
def pl(db):
    return Playlists(db)


def _fill(pl, make_track, n: int = 4):
    info = pl.create("Mix")
    refs = [f"youtube:t{i}" for i in range(n)]
    for i, ref in enumerate(refs):
        pl.add(info.id, ref, make_track(ref, title=f"T{i}"))
    return info, refs


def test_create_list_get(pl, make_track):
    info = pl.create("  Chill  ")
    assert info.name == "Chill" and info.track_count == 0
    pl.create("abend")
    assert [p.name for p in pl.list()] == ["abend", "Chill"]  # ohne Gross/Klein
    assert pl.get(info.id).tracks == []
    assert pl.get_by_name("Chill").id == info.id
    assert pl.get(9999) is None and pl.get_by_name("nix") is None


def test_create_fehler(pl):
    pl.create("Mix")
    with pytest.raises(DuplicateName):
        pl.create("Mix")
    with pytest.raises(ValueError):
        pl.create("   ")


def test_rename(pl):
    a = pl.create("A")
    pl.create("B")
    pl.rename(a.id, "C")
    assert pl.get(a.id).name == "C"
    with pytest.raises(DuplicateName):
        pl.rename(a.id, "B")
    with pytest.raises(NotFound):
        pl.rename(4242, "X")


def test_add_reihenfolge_und_duplikat(pl, make_track):
    info, refs = _fill(pl, make_track, 3)
    assert pl.get(info.id).refs == refs
    assert [p.track_count for p in pl.list()] == [3]
    # gleicher Ref wird nicht doppelt angehaengt, Position bleibt
    assert pl.add(info.id, refs[1]) == 1
    assert pl.get(info.id).refs == refs
    with pytest.raises(NotFound):
        pl.add(777, "youtube:x")
    with pytest.raises(ValueError):
        pl.add(info.id, "youtube:x", make_track("youtube:y"))


def test_titel_ohne_metadaten_werden_uebersprungen(pl, make_track):
    info = pl.create("Mix")
    pl.add(info.id, "youtube:mit", make_track("youtube:mit"))
    pl.add(info.id, "jellyfin:ohne")          # nie gesehene Quelle
    assert pl.get(info.id).refs == ["youtube:mit"]
    assert pl.list()[0].track_count == 2


@pytest.mark.parametrize("pos", [0, 1, 3])
def test_remove_rueckt_auf(pl, make_track, pos):
    info, refs = _fill(pl, make_track, 4)
    assert pl.remove(info.id, pos) is True
    expected = refs[:pos] + refs[pos + 1:]
    assert pl.get(info.id).refs == expected
    # danach weiter anhaengen funktioniert ohne Positionskonflikt
    pl.add(info.id, "youtube:neu", make_track("youtube:neu"))
    assert pl.get(info.id).refs == expected + ["youtube:neu"]
    assert pl.remove(info.id, 99) is False


def test_remove_ref_schliesst_luecken(pl, make_track):
    info, refs = _fill(pl, make_track, 4)
    assert pl.remove_ref(info.id, refs[1]) == 1
    assert pl.remove_ref(info.id, "youtube:gibtsnicht") == 0
    assert pl.get(info.id).refs == [refs[0], refs[2], refs[3]]
    pl.remove(info.id, 2)                     # Positionen sind wieder dicht
    assert pl.get(info.id).refs == [refs[0], refs[2]]


@pytest.mark.parametrize("src,dst,expected", [
    (0, 3, [1, 2, 3, 0]),
    (3, 0, [3, 0, 1, 2]),
    (1, 2, [0, 2, 1, 3]),
    (2, 99, [0, 1, 3, 2]),                    # ueber das Ende -> ans Ende
])
def test_move(pl, make_track, src, dst, expected):
    info, refs = _fill(pl, make_track, 4)
    pl.move(info.id, src, dst)
    assert pl.get(info.id).refs == [refs[i] for i in expected]


def test_move_fehler(pl, make_track):
    info, _ = _fill(pl, make_track, 2)
    with pytest.raises(NotFound):
        pl.move(info.id, 5, 0)
    with pytest.raises(NotFound):
        pl.move(4242, 0, 1)


def test_delete(pl, make_track):
    info, _ = _fill(pl, make_track, 2)
    assert pl.delete(info.id) is True
    assert pl.get(info.id) is None and pl.list() == []
    assert pl.delete(info.id) is False
