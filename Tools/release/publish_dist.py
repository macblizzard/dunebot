#!/usr/bin/env python3
"""The one writer of the served release directory.

Everything that ends up on `https://<host>:8444/` comes through this module: the artifacts, the
manifests that advertise them, the landing page, and the check that each of those is actually
downloadable over the wire afterwards. `publish_altstore.py` (GitHub release + Pages + mirror) calls
in here for the mirror half, and this module's CLI does the same publish on its own for a repair or a
rebuild from artifacts already on disk:

    python3 Tools/release/publish_dist.py --ipa build/Dunebot-0.1.484-b484.ipa \\
        --dmg build/Dunebot-macOS-unsigned.dmg --directory /srv/dune-apps-dist \\
        --base-url https://your-host.example.ts.net:8444 --notes "..."

Why it is built this way, each rule paid for by a real failure:

* **Manifests are generated from the artifact just staged**, by re-reading the *published* file's
  size and sha256 — never from the arguments, never hand-edited. `source.json` on the host once sat
  at `0.1.52` for ~430 builds because a second script wrote it and nothing compared it with the
  newest file in the directory.
* **Nothing is written in place.** A 10 MB disk image copied over a live `SimpleHTTPRequestHandler`
  is downloadable mid-copy: a truncated file with a 200 and a Content-Length that lies. Each artifact
  goes to `.incoming-<pid>-<name>` in the same directory, is fsynced, then `os.replace`d — one
  atomic rename on the same filesystem.
* **Published means verified.** After staging, every URL the manifests advertise is fetched over the
  real origin, and its length and sha256 are compared with the bytes on disk; then the manifests are
  re-fetched and their newest build is compared with the build just staged. Any mismatch is a
  non-zero exit with the reason, because a publish that cannot say what it published is not one.
* **The DMG filename is versioned** (`Dunebot-macOS-0.1.484.dmg`). The IPA always was; the disk image
  was one name forever, which is how a fresh Mac install ran a build from hours earlier. The stable
  name survives as a byte-identical alias written in the same publish, for links already in the wild.
"""

from __future__ import annotations

import argparse
import datetime as dt
from dataclasses import dataclass
import hashlib
import html
import json
import os
import re
import shutil
import ssl
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from product_name import product_name  # noqa: E402  (same directory: the one name, from project.yml)
from publish_source import read_ipa, safe_component  # noqa: E402  (same directory)

TINT = "#007CF7"
#: The GitHub document has always used this grey; kept so the published source does not change
#: colour mid-history for no reason. Everything else about the two documents is shared.
TINT_GITHUB = "#9A9AA0"
#: Read from `project.yml`, never typed here: an artifact named after a hardcoded string is how a
#: rename ships a Dunebot app under a Dune filename.
SOURCE_NAME = product_name()
SOURCE_ID = "dev.dunebot.app.source"
#: Links already in a message thread, a bookmark or an old release note. Written every publish, so it
#: can never be a different build from the versioned name beside it.
STABLE_DMG_ALIAS = f"{SOURCE_NAME}-macOS-unsigned.dmg"
MANIFEST_NAMES = ("altstore.json", "source.json")
#: Sparkle's appcast and the notifier feed. Both name the macOS build, both are generated here, and
#: both are verified back over HTTPS: a feed that disagrees with the artifact is an update path that
#: either never offers a build or offers one that cannot be installed.
FEED_NAMES = ("appcast.xml", "mac.json")
MAC_MINIMUM_SYSTEM_VERSION = "14.0"
#: The Ed25519 private key, in the 64-byte libsodium form Sparkle's own `sign_update` writes.
#: Outside the repo and outside git: `publish` refuses to emit an appcast without it rather than
#: publish an unsigned feed, because an unsigned item is an update Sparkle will not install.
#:
#: The canonical home is this product's own path. A host that carried an earlier name for the same
#: product keeps the same key (its public half is `SUPublicEDKey` in `project.yml`) in its own
#: directory under `/etc`, so the key is also looked up **by its filename**: a publish must not stop
#: dead with "no Sparkle key" while the right key sits one directory away.
SPARKLE_KEY_NAME = "sparkle-ed25519.key"
SPARKLE_KEY_CANONICAL = Path("/etc/dune") / SPARKLE_KEY_NAME


