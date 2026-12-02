"""Hilfen fuer Tests (auch fuer Integrationstests anderer Pakete): synthetische Toene als
Dateien schreiben (PyAV) und daraus Track/Playable bauen. Kein Netzwerk, kein Geraet."""

from __future__ import annotations

from pathlib import Path
from typing import Sequence

import av
import numpy as np

from djqwen.model import SAMPLE_RATE, Playable, SourceKind, Track, TrackRef

# Segment: (Sekunden, Frequenz Hz, Amplitude 0..1); Amplitude 0 = Stille
Segment = tuple[float, float, float]


def tone_pcm(segments: Sequence[Segment], *, rate: int = SAMPLE_RATE) -> np.ndarray:
    parts = []
    phase = 0.0
    for secs, freq, amp in segments:
        n = int(round(secs * rate))
        t = np.arange(n) / rate
        parts.append((amp * np.sin(phase + 2 * np.pi * freq * t)).astype(np.float32))
        phase += 2 * np.pi * freq * n / rate
    mono = np.concatenate(parts) if parts else np.zeros(0, np.float32)
    return np.repeat(mono[:, None], 2, axis=1)


def write_tone(path: str | Path, segments: Sequence[Segment], *, codec: str = "pcm_f32le",
               rate: int = SAMPLE_RATE) -> Path:
    """Schreibt die Segmente als Stereo-Datei (Default WAV float32, alternativ "aac" etc.)."""
    path = Path(path)
    pcm = tone_pcm(segments, rate=rate)
    with av.open(str(path), "w") as box:
        stream = box.add_stream(codec, rate=rate, layout="stereo")
        fmt = stream.codec_context.format
        name = fmt.name if fmt is not None else "flt"
        if name.startswith("s16"):
            data, avfmt = (np.clip(pcm, -1, 1) * 32767).astype(np.int16), "s16"
        else:
            data, avfmt = pcm, "flt"
        step = 1024
        for i in range(0, len(data), step):
            chunk = np.ascontiguousarray(data[i:i + step].reshape(1, -1))
            frame = av.AudioFrame.from_ndarray(chunk, format=avfmt, layout="stereo")
            frame.sample_rate = rate
            frame.pts = i
            if name.endswith("p"):
                frame = av.AudioResampler(format=name, layout="stereo", rate=rate).resample(frame)[0]
            for pkt in stream.encode(frame):
                box.mux(pkt)
        for pkt in stream.encode(None):
            box.mux(pkt)
    return path


def make_track(name: str, duration: float = 0.0, **kw) -> Track:
    return Track(ref=TrackRef(SourceKind.FILE, name), title=name, artist="Test",
                 duration=duration, **kw)


def make_playable(path: str | Path, name: str | None = None, duration: float = 0.0,
                  **kw) -> Playable:
    path = Path(path)
    return Playable(track=make_track(name or path.stem, duration), location=str(path),
                    is_local=True, **kw)
