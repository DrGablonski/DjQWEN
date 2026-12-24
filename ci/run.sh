#!/usr/bin/env bash
# DjQwen-CI: ein Einstiegspunkt fuer lokal und Runner.
#
#   ci/run.sh                      alle Stufen
#   ci/run.sh py-unit py-e2e       nur diese Stufen (Reihenfolge wie angegeben)
#   ci/run.sh --release            zusaetzlich mac-build im Release-Modus
#   ci/run.sh --fail-fast          nach der ersten roten Stufe abbrechen
#
# Stufen:
#   setup       eigenes .venv im Checkout (uv) + `pip install -e .[dev]`
#   py-lint     ruff (Regeln in pyproject.toml: Env nur in config.py, keine stillen Fehler …)
#   py-unit     pytest tests/  (offline; parallel ueber pytest-xdist)
#   py-e2e      echter `djqwen serve --insecure --no-audio` + HTTP/WS-Ablaeufe (ci/e2e)
#   mac-build   Mac-App gegen das macOS-SDK kompilieren (xtool, nur Compile-Check)
#   swift-e2e   echte App-Kernklassen (APIClient/Models/EventStream) unter Linux bauen und
#               gegen einen laufenden Kern fahren (ci/swift-e2e)
#   pack        gebuendelten Kern bauen (macapp/package/build-core.sh, PyInstaller-Onedir),
#               dann Offline-Pruefung mit Token, lokaler Suche und Testton.
#               Auf macOS laueft dieselbe Stufe nativ (kein xtool/taskset noetig).
#   rust-lint   Rust-App (crates/): rustfmt --check + clippy ohne Warnungen
#   rust-test   Rust-App: cargo test ueber alle Pakete
#               (beide nur auf Wunsch, nicht im Standardlauf; CARGO_TARGET_DIR wird beachtet)
#
# Umgebung (alles optional):
#   DJQWEN_CI_JOBS         Swift-Parallelitaet (Standard 8; taskset auf so viele Kerne,
#                          falls vorhanden – macOS hat kein taskset)
#   DJQWEN_CI_PYTEST_JOBS  pytest-xdist-Workerzahl fuer py-unit (Standard 4; 0 = seriell)
#   DJQWEN_CI_SWIFT_BIN    Swift-Toolchain   (Standard /root/swift-tc/swift-6.4.3-RELEASE-ubuntu24.04/usr/bin)
#   DJQWEN_CI_XTOOL_BIN    xtool-Fakebin     (Standard /root/xtool/fakebin, liefert `codesign`)
#   DJQWEN_CI_SWIFT_LOCK   Sperrdatei, damit nie zwei Swift-Builds gleichzeitig laufen
#   DJQWEN_CI_OUT          Log-Ordner        (Standard ci/.out)
#   DJQWEN_CI_NO_RETRY=1   py-unit: fehlgeschlagene Tests nicht einmal wiederholen
#   DJQWEN_CI_CACHE        Ordner fuer venv und Swift-Build-Verzeichnisse ausserhalb des
#                          Checkouts (Runner: Checkout ist pro Job frisch, Builds sollen bleiben)
#
# Exit-Code 0 nur, wenn alle gewaehlten Stufen gruen sind.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 1

JOBS="${DJQWEN_CI_JOBS:-8}"
SWIFT_BIN="${DJQWEN_CI_SWIFT_BIN:-/root/swift-tc/swift-6.4.3-RELEASE-ubuntu24.04/usr/bin}"
XTOOL_BIN="${DJQWEN_CI_XTOOL_BIN:-/root/xtool/fakebin}"
SWIFT_LOCK="${DJQWEN_CI_SWIFT_LOCK:-/tmp/djqwen-ci-swift.lock}"
OUT="${DJQWEN_CI_OUT:-$ROOT/ci/.out}"
CACHE="${DJQWEN_CI_CACHE:-}"
if [ -n "$CACHE" ]; then
    mkdir -p "$CACHE"
    VENV="$CACHE/venv"
    MAC_SCRATCH=(--scratch-path "$CACHE/macapp-build")
    E2E_SCRATCH=(--scratch-path "$CACHE/swift-e2e-build")
else
    VENV="$ROOT/.venv"
    MAC_SCRATCH=()
    E2E_SCRATCH=()
fi
PY="$VENV/bin/python"

RELEASE=0
FAIL_FAST=0
STAGES=()
for arg in "$@"; do
    case "$arg" in
        --release) RELEASE=1 ;;
        --fail-fast) FAIL_FAST=1 ;;
        -h|--help) sed -n '2,37p' "$0"; exit 0 ;;
        setup|py-lint|py-unit|py-e2e|mac-build|swift-e2e|pack|rust-lint|rust-test) STAGES+=("$arg") ;;
        *) echo "Unbekannte Stufe/Option: $arg" >&2; exit 2 ;;
    esac