def sparkle_key_candidates() -> tuple[Path, ...]:
    """Every place a key may live, in the order it is trusted.

    `DUNEBOT_SPARKLE_KEY_FILE` is obeyed outright — a caller that names a key and silently gets a
    different one has no way to know which key signed the feed. Otherwise the canonical path comes
    first, then any other `/etc/*/sparkle-ed25519.key`, so an inherited directory still works
    without this file naming another product.
    """
    override = os.environ.get("DUNEBOT_SPARKLE_KEY_FILE")
    if override:
        return (Path(override),)
    found: list[Path] = [SPARKLE_KEY_CANONICAL]
    try:
        found.extend(
            sorted(
                candidate
                for candidate in Path("/etc").glob(f"*/{SPARKLE_KEY_NAME}")
                if candidate.is_file() and candidate != SPARKLE_KEY_CANONICAL
            )
        )
    except OSError:  # pragma: no cover - /etc is unreadable on no host this runs on
        pass
    return tuple(found)


SPARKLE_KEY_FILE = next(
    (candidate for candidate in sparkle_key_candidates() if candidate.is_file()),
    SPARKLE_KEY_CANONICAL,
)


def stage(source: Path, directory: Path, name: str) -> Path:
    """Copy `source` into `directory/name` atomically: no reader ever sees a partial file."""
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / name
    incoming = directory / f".incoming-{os.getpid()}-{name}"
    try:
        shutil.copyfile(source, incoming)
        shutil.copystat(source, incoming)
        with open(incoming, "rb") as handle:
            os.fsync(handle.fileno())
        os.replace(incoming, target)
    finally:
        if incoming.exists():
            incoming.unlink()
    return target


def write_atomic(path: Path, text: str) -> None:
    """Same discipline for a manifest: a half-written source is a sideloader reading garbage."""
    incoming = path.with_name(f".incoming-{os.getpid()}-{path.name}")
    try:
        incoming.write_text(text, encoding="utf-8")
        with open(incoming, "rb") as handle:
            os.fsync(handle.fileno())
        os.replace(incoming, path)
    finally:
        if incoming.exists():
            incoming.unlink()


def digest_of(path: Path) -> tuple[int, str]:
    """Size and sha256 of the bytes that are actually on disk."""
    hasher = hashlib.sha256()
    size = 0
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            hasher.update(chunk)
            size += len(chunk)
    return size, hasher.hexdigest()


#: Printed the first time TLS verification is turned off, and never repeated: one line, greppable,
#: on stderr so it is not lost between the publish's own output lines.
INSECURE_WARNING = (
    "WARNING: --insecure — TLS verification is OFF for this publish's wire check; "
    "a self-signed origin you control is the only safe target"
)

_insecure_warned = False


def _warn_insecure_once() -> None:
    global _insecure_warned
    if not _insecure_warned:
        print(INSECURE_WARNING, file=sys.stderr, flush=True)
        _insecure_warned = True


def unverified_context() -> ssl.SSLContext:
    """An unverified TLS context — reachable only through `--insecure`, and loud when it is used.

    The one caller is `fetch(insecure=True)`; the one caller of that with a live flag is `main()`,
    which passes `insecure=args.insecure`. There is no other route: no error handler retries with
    verification off, and `fetch` only takes the plaintext context when `insecure is True` rather
    than on anything merely truthy. A verification failure stays a failure (`verify()` records it
    and the publish exits non-zero), because a check that quietly turns itself off is not a check.
    """
    _warn_insecure_once()
    # nosemgrep: python.lang.security.unverified-ssl-context.unverified-ssl-context
    return ssl._create_unverified_context()  # nosec B323  # noqa: S323 — only via --insecure


