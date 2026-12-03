"""Gemeinsame Datentypen und Schnittstellen (Vertrag zwischen allen Paketen).

Diese Datei ist der VERTRAG des Rewrites. Arbeitspakete duerfen sie nur
erweitern (neue optionale Felder, neue Typen), nie bestehende Felder umbenennen
oder Semantik aendern – andere Pakete werden parallel dagegen gebaut.
Siehe docs/REWRITE.md.
"""

from __future__ import annotations

import enum
import time
import uuid
from dataclasses import asdict, dataclass, field
from typing import Any, Callable, Protocol, runtime_checkable

import numpy as np

# --------------------------------------------------------------------------- Audio
SAMPLE_RATE = 48_000          # Hz, ueberall im Kern
CHANNELS = 2                  # Stereo
BLOCK_FRAMES = 960            # 20 ms pro Block
# PCM im Kern: np.float32, Form (frames, 2), Wertebereich nominal [-1, 1].
PCM = np.ndarray


# --------------------------------------------------------------------------- Titel
class SourceKind(str, enum.Enum):
    JELLYFIN = "jellyfin"
    YOUTUBE = "youtube"
    FILE = "file"             # lokale Datei (Drag&Drop, Tests)


@dataclass(frozen=True, slots=True)
class TrackRef:
    """Eindeutiger Verweis auf einen Titel. String-Form: ``"<source>:<id>"``."""
    source: SourceKind
    id: str

    def __str__(self) -> str:
        return f"{self.source.value}:{self.id}"

    @classmethod
    def parse(cls, text: str) -> "TrackRef":
        src, sep, ident = text.partition(":")
        if not sep or not ident:
            raise ValueError(f"Ungueltige TrackRef: {text!r}")
        return cls(SourceKind(src), ident)


@dataclass(slots=True)
class Track:
    """Metadaten eines Titels – quellenunabhaengig."""
    ref: TrackRef
    title: str
    artist: str = ""
    album: str = ""
    duration: float = 0.0               # Sekunden, 0 = unbekannt
    artwork_url: str = ""               # http(s)-URL oder leer
    year: int | None = None
    genres: tuple[str, ...] = ()
    # Lautheit in LUFS (integriert), falls bekannt (Jellyfin-Tags/Analyse);
    # die Engine normalisiert damit auf EngineSettings.target_lufs.
    loudness_lufs: float | None = None
    extra: dict[str, Any] = field(default_factory=dict)  # quellenspezifisch (z.B. Jellyfin AlbumId)

    def to_json(self) -> dict:
        d = asdict(self)
        d["ref"] = str(self.ref)
        d["source"] = self.ref.source.value
        d["genres"] = list(self.genres)
        return d

    @classmethod
    def from_json(cls, d: dict) -> "Track":
        """Gegenspieler zu ``to_json`` – Roundtrip für Speicher (z.B. SQLite)."""
        ref = d.get("ref")
        if isinstance(ref, TrackRef):
            pass
        elif isinstance(ref, str):
            ref = TrackRef.parse(ref)
        elif isinstance(ref, dict):
            ref = TrackRef(SourceKind(str(ref.get("source", ""))), str(ref.get("id", "")))
        else:
            raise ValueError("Track ohne ref")
        year = d.get("year")
        loud = d.get("loudness_lufs")
        return cls(
            ref=ref,
            title=str(d.get("title") or ""),
            artist=str(d.get("artist") or ""),
            album=str(d.get("album") or ""),
            duration=float(d.get("duration") or 0.0),
            artwork_url=str(d.get("artwork_url") or ""),
            year=int(year) if year is not None else None,
            genres=tuple(str(g) for g in (d.get("genres") or ())),
            loudness_lufs=float(loud) if loud is not None else None,
            extra=dict(d.get("extra") or {}),
        )


@dataclass(slots=True)
class Playable:
    """Abspielbares Medium fuer die Engine: lokaler Pfad ODER http(s)-URL,
    die PyAV direkt oeffnen kann (z.B. Jellyfin-Direct-Stream)."""
    track: Track
    location: str
    is_local: bool
    # Erkannte Stille am Anfang/Ende (Sekunden) – optional, die Engine misst sonst selbst.
    lead_silence: float | None = None
    tail_silence: float | None = None
    # HTTP-Koepfe fuer ``location`` (z.B. Jellyfin-Auth) – Schluessel nie in die URL legen,
    # sie landet sonst in Fehlermeldungen/Logs.
    headers: dict[str, str] | None = None


