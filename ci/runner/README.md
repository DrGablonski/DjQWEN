# Forgejo-Runner (Host-Modus, Label `xtool`)

Der Runner läuft auf dem Linux-Rechner mit Swift-Toolchain und xtool (macOS-SDK). Es gibt dort
kein Docker/Podman, darum **Host-Modus**: Jobs laufen direkt als Prozess des Runners.

> Sicherheit: Host-Modus heißt, Workflow-Code läuft ungeschützt auf dem Rechner (als root).
> Der Runner ist deshalb nur für dieses Repo registriert, und `.forgejo/workflows/ci.yml` hat
> absichtlich keinen `pull_request`-Trigger (kein Code aus Forks).

## Einrichtung (so ist er eingerichtet)

```bash
# 1. Binary (fest gepinnte Version, Prüfsumme kontrollieren)
mkdir -p /root/ci-runner && cd /root/ci-runner
V=13.2.2
curl -sSfLO https://code.forgejo.org/forgejo/runner/releases/download/v$V/forgejo-runner-$V-linux-amd64
curl -sSfLO https://code.forgejo.org/forgejo/runner/releases/download/v$V/forgejo-runner-$V-linux-amd64.sha256
sha256sum -c forgejo-runner-$V-linux-amd64.sha256
chmod +x forgejo-runner-$V-linux-amd64 && ln -sf forgejo-runner-$V-linux-amd64 forgejo-runner

# 2. Registrierungs-Token fürs Repo (Admin-Rechte nötig) – per API oder
#    Weboberfläche: Repo → Einstellungen → Actions → Runner → „Neuen Runner erstellen“
TOKEN=$(curl -s -u "<nutzer>:<passwort-oder-token>" \
  https://git.home.gho.mom/api/v1/repos/Gabriel/DjQwen/actions/runners/registration-token \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')

# 3. Konfiguration + Registrierung
./forgejo-runner generate-config > config.yml
#    in config.yml:  runner.timeout: 90m,  host.workdir_parent: /root/ci-runner/work
./forgejo-runner register --no-interactive --instance https://git.home.gho.mom \
  --token "$TOKEN" --name "$(hostname)-xtool" --labels "xtool:host" -c config.yml
chmod 600 .runner                       # enthält das Runner-Geheimnis

# 4. Dienst
cp <repo>/ci/runner/forgejo-runner.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now forgejo-runner
journalctl -u forgejo-runner -f
```

Der Job setzt `DJQWEN_CI_CACHE=/root/ci-runner/cache` (venv und Swift-Build-Ordner überleben
den pro Job frischen Checkout) und `DJQWEN_CI_OUT=/root/ci-runner/logs/latest`.
`capacity: 1` in `config.yml` sorgt dafür, dass nie zwei Jobs gleichzeitig laufen.

## Voraussetzungen auf dem Rechner

- `uv` unter `/root/.local/bin` (Python 3.12 holt uv selbst), `git`, `flock`, `taskset`
- Swift-Toolchain `/root/swift-tc/swift-6.4.3-RELEASE-ubuntu24.04` mit installiertem
  macOS-SDK (`swift sdk list` → `arm64-apple-macosx`) und `/root/xtool/fakebin` (`codesign`-Attrappe)
- PortAudio-Bibliothek (`libportaudio2`) für `sounddevice`

## Betrieb

```bash
systemctl status forgejo-runner
systemctl restart forgejo-runner
# Runner entfernen: Repo → Einstellungen → Actions → Runner, dann
systemctl disable --now forgejo-runner && rm /etc/systemd/system/forgejo-runner.service
```
