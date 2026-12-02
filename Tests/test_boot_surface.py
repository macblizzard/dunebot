"""The boot surface is one continuous colour, measured in the pixels rather than by eye.

The Mac's boot screen used to show the Dunebot lockup as a rounded navy tile on a near-black page:
the view painted the theme's canvas (`#0A0A0A`, Midnight) while the artwork's own field is the
brand's `night` (`#0B1020`, baked into `docs/brand/lockup-horizontal.png` at every pixel of its flat
area). The same baked field sat on the iOS splash's gradient, whose far corners darken to `#080B14`,
and on the static launch screen, which carried the canvas too — three colours at one edge.

The fix is one token for the boot surface — the brand's `night` — painted by the page wherever the
artwork appears, with the artwork's field equal to it (the app icon keeps its tile; a boot surface
never shows one). These tests read the actual PNG pixels with a small stdlib PNG decoder, because
the alternative is a ten-minute build per platform followed by a person noticing the box.

What "continuous" means here, measurably:
  * the border ring of every boot/splash PNG is exactly the token (or fully transparent) — a tile
    edge cannot exist, because the outermost pixels cannot differ from the page;
  * no single colour other than the token covers 10 % or more of a boot/splash PNG — a baked
    background (the old lockup field was 91 % of its image) cannot hide at a size that reads as a
    field. The splash's horizon glow is a gradient: no band of it reaches 10 %, and its far field is
    flat token;
  * the same token is declared once per surface: brand tokens, the Swift token, the launch-screen
    colour asset, the web app's first paint and `brand.md` must all name the same value.
"""

from __future__ import annotations

import json
import pathlib
import re
import struct
import unittest
import zlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
BRAND = ROOT / "docs" / "brand"
SHARED = ROOT / "Apps" / "Shared" / "BrandAssets.xcassets"
TOKEN_HEX = "#0B1020"
TOKEN = (0x0B, 0x10, 0x20)

TOKENS_JSON = BRAND / "tokens.json"
TOKENS_CSS = BRAND / "tokens.css"
BRAND_MD = BRAND / "brand.md"
WEB_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
WEB_MARK = ROOT / "duned" / "assets" / "web" / "mark.svg"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
BOOT_SCREEN = ROOT / "Sources" / "DuneUI" / "BootScreen.swift"
FIRST_RUN = ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationPane.swift"
LAUNCH_COLOUR = ROOT / "Apps" / "DuneMobile" / "Assets.xcassets" / "LaunchBackground.colorset" / "Contents.json"

#: The boot/splash artwork: the masters under `docs/brand/` and the copies the apps compile.
BOOT_ART = (
    ("splash-1290x2796.png", "DunebotSplash.imageset", "DunebotSplash.png"),
    ("lockup-horizontal.png", "DunebotLockup.imageset", "DunebotLockup.png"),
)


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


def hex_of(text: str, pattern: str) -> str:
    """The one hex colour in `text` matching `pattern`, upper case without the `#`."""
    match = re.search(pattern, text)
    if match is None:
        raise AssertionError(f"nothing matched {pattern!r}")
    return match.group(1).upper()


# ---------------------------------------------------------------------------
# The PNG decoder. Pure stdlib, so the guard measures pixels anywhere the suite
# runs (CI installs nothing beyond Python). It supports what the brand renders
# are: 8-bit, non-interlaced RGB and RGBA. Verified against Pillow, ImageMagick
# and ffmpeg on this repository's artwork before being trusted here.
# ---------------------------------------------------------------------------

_DECODED: dict[str, tuple[int, int, int, list[bytes]]] = {}


