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
export GH_CONFIG_DIR="${GH_CONFIG_DIR:-/root/.config/gh}"

TAG="${1:-}"
if [ -z "$TAG" ]; then
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/duned/Cargo.toml" | head -1)
    [ -n "$version" ] || { echo "error: no version in duned/Cargo.toml" >&2; exit 1; }
    TAG="duned-v$version"
fi
echo "mirroring $SOURCE_REPO@$TAG -> $TARGET_REPO"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

assets=(duned-linux-x86_64 duned-linux-aarch64 duned-darwin-arm64 duned-darwin-x86_64 SHA256SUMS install.sh)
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

anon=$(curl -s -m 30 "https://api.github.com/repos/$TARGET_REPO/releases?per_page=40" | grep -c "\"tag_name\": *\"$TAG\"")
[ "$anon" -ge 1 ] || { echo "error: the anonymous feed does not list $TAG" >&2; exit 1; }

echo "ok: $TAG is public at https://github.com/$TARGET_REPO/releases/tag/$TAG"