done
[ ${#STAGES[@]} -eq 0 ] && STAGES=(setup py-lint py-unit py-e2e mac-build swift-e2e)
# Python-Stufen brauchen das venv: setup immer vorne anstellen, wenn es fehlt
if [[ " ${STAGES[*]} " =~ \ (py-lint|py-unit|py-e2e|swift-e2e)\  ]] && [[ ! " ${STAGES[*]} " =~ " setup " ]]; then
    STAGES=(setup "${STAGES[@]}")
fi

mkdir -p "$OUT"
if [ -t 1 ]; then B=$'\e[1m'; G=$'\e[32m'; R=$'\e[31m'; N=$'\e[0m'; else B=; G=; R=; N=; fi
log() { printf '%s[ci %s]%s %s\n' "$B" "$(date +%H:%M:%S)" "$N" "$*"; }

# ------------------------------------------------------------------ Swift-Hilfen
swift_env() {
    if [ "$(uname -s)" = Darwin ]; then
        SWIFT_BIN="${DJQWEN_CI_SWIFT_BIN:-$(dirname "$(xcrun --find swift)")}"
        export PATH="$SWIFT_BIN:$PATH"
        [ -x "$SWIFT_BIN/swift" ] || { log "Swift fehlt – Xcode installieren."; return 1; }
        return 0
    fi
    export PATH="$XTOOL_BIN:$SWIFT_BIN:$PATH"
    unset SDKROOT
    [ -x "$SWIFT_BIN/swift" ] || { log "Swift-Toolchain fehlt: $SWIFT_BIN"; return 1; }
}

# Nie zwei Swift-Builds gleichzeitig (RAM!): eigene Sperre + auf fremde Builds warten.
# macOS hat weder flock(1) noch taskset(1) – dort laeuft der Build direkt; die
# Parallelitaet regelt `swift build -j` selbst (im mac-build/stage_pack uebergeben).
swift_locked() {
    local locked=0 rc=0
    if command -v flock >/dev/null 2>&1; then
        exec 9>"$SWIFT_LOCK"
        if ! flock -n 9; then
            log "warte auf Swift-Sperre $SWIFT_LOCK …"
            flock 9 || return 1
        fi
        local waited=0
        while pgrep -x swift-build >/dev/null 2>&1; do
            [ $waited -eq 0 ] && log "fremder swift-build laeuft – warte (max. 60 min) …"
            sleep 10; waited=$((waited + 10))
            if [ $waited -ge 3600 ]; then log "fremder swift-build laeuft immer noch – Abbruch"; return 1; fi
        done
        locked=1
    fi
    if command -v taskset >/dev/null 2>&1; then
        taskset -c "0-$((JOBS - 1))" "$@" || rc=$?
    else
        "$@" || rc=$?
    fi
    if [ $locked -eq 1 ]; then flock -u 9; fi
    return $rc
}

# ------------------------------------------------------------------ Stufen
stage_setup() {
    command -v uv >/dev/null || { log "uv fehlt (https://docs.astral.sh/uv/)"; return 1; }
    # Eigenes venv im Checkout: nie das einer anderen Arbeitskopie (editable!) mitbenutzen.
    if [ ! -x "$PY" ]; then
        uv venv -q --python 3.12 "$VENV" || return 1
    fi
    uv pip install -q -p "$PY" -e ".[dev]" || return 1
    "$PY" - <<'EOF'
import djqwen, os, sys
root = os.path.realpath(os.getcwd())
path = os.path.realpath(djqwen.__file__)
print(f"djqwen aus {path}")
sys.exit(0 if path.startswith(root + os.sep) else "djqwen kommt nicht aus diesem Checkout!")
EOF
}

stage_py_lint() {
    "$VENV/bin/ruff" check djqwen tests ci
}

stage_py_unit() {
    local cache="$OUT/.pytest-cache"
    rm -rf "$cache" "$OUT/py-unit.flaky"
    # pytest-xdist (zusaetzliches Dev-Extra): die Suite wartet groesstenteils in (beschleunigter)
    # Echtzeit; parallel ueberlappen sich diese Wartezeiten statt sich zu reihen. Standard 4
    # Worker (DJQWEN_CI_PYTEST_JOBS; 0 schaltet ab): deutlich mehr Worker lassen die Takt-Tests
    # in tests/audio flakern, ohne spuerbar schneller zu sein. Die Wiederholung unten bleibt
    # seriell und faengt vereinzelte Takt-Verfehlungen wie bisher ab.
    "$PY" -m pytest tests -q -n "${DJQWEN_CI_PYTEST_JOBS:-4}" -o cache_dir="$cache" -rf && return 0
    [ "${DJQWEN_CI_NO_RETRY:-0}" = 1 ] && return 1
    # Einige Engine-Tests mischen getaktet in (beschleunigter) Echtzeit und koennen auf extrem
    # ueberlastetem Rechner einen Takt verpassen (tests/audio/test_engine.py).
    # Einmal NUR die fehlgeschlagenen Tests wiederholen; gruen danach = "flaky" in der
    # Zusammenfassung. Rot bleibt rot. DJQWEN_CI_NO_RETRY=1 schaltet das ab.
    log "Wiederhole nur die fehlgeschlagenen Tests einmal (--last-failed) …"
    "$PY" -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))))' \
        "$cache/v/cache/lastfailed" > "$OUT/py-unit.flaky" 2>/dev/null
    if "$PY" -m pytest tests -q -o cache_dir="$cache" --last-failed --last-failed-no-failures none; then
        log "WARNUNG: erst in der Wiederholung gruen (flaky):"
        sed 's/^/    /' "$OUT/py-unit.flaky"
        return 0
    fi
    rm -f "$OUT/py-unit.flaky"
    return 1
}