# --------------------------------------------------------------------------- Queue
@dataclass(slots=True)
class QueueItem:
    track: Track
    id: str = field(default_factory=lambda: uuid.uuid4().hex[:12])
    origin: str = "user"                # "user" | "dj" (Autoplay/DJ-Modus) | "playlist:<name>"
    added_at: float = field(default_factory=time.time)

    def to_json(self) -> dict:
        return {"id": self.id, "origin": self.origin, "added_at": self.added_at,
                "track": self.track.to_json()}


class PlayState(str, enum.Enum):
    STOPPED = "stopped"
    LOADING = "loading"                 # Titel wird beschafft/geoeffnet
    PLAYING = "playing"
    PAUSED = "paused"


class RepeatMode(str, enum.Enum):
    OFF = "off"
    ONE = "one"
    ALL = "all"


# --------------------------------------------------------------------------- Ereignisse
@dataclass(slots=True)
class Event:
    """Ereignis vom Kern an UI/API. ``type`` ist einer der EVENT_TYPES."""
    type: str
    data: dict[str, Any] = field(default_factory=dict)
    ts: float = field(default_factory=time.time)

    def to_json(self) -> dict:
        return {"type": self.type, "data": self.data, "ts": self.ts}


# Vollstaendige Liste – Datenformate stehen in docs/REWRITE.md §5.
EVENT_TYPES = frozenset({
    "state",            # Vollzustand (bei Verbindung + bei jeder Zustandsaenderung)
    "position",         # {position, duration} – 1 Hz, UI interpoliert
    "track",            # {track, queue_item_id} – neuer Titel laeuft
    "queue",            # {items, history_len}
    "beat",             # {bpm, phase, energy, drop} – ~8 Hz waehrend Wiedergabe
    "dj",               # {speaking: bool, text, kind}  – Moderation beginnt/endet
    "dj_message",       # {role, text} – Antwort im „Frag DjQwen“-Chat
    "download",         # {ref, progress 0..1, state: "running"|"done"|"error", error?}
    "health",           # {audio, jellyfin, llm, tts}
    "error",            # {message, where}
})

EventSink = Callable[[Event], None]   # MUSS thread-sicher sein (Engine ruft aus Audio-Threads)


# --------------------------------------------------------------------------- Schnittstellen
@runtime_checkable
class Source(Protocol):
    """Eine Musikquelle (sources/). Alle Methoden duerfen MediaError werfen."""
    kind: SourceKind

    async def available(self) -> bool: ...
    async def search(self, query: str, limit: int = 20) -> list[Track]: ...
    async def get(self, ref: TrackRef) -> Track | None: ...
    async def materialize(self, track: Track,
                          progress: Callable[[float], None] | None = None) -> Playable: ...
    async def similar(self, track: Track, limit: int = 20) -> list[Track]: ...


class Materializer(Protocol):
    """Wird vom PlayerController genutzt: Track -> Playable (Cache/Download/Stream)."""
    async def __call__(self, track: Track) -> Playable: ...


@dataclass(slots=True)
class VoiceClip:
    """Gesprochene Ansage als PCM (SAMPLE_RATE, Stereo float32)."""
    pcm: PCM
    text: str
    kind: str = "transition"           # "transition" | "intro" | "shout" | "outro" | "chat"


class Narrator(Protocol):
    """DJ-Stimme (dj/). Der PlayerController fragt rechtzeitig VOR einem Uebergang an,
    damit TTS fertig ist, wenn die Ueberblendung beginnt. None = nichts sagen."""
    async def transition(self, prev: Track | None, nxt: Track,
                         context: dict[str, Any]) -> VoiceClip | None: ...
    async def shout(self, current: Track, context: dict[str, Any]) -> VoiceClip | None: ...


class NextTrackProvider(Protocol):
    """DJ-Modus/Autoplay (dj/): liefert Nachschub, wenn die Queue leer laeuft."""
    async def next_tracks(self, history: list[Track], current: Track | None,
                          n: int = 3) -> list[Track]: ...


PcmTap = Callable[[PCM, float], None]   # (Musik-Block ohne Stimme, Song-Position s) – Analyse


class MediaError(RuntimeError):
    """Quelle/Download/Dekodierung fehlgeschlagen – nutzerlesbare Meldung."""
