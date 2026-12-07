#!/usr/bin/env bash
# Build both unsigned artifacts on a Mac, exactly as the `apps` CI job does.
#
#   Tools/release/build_on_mac.sh 0.1.497 497
#
# Why this exists: GitHub's hosted macOS runners are the scarce resource — a job can sit in the queue
# and be cancelled without ever starting, which stops a release dead even when the code is fine. A Mac
# we control builds the same tree with the same commands, and `publish_github.sh` already accepts
# artifact paths, so the release path does not change.
#
# Requires: Xcode with the macOS 26 SDK (`glassEffect`), and xcodegen (installed here if missing).
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION="${1:?usage: build_on_mac.sh <version> [build]   e.g. 0.1.497}"
# **The build number is the patch plus one, derived, never typed.** `CURRENT_PROJECT_VERSION` has to be
# strictly greater than every build already shipped, and one release per version means the smallest
# legal number is the patch + 1 — 0.1.725 → 726, 0.1.726 → 727. Passing it by hand let it drift (the
# owner got 0.1.725 shown as "build 726" and asked why); deriving it makes the answer to "why?" the
# rule itself. An explicit second argument still wins, for a rebuild of the same version.
#
# **Version and build are the same number.** They used to differ by one (0.1.731 shipped as build 732),
# and the owner asked twice why a build was numbered above its own version. One number cannot disagree
# with itself: 0.1.732 IS build 732, and the patch is the only counter anybody bumps. iOS still needs
# CFBundleVersion to grow, and it does — every release raises the patch by one.
PATCH="$(printf '%s' "$VERSION" | awk -F. '{print $NF}')"
case "$PATCH" in ''|*[!0-9]*) echo "version must end in a number: $VERSION" >&2; exit 2 ;; esac
BUILD="${2:-$PATCH}"

# The product name is the project's, not this script's: `project.yml` is the one place a rename is
# applied, and the artifact names, the DMG's window title and the .app inside both follow it.
PRODUCT="$(python3 Tools/release/product_name.py)"
[ -n "$PRODUCT" ] || { echo "could not read the product name from project.yml"; exit 1; }

command -v xcodegen >/dev/null || brew install xcodegen
xcodegen generate

echo "== macOS app =="
# Universal, explicitly. With nothing pinning the architecture, a build on Apple silicon resolved to
# the active arch alone and shipped 0.1.575 as arm64-only (half the size, and an Intel Mac cannot run
# it), while earlier builds happened to come out fat. `ARCHS_STANDARD` is Xcode's default but is not
# reliable when a concrete `-destination` is given, so both settings are stated.
xcodebuild -skipPackagePluginValidation -project DuneApps.xcodeproj -scheme DuneMac -configuration Release \
  -destination 'platform=macOS' -derivedDataPath build/dd \
  ARCHS="arm64 x86_64" ONLY_ACTIVE_ARCH=NO \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" \
  MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$BUILD" build

# Discovered, not assumed: `PRODUCT_NAME` in project.yml decides the bundle's file name, and the
# release name (`CFBundleDisplayName`) is what it is shipped as. Reading both keeps this script
# working across the rename instead of failing at a path that no longer exists.
APP="$(find build/dd/Build/Products/Release -maxdepth 1 -name '*.app' -print -quit)"
test -n "$APP" && test -d "$APP" || { echo "no .app in build/dd/Build/Products/Release"; exit 1; }
BUILT="$(basename "$APP" .app)"
# A thin binary is a broken artifact, not a smaller download: say so here rather than in a bug report.
ARCHS_FOUND=$(lipo -archs "$APP/Contents/MacOS/$BUILT")
case "$ARCHS_FOUND" in
  *arm64*x86_64*|*x86_64*arm64*) : ;;
  *) echo "refusing to package: $APP is $ARCHS_FOUND, expected arm64 and x86_64"; exit 1 ;;
esac
# **A stable signature, because TCC keys permissions to it.** macOS remembers Accessibility, Screen
# Recording and the rest per designated requirement. An ad-hoc signature (`--sign -`) has only a
# cdhash in that requirement, so every rebuild is a different app: the old grant stops matching and
# the owner has to remove the stale entry and grant everything again after each update. A local
# self-signed certificate makes the requirement `identifier "…" and certificate root = H"…"`, which
# every build satisfies — grant once, keep it until the app is uninstalled. The identity is created
# once per Mac by `Tools/release/install_local_signing_identity.sh`; a host without it still builds,
# ad-hoc, with a warning instead of a broken release.
IDENTITY="${DUNE_CODESIGN_IDENTITY:-Dunebot Local Code Signing}"
if security find-identity -p codesigning | grep -qF "$IDENTITY"; then
  echo "signing with: $IDENTITY"
  # --deep reaches Sparkle.framework and its helpers. They are nested code, and the bundle's
  # requirement only holds if they are signed too.
  codesign --force --deep --sign "$IDENTITY" --timestamp=none "$APP"
