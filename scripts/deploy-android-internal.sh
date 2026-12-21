#!/usr/bin/env bash
# ──────────────────────────────────────────────────────────────────────────
# DropLink Android — deploy automatico su Play Store Internal Testing.
#
# Cosa fa:
#   1. Carica le env var dal file ~/.config/droplink-deploy/deploy.env (se esiste)
#   2. Verifica presenza di tutti i secret richiesti
#   3. Compila il core Rust per Android (release) e lo copia in jniLibs
#   4. Lancia `:app:publishReleaseBundle` — gradle-play-publisher:
#      • legge l'ultimo versionCode da Play Console e fa +1 (autoincrement)
#      • firma l'AAB con la upload key
#      • upload su track `internal` come bozza (DRAFT)
#   5. Stampa link Play Console per promuovere la bozza a release effettiva
#
# Env vars richieste (tutte definite in deploy.env oppure esportate a parte):
#   DROPLINK_PLAY_SA_JSON      — path al JSON Service Account Play Store
#   DROPLINK_KEYSTORE_PATH     — path al keystore upload (.jks)
#   DROPLINK_KEYSTORE_PASSWORD — password keystore
#   DROPLINK_KEY_ALIAS         — alias chiave nel keystore
#   DROPLINK_KEY_PASSWORD      — password della chiave
#
# Uso:
#   ./scripts/deploy-android-internal.sh
#   ./scripts/deploy-android-internal.sh --skip-rust   # se il core è già compilato
# ──────────────────────────────────────────────────────────────────────────
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="${REPO_ROOT}/android"
ENV_FILE="${HOME}/.config/droplink-deploy/deploy.env"

# Pinna JDK 17, il minimo di AGP 9 e la stessa versione usata in CI.
if jdk17="$(/usr/libexec/java_home -v 17 2>/dev/null)"; then
    export JAVA_HOME="${jdk17}"
    export PATH="${JAVA_HOME}/bin:${PATH}"
fi

red()    { printf '\033[31m%s\033[0m\n' "$*"; }
green()  { printf '\033[32m%s\033[0m\n' "$*"; }
yellow() { printf '\033[33m%s\033[0m\n' "$*"; }
bold()   { printf '\033[1m%s\033[0m\n' "$*"; }

bold "▶ DropLink Android — deploy Internal Testing"

# ── 1. Carica env file se presente ────────────────────────────────────────
if [[ -f "${ENV_FILE}" ]]; then
    # shellcheck disable=SC1090
    source "${ENV_FILE}"
    green "✓ Caricato ${ENV_FILE}"
else
    yellow "⚠ ${ENV_FILE} non trovato — uso solo env vars già esportate"
fi

# ── 2. Verifica secret ────────────────────────────────────────────────────
required=(
    DROPLINK_PLAY_SA_JSON
    DROPLINK_KEYSTORE_PATH
    DROPLINK_KEYSTORE_PASSWORD
    DROPLINK_KEY_ALIAS
    DROPLINK_KEY_PASSWORD
)
missing=()
for v in "${required[@]}"; do
    if [[ -z "${!v:-}" ]]; then missing+=("$v"); fi
done
if (( ${#missing[@]} > 0 )); then
    red "✗ Env vars mancanti:"
    printf '  - %s\n' "${missing[@]}"
    red "Crea ${ENV_FILE} oppure esportale prima di rilanciare."
    exit 1
fi

for f in "${DROPLINK_PLAY_SA_JSON}" "${DROPLINK_KEYSTORE_PATH}"; do
    if [[ ! -f "$f" ]]; then
        red "✗ File non trovato: $f"
        exit 1
    fi
done
green "✓ Tutti i secret presenti"

# ── 3. Build core Rust per Android ────────────────────────────────────────
SKIP_RUST=0
for arg in "$@"; do
    [[ "$arg" == "--skip-rust" ]] && SKIP_RUST=1
done

if (( SKIP_RUST == 0 )); then
    bold "▶ Compilo core Rust (release) per Android…"
    "${REPO_ROOT}/scripts/build-android.sh"
    green "✓ Core Rust compilato"
else
    yellow "⚠ Skip build Rust (--skip-rust)"
fi

# ── 4. Gradle bundle + publish ───────────────────────────────────────────
bold "▶ Gradle: bundle release + upload Play Store…"
cd "${ANDROID_DIR}"
export DROPLINK_PLAY_DEPLOY=1
# --no-configuration-cache: come nel job CI; la pubblicazione non è mai stata
# provata con la configuration cache.
./gradlew :app:publishReleaseBundle --no-configuration-cache --stacktrace

green "✓ Upload completato"
bold "  Apri Play Console → DropLink → Test → Test interni per promuovere la bozza"
bold "  https://play.google.com/console/u/0/developers"