stage_py_e2e() {
    "$PY" ci/e2e/stack.py --workdir "$OUT/py-e2e-work" -- \
        "$PY" -m pytest ci/e2e -q -p no:cacheprovider
}

stage_mac_build() {
    swift_env || return 1
    local cfg
    local configs=(debug)
    [ $RELEASE -eq 1 ] && configs+=(release)
    for cfg in "${configs[@]}"; do
        if [ "$(uname -s)" = Darwin ]; then
            (cd macapp && swift build ${MAC_SCRATCH[@]+"${MAC_SCRATCH[@]}"} -c "$cfg" -j "$JOBS") || return 1
            continue
        fi
        log "macapp: swift build -c $cfg --swift-sdk arm64-apple-macosx -j $JOBS"
        (cd macapp && swift_locked swift build "${MAC_SCRATCH[@]}" -c "$cfg" --build-system native \
            --swift-sdk arm64-apple-macosx -j "$JOBS") || return 1
    done
}

stage_swift_e2e() {
    swift_env || return 1
    log "ci/swift-e2e: swift build (nativ) -j $JOBS"
    (cd ci/swift-e2e && swift_locked swift build ${E2E_SCRATCH[@]+"${E2E_SCRATCH[@]}"} -j "$JOBS") || return 1
    local bin
    bin="$(cd ci/swift-e2e && swift build ${E2E_SCRATCH[@]+"${E2E_SCRATCH[@]}"} --show-bin-path)/DjQwenE2E"
    [ -x "$bin" ] || { log "Binary fehlt: $bin"; return 1; }
    "$PY" ci/e2e/stack.py --workdir "$OUT/swift-e2e-work" -- "$bin"
}

stage_rust_lint() {
    command -v cargo >/dev/null || { log "cargo fehlt (https://rustup.rs)"; return 1; }
    cargo fmt --all --check || return 1
    cargo clippy --locked --workspace --all-targets -- -D warnings
}

stage_rust_test() {
    command -v cargo >/dev/null || { log "cargo fehlt (https://rustup.rs)"; return 1; }
    cargo test --locked --workspace
}

stage_pack() {
    local core="${DJQWEN_CORE_OUT:-$ROOT/macapp/build/core}/djqwen-core"
    bash macapp/package/build-core.sh || return 1
    [ -s "$core/Lizenzen.txt" ] || return 1
    local py="${DJQWEN_CORE_VENV:-$ROOT/macapp/build/pack-venv}"
    if [ -d "$py" ]; then py="$py/bin/python"; fi
    "$py" ci/package_smoke.py "$core/djqwen-core" "$(sed -n 's/^version = "\([^"]*\)"/\1/p' pyproject.toml)"
}

# ------------------------------------------------------------------ Ablauf
declare -a RESULTS=()
FAILED=0
T_ALL=$(date +%s)
for st in "${STAGES[@]}"; do
    fn="stage_${st//-/_}"
    log "${B}==== $st ====${N}"
    t0=$(date +%s)
    "$fn" 2>&1 | tee "$OUT/$st.log"
    rc=${PIPESTATUS[0]}
    dt=$(( $(date +%s) - t0 ))
    if [ "$rc" -eq 0 ] && [ -s "$OUT/$st.flaky" ]; then
        RESULTS+=("$(printf '  %-10s %sOK%s    %4ds  (flaky, erst in der Wiederholung gruen: %s)' \
            "$st" "$G" "$N" "$dt" "$(paste -sd' ' "$OUT/$st.flaky")")")
    elif [ "$rc" -eq 0 ]; then
        RESULTS+=("$(printf '  %-10s %sOK%s    %4ds' "$st" "$G" "$N" "$dt")")
    else
        RESULTS+=("$(printf '  %-10s %sFEHLER%s %4ds  (Code %d, Log: %s)' "$st" "$R" "$N" "$dt" "$rc" "$OUT/$st.log")")
        FAILED=1
        log "${R}$st fehlgeschlagen (Code $rc)${N}"
        if [ $FAIL_FAST -eq 1 ] || [ "$st" = setup ]; then break; fi
    fi
done

echo
log "Zusammenfassung ($(( $(date +%s) - T_ALL ))s gesamt):"
printf '%s\n' "${RESULTS[@]}"
if [ $FAILED -ne 0 ]; then
    log "${R}CI ROT${N}"
    exit 1
fi
log "${G}CI GRUEN${N}"