else
  echo "warning: code-signing identity '$IDENTITY' not found; signing ad-hoc." >&2
  echo "         macOS will ask for every permission again on each install." >&2
  echo "         Run Tools/release/install_local_signing_identity.sh once on this Mac." >&2
  codesign --force --sign - --timestamp=none "$APP"
fi
codesign --verify --strict "$APP"

mkdir -p dist dist/dmg-root
rm -rf dist/dmg-root/*
# Shipped under the product name: the bundle's *file* name is what Finder shows when the disk image
# opens, so a DMG holding the old app name would undo the rename at the last step.
cp -R "$APP" "dist/dmg-root/$PRODUCT.app"
ln -s /Applications dist/dmg-root/Applications
hdiutil create -volname "$PRODUCT" -srcfolder dist/dmg-root \
  -fs HFS+ -format UDZO -imagekey zlib-level=9 -ov "dist/$PRODUCT-macOS-$VERSION.dmg"
rm -rf dist/dmg-root
hdiutil verify "dist/$PRODUCT-macOS-$VERSION.dmg"

echo "== iOS app =="
xcodebuild -skipPackagePluginValidation -project DuneApps.xcodeproj -scheme DuneMobile -configuration Release \
  -destination 'generic/platform=iOS' -archivePath build/DuneMobile.xcarchive \
  -derivedDataPath build/ipa-dd \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" \
  CODE_SIGN_ENTITLEMENTS="" PROVISIONING_PROFILE_SPECIFIER="" \
  MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$BUILD" archive

IOS_APP=$(find build/DuneMobile.xcarchive/Products/Applications -maxdepth 1 -name '*.app' | head -n 1)
test -n "$IOS_APP" || { echo "no .app in the archive"; exit 1; }
rm -rf Payload && mkdir -p Payload
cp -R "$IOS_APP" Payload/
# Same reason as the Mac: the directory inside the IPA is what an installer shows. When the build
# already produced the product's name (PRODUCT_NAME == the shipped name) the move is a rename onto
# itself, which `mv` refuses with "Invalid argument" — so only move when the names actually differ.
BUILT_APP="$(basename "$IOS_APP")"
if [ "$BUILT_APP" != "$PRODUCT.app" ]; then
  mv "Payload/$BUILT_APP" "Payload/$PRODUCT.app"
fi
codesign --force --deep --sign - "Payload/$PRODUCT.app" || echo "ad-hoc signing skipped"

# Zip from the repository root, NOT from `dist` with `../Payload`. Zipping a path that climbs out of the
# working directory stores every entry as `../Payload/<app>.app/…`, so the archive has no
# `Payload/*.app/Info.plist` at its root: `sync_store.py --check` refuses it, and any strict extractor
# would find nothing to install. Sideloaders happened to tolerate the `../`, which is exactly why this
# shipped for ten builds without being noticed (found 2026-11-17 by the CI check on main).
rm -f "dist/$PRODUCT-$VERSION-b$BUILD.ipa"
zip -qry "dist/$PRODUCT-$VERSION-b$BUILD.ipa" Payload

echo
echo "artifacts:"
ls -la "dist/$PRODUCT-macOS-$VERSION.dmg" "dist/$PRODUCT-$VERSION-b$BUILD.ipa"
echo
echo "publish with:"
# publish_github.sh takes a CI *run id* and downloads that run's artifacts; handed local paths
# it treats them as a run id and dies on a 404 (api.github.com/.../runs/dist/<product>-*.ipa/...).
# Artifacts built here are published with the publisher itself, which takes paths. Printed as one
# line on purpose: a backslash continuation in a hint is the kind of thing that breaks on paste.
echo "  python3 Tools/release/publish_altstore.py --ipa dist/$PRODUCT-$VERSION-b$BUILD.ipa --mac-dmg dist/$PRODUCT-macOS-$VERSION.dmg --repo macblizzard/dunebot --public-repo macblizzard/dunebot-releases --downloads-repo macblizzard/dunebot-releases"
echo "  (publish_github.sh is only for runner builds: it takes a run id, not paths)"
