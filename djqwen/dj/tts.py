"""Piper-TTS: Text -> ``VoiceClip`` (48 kHz Stereo float32). Rueckgabe immer ``None``
statt Exception, wenn keine Stimme da ist – die DJ-Logik darf niemals still werden oder
abstuerzen.

Backend-Kette (WP3-Reihenfolge): Python-Paket ``piper`` -> Binary ``piper`` im PATH ->
keine Stimme. Piper liefert mono int16 mit nativer Samplerate; ``_to_stereo48k_f32``
resampelt (PyAV) auf das Kernformat ``PCM`` (float32, ``(frames, 2)``, 48 kHz) inkl.
Stille davor/danach (Ducking-Zeit der Engine).

Textvorverarbeitung: Aussprache-Map ("DjQwen" -> "DJ Kwen"), Zahlen in Worten,
"feat." geglaettet, Video-Muell entfernt. Ergebnis-Cache fuer wiederholte Saetze.
"""

from __future__ import annotations

import asyncio
import logging
import os
import re
import shutil
import subprocess
import tempfile
import threading
import wave
from collections import OrderedDict

import numpy as np

from ..model import SAMPLE_RATE, VoiceClip

log = logging.getLogger(__name__)

LEAD_IN = 0.3          # Stille vor der Stimme (Musik wird in der Zeit geleiser)
TAIL = 0.5             # Stille danach (Musik wieder hoch)

# "(Official Video)", "[Lyrics]", "| 4K" ... wirken vorgelesen albern (Port aus ansage.py).
_NOISE = re.compile(
    r"\s*[\(\[][^\)\]]*(official|video|lyric|audio|visuali[sz]er|hd|4k|remaster|clip|mv)[^\)\]]*[\)\]]",
    re.IGNORECASE)

# Standard-Aussprache: der DJ heisst geschrieben "DjQwen", gesprochen "DJ Kwen".
DEFAULT_SAY_AS = {
    "DjQwen": "DJ Kwen",
    "DJQwen": "DJ Kwen",
    "djqwen": "DJ Kwen",
    "feat.": "feat",
    "ft.": "feat",
}

_ZERO = ["null", "eins", "zwei", "drei", "vier", "fuenf", "sechs", "sieben", "acht", "neun",
         "zehn", "elf", "zwoelf", "dreizehn", "vierzehn", "fuenfzehn", "sechzehn",
         "siebzehn", "achtzehn", "neunzehn"]
_UND = ["", "ein", "zwei", "drei", "vier", "fuenf", "sechs", "sieben", "acht", "neun"]
_TENS = {2: "zwanzig", 3: "dreissig", 4: "vierzig", 5: "fuenfzig", 6: "sechzig",
         7: "siebzig", 8: "achtzig", 9: "neunzig"}


def _zahl_wort(n: int) -> str:
    """Ganze Zahl (0..999) als deutsches Wort – fuer BPM, Uhrzeit, Lautstaerke."""
    if n < 0:
        return "minus " + _zahl_wort(-n)
    if n < 20:
        return _ZERO[n]
    if n < 100:
        z, e = divmod(n, 10)
        return (_UND[e] + "und" if e else "") + _TENS[z]
    if n < 1000:
        h, rest = divmod(n, 100)
        return ("ein" if h == 1 else _ZERO[h]) + "hundert" + (_zahl_wort(rest) if rest else "")
    return str(n)


def _numbers_to_words(text: str) -> str:
    """Stehende Ganzzahlen 0..999 in Worten (BPM/Lautstarke klingen sonst seltsam)."""

    def repl(m: re.Match[str]) -> str:
        return _zahl_wort(int(m.group()))

    return re.sub(r"(?<![\d:.\-])\d{1,3}(?![\d:.\-])", repl, text)


class TtsSettings:
    """Einstellungen fur die Stimme; nur WP5 fuellt sie aus Config/Env."""

    def __init__(self, voice_path: str = "", say_as: dict[str, str] | None = None,
                 piper_bin: str = "piper", cache_size: int = 64,
                 lead_in: float = LEAD_IN, tail: float = TAIL) -> None:
        self.voice_path = voice_path
        self.say_as = {**DEFAULT_SAY_AS, **(say_as or {})}
        self.piper_bin = piper_bin
        self.cache_size = max(0, cache_size)
        self.lead_in = lead_in
        self.tail = tail


