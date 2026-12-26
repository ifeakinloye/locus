#!/bin/sh
# Fresh Locus data with working macOS Keychain access for interactive sign-in.
set -eu
umask 077
cd "$(dirname "$0")/.."
app="$PWD/build/Locus.app"
if [ ! -x "$app/Contents/MacOS/Locus" ]; then
    echo "Missing release bundle at $app" >&2
    exit 1
fi
# Changing HOME hides the login keychain from provider subprocesses.
if ! /usr/bin/security default-keychain -d user >/dev/null 2>&1; then
    echo "No default keychain available. Run from your normal macOS login environment." >&2
    exit 1
fi
session=$(mktemp -d /tmp/locus-clean-session-XXXXXXXX)
mkdir "$session/claude" "$session/codex"
real_models="$HOME/Library/Application Support/Locus/models"
mkdir -p "$real_models"
ln -s "$real_models" "$session/models"
echo "Fresh Locus session at $session (sharing models at $real_models)"
/usr/bin/env -i \
    "HOME=$HOME" \
    "USER=${USER:-$(id -un)}" \
    "LOGNAME=${LOGNAME:-$(id -un)}" \
    "TMPDIR=${TMPDIR:-/tmp}" \
    "PATH=$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
    /usr/bin/open -n "$app" \
    --env "HOME=$HOME" \
    --env "PATH=$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
    --env "CLAUDE_CONFIG_DIR=$session/claude" \
    --env "CODEX_HOME=$session/codex" \
    --args --db "$session/locus.db" --onboarding