def decode_png(path: pathlib.Path) -> tuple[int, int, int, list[bytes]]:
    """Decode `path` to (width, height, bytes-per-pixel, rows of raw pixel bytes).

    Results are cached per path within the run: two tests measuring the same artwork measure it
    once. The cache is only a run's-worth of numbers — the pixels on disk stay the source of truth,
    and a changed file gets a fresh decode on the next run.
    """
    key = f"{path}:{path.stat().st_mtime_ns}:{path.stat().st_size}"
    if key in _DECODED:
        return _DECODED[key]
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"{path.name} is not a PNG"
    position, idat, width, height, colour_type = 8, b"", 0, 0, 0
    while position < len(data):
        length = struct.unpack(">I", data[position:position + 4])[0]
        kind = data[position + 4:position + 8]
        if kind == b"IHDR":
            width, height, depth, colour_type, _, _, interlace = struct.unpack(
                ">IIBBBBB", data[position + 8:position + 21])
            assert depth == 8 and interlace == 0 and colour_type in (2, 6), (
                f"{path.name}: unsupported PNG shape "
                f"(depth {depth}, colour type {colour_type}, interlace {interlace})")
        elif kind == b"IDAT":
            idat += data[position + 8:position + 8 + length]
        position += 12 + length
    raw = zlib.decompress(idat)
    bpp = 3 if colour_type == 2 else 4
    stride = width * bpp

    rows: list[bytes] = []
    previous = bytes(stride)
    offset = 0
    for _ in range(height):
        kind = raw[offset]
        row = raw[offset + 1:offset + 1 + stride]
        offset += stride + 1
        if kind == 0:
            current = row
        elif kind == 2:
            # Up: add the row above, byte by byte. The 16-bit lanes keep the sums under a byte
            # wide so a big-int add cannot carry between them, which keeps this off the slow path.
            doubled = 2 * stride
            spread_self = bytearray(doubled)
            spread_self[0::2] = row
            spread_prior = bytearray(doubled)
            spread_prior[0::2] = previous
            lanes = (int.from_bytes(spread_self, "little")
                     + int.from_bytes(spread_prior, "little")).to_bytes(doubled, "little")
            current = lanes[0::2]
        elif kind in (1, 3, 4):
            recovered = bytearray(row)
            for index in range(stride):
                left = recovered[index - bpp] if index >= bpp else 0
                above = previous[index]
                above_left = previous[index - bpp] if index >= bpp else 0
                value = recovered[index]
                if kind == 1:
                    recovered[index] = (value + left) & 0xFF
                elif kind == 3:
                    recovered[index] = (value + ((left + above) >> 1)) & 0xFF
                else:
                    total = left + above - above_left
                    pa, pb, pc = abs(total - left), abs(total - above), abs(total - above_left)
                    nearest = (left if (pa <= pb and pa <= pc)
                               else (above if pb <= pc else above_left))
                    recovered[index] = (value + nearest) & 0xFF
            current = bytes(recovered)
        else:
            raise AssertionError(f"{path.name}: unknown PNG filter {kind}")
        rows.append(current)
        previous = current
    result = (width, height, bpp, rows)
    _DECODED[key] = result
    return result


def border_ring(width: int, height: int, bpp: int, rows: list[bytes], depth: int = 2) -> list[tuple[int, ...]]:
    """The `depth`-pixel ring along every edge: where a tile edge would have to show."""
    ring: list[tuple[int, ...]] = []
    for y in list(range(depth)) + list(range(height - depth, height)):
        row = rows[y]
        ring.extend(tuple(row[x * bpp:(x + 1) * bpp]) for x in range(width))
    for x in list(range(depth)) + list(range(width - depth, width)):
        for y in range(height):
            row = rows[y]
            ring.append(tuple(row[x * bpp:(x + 1) * bpp]))
    return ring


def sampled_colours(width: int, height: int, bpp: int, rows: list[bytes]) -> dict[tuple[int, ...], int]:
    """Colour coverage on a 1-in-3 grid of rows and columns (enough for a ≥10 % claim)."""
    counts: dict[tuple[int, ...], int] = {}
    for y in range(0, height, 3):
        row = rows[y]
        for x in range(0, width, 3):
            colour = tuple(row[x * bpp:(x + 1) * bpp])
            counts[colour] = counts.get(colour, 0) + 1
    return counts