def spoken_text(text: str, say_as: dict[str, str] | None = None) -> str:
    """Textvorverarbeitung: Video-Muell raus, Aussprache-Map, Zahlen, "feat."."""
    text = _NOISE.sub("", text or "")
    for written, spoken in (say_as or DEFAULT_SAY_AS).items():
        if written:
            text = text.replace(written, spoken)
    text = _numbers_to_words(text)
    return re.sub(r"\s{2,}", " ", text).strip()


def _read_wav_mono16(path: str) -> tuple[np.ndarray, int] | None:
    """WAV -> (int16-mono, Samplerate); None bei fehlt/kaputt/leer (aus ansage.py)."""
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
    if channels > 1:
        samples = samples.reshape(-1, channels)[:, 0]
    return samples, int(rate)


def _to_stereo48k_f32(mono: np.ndarray, rate: int, lead_in: float, tail: float) -> np.ndarray:
    """int16-mono nativer Rate -> float32 ``(frames, 2)`` @ 48 kHz, mit Stille drumrum."""
    import av

    frame = av.AudioFrame.from_ndarray(np.ascontiguousarray(mono, dtype=np.int16).reshape(1, -1),
                                       format="s16", layout="mono")
    frame.sample_rate = rate
    # av liefert fltp planar -> (2, frames); auf (frames, 2) drehen und auf [-1,1] normieren.
    resampler = av.AudioResampler(format="fltp", layout="stereo", rate=SAMPLE_RATE)
    parts: list[np.ndarray] = []
    for out in resampler.resample(frame):
        parts.append(out.to_ndarray())
    for out in resampler.resample(None):
        parts.append(out.to_ndarray())
    if not parts:
        raise RuntimeError("Resampler ohne Ausgabe")
    # av liefert flt planar -> (2, frames); auf (frames, 2) drehen und auf [-1,1] normieren.
    speech = np.concatenate(parts, axis=1)             # (2, n)
    if speech.dtype != np.float32:
        speech = speech.astype(np.float32)
    speech = np.clip(speech, -1.0, 1.0).T.copy()       # (n, 2)
    n_pre, n_post = int(lead_in * SAMPLE_RATE), int(tail * SAMPLE_RATE)
    pad = np.zeros((n_pre + n_post, 2), np.float32)
    return np.concatenate([pad[:n_pre], speech, pad[n_post:]], axis=0)