def fetch(url: str, timeout: float = 60, insecure: bool = False) -> bytes:
    scheme = urllib.parse.urlsplit(url).scheme.lower()
    if scheme not in ("http", "https"):
        # `urlopen` also speaks file:// and ftp://. A manifest that named one of those would turn
        # this wire check into a local read, so the tool refuses anything that is not http(s).
        raise RuntimeError(f"refusing to fetch {url}: only http(s) URLs are verified")
    context = unverified_context() if insecure is True else None
    request = urllib.request.Request(url, headers={"Cache-Control": "no-cache"})
    with urllib.request.urlopen(request, timeout=timeout, context=context) as response:
        if response.status != 200:
            raise RuntimeError(f"{url} answered {response.status}")
        return response.read()


def sparkle_signature(path: Path) -> str:
    """The `sparkle:edSignature` for a file: Ed25519 over its bytes, base64.

    Sparkle's `sign_update` signs the file's contents with the private key from the Keychain; this
    signs the same bytes with the same key from a file, so the public key shipped as `SUPublicEDKey`
    verifies it. No hash in between — the signature is over the artifact itself.
    """
    try:
        import base64 as b64

        import nacl.signing
    except ImportError as error:  # pragma: no cover - the host has it
        raise SystemExit(f"publishing an appcast needs PyNaCl: {error}") from error
    if not SPARKLE_KEY_FILE.is_file():
        looked = ", ".join(str(candidate) for candidate in sparkle_key_candidates())
        raise SystemExit(
            f"no Sparkle key at {looked}: an unsigned appcast installs nothing, so the publish "
            "stops here instead of shipping a feed Sparkle will refuse. The key is the Ed25519 "
            "secret whose public half is SUPublicEDKey in project.yml"
        )
    secret = b64.b64decode(SPARKLE_KEY_FILE.read_bytes())
    if len(secret) != 64:
        raise SystemExit(f"{SPARKLE_KEY_FILE}: expected a 64-byte Ed25519 secret key, got {len(secret)}")
    signing = nacl.signing.SigningKey(secret[:32])
    signature = signing.sign(path.read_bytes()).signature
    return b64.b64encode(signature).decode()


def sparkle_public_key() -> str:
    """The `SUPublicEDKey` for the app's Info.plist, derived from the same private key."""
    import base64 as b64

    import nacl.signing

    secret = b64.b64decode(SPARKLE_KEY_FILE.read_bytes())
    return b64.b64encode(bytes(nacl.signing.SigningKey(secret[:32]).verify_key)).decode()


def appcast_document(entry: dict, dmg_url: str, dmg_size: int, signature: str, notes: str,
                     release_page: str) -> str:
    """Sparkle 2's feed: one item, the build that was just staged."""
    published = dt.datetime.strptime(entry["date"], "%Y-%m-%dT%H:%M:%SZ").replace(
        tzinfo=dt.timezone.utc)
    item = {
        "title": f"{SOURCE_NAME} {entry['version']}",
        "pubDate": published.strftime("%a, %d %b %Y %H:%M:%S +0000"),
        "version": entry["buildVersion"],
        "short": entry["version"],
        "minimum": MAC_MINIMUM_SYSTEM_VERSION,
        # Sparkle renders the description as HTML, where a newline is only a space: release notes
        # arrive one line per change, so the breaks are made explicit.
        "notes": "<br/>".join(html.escape(line) for line in
                              (notes or f"Build {entry['version']} ({entry['buildVersion']}).").splitlines())
                 or "&nbsp;",
        "url": html.escape(dmg_url, quote=True),
        "size": dmg_size,
        "signature": signature,
        "page": html.escape(release_page, quote=True),
    }
    return f"""<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>{SOURCE_NAME}</title>
    <link>{item['page']}</link>
    <description>{SOURCE_NAME} for macOS</description>
    <language>en</language>
    <item>
      <title>{item['title']}</title>
      <pubDate>{item['pubDate']}</pubDate>
      <sparkle:version>{item['version']}</sparkle:version>
      <sparkle:shortVersionString>{item['short']}</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>{item['minimum']}</sparkle:minimumSystemVersion>
      <link>{item['page']}</link>
      <description>{item['notes']}</description>
      <enclosure url="{item['url']}" length="{item['size']}" type="application/octet-stream"
                 sparkle:edSignature="{item['signature']}"/>
    </item>
  </channel>
</rss>
"""


