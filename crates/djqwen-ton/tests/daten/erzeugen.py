"""Erzeugt die kleinen Prüfdateien: 1 s mit Klicks bei 0,25 s und 0,75 s.

Aufruf: .venv/bin/python crates/djqwen-ton/tests/daten/erzeugen.py
"""

from fractions import Fraction
from pathlib import Path

import av
import numpy as np

HIER = Path(__file__).parent

# Name, Behälter, Verfahren, Rate, Kanäle
DATEIEN = [
    ("klick.wav", "wav", "pcm_s16le", 22050, 2),
    ("klick.aiff", "aiff", "pcm_s16be", 22050, 2),
    ("klick.flac", "flac", "flac", 22050, 2),
    ("klick_alac.m4a", "ipod", "alac", 22050, 2),
    ("klick.mp3", "mp3", "libmp3lame", 44100, 2),
    ("klick.m4a", "ipod", "aac", 44100, 2),
    ("klick.aac", "adts", "aac", 44100, 2),
    ("klick.ogg", "ogg", "vorbis", 44100, 2),
    ("klick.opus", "ogg", "libopus", 48000, 2),
    ("sechs.flac", "flac", "flac", 8000, 6),
]


def ton(rate: int, kanaele: int) -> np.ndarray:
    t = np.arange(rate) / rate
    x = np.stack([0.15 * np.sin(2 * np.pi * (440 + 220 * k) * t) for k in range(kanaele)])
    for stelle in (0.25, 0.75):
        i = int(stelle * rate)
        n = rate // 500
        x[:, i : i + n] += 0.7 * np.hanning(n)
    return x


for name, behaelter, verfahren, rate, kanaele in DATEIEN:
    lage = {1: "mono", 2: "stereo", 6: "5.1"}[kanaele]
    with av.open(str(HIER / name), "w", format=behaelter) as aus:
        spur = aus.add_stream(verfahren, rate=rate)
        spur.layout = lage
        # Der eingebaute Vorbis-Kodierer gilt als experimentell.
        spur.options = {"strict": "experimental"}
        x = (ton(rate, kanaele) * 32767).astype(np.int16)
        bild = av.AudioFrame.from_ndarray(x.T.reshape(1, -1), format="s16", layout=lage)
        bild.sample_rate = rate
        bild.pts, bild.time_base = 0, Fraction(1, rate)
        wandler = av.AudioResampler(format=spur.format, layout=lage, rate=rate,
                                    frame_size=spur.codec_context.frame_size or None)
        stelle = 0
        for teil in [*wandler.resample(bild), *wandler.resample(None)]:
            # Ohne Zeitstempel schreibt der MP4-Muxer keinen Encoder-Vorlauf.
            teil.pts, teil.time_base = stelle, Fraction(1, rate)
            stelle += teil.samples
            for paket in spur.encode(teil):
                aus.mux(paket)
        for paket in spur.encode(None):
            aus.mux(paket)
    print(name, (HIER / name).stat().st_size)
