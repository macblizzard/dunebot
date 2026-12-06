#!/usr/bin/env bash
# Publish the newest green CI build to the public GitHub sideload source.
#
#   Tools/release/publish_github.sh            # newest successful run on main
#   Tools/release/publish_github.sh 42100765552
#   NOTES="what changed" Tools/release/publish_github.sh
#
#   # and, on the host that also serves the tailnet mirror:
#   MIRROR_TO=/srv/dune-apps-dist MIRROR_BASE_URL=https://host.example.ts.net:8444 \
#     Tools/release/publish_github.sh
#
# The mirror half is `Tools/release/publish_dist.py`, which stages atomically, generates the mirror's
# manifests from the staged file, and verifies them over the wire before this script exits 0.
# The IPA becomes a release asset, and `altstore.json` is written to the release and to `gh-pages`,
# so the install URL works from anywhere — no Tailscale, no self-hosted file server, no cache to
# fight. `macblizzard/dunebot` is the only shipping target; the predecessor repo is gone.
set -euo pipefail

cd "$(dirname "$0")/../.."
RUN_ID=${1:-}
REPO=${REPO:-macblizzard/dunebot}

# A mirror is a *second* copy for devices that cannot reach GitHub's release CDN, so it is optional.
# A run that names one must also name the URL it is served on: left to itself the publish tool fills
# in a placeholder host, and a mirrored manifest whose downloads point at a name nobody has looks
# exactly like a successful publish. That is the failure this guard exists to make impossible.
# One token source for the whole publish. `gh auth status` on this host reports "not logged into any
# GitHub hosts" while `hosts.yml` holds a working token, so the token is read from the file rather
# than assumed to be in the environment — a publish that dies at the last step having already pushed
# a release is worse than one that refuses to start.
if [ -z "${GITHUB_TOKEN:-}" ]; then
  GITHUB_TOKEN="${GH_TOKEN:-}"
  if [ -z "$GITHUB_TOKEN" ] && [ -r "${HOME}/.config/gh/hosts.yml" ]; then
    GITHUB_TOKEN=$(python3 -c "import re,pathlib;print(re.search(r'oauth_token:\s*(\S+)', pathlib.Path('${HOME}/.config/gh/hosts.yml').read_text()).group(1))")
  fi
  [ -n "$GITHUB_TOKEN" ] || {
    echo "no GitHub token: set GH_TOKEN or run 'gh auth login'" >&2
    exit 1
  }
  export GITHUB_TOKEN
fi

# The macOS download in `docs/APPS.md` lives in a separate Pages repo. This flag used to be opt-in
# and the documented publish command never set it, so the *only public* macOS link served a build
# from 2026-11-11 while the release was current — twice, the second time on 2026-11-16, with a comment
# right here claiming it was part of the publish. It is not opt-in any more: the repo is named below,
# the image is published from the same artifact as the release, and `DOWNLOADS_REPO=` is the explicit
# way to skip it.
DOWNLOADS_REPO=${DOWNLOADS_REPO-macblizzard/dunebot-downloads}
DOWNLOAD_ARGS=()
if [ -n "$DOWNLOADS_REPO" ]; then
  DOWNLOAD_ARGS=(--downloads-repo "$DOWNLOADS_REPO")
fi

# The feed an *installed* app reads is the public downloads repository, not `$REPO`: the Mac and the
# phone ask `github.com/macblizzard/dunebot-releases/releases/latest/download/mac.json` and
# `…/altstore.json`, and a publish that only lands here rewrites neither. That is how 0.1.747 shipped
# while every device kept being offered 0.1.746: the release page was current and the feed was not,
# and nothing failed. The second publish is not optional, and it is verified by reading the feed back
# anonymously — an upload is not a published feed.
PUBLIC_REPO=${PUBLIC_REPO-macblizzard/dunebot-releases}