def mac_feed_document(entry: dict, dmg_url: str, dmg_size: int, dmg_sha: str, notes: str) -> str:
    """The notifier's feed for macOS: everything the prompt needs, nothing it has to derive."""
    return json.dumps({
        "app": SOURCE_NAME.lower(),
        "platform": "macos",
        "version": entry["version"],
        "build": entry["buildVersion"],
        "size": dmg_size,
        "sha256": dmg_sha,
        "url": dmg_url,
        "publishedAt": entry["date"],
        "notes": notes or f"Build {entry['version']} ({entry['buildVersion']}).",
        "minimumSystemVersion": MAC_MINIMUM_SYSTEM_VERSION,
    }, indent=2) + "\n"


def verify(directory: Path, base_url: str, names: list[str], version: str, build: str,
           attempts: int = 6, insecure: bool = False) -> None:
    """Prove what was published: every advertised URL, then the manifests that advertise them.

    Retried because the origin is a TLS front end over a loopback file server, and a rename landing
    while a request is in flight can surface the previous file once; a publish that only *usually*
    verifies is the behaviour this whole module exists to replace.
    """
    base = base_url.rstrip("/")
    problems: list[str] = []
    for attempt in range(1, attempts + 1):
        problems = []
        stamp = f"cb={int(time.time())}{attempt}"
        for name in names:
            expected_size, expected_sha = digest_of(directory / name)
            try:
                body = fetch(f"{base}/{name}?{stamp}", insecure=insecure)
            except Exception as error:  # noqa: BLE001 (the reason is the report)
                problems.append(f"{name}: {error}")
                continue
            if len(body) != expected_size:
                problems.append(f"{name}: served {len(body)} bytes, on disk {expected_size}")
            elif hashlib.sha256(body).hexdigest() != expected_sha:
                problems.append(f"{name}: served bytes differ from the file on disk")
        for manifest in MANIFEST_NAMES:
            try:
                document = json.loads(fetch(f"{base}/{manifest}?{stamp}", insecure=insecure))
            except Exception as error:  # noqa: BLE001
                problems.append(f"{manifest}: {error}")
                continue
            newest = ((document.get("apps") or [{}])[0].get("versions") or [{}])[0]
            if str(newest.get("buildVersion")) != build or str(newest.get("version")) != version:
                problems.append(f"{manifest}: advertises {newest.get('version')} "
                                f"({newest.get('buildVersion')}), published {version} ({build})")
            advertised = (newest.get("downloadURL") or "").rsplit("/", 1)[-1]
            if advertised not in names:
                problems.append(f"{manifest}: downloadURL names {advertised!r}, "
                                f"which this publish did not stage")
        for feed in FEED_NAMES:
            if not (directory / feed).exists():
                continue
            try:
                text = fetch(f"{base}/{feed}?{stamp}", insecure=insecure).decode()
            except Exception as error:  # noqa: BLE001
                problems.append(f"{feed}: {error}")
                continue
            if feed == "appcast.xml":
                found = re.search(r"<sparkle:version>([^<]+)</sparkle:version>", text)
                named = re.findall(r'url="([^"]+)"', text)
                feed_build = found.group(1).strip() if found else ""
                feed_size = re.search(r'length="(\d+)"', text)
                if feed_build != build:
                    problems.append(f"appcast.xml: advertises build {feed_build!r}, published {build}")
                enclosure_name = named[0].rsplit("/", 1)[-1] if named else ""
                if enclosure_name not in names:
                    problems.append("appcast.xml: enclosure names a file this publish did not stage")
                elif not feed_size or int(feed_size.group(1)) != \
                        (directory / enclosure_name).stat().st_size:
                    problems.append("appcast.xml: enclosure length does not match the disk image")
            else:
                try:
                    feed_doc = json.loads(text)
                except json.JSONDecodeError:
                    problems.append("mac.json: is not JSON")
                    continue
                if str(feed_doc.get("build")) != build or str(feed_doc.get("version")) != version:
                    problems.append(f"mac.json: advertises {feed_doc.get('version')} "
                                    f"({feed_doc.get('build')}), published {version} ({build})")
                if (feed_doc.get("url") or "").rsplit("/", 1)[-1] not in names:
                    problems.append("mac.json: names a file this publish did not stage")
        if not problems:
            print(f"  verified {len(names)} artifacts + {len(MANIFEST_NAMES)} manifests over the wire")
            return
        if attempt < attempts:
            time.sleep(1.5)
    raise SystemExit("publish verification failed:\n  " + "\n  ".join(problems))


