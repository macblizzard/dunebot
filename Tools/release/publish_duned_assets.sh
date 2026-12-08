#!/usr/bin/env bash
# Mirror the host's release assets into the **public** releases repo.
#
# `duned` is not a hosted service: it is a binary an owner runs on their own machine, and its update
# check is an anonymous read of a release feed. This repository is private, so that read is a 404 —
# every host then reports "there is no public release feed", which is true and useless.
#
# The apps already publish into `dunebot-releases` for exactly this reason, so the host's assets go
# to the same place: one public repo that answers an unauthenticated reader, and one address the
# daemon and `setup/install.sh` both name.
#
#   Tools/release/publish_duned_assets.sh            # mirror the tag in duned/Cargo.toml
#   Tools/release/publish_duned_assets.sh duned-v0.12.0
#
# Reads the assets out of the private release with the local `gh` credentials and uploads them with
# `--clobber`, so a re-run is safe. It then reads the public feed back, anonymously, and fails if the
# tag is not there: an upload is not a published asset.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SOURCE_REPO="${DUNE_SOURCE_REPO:-macblizzard/dunebot}"
TARGET_REPO="${DUNE_PUBLIC_REPO:-macblizzard/dunebot-releases}"
# gh reads the token from $HOME/.config/gh. Pinning /root unconditionally made this fail on any host
# that runs it as its owning user (it is also run from a Mac and from a plain user account), so the
# root config is used only when this actually runs as root with one there.
if [ -z "${GH_CONFIG_DIR:-}" ] && [ "$(id -u)" = 0 ] && [ -r /root/.config/gh/hosts.yml ]; then
    export GH_CONFIG_DIR=/root/.config/gh
fi

TAG="${1:-}"
if [ -z "$TAG" ]; then
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/duned/Cargo.toml" | head -1)
    [ -n "$version" ] || { echo "error: no version in duned/Cargo.toml" >&2; exit 1; }
    TAG="duned-v$version"
fi
echo "mirroring $SOURCE_REPO@$TAG -> $TARGET_REPO"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Every asset `setup/install.sh` asks for, including the card plugin: it downloads the tarball and
# verifies it against SHA256SUMS, so a mirror without it turns a first install into a dead end at the
# plugin step while every other file looked fine.
assets=(duned-linux-x86_64 duned-linux-aarch64 duned-darwin-arm64 duned-darwin-x86_64 \
        dune-genui-plugin.tar.gz SHA256SUMS install.sh)
for asset in "${assets[@]}"; do
    gh release download "$TAG" --repo "$SOURCE_REPO" --pattern "$asset" --dir "$work" --clobber \
        || { echo "error: $TAG in $SOURCE_REPO has no $asset" >&2; exit 1; }
done

if ! gh release view "$TAG" --repo "$TARGET_REPO" >/dev/null 2>&1; then
    gh release create "$TAG" --repo "$TARGET_REPO" --title "duned $TAG" \
        --notes "duned $TAG. The host's own binary; install.sh and SHA256SUMS are beside it."
fi
gh release upload "$TAG" --repo "$TARGET_REPO" "${assets[@]/#/$work/}" --clobber

# Read back what a fresh, unauthenticated host will read.
for asset in "${assets[@]}"; do
    url="https://github.com/$TARGET_REPO/releases/download/$TAG/$asset"
    code=$(curl -s -o /dev/null -w '%{http_code}' -L -m 60 "$url")
    [ "$code" = "200" ] || { echo "error: $url answered $code" >&2; exit 1; }
done

# Anonymous, because that is the reader a host is. **By tag, not by page**: the listing is ordered by
# `created_at`, and a mirrored release inherits an old one (duned-v0.11.32 carries 2026-12-01), so a
# `per_page=40` scan never reaches it and reported `error: the anonymous feed does not list …` for a
# release that answered 200. The tag endpoint is exact and is the same read `setup/install.sh` makes.
code_tag=$(curl -s -o /dev/null -w '%{http_code}' -m 30 \
    "https://api.github.com/repos/$TARGET_REPO/releases/tags/$TAG")
[ "$code_tag" = "200" ] || {
    echo "error: the anonymous feed does not list $TAG (HTTP $code_tag)" >&2; exit 1; }

# `releases/latest/download/mac.json` is how every installed app asks "is there a newer build", and
# GitHub's "latest" is the newest release of any kind — so uploading a host release here makes it the
# latest and takes the app's feed down with a 404. Put the newest app release back on top, then read
# the app's own URL until it answers.
latest_app=$(gh release list --repo "$TARGET_REPO" --limit 40 --json tagName,publishedAt,isPrerelease \
    --jq '[.[] | select(.tagName | startswith("v0.1.")) | select(.isPrerelease | not)] | sort_by(.publishedAt) | last | .tagName')
# An empty answer is not "nothing to do": the host release we just uploaded is now `latest`, so the
# app's feed is down until something marks an app release latest. An earlier run skipped this branch
# silently and left mac.json 404-ing.
if [ -z "$latest_app" ] || [ "$latest_app" = "null" ]; then
    echo "error: could not name the newest app release; the app feed is the host release now" >&2
    echo "       fix with: gh release edit v0.1.<n> --repo $TARGET_REPO --latest=true" >&2
    exit 1
fi
gh release edit "$latest_app" --repo "$TARGET_REPO" --latest=true >/dev/null
# The API, not the CDN: `releases/latest` there is the fact Sparkle's URL resolves through, and the
# download edge can keep serving a stale 404 for minutes after the flag moved.
for i in 1 2 3 4 5 6; do
    now_latest=$(curl -s -m 30 "https://api.github.com/repos/$TARGET_REPO/releases/latest" \
        | python3 -c 'import json,sys;print(json.load(sys.stdin).get("tag_name",""))' 2>/dev/null || true)
    [ "$now_latest" = "$latest_app" ] && break
    sleep 5
done
[ "$now_latest" = "$latest_app" ] || {
    echo "error: latest is '$now_latest', expected '$latest_app'" >&2; exit 1; }
echo "kept the app feed on $latest_app"
for i in 1 2 3 4 5 6 7 8 9 10; do
    code_add=$(curl -s -o /dev/null -w '%{http_code}' -L -m 30 \
        "https://github.com/$TARGET_REPO/releases/latest/download/mac.json?cb=$(date +%s)")
    [ "$code_add" = "200" ] && break
    sleep 10
done
[ "$code_add" = "200" ] || echo "warning: the app feed still answers $code_add — the CDN may hold its 404 for a few minutes" >&2

echo "ok: $TAG is public at https://github.com/$TARGET_REPO/releases/tag/$TAG"
