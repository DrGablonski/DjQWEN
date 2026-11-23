"""Ansage "Jetzt kommt: <Titel>" mit Piper (lokale Sprachausgabe auf der CPU).

Backends der Reihe nach:

1. **Piper-Binary** (cfg.piper_bin, Standard ~/.local/bin/piper): derselbe Aufruf wie
   der `tts`-Befehl dieses Rechners – Text via stdin, Ausgabe als temporäre WAV. Kein
   Python-Paket nötig; der Prozess startet bei jeder Ansage neu (~0,5–1 s).
2. **Python-Paket `piper`** (piper-tts, optionales Extra "voice"): Stimme wird beim
   ersten Gebrauch geladen (~0,3 s, ~150 MB RAM) und bleibt dann im Speicher.
3. **Keine Stimme**: `synth()` liefert None ("nicht gesprochen") – kein Absturz,
   der Bot spielt normal weiter.

Beide Backends erzeugen mono int16 mit nativer Samplerate; `to_stereo48k()` resampelt
auf 48 kHz stereo inkl. Stille davor/danau – genau das Blockformat, das
player._mix_voice erwartet (der Player resampelt die Ansage nicht selbst).
"""

from __future__ import annotations

import logging
import os
import re
import shutil
import subprocess
import tempfile
import threading
import wave

import av
import numpy as np

from .config import _DEFAULT_PIPER_BIN

log = logging.getLogger(__name__)

SAMPLE_RATE = 48000
LEAD_IN = 0.3      # Stille vor der Stimme (Musik wird in der Zeit leiser)
TAIL = 0.5         # Stille danach (Musik wird wieder lauter)

# "(Official Video)", "[Lyrics]", "| 4K" ... wirken vorgelesen albern
_NOISE = re.compile(
    r"\s*[\(\[][^\)\]]*(official|video|lyric|audio|visuali[sz]er|hd|4k|remaster|clip|mv)[^\)\]]*[\)\]]",
    re.IGNORECASE)


def spoken_title(title: str, artist: str = "") -> tuple[str, str]:
    """Titel/Interpret aufraeumen; 'Interpret - Titel' wird aufgeteilt."""
    title = _NOISE.sub("", title or "").strip()
    title = re.split(r"\s+[|•]\s+", title)[0].strip()
    artist = (artist or "").removesuffix(" - Topic").strip()
    if " - " in title:
        left, right = title.split(" - ", 1)
        if not artist or artist.lower() in left.lower():
            artist, title = left.strip(), right.strip()
    return title or "der nächste Titel", artist


def text_for(title: str, artist: str = "") -> str:
    return f"Jetzt kommt: {title}" + (f" von {artist}" if artist else "") + "!"


def _read_wav_mono16(path: str) -> tuple[np.ndarray, int] | None:
    """WAV -> (int16-mono, Samplerate); None, wenn Datei fehlt/kaputt/leer."""
    try:
        with wave.open(path, "rb") as w:
            rate, channels, width = w.getframerate(), w.getnchannels(), w.getsampwidth()
            data = w.readframes(w.getnframes())
    except (OSError, wave.Error):
        return None
    if not data:
        return None
    if width == 2:
        samples = np.frombuffer(data, dtype="<i2")
    elif width == 4:
        samples = (np.frombuffer(data, dtype="<i4") >> 16).astype(np.int16)
    elif width == 1:
        samples = ((np.frombuffer(data, dtype=np.uint8).astype(np.int16) - 128) << 8)
    else:
        return None
    if channels > 1:                      # Piper liefert mono; sicherheitshalber Kanal 0
        samples = samples.reshape(-1, channels)[:, 0]
    return samples, rate