@dataclass(frozen=True)
class Destination:
    """Where a document is published, expressed as the only fields that may differ.

    One measurement produces the entry (size, sha256, version, build); a destination only rewrites
    where the bytes live. Two generators used to do this and drifted apart in exactly these fields.
    """
    name: str
    base_url: str
    tint: str = TINT
    icon_url: str | None = None
    header_url: str | None = None
    source_url: str | None = None


def verify_url(url: str, expected_size: int, expected_sha: str, label: str,
               attempts: int = 4, insecure: bool = False) -> None:
    """Fetch one published URL and compare it with the bytes it is supposed to be.

    Used for destinations we do not serve ourselves: the release asset is on GitHub's CDN, which
    answers 502/504 often enough that an upload can look complete while the asset is momentarily
    unavailable. Retries are for that, not for hiding a mismatch — a wrong length or digest fails on
    the last attempt with the reason.
    """
    problem = ""
    for attempt in range(1, attempts + 1):
        try:
            body = fetch(f"{url}?cb={int(time.time())}{attempt}", insecure=insecure)
        except Exception as error:  # noqa: BLE001
            problem = str(error)
        else:
            if len(body) != expected_size:
                problem = f"served {len(body)} bytes, expected {expected_size}"
            elif hashlib.sha256(body).hexdigest() != expected_sha:
                problem = "served bytes differ from the published artifact"
            else:
                print(f"  verified {label} over the wire ({expected_size} bytes)")
                return
        if attempt < attempts:
            time.sleep(2)
    raise SystemExit(f"{label} failed verification: {problem}")


def source_document(info: dict, entry: dict, destination: Destination, notes: str) -> dict:
    """One document, generated from the staged artifact: version, build, size and sha256 all come
    from the entry, which was measured on the file that was just renamed into place."""
    base = destination.base_url.rstrip("/")
    version = entry["version"]
    build = entry["buildVersion"]
    bundle = str(info["CFBundleIdentifier"])
    document = {
        "name": SOURCE_NAME,
        "identifier": SOURCE_ID,
        "subtitle": "Your bots, on your phone",
        "description": (
            "Dunebot is the native client for your own bot host. Every bot (every profile) is reachable "
            "through one gateway; approvals, streaming replies and tool output appear in the "
            "conversation. Builds are unsigned and must be re-signed by your sideloading app."
        ),
        "iconURL": destination.icon_url or f"{base}/icon-512.png",
        "headerURL": destination.header_url or f"{base}/app-icon-1024.png",
        "tintColor": destination.tint,
        "featuredApps": [bundle],
        "apps": [{
            "name": SOURCE_NAME,
            "bundleIdentifier": bundle,
            "developerName": SOURCE_NAME,
            "subtitle": "Your bots, on your phone",
            "localizedDescription": (
                "Chats with every Dune bot, streaming replies, tool cards, inline approvals and "
                "per-device pairing."
            ),
            "iconURL": destination.icon_url or f"{base}/icon-512.png",
            "tintColor": destination.tint,
            "category": "utilities",
            "screenshots": [],
            # One entry, deliberately: the directory keeps only the newest IPA, so a longer history
            # would advertise sha256s for bytes that are no longer on disk.
            "versions": [entry],
            "appPermissions": {"entitlements": [], "privacy": {
                "NSCameraUsageDescription": "Scan the pairing code shown by your Dunebot host to connect this device.",
                "NSLocalNetworkUsageDescription": "Dunebot connects to your own bot host over your private network.",
            }},
        }],
        "news": [{
            "title": f"Dunebot {version} ({build})",
            "identifier": f"dunebot-{version}-{build}",
            "caption": notes or f"Build {build}",
            "date": entry["date"],
            "tintColor": destination.tint,
        }],
    }
    if destination.source_url:
        document["sourceURL"] = destination.source_url
    return document


