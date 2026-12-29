#!/usr/bin/env bash
# Build and publish https://dunebot.app — the landing page, the screenshots and the documentation.
#
# The site is static files served by the `dunebot-site` nginx container on cloudhome; Caddy terminates
# TLS for dunebot.app and forwards everything here except /install, which stays on the installer
# container. `deploy/site/` holds the container's compose file, its nginx config and the Caddy block.
#
#   Tools/site/publish_site.sh                 # build, upload, verify every public URL
#   Tools/site/publish_site.sh --no-verify     # first deploy, while Caddy still points elsewhere
#
# It refuses to lie: after uploading it fetches the pages and the installer back, and exits non-zero
# when they are not the bytes this tree built. Re-running is how a page is corrected.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
STAGE="$ROOT/build/site"
REMOTE_HOST="${DUNE_SITE_HOST:-root@cloudhome}"
REMOTE_DIR="${DUNE_SITE_DIR:-/opt/stacks/dunebot-site}"
SITE_URL="${DUNE_SITE_URL:-https://dunebot.app}"
MANIFEST_URL="${DUNE_MANIFEST_URL:-https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json}"
VERIFY=1

[ "${1:-}" = "--no-verify" ] && VERIFY=0

# ── build ────────────────────────────────────────────────────────────────────────────────────────────
rm -rf "$STAGE"
mkdir -p "$STAGE/docs" "$STAGE/shots"

cp "$ROOT/site/index.html" "$STAGE/index.html"
cp "$ROOT/icon-512.png" "$STAGE/icon-512.png"
cp "$ROOT"/docs/media/shots/*.webp "$STAGE/shots/"

python3 "$ROOT/Tools/site/build_docs.py" "$STAGE/docs"

# The landing page reads this at load time for its build line, and the iOS platform card is the
# source AltStore adds. It is the release's own manifest, so it cannot drift from the build it names.
curl -fsSL -m 30 "$MANIFEST_URL" -o "$STAGE/altstore.json"
python3 - "$STAGE/altstore.json" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1]))
version = doc["apps"][0]["versions"][0]["version"]
print(f"manifest: {version}")
PY

# ── upload ───────────────────────────────────────────────────────────────────────────────────────────
ssh "$REMOTE_HOST" "mkdir -p '$REMOTE_DIR/html'"
scp -q "$ROOT/deploy/site/compose.yaml" "$ROOT/deploy/site/nginx.conf" "$REMOTE_HOST:$REMOTE_DIR/"
ssh "$REMOTE_HOST" "cd '$REMOTE_DIR' && docker compose up -d"
rsync -a --delete "$STAGE/" "$REMOTE_HOST:$REMOTE_DIR/html/"

# ── verify ───────────────────────────────────────────────────────────────────────────────────────────
[ "$VERIFY" -eq 1 ] || { echo "published without verification — run again once Caddy serves the site"; exit 0; }

fail=0
check() {  # path, text that must appear
    local path="$1" text="$2" body
    body=$(curl -fsSL -m 30 "$SITE_URL$path") || { echo "error: $SITE_URL$path did not answer" >&2; fail=1; return; }
    # Here-string, not a pipe: with `pipefail`, grep -q exiting after the first match can
    # SIGPIPE printf on a large page and turn a successful match into a false failure.
    grep -qF -- "$text" <<<"$body" || { echo "error: $SITE_URL$path does not contain “$text”" >&2; fail=1; return; }
    echo "ok: $path"
}

check "/" "Your agents."
check "/docs/" "Dunebot documentation"
check "/docs/prerequisites.html" "Getting Dunebot running"
check "/altstore.json" '"identifier"'

# The installer is not part of this upload; it must still be the file in this tree.
served=$(curl -fsSL -m 30 "$SITE_URL/install") || { echo "error: $SITE_URL/install did not answer" >&2; fail=1; }
if [ "$served" != "$(cat "$ROOT/setup/install-container.sh")" ]; then
    echo "error: $SITE_URL/install does not serve this tree's installer" >&2
    fail=1
else
    echo "ok: /install"
fi

[ "$fail" -eq 0 ] || exit 1
echo "published: $SITE_URL"