class Ansager:
    """Sprachausgabe; erst Piper-Binaerdatei, dann piper-tts, dann bleibt es stumm.

    `piper_bin=None` nimmt den Konfigurations-Default (cfg.piper_bin entspricht
    `_DEFAULT_PIPER_BIN`); player.py baut den Ansager wie bisher mit zwei Argumenten.
    """

    def __init__(self, model_path: str, say_as: dict[str, str] | None = None,
                 piper_bin: str | None = None) -> None:
        self.model_path = model_path
        self.say_as = {k: v for k, v in (say_as or {}).items() if k and v}   # Schreibweise -> Aussprache
        self.piper_bin = _DEFAULT_PIPER_BIN if piper_bin is None else piper_bin
        self._voice = None
        self._lock = threading.Lock()
        self.available = bool(model_path) and os.path.exists(model_path)
        if model_path and not self.available:
            log.warning("Ansage aus: Stimme %s fehlt", model_path)
        self._bin = self._find_bin() if self.available else None
        if self.available and self._bin is None and self.piper_bin:
            log.info("Piper-Binary %s nicht gefunden, try piper-tts (Python)", self.piper_bin)

    def _find_bin(self) -> str | None:
        if not self.piper_bin:
            return None
        return shutil.which(self.piper_bin) or (self.piper_bin if os.path.exists(self.piper_bin) else None)

    def _load(self):
        if self._voice is None:
            from piper import PiperVoice
            self._voice = PiperVoice.load(self.model_path)
            log.info("Ansage-Stimme geladen: %s", os.path.basename(self.model_path))
        return self._voice

    def synth(self, text: str) -> np.ndarray | None:
        """Sprachausgabe als int16-Bloecke wie der Player sie mischt: (1, n*2), 48 kHz stereo,
        mit kurzer Stille davor und danach. None = nicht gesprochen. Blockiert – im Thread aufrufen."""
        if not self.available:
            return None
        for written, spoken in self.say_as.items():
            text = text.replace(written, spoken)
        try:
            with self._lock:
                mono = self._synth_binary(text) if self._bin else None
                if mono is None:
                    mono = self._synth_module(text)
        except Exception:  # noqa: BLE001
            log.warning("Ansage fehlgeschlagen, Ansage aus", exc_info=True)
            self.available = False
            return None
        if mono is None:
            return None
        return to_stereo48k(*mono)

    # -------------------------------------------------------------- Backends
    def _synth_binary(self, text: str) -> tuple[np.ndarray, int] | None:
        """(int16-mono, Samplerate) via Piper-Binaerdatei; None bei Problemen (dann Fallback)."""
        model = os.path.abspath(self.model_path)
        fd, tmp_wav = tempfile.mkstemp(suffix=".wav")
        os.close(fd)
        cmd = [self._bin,
               "-m", os.path.basename(model).removesuffix(".onnx"),
               "--data-dir", os.path.dirname(model),
               "-f", tmp_wav]
        try:
            try:
                proc = subprocess.run(cmd, input=text.encode("utf-8"),
                                      stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                      timeout=60)
            except (OSError, subprocess.SubprocessError) as exc:
                log.warning("Piper-Binary %s laeuft nicht (%s), try piper-tts (Python)", self._bin, exc)
                self._bin = None          # kaputtes Binary nicht bei jeder Ansage erneut versuchen
                return None
            if proc.returncode != 0:      # z.B. Text ohne Phoneme: Binary behalten, Stimme fallbackt
                log.warning("Piper-Binary Exit %d: %s", proc.returncode,
                            (proc.stderr or b"").decode("utf-8", "replace")[-200:])
                return None
            audio = _read_wav_mono16(tmp_wav)
            if audio is None:
                log.warning("Piper-Binary schrieb kein lesbares WAV: %s", tmp_wav)
            return audio
        finally:
            try:
                os.unlink(tmp_wav)
            except OSError:
                pass

    def _synth_module(self, text: str) -> tuple[np.ndarray, int] | None:
        voice = self._load()
        chunks = list(voice.synthesize(text))
        if not chunks:
            return None
        mono = np.concatenate([c.audio_int16_array for c in chunks]).astype(np.int16)
        return mono, chunks[0].sample_rate


def to_stereo48k(mono: np.ndarray, rate: int) -> np.ndarray:
    frame = av.AudioFrame.from_ndarray(mono.reshape(1, -1), format="s16", layout="mono")
    frame.sample_rate = rate
    resampler = av.AudioResampler(format="s16", layout="stereo", rate=SAMPLE_RATE)
    parts = [f.to_ndarray().reshape(1, -1) for f in resampler.resample(frame)]
    parts += [f.to_ndarray().reshape(1, -1) for f in resampler.resample(None)]
    speech = np.concatenate(parts, axis=1).astype(np.int16)
    pad = lambda s: np.zeros((1, int(s * SAMPLE_RATE) * 2), np.int16)  # noqa: E731
    return np.concatenate([pad(LEAD_IN), speech, pad(TAIL)], axis=1)