class PiperTts:
    """Lokale Sprachausgabe. ``available`` False wenn keine Stimme -> alles ``None``.

    ``synth`` blockiert (Prozess/Inferenz) und soll im Thread laufen (z. B.
    ``asyncio.to_thread``). Fuer asynchrone Aufrufer gibt es ``synth_async``."""

    def __init__(self, settings: TtsSettings | None = None) -> None:
        self.settings = settings or TtsSettings()
        self.available = bool(self.settings.voice_path) and os.path.exists(self.settings.voice_path)
        self._voice = None
        self._lock = threading.Lock()
        self._cache: OrderedDict[str, np.ndarray] = OrderedDict()
        self._bin: str | None = None
        self._prefer_module = False
        if self.available:
            self._prefer_module = _has_piper_module()
            if not self._prefer_module:
                self._bin = self._find_bin()
            if not self._prefer_module and self._bin is None:
                log.info("Kein Piper (Paket und Binary fehlt) – Stimme aus, DJ bleibt stumm.")
                self.available = False
        elif self.settings.voice_path:
            log.warning("Stimme %s fehlt – TTS aus", self.settings.voice_path)

    def _find_bin(self) -> str | None:
        b = self.settings.piper_bin
        if not b:
            return None
        return shutil.which(b) or (b if os.path.exists(b) else None)

    # ---------------------------------------------------------------- Backend
    def _load_voice(self):
        if self._voice is None:
            from piper import PiperVoice   # nur bei Bedarf
            self._voice = PiperVoice.load(self.settings.voice_path)
            log.info("Piper-Stimme geladen: %s", os.path.basename(self.settings.voice_path))
        return self._voice

    def _synth_module(self, text: str) -> tuple[np.ndarray, int] | None:
        voice = self._load_voice()
        chunks = list(voice.synthesize(text))
        if not chunks:
            return None
        mono = np.concatenate([c.audio_int16_array for c in chunks]).astype(np.int16)
        return mono, int(chunks[0].sample_rate)

    def _synth_binary(self, text: str) -> tuple[np.ndarray, int] | None:
        if not self._bin:
            return None
        model = os.path.abspath(self.settings.voice_path)
        fd, tmp_wav = tempfile.mkstemp(suffix=".wav")
        os.close(fd)
        cmd = [self._bin, "-m", os.path.basename(model).removesuffix(".onnx"),
               "--data-dir", os.path.dirname(model), "-f", tmp_wav]
        try:
            try:
                proc = subprocess.run(cmd, input=text.encode("utf-8"),
                                      stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                      timeout=60)
            except (OSError, subprocess.SubprocessError) as exc:
                log.warning("Piper-Binary %s laeuft nicht (%s) – versuche Paket",
                            self._bin, exc.__class__.__name__)
                self._bin = None
                return None
            if proc.returncode != 0:
                log.warning("Piper-Binary Exit %d: %s", proc.returncode,
                            (proc.stderr or b"").decode("utf-8", "replace")[-200:])
                return None
            audio = _read_wav_mono16(tmp_wav)
            if audio is None:
                log.warning("Piper-Binary schrieb kein lesbares WAV")
            return audio
        finally:
            try:
                os.unlink(tmp_wav)
            except OSError:
                pass

    # ---------------------------------------------------------------- Oeffentlich
    def synth(self, text: str, kind: str = "transition") -> VoiceClip | None:
        """Text -> VoiceClip (48 kHz Stereo float32) oder None. Faengt alle Fehler ab."""
        if not self.available:
            return None
        spoken = spoken_text(text, self.settings.say_as)
        if not spoken:
            return None
        with self._lock:
            cached = self._cache.get(spoken)
            if cached is not None:
                self._cache.move_to_end(spoken)
                return VoiceClip(pcm=cached.copy(), text=text, kind=kind)
        try:
            with self._lock:
                mono = None
                if self._prefer_module:
                    mono = self._try(lambda: self._synth_module(spoken))
                    if mono is None:
                        mono = self._try(self._synth_binary, spoken)
                else:
                    mono = self._try(self._synth_binary, spoken)
                    if mono is None:
                        mono = self._try(lambda: self._synth_module(spoken))
                if mono is None:
                    return None
                pcm = _to_stereo48k_f32(mono[0], mono[1],
                                        self.settings.lead_in, self.settings.tail)
        except Exception:  # noqa: BLE001
            log.warning("TTS fehlgeschlagen, DJ spricht nicht", exc_info=True)
            return None
        self._cache_put(spoken, pcm)
        return VoiceClip(pcm=pcm, text=text, kind=kind)

    def _try(self, fn, *args) -> tuple[np.ndarray, int] | None:
        try:
            return fn(*args)
        except ImportError:
            return None
        except Exception as exc:  # noqa: BLE001 – ein Backend probieren, naechstes ist dran
            log.debug("TTS-Backend %s: %s", getattr(fn, "__name__", "fn"),
                      exc.__class__.__name__)
            return None

    def _cache_put(self, key: str, pcm: np.ndarray) -> None:
        if self.settings.cache_size <= 0:
            return
        with self._lock:
            self._cache[key] = pcm
            self._cache.move_to_end(key)
            while len(self._cache) > self.settings.cache_size:
                self._cache.popitem(last=False)

    def clear_cache(self) -> None:
        with self._lock:
            self._cache.clear()

    async def synth_async(self, text: str, kind: str = "transition") -> VoiceClip | None:
        """``synth`` im Worker-Thread (blockiert nicht den Eventloop)."""
        return await asyncio.to_thread(self.synth, text, kind)


def _has_piper_module() -> bool:
    import importlib.util
    if importlib.util.find_spec("piper") is None:
        return False
    # eSpeak kann bei fehlenden Sprachdaten den gesamten Prozess beenden.
    package = importlib.util.find_spec("piper_tts") or importlib.util.find_spec("piper")
    if package and package.origin:
        folder = os.path.join(os.path.dirname(package.origin), "espeak-ng-data")
        if not all(os.path.isfile(os.path.join(folder, name))
                   for name in ("phontab", "phondata", "phonindex", "intonations")):
            log.warning("Piper-Sprachdaten fehlen, verwende ggf. externes Piper.")
            return False
    return True
