#!/usr/bin/env bash
# Cut a `duned` release on this machine, without GitHub Actions.
#
#   Tools/release/build_duned_local.sh                  # build the targets this machine can, publish
#   Tools/release/build_duned_local.sh --no-publish     # build and package only
#   TARGETS=linux-x86_64 Tools/release/build_duned_local.sh       # one target
#   Tools/release/build_duned_local.sh duned-v0.11.5    # a tag other than Cargo.toml's version
#
# Actions cannot be the only way to cut a host release: on 2026-12-04 both `duned-v0.11.3` and
# `duned-v0.11.4` died with "The job was not started because recent account payments have failed",
# so the binaries, the plugin tarball and the installer never existed while the code was fine. This
# script produces the same assets `duned-release.yml` does, publishes them with `gh`, and then runs
# `publish_duned_assets.sh` so the **public** feed `setup/install.sh` and `duned/src/update.rs` read
# is current.
#
# What it builds is what the host in front of it can build — Linux targets on Linux, Darwin targets on
# macOS — and it says out loud what it skipped rather than shipping a platform it did not build. The
# plugin tarball, `install.sh` and `SHA256SUMS` are produced here, not in the workflow, because they
# are the assets an install actually fails on.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

SOURCE_REPO="${DUNE_SOURCE_REPO:-macblizzard/dunebot}"
PUBLIC_REPO="${DUNE_PUBLIC_REPO:-macblizzard/dunebot-releases}"

TAG=""
PUBLISH=1
for arg in "$@"; do
    case "$arg" in
        --no-publish) PUBLISH=0 ;;
        -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) echo "error: unknown option $arg" >&2; exit 2 ;;
        *) TAG="$arg" ;;
    esac
done

VERSION_FROM_CRATE=$(sed -n 's/^version = "\(.*\)"/\1/p' duned/Cargo.toml | head -1)
[ -n "$VERSION_FROM_CRATE" ] || { echo "error: no version in duned/Cargo.toml" >&2; exit 1; }
if [ -z "$TAG" ]; then
    TAG="duned-v$VERSION_FROM_CRATE"
else
    case "$TAG" in duned-v*) ;; *) echo "error: tag must look like duned-vX.Y.Z" >&2; exit 2 ;; esac
    # The tag is what the daemon compares against its own `--version`, so a tag that disagrees with
    # the crate ships a binary claiming to be a build nobody tagged.
    [ "${TAG#duned-v}" = "$VERSION_FROM_CRATE" ] || {
        echo "error: $TAG does not match duned/Cargo.toml's version $VERSION_FROM_CRATE" >&2
        exit 1
    }
fi
echo "== $TAG"

command -v cargo >/dev/null || { echo "error: no cargo on PATH" >&2; exit 1; }
command -v gh >/dev/null || [ "$PUBLISH" = 0 ] || { echo "error: no gh on PATH" >&2; exit 1; }

# target → the asset name the installer's detect_target() asks for
targets_for_host() {
    case "$(uname -s)" in
        Linux) printf '%s\n' linux-x86_64 linux-aarch64 ;;
        Darwin) printf '%s\n' darwin-arm64 darwin-x86_64 ;;
        *) echo "error: this script builds on Linux or macOS; $(uname -s) has no published target" >&2
           exit 1 ;;
    esac
}

wanted=()
if [ -n "${TARGETS:-}" ]; then
    for t in ${TARGETS//,/ }; do wanted+=("$t"); done
else
    while read -r t; do wanted+=("$t"); done < <(targets_for_host)
fi

asset_target() {
    case "$1" in
        linux-x86_64)  echo x86_64-unknown-linux-gnu ;;
        linux-aarch64) echo aarch64-unknown-linux-gnu ;;
        darwin-arm64)  echo aarch64-apple-darwin ;;
        darwin-x86_64) echo x86_64-apple-darwin ;;
        *) echo "" ;;
    esac
}

rm -rf dist
mkdir -p dist
built=()
skipped=()

for asset in ${wanted[@]+"${wanted[@]}"}; do
    target=$(asset_target "$asset")
    [ -n "$target" ] || { echo "error: unknown target $asset" >&2; exit 2; }

    # A cross linker is a dependency, not an assumption: without it cargo fails halfway through a
    # release with a linker error that reads like a source problem.
    if [ "$target" = "aarch64-unknown-linux-gnu" ]; then
        if ! command -v aarch64-linux-gnu-gcc >/dev/null; then
            skipped+=("$asset (no aarch64-linux-gnu-gcc; apt install gcc-aarch64-linux-gnu)")
            continue
        fi
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
        export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    fi
    if [ "$target" = "x86_64-apple-darwin" ] && [ "$(uname -s)" = Darwin ]; then
        rustup target list --installed | grep -qx "$target" || rustup target add "$target" || {
            skipped+=("$asset (could not add the $target rustup target)"); continue; }
    fi

    echo "== building $asset ($target)"
    ( cd duned && cargo build --release --locked --target "$target" )
    install -m 0755 "duned/target/$target/release/duned" "dist/duned-$asset"
    built+=("$asset")
done

[ "${#built[@]}" -gt 0 ] || { echo "error: nothing was built" >&2; exit 1; }

# The card plugin the apps need. Upstream does not ship it, and every generated-UI card answers 503
# until it is in the engine's plugin directory; a release without it installs a daemon that looks
# broken.
echo "== packaging"
tar -czf dist/dune-genui-plugin.tar.gz -C setup/plugins dune-genui
sh -n setup/install.sh
install -m 0644 setup/install.sh dist/install.sh

( cd dist && sha256sum duned-* dune-genui-plugin.tar.gz > SHA256SUMS && sha256sum -c SHA256SUMS >/dev/null )
echo "checksums:"
sed 's/^/  /' dist/SHA256SUMS

if [ "${#skipped[@]}" -gt 0 ]; then
    echo
    echo "not built here (build them on the other platform and re-run with the same tag):"
    printf '  - %s\n' "${skipped[@]}"
fi

if [ "$PUBLISH" = 0 ]; then
    echo
    echo "packaged in dist/ — nothing was published (--no-publish)"
    exit 0
fi

echo "== publishing $TAG to $SOURCE_REPO"
if ! gh release view "$TAG" --repo "$SOURCE_REPO" >/dev/null 2>&1; then
    gh release create "$TAG" --repo "$SOURCE_REPO" --title "duned $TAG" \
        --notes "duned $TAG — built on $(hostname -s) with Tools/release/build_duned_local.sh.
Install with:

\`\`\`
curl -fsSL https://github.com/$PUBLIC_REPO/releases/latest/download/install.sh | sudo sh
\`\`\`

Binaries are listed in SHA256SUMS; setup/install.sh verifies it before installing."
fi
gh release upload "$TAG" --repo "$SOURCE_REPO" dist/* --clobber

# The mirror is the address a host with no credentials reads, so publishing is not finished until it
# holds the same assets and its read-back passes.
Tools/release/publish_duned_assets.sh "$TAG"