def landing_page(base_url: str, version: str, build: str, ipa_name: str, ipa_size: int,
                 dmg_name: str | None, dmg_size: int | None) -> str:
    base = base_url.rstrip("/")
    items = [f"<li><a href='source.json'>source.json</a> — add this in your sideloading app</li>",
             f"<li><a href='{html.escape(ipa_name)}'>{html.escape(ipa_name)}</a> ({ipa_size // 1024} KB)</li>"]
    if dmg_name:
        items.append(f"<li><a href='{html.escape(dmg_name)}'>{html.escape(dmg_name)}</a>"
                     f" ({(dmg_size or 0) // 1024} KB)</li>")
        items.append(f"<li><a href='{html.escape(STABLE_DMG_ALIAS)}'>{html.escape(STABLE_DMG_ALIAS)}</a>"
                     " — same build, stable name</li>")
    return (
        f"<!doctype html><meta charset=utf-8><title>{SOURCE_NAME} builds</title>"
        "<body style='font:15px -apple-system,sans-serif;background:#1a1a1a;color:#dcdcdc;padding:28px'>"
        f"<h2 style='margin:0 0 4px'>{SOURCE_NAME} {html.escape(version)} ({html.escape(build)})</h2>"
        f"<p style='color:#979797'>Add <code>{base}/source.json</code> to your sideloading app.</p>"
        f"<ul>{''.join(items)}</ul></body>"
    )


def publish(directory: Path, base_url: str, ipa: Path, dmg: Path | None, notes: str,
            verify_wire: bool = True, insecure: bool = False,
            keep_dmg_alias: bool = True) -> dict:
    """Stage the artifacts, generate both manifests from them, then prove it over the wire."""
    info = read_ipa(ipa)
    version = safe_component(info["CFBundleShortVersionString"])
    build = safe_component(info["CFBundleVersion"])

    ipa_name = f"{SOURCE_NAME}-{version}-b{build}.ipa"
    staged_ipa = stage(ipa, directory, ipa_name)
    names = [ipa_name]
    size, sha = digest_of(staged_ipa)
    stamp = dt.datetime.fromtimestamp(staged_ipa.stat().st_mtime, dt.timezone.utc)
    print(f"  staged  {ipa_name}  ({size} bytes, sha256 {sha[:12]}…)")

    dmg_name: str | None = None
    dmg_size: int | None = None
    if dmg and dmg.is_file():
        dmg_name = f"{SOURCE_NAME}-macOS-{version}.dmg"
        staged_dmg = stage(dmg, directory, dmg_name)
        dmg_size, dmg_sha = digest_of(staged_dmg)
        names.append(dmg_name)
        print(f"  staged  {dmg_name}  ({dmg_size} bytes)")
        if keep_dmg_alias:
            stage(dmg, directory, STABLE_DMG_ALIAS)
            names.append(STABLE_DMG_ALIAS)

    entry = {
        "version": version,
        "buildVersion": build,
        "date": stamp.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "localizedDescription": notes or f"Build {build}.",
        "downloadURL": f"{base_url.rstrip('/')}/{ipa_name}",
        "size": size,
        "minOSVersion": str(info.get("MinimumOSVersion") or "17.0"),
        "sha256": sha,
    }
    document = source_document(info, entry, Destination(name="mirror", base_url=base_url), notes)
    payload = json.dumps(document, indent=2) + "\n"
    for manifest in MANIFEST_NAMES:
        write_atomic(directory / manifest, payload)
    written = [*MANIFEST_NAMES, "index.html"]
    if dmg_name:
        base = base_url.rstrip("/")
        dmg_url = f"{base}/{dmg_name}"
        write_atomic(directory / "appcast.xml",
                     appcast_document(entry, dmg_url, dmg_size, sparkle_signature(Path(staged_dmg)),
                                      notes, f"{base}/"))
        write_atomic(directory / "mac.json",
                     mac_feed_document(entry, dmg_url, dmg_size, dmg_sha, notes))
        written += list(FEED_NAMES)
    write_atomic(directory / "index.html",
                 landing_page(base_url, version, build, ipa_name, size, dmg_name, dmg_size))
    print("  wrote   " + ", ".join(written))

    if verify_wire:
        verify(directory, base_url, names, version, build, insecure=insecure)
    else:
        print("  skipped wire verification (--no-verify)")
    return document


