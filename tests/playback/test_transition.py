from djqwen.model import SourceKind, Track, TrackRef
from djqwen.playback.transition import transition_seconds


def tr(**extra) -> Track:
    return Track(ref=TrackRef(SourceKind.FILE, "t"), title="t", artist="a", extra=extra)


def test_without_data_or_gapless_keeps_setting():
    assert transition_seconds(6.0, tr(), tr()) == 6.0
    assert transition_seconds(6.0, None, tr(bpm=120)) == 6.0
    assert transition_seconds(0.0, tr(bpm=120), tr(bpm=120)) == 0.0


def test_matching_tempo_mixes_longer_and_tempo_break_cuts_short():
    assert transition_seconds(6.0, tr(bpm=120), tr(bpm=121)) == 7.5
    assert transition_seconds(6.0, tr(bpm=140), tr(bpm=70)) == 7.5      # doppeltes Tempo
    assert transition_seconds(6.0, tr(bpm=90), tr(bpm=128)) == 3.0


def test_energy_and_key_shape_length_within_bounds():
    assert transition_seconds(6.0, tr(energy=0.1), tr(energy=0.9)) == 4.2
    assert transition_seconds(6.0, tr(energy=0.2), tr(energy=0.3)) == 7.5
    calm_match = tr(bpm=100, energy=0.2, key="8A")
    assert transition_seconds(6.0, calm_match, tr(bpm=100, energy=0.2, key="8a")) == 9.0   # gedeckelt
    assert transition_seconds(6.0, tr(bpm=80, energy=0.0, key="1A"),
                              tr(bpm=130, energy=0.9, key="5B")) == 2.4                    # Untergrenze


def test_garbage_values_are_ignored():
    assert transition_seconds(6.0, tr(bpm="schnell", energy=float("nan")), tr(bpm=None)) == 6.0