def channel_error(colour: tuple[int, ...], token: tuple[int, ...]) -> int:
    return max(abs(colour[i] - token[i]) for i in range(3))


def is_transparent(colour: tuple[int, ...]) -> bool:
    return len(colour) == 4 and colour[3] <= 1


class TheBootSurfaceIsOneToken(unittest.TestCase):
    """Every declaration of the boot surface names the same value: the brand's `night`."""

    def test_the_brand_tokens_declare_night(self) -> None:
        self.assertEqual(json.loads(read(TOKENS_JSON))["color"]["night"], TOKEN_HEX)
        self.assertIn(f"--db-night: {TOKEN_HEX};", read(TOKENS_CSS))

    def test_the_swift_token_is_night(self) -> None:
        source = read(TOKENS_SWIFT)
        self.assertEqual(hex_of(source, r"bootSurface = Color\(hex: 0x([0-9A-Fa-f]{6})\)"),
                         TOKEN_HEX.lstrip("#"))
        self.assertIn("bootSurface", source, "the boot surface is a named token, not a literal")

    def test_the_static_launch_screen_is_night(self) -> None:
        asset = json.loads(read(LAUNCH_COLOUR))
        components = asset["colors"][0]["color"]["components"]
        declared = "".join(str(components[channel]).replace("0x", "")
                           for channel in ("red", "green", "blue"))
        self.assertEqual(declared.upper(), TOKEN_HEX.lstrip("#"))

    def test_the_brand_doc_names_the_boot_token(self) -> None:
        doc = read(BRAND_MD)
        self.assertIn(TOKEN_HEX, doc)
        self.assertRegex(doc, r"(?i)no boot or splash asset may bake any\s+other background")


class TheBootViewsPaintIt(unittest.TestCase):
    """The views that show the artwork paint the token behind it — never a theme canvas."""

    def test_the_boot_screen_fills_with_the_token(self) -> None:
        source = read(BOOT_SCREEN)
        body = source.split("public var body: some View", 1)[1]
        self.assertIn("Tokens.bootSurface", body,
                      "the boot screen's fill is the boot surface token")
        self.assertNotIn("Tokens.canvas", body,
                         "a theme canvas is the mismatched box the artwork sits on")

    def test_the_first_run_state_is_a_boot_surface_too(self) -> None:
        # The Mac's first-run pane draws the same lockup the launch screen does, so it paints the
        # same surface behind it. Its paired states have no artwork and keep the theme's canvas.
        source = read(FIRST_RUN)
        self.assertIn("Tokens.bootSurface", source)
        self.assertIn(".background(store.isPaired ? Tokens.canvas : Tokens.bootSurface)", source,
                      "the pane's background picks the boot surface exactly when the lockup shows")

    def test_the_boot_screen_draws_no_plate_around_the_artwork(self) -> None:
        # A rounded clip or a card behind the lockup is a tile by another name: the artwork's field
        # already is the boot surface, so there is nothing to clip and nothing to plate.
        source = read(BOOT_SCREEN)
        lockup = source.split("private var lockup: some View", 1)[1].split("#endif", 1)[0]
        self.assertNotIn("clipShape", lockup)
        self.assertNotIn("background(", lockup)
        self.assertNotIn("RoundedRectangle", lockup)