def latest_artifacts(directory: Path) -> tuple[Path, Path | None]:
    """Newest IPA and DMG already in the directory, for a manifest repair that rebuilds nothing."""
    ipas = sorted(directory.glob(f"{SOURCE_NAME}-*.ipa"),
                  key=lambda p: p.stat().st_mtime)
    if not ipas:
        raise SystemExit(f"no {SOURCE_NAME}-*.ipa in {directory}")
    # The stable alias can share the newest mtime with the versioned copy. Exclude it so a repair
    # is deterministic and can never re-stamp the permanent alias as the "newest" build.
    dmgs = sorted((path for path in directory.glob(f"{SOURCE_NAME}-macOS-*.dmg")
                   if path.name != STABLE_DMG_ALIAS),
                  key=lambda p: p.stat().st_mtime)
    return ipas[-1], (dmgs[-1] if dmgs else None)


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument("--ipa", type=Path)
    parser.add_argument("--dmg", type=Path)
    parser.add_argument("--from-disk", action="store_true",
                        help="publish the newest artifacts already in --directory (a manifest repair)")
    parser.add_argument("--directory", type=Path, default=Path("/srv/dune-apps-dist"))
    # No default host: this tree is public, and a tailnet name baked into a released tool is both a
    # credential-shaped string for the secret scan and a URL that means nothing on anyone else's
    # machine. The publish that knows its host passes it; the CLI demands one.
    parser.add_argument("--base-url", default=os.environ.get("DUNEBOT_MIRROR_BASE_URL"))
    parser.add_argument("--notes", default="")
    parser.add_argument("--no-verify", action="store_true")
    parser.add_argument("--insecure", action="store_true",
                        help="skip TLS verification for the wire check (self-signed origins only)")
    args = parser.parse_args()

    if args.insecure:
        # Announced before the first request, on stderr, so it sits above whatever the publish
        # prints and cannot be missed in a build log. `unverified_context` repeats it only if the
        # flag somehow reached the fetch without passing here.
        _warn_insecure_once()

    if not args.base_url:
        parser.error("--base-url is required (or set DUNE_MIRROR_BASE_URL)")

    if args.from_disk:
        ipa, dmg = latest_artifacts(args.directory)
        print(f"  using   {ipa.name} + {dmg.name if dmg else 'no dmg'}")
    else:
        if not args.ipa:
            parser.error("--ipa is required unless --from-disk")
        ipa, dmg = args.ipa, args.dmg

    document = publish(args.directory, args.base_url, ipa, dmg, args.notes,
                       verify_wire=not args.no_verify, insecure=args.insecure)
    newest = document["apps"][0]["versions"][0]
    print()
    print(f"  published {newest['version']} ({newest['buildVersion']}) to {args.base_url.rstrip('/')}/")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

