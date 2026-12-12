# -*- mode: python ; coding: utf-8 -*-
"""PyInstaller-Spec: der DjQwen-Kern als eigenstaendiges Onedir-Bundle (`djqwen-core`).

Gebaut von macapp/package/build-core.sh (dort auch ffmpeg, Stimme und Lizenzen
ergaenzt); die Mac-App bettet das Ergebnis unter Contents/Resources/core ein.
Onedir (nicht --onefile): schneller Start, keine Entpack-Dateien in $TMPDIR,
und die Abhaengigkeiten bleiben als echte Dateien fuer die Signatur erhalten.

Alle optionalen Pakete (piper, curl_cffi, …) werden nur eingesammelt, wenn sie
im Build-Venv installiert sind – der Kern bleibt ohne sie funktionsfaehig
(Regel aus AGENTS.md: fehlende Teile darf der Rest nicht stoppen).
"""

import importlib
import os

from PyInstaller.utils.hooks import (
    collect_data_files,
    copy_metadata,
    collect_dynamic_libs,
    collect_submodules,
)

HERE = os.path.abspath(SPECPATH)                      # …/macapp/package
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))  # Checkout-Wurzel (djqwen/ liegt hier)


def _importable(module_name: str) -> bool:
    try:
        importlib.import_module(module_name)
        return True
    except ImportError:
        return False


def _vendored_libs(module_name: str) -> list[tuple[str, str]]:
    """Bibliotheken aus dem `<name>.libs`-Nebenordner (auditwheel/delocate-Wheels).

    Die Extensions (z. B. av/_core.abi3.so) verweisen per RPATH auf diese .so/.dylib;
    PyInstaller findet sie beim statischen Analysieren nicht immer selbst.
    """
    if not _importable(module_name):
        return []
    mod = importlib.import_module(module_name)
    parent = os.path.dirname(os.path.dirname(os.path.abspath(mod.__file__)))
    libs_dir = os.path.join(parent, module_name + ".libs")
    out: list[tuple[str, str]] = []
    if os.path.isdir(libs_dir):
        for fn in sorted(os.listdir(libs_dir)):
            if ".dylib" in fn or ".so" in fn or fn.endswith(".dll"):
                out.append((os.path.join(libs_dir, fn), "."))
    return out


hiddenimports: list[str] = [
    # Gesamtes Paket einsammeln: der Kern importiert Teile lazy (in Funktionen),
    # und neue Module sollen den Spec nicht jedes Mal aendern lassen.
    *collect_submodules("djqwen"),
    "djqwen",
    "djqwen.__main__",
]

binaries: list[tuple[str, str]] = []
datas: list[tuple[str, str]] = copy_metadata("djqwen")

# --- PyAV: die FFmpeg-Bibliotheken selbst (Dekodierung/Mixing laufen darueber,
# --- ohne System-ffmpeg). Extension-Module sammelt PyInstaller bereits; die
# --- vendored .so/.dylib-Abhaengigkeiten kommen hier sicher dazu.
if _importable("av"):
    binaries += _vendored_libs("av")
    binaries += collect_dynamic_libs("av")
    datas += collect_data_files("av")

# --- Sonstige Wheels mit Bibliotheken neben dem Paket (BLAS fuer numpy etc.).
for pkg in ("numpy", "pillow", "Cryptodome", "onnxruntime", "curl_cffi"):
    binaries += _vendored_libs(pkg)

# --- Piper-Stimme (Extra `voice`): Paket, Phonem-Daten und onnxruntime.
if _importable("piper"):
    hiddenimports += collect_submodules("piper")
    datas += collect_data_files("piper")
# Ab Piper 1.9 ist piper nur noch ein Alias. Ohne diese Tabellen beendet
# die native Sprachbibliothek den gesamten Prozess bei der ersten Ansage.
if _importable("piper_tts"):
    datas += collect_data_files("piper_tts", includes=["espeak-ng-data/**", "rules/**"])
if _importable("onnxruntime"):
    binaries += collect_dynamic_libs("onnxruntime")
    datas += collect_data_files("onnxruntime")

# --- yt-dlp: sein eigenes Hook-Paket (yt_dlp/__pyinstaller) uebernimmt
# --- Extractor/Postprocessor-Details; hier nur absichern, falls die
# --- Auto-Erkennung es nicht zieht.
if _importable("yt_dlp"):
    hiddenimports += collect_submodules("yt_dlp.postprocessor")
    hiddenimports += ["yt_dlp_ejs"]
    datas += collect_data_files("yt_dlp_ejs")

# --- certifi-Wurzelzertifikate (TLS gegen Jellyfin/LLM/YouTube).
if _importable("certifi"):
    datas += collect_data_files("certifi")

# --- Eigene Paketdaten (baer_assets) – klein und zugehoerig zum Paket.
datas += collect_data_files("djqwen")

a = Analysis(
    [os.path.join(HERE, "core_entry.py")],
    pathex=[ROOT],                 # djqwen/ aus dem Checkout (Editable-Install)
    binaries=binaries,
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=[
        "tkinter",
        "pytest",
        "_pytest",
        "setuptools",
        "pip",
        "matplotlib",
        "playwright",
        "IPython",
    ],
    win_no_prefer_redirects=False,
    win_private_assemblies=False,
    cipher=None,
)

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="djqwen-core",
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=True,                  # Kern loggt auf stderr; die App leitet um
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    strip=False,
    upx=False,
    name="djqwen-core",
)