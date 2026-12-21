#!/usr/bin/env bash
# scripts/version.sh
# Calcola la versione del core dal commit corrente, in formato:
#
#   {N_COMMITS}.{SHA}
#
# Dove:
#   N_COMMITS = commit raggiungibili da HEAD
#   SHA       = hash di HEAD, 7 caratteri
#
# Lo stesso commit produce la stessa versione su ogni macchina, se il clone
# contiene la storia completa (in CI: fetch-depth 0).
#
# Esporta le variabili:
#   DROPLINK_VERSION, DROPLINK_BRANCH_NAME, DROPLINK_COMMIT_SHA
#
# Uso:
#   source scripts/version.sh
#   echo "$DROPLINK_VERSION"

if ! git rev-parse --show-toplevel >/dev/null 2>&1; then
    echo "⚠️  version.sh: non siamo in un repo git, uso placeholder" >&2
    export DROPLINK_VERSION="0.0.0"
    export DROPLINK_BRANCH_NAME="unknown"
    export DROPLINK_COMMIT_SHA="unknown"
    return 0 2>/dev/null || exit 0
fi

DROPLINK_BRANCH_NAME=$(git rev-parse --abbrev-ref HEAD)
DROPLINK_COMMIT_SHA=$(git rev-parse --short=7 HEAD)
DROPLINK_VERSION="$(git rev-list --count HEAD).$DROPLINK_COMMIT_SHA"
export DROPLINK_BRANCH_NAME DROPLINK_COMMIT_SHA DROPLINK_VERSION

# Scrive `core/src/build_version.rs` con costanti const esposte come `pub`.
# Il file viene rigenerato solo se il contenuto cambia, così cargo non
# ricompila inutilmente il core quando la versione non e' variata.
#
# Uso:
#   droplink_write_rust_version_file
droplink_write_rust_version_file() {
    local repo_root
    repo_root="$(git rev-parse --show-toplevel 2>/dev/null)"
    if [[ -z "$repo_root" ]]; then
        echo "⚠️  droplink_write_rust_version_file: non in un repo git, skip" >&2
        return 0
    fi

    local out="$repo_root/core/src/build_version.rs"
    local new_content
    new_content="// AUTO-GENERATO da scripts/version.sh — NON modificare a mano.
// Versione del core calcolata da git al momento del build.
// Formato: {n_commits}.{sha}

pub const BUILD_VERSION: &str = \"${DROPLINK_VERSION}\";
pub const BUILD_BRANCH_NAME: &str = \"${DROPLINK_BRANCH_NAME}\";
pub const BUILD_COMMIT_SHA: &str = \"${DROPLINK_COMMIT_SHA}\";
"

    # Scrivi solo se diverso dal contenuto corrente (evita cargo rebuild).
    if [[ -f "$out" ]] && [[ "$(cat "$out")" == "$new_content" ]]; then
        return 0
    fi
    printf '%s' "$new_content" > "$out"
    echo "▶  Aggiornato $out (${DROPLINK_VERSION})"
}