class TheLaunchArtCarriesNoOtherBackground(unittest.TestCase):
    """The pixels: no boot/splash asset can put a second colour at its own edge."""

    def test_every_boot_artwork_is_continuous_with_the_token(self) -> None:
        for master, imageset, copy in BOOT_ART:
            # The catalog copy must be the master, and is then covered by the master's own
            # measurement — decoding the same bytes twice measures nothing twice.
            self.assertEqual((BRAND / master).read_bytes(), (SHARED / imageset / copy).read_bytes(),
                             f"{copy} has drifted from docs/brand/{master}")
            for path in (BRAND / master,):
                with self.subTest(asset=str(path.relative_to(ROOT))):
                    width, height, bpp, rows = decode_png(path)
                    ring = border_ring(width, height, bpp, rows)
                    opaque = [colour for colour in ring if not is_transparent(colour)]
                    self.assertTrue(opaque, f"{path.name} has no opaque pixels to measure")
                    worst = max(channel_error(colour, TOKEN) for colour in opaque)
                    self.assertLessEqual(worst, 1,
                                         f"{path.name}: the border ring is not the boot surface — "
                                         f"worst channel error {worst} against {TOKEN_HEX}")

                    coverage = sampled_colours(width, height, bpp, rows)
                    total = sum(coverage.values())
                    mode, mode_count = max(coverage.items(), key=lambda item: item[1])
                    self.assertLessEqual(channel_error(mode, TOKEN), 1,
                                         f"{path.name}: the most common colour is "
                                         f"#{mode[0]:02X}{mode[1]:02X}{mode[2]:02X}, not {TOKEN_HEX}")
                    for colour, count in coverage.items():
                        share = count / total
                        if share < 0.10 or channel_error(colour, TOKEN) <= 1 or is_transparent(colour):
                            continue
                        self.fail(
                            f"{path.name}: #{colour[0]:02X}{colour[1]:02X}{colour[2]:02X} covers "
                            f"{share:.1%} of the image — a baked background that is not {TOKEN_HEX}")

    def test_the_splash_glow_is_confined_to_the_field(self) -> None:
        # The splash's horizon glow is artwork, not background: it must end before the edges, which
        # is what the border-ring check enforces. This test pins the glow still exists — a flat
        # token-only splash would be a different picture than the brand's.
        width, height, bpp, rows = decode_png(BRAND / "splash-1290x2796.png")
        coverage = sampled_colours(width, height, bpp, rows)
        total = sum(coverage.values())
        glow = [colour for colour, count in coverage.items()
                if channel_error(colour, TOKEN) > 8 and count / total > 0.001]
        self.assertTrue(glow, "the splash no longer carries its horizon glow")


class TheWebMarkKeepsTheBootField(unittest.TestCase):
    """The web page's chrome is a theme palette; the mark it draws keeps the brand's field.

    This class used to assert that the whole page painted `night`. It does not any more, and that is
    the change `docs/WEB_PARITY.md` records under *The eight themes*: the page is the app's chrome, so
    it wears the theme the app wears (`duned/assets/web/app.css`, one block per palette, checked by
    `Tests/test_web_themes.py`), while `night` stays where the artwork bakes it — in the mark itself,
    which is what this file's own field assertion is about. Midnight, the default, paints the same
    `#0A0A0A` the Mac's canvas does.
    """

    def test_the_page_wears_a_theme_not_a_brand_colour(self) -> None:
        css = read(WEB_CSS)
        body = css.split("\nbody {", 1)[1].split("}", 1)[0]
        self.assertIn("background: var(--db-canvas);", body,
                      "the web page's field is a theme's canvas, as the apps' conversation pane is")
        self.assertNotIn(TOKEN_HEX, css,
                         "`night` is the artwork's field; the page's chrome is a palette's")

    def test_the_web_mark_bakes_the_token_or_nothing(self) -> None:
        # `mark.svg` is the web app's mark, favicon included; its field may be the boot surface's
        # own value or transparent, never a second navy.
        svg = read(WEB_MARK)
        for fill in re.findall(r"<rect[^>]*fill=\"#([0-9A-Fa-f]{6})\"", svg):
            self.assertEqual(fill.upper(), TOKEN_HEX.lstrip("#"),
                             "the web mark's field is a second navy on the boot surface")


if __name__ == "__main__":
    unittest.main()
