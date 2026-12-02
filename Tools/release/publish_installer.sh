#!/usr/bin/env bash
# Publish the host installer to the address it advertises.
#
# `https://dunebot.app/install` is a copy of `setup/install-container.sh` served by a small nginx on
# cloudhome (tailnet nginx on :8899, TLS and the one path by Caddy on cloudhome itself). The copy is a
# *copy*: nothing pulls it, so it goes stale the moment the script changes — which is what this fixes.
#
# Run it at the end of every release, and after any edit to the installer:
#
#   Tools/release/publish_installer.sh
#
# It refuses to lie: after uploading, it fetches the public URL and compares it byte for byte with the
# file in the tree, and exits non-zero when they differ.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SOURCE="$ROOT/setup/install-container.sh"
REMOTE_HOST="${DUNE_INSTALL_HOST:-root@cloudhome}"
REMOTE_DIR="${DUNE_INSTALL_DIR:-/opt/stacks/dunebot-install}"
URL="${DUNE_INSTALL_URL:-https://dunebot.app/install}"

[ -f "$SOURCE" ] || { echo "error: $SOURCE is missing" >&2; exit 1; }
sh -n "$SOURCE" || { echo "error: the installer is not valid shell" >&2; exit 1; }

echo "uploading $(wc -c <"$SOURCE" | tr -d ' ') bytes to $REMOTE_HOST:$REMOTE_DIR/install.sh"
scp -q "$SOURCE" "$REMOTE_HOST:$REMOTE_DIR/install.sh"

echo "checking $URL"
served=$(curl -fsSL -m 30 "$URL") || { echo "error: $URL did not answer" >&2; exit 1; }
if [ "$served" != "$(cat "$SOURCE")" ]; then
    echo "error: $URL does not serve the file in this tree" >&2
    diff <(printf '%s\n' "$served") "$SOURCE" | head -20 >&2 || true
    exit 1
fi

echo "ok: $URL serves this tree's installer ($(printf '%s' "$served" | wc -c | tr -d ' ') bytes)"