# Release notes are the publisher's job: it reads CHANGELOG.md for the version inside the IPA.
# `--notes` here is an *override* for the rare release the changelog cannot describe, and it used to
# be `--notes "${NOTES:-Build from CI run $RUN_ID.}"` — a placeholder that was always non-empty, so
# the publisher never reached the changelog. Every release body, the appcast's `<description>` (the
# Sparkle update dialog) and both manifests said "Build from CI run N." instead of what changed.
NOTES_ARGS=()
if [ -n "${NOTES:-}" ]; then
  NOTES_ARGS=(--notes "$NOTES")
fi

MIRROR_ARGS=()
if [ -n "${MIRROR_TO:-}" ]; then
  [ -n "${MIRROR_BASE_URL:-}" ] || {
    echo "MIRROR_TO is set but MIRROR_BASE_URL is not — the mirror's manifest would point at a host that does not exist" >&2
    exit 1
  }
  MIRROR_ARGS=(--mirror-to "$MIRROR_TO" --mirror-base-url "$MIRROR_BASE_URL")
fi

if [ -z "$RUN_ID" ]; then
  RUN_ID=$(gh run list --workflow=ci --branch=main --status=success --limit=1 --json databaseId --jq '.[0].databaseId')
fi
[ -n "$RUN_ID" ] || { echo "no successful ci run found" >&2; exit 1; }

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
gh run download "$RUN_ID" -D "$TMP" >/dev/null
IPA=$(find "$TMP" -name '*.ipa' | head -1)
MAC=$(find "$TMP" -name '*.dmg' | head -1)
[ -n "$IPA" ] || { echo "run $RUN_ID has no .ipa artifact" >&2; exit 1; }

python3 Tools/release/publish_altstore.py \
  --ipa "$IPA" \
  ${MAC:+--mac-dmg "$MAC"} \
  --repo "$REPO" \
  ${NOTES_ARGS[@]+"${NOTES_ARGS[@]}"} \
  ${MIRROR_ARGS[@]+"${MIRROR_ARGS[@]}"} \
  ${DOWNLOAD_ARGS[@]+"${DOWNLOAD_ARGS[@]}"}

if [ -n "$PUBLIC_REPO" ] && [ "$PUBLIC_REPO" != "$REPO" ]; then
  echo
  echo "public feed: mirroring into $PUBLIC_REPO"
  # Same artifacts, same notes, one measurement — but pointed at the repository the apps read. The
  # host mirror and the Pages downloads repo belong to `$REPO`'s publish only: a public manifest that
  # named a tailnet host would be a feed no device outside the tailnet could install from.
  python3 Tools/release/publish_altstore.py \
    --ipa "$IPA" \
    ${MAC:+--mac-dmg "$MAC"} \
    --repo "$PUBLIC_REPO" \
    ${NOTES_ARGS[@]+"${NOTES_ARGS[@]}"}

  BUILD=$(python3 -c 'import pathlib,sys; sys.path.insert(0, "Tools/release"); import publish_altstore as p; print(p.read_ipa(pathlib.Path(sys.argv[1]))["CFBundleVersion"])' "$IPA")
  seen=""
  for _ in $(seq 1 12); do
    seen=$(curl -fsS -m 30 -H 'Cache-Control: no-cache' -L \
      "https://github.com/$PUBLIC_REPO/releases/latest/download/mac.json?cb=$(date +%s)" 2>/dev/null \
      | python3 -c 'import json,sys; print(json.load(sys.stdin).get("build", ""))' 2>/dev/null) || seen=""
    [ "$seen" = "$BUILD" ] && break
    sleep 10
  done
  if [ "$seen" != "$BUILD" ]; then
    echo "the public feed advertises '${seen:-nothing}', not build $BUILD — no device can see this release" >&2
    exit 1
  fi
  echo "public feed: $PUBLIC_REPO advertises build $BUILD"
fi

echo
echo "add this source once in your sideloading app — later releases appear there as updates:"
echo "  https://github.com/${PUBLIC_REPO:-$REPO}/releases/latest/download/altstore.json"