def verify_public_feeds(base_url: str, version: str, build: str, artifact_names: list[str],
                        manifests: tuple[str, ...] = (), attempts: int = 6,
                        interval: float = 30.0, elsewhere: tuple[str, ...] = ()) -> None:
    """§3.3: fetch the public feeds back over HTTPS and fail the publish if they disagree.

    Pages lags its commit by tens of seconds to minutes, so this retries — with the reason printed on
    every attempt, because "it worked after a while" and "it never worked" must not look the same in
    a log. Exhausted retries exit non-zero listing the refused URLs; there is no warn-and-continue.

    # `elsewhere` names artifacts this directory advertises without hosting: the downloads repo
    # carries the macOS image and the sideload source in one folder, while that source points at
    # the IPA on the GitHub release. Checking against `artifact_names` alone reported "names an
    # artifact this publish did not stage" on every publish that used --downloads-repo, after the
    # release had already been verified, so the last line of the output was wrong every time.
    """
    base = base_url.rstrip("/")
    problems: list[str] = []
    for attempt in range(1, attempts + 1):
        problems = []
        stamp = f"cb={int(time.time())}{attempt}"
        for name in artifact_names:
            url = f"{base}/{name}?{stamp}"
            try:
                status, length = fetch_length(url)
            except Exception as error:  # noqa: BLE001
                problems.append(f"{name}: {error}")
                continue
            if status != 200:
                problems.append(f"{name}: HTTP {status}")
        for feed in FEED_NAMES:
            try:
                text = fetch(f"{base}/{feed}?{stamp}").decode()
            except Exception as error:  # noqa: BLE001
                problems.append(f"{feed}: {error}")
                continue
            if feed == "appcast.xml":
                found = re.search(r"<sparkle:version>([^<]+)</sparkle:version>", text)
                if (found.group(1).strip() if found else "") != build:
                    problems.append(f"appcast.xml: build {(found.group(1).strip() if found else 'missing')}"
                                    f" != {build}")
                enclosure = re.search(r'url="([^"]+)"', text)
                named = enclosure.group(1).rsplit("/", 1)[-1] if enclosure else ""
                if named not in artifact_names:
                    problems.append(f"appcast.xml: enclosure names {named!r}")
                if 'sparkle:edSignature=""' in text or 'sparkle:edSignature=' not in text:
                    problems.append("appcast.xml: item carries no signature")
            else:
                try:
                    feed_doc = json.loads(text)
                except json.JSONDecodeError:
                    problems.append("mac.json: is not JSON")
                    continue
                if str(feed_doc.get("build")) != build or str(feed_doc.get("version")) != version:
                    problems.append(f"mac.json: advertises {feed_doc.get('version')} "
                                    f"({feed_doc.get('build')}), published {version} ({build})")
                feed_name = (feed_doc.get("url") or "").rsplit("/", 1)[-1]
                if feed_name not in artifact_names and feed_name not in elsewhere:
                    problems.append("mac.json: names an artifact this publish did not stage")
        for manifest in manifests:
            try:
                manifest_doc = json.loads(fetch(f"{base}/{manifest}?{stamp}").decode())
                newest = manifest_doc["apps"][0]["versions"][0]
            except Exception as error:  # noqa: BLE001
                problems.append(f"{manifest}: {error}")
                continue
            if str(newest.get("version")) != version or str(newest.get("buildVersion")) != build:
                problems.append(f"{manifest}: advertises {newest.get('version')} "
                                f"({newest.get('buildVersion')}), published {version} ({build})")
            advertised = (newest.get("downloadURL") or "").rsplit("/", 1)[-1]
            if advertised not in artifact_names and advertised not in elsewhere:
                problems.append(f"{manifest}: names an artifact this publish did not stage")
        if not problems:
            print(f"  verified {len(artifact_names)} artifact(s) + {len(FEED_NAMES)} feeds on the "
                  f"public origin (attempt {attempt})")
            return
        if attempt < attempts:
            print(f"  waiting {interval:g}s for the public origin: {'; '.join(problems[:2])}")
            time.sleep(interval)
    raise SystemExit("public feed verification failed:\n  " + "\n  ".join(problems))


def fetch_length(url: str, timeout: float = 60) -> tuple[int, int | None]:
    """HEAD `url`: status and Content-Length, without downloading a 10 MB image again."""
    request = urllib.request.Request(url, method="HEAD")
    with urllib.request.urlopen(request, timeout=timeout) as response:
        length = response.headers.get("Content-Length")
        return response.status, (int(length) if length is not None else None)
