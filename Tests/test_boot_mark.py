"""The launch art is the product's own — and both apps ship it in the catalog they compile.

The splash used to be a face assembled in code from `HermeyMark.png`. The product is Dunebot now, and
the brand ships two pictures under `docs/brand/`: a portrait splash and a horizontal lockup. Both are
copied into `Apps/Shared/BrandAssets.xcassets` — the one catalog both apps compile — because
`Image(_:)` resolves through the *app's* catalog: `0.1.482` drew `Image("HermeyMark", bundle: .module)`,
the PNG was in the IPA inside `HermesApps_HermeyUI.bundle`, and the splash drew no mark at all, which
reads as "the boot screen does not show up".

Static checks, because the alternative is a ten-minute build per platform followed by a human noticing
an empty screen.
"""

import json
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
BOOT = (ROOT / "Sources" / "HermeyUI" / "BootScreen.swift").read_text(encoding="utf-8")
SHARED = ROOT / "Apps" / "Shared" / "BrandAssets.xcassets"
PROJECT = (ROOT / "project.yml").read_text(encoding="utf-8")

# The artwork's own pixels, from the PNG header: the splash is exactly the portrait iPhone it was
# drawn for, the lockup is exactly the aspect the launch view fits.
ARTWORK = {
    "DunebotSplash": (1290, 2796),
    "DunebotLockup": (1600, 460),
}


def png_size(path: pathlib.Path) -> tuple[int, int]:
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"{path.name} is not a PNG"
    return int.from_bytes(data[16:20], "big"), int.from_bytes(data[20:24], "big")


class TheLaunchArtIsInTheCatalogBothAppsCompile(unittest.TestCase):
    def test_both_catalogs_come_from_the_shared_one(self) -> None:
        self.assertEqual(PROJECT.count("Apps/Shared/BrandAssets.xcassets"), 2,
                         "the shared catalog must be a source of both the Mac and the iOS target")

    def test_every_launch_image_is_an_imageset_with_its_own_png(self) -> None:
        for name, size in ARTWORK.items():
            directory = SHARED / f"{name}.imageset"
            self.assertTrue(directory.is_dir(), f"{name}.imageset is missing from the shared catalog")
            png = directory / f"{name}.png"
            self.assertTrue(png.is_file(), f"{name}.png is missing from its imageset")
            self.assertEqual(png_size(png), size, f"{name}.png is not the artwork the brand ships")
            contents = json.loads((directory / "Contents.json").read_text(encoding="utf-8"))
            names = [image.get("filename") for image in contents["images"]]
            self.assertIn(f"{name}.png", names,
                          f"{name}.imageset's Contents.json does not list its own PNG")
            self.assertEqual(contents.get("properties", {}).get("template-rendering-intent"), "original",
                             "the artwork is colour, not a template to be tinted")

    def test_the_brand_sources_are_the_files_that_were_copied(self) -> None:
        # A copy that drifted from `docs/brand/` is a second version of the brand; these are the
        # approved masters and the catalog holds them byte for byte.
        for name, source in (("DunebotSplash", "splash-1290x2796.png"),
                             ("DunebotLockup", "lockup-horizontal.png")):
            self.assertEqual((SHARED / f"{name}.imageset" / f"{name}.png").read_bytes(),
                             (ROOT / "docs" / "brand" / source).read_bytes(),
                             f"{name}.png has drifted from docs/brand/{source}")


class TheBootScreenDrawsThatArtwork(unittest.TestCase):
    def test_the_phone_gets_the_splash_and_the_mac_the_lockup(self) -> None:
        # One picture per platform: each lives in its own branch of the platform switch, so a phone
        # can never draw the Mac's landscape lockup (or the Mac a portrait splash) by accident.
        body = BOOT.split("public var body: some View {", 1)[1]
        self.assertIn("#if os(iOS)", body)
        self.assertIn("splash", body.split("#if os(iOS)", 1)[1].split("#else", 1)[0])
        self.assertIn("lockup", body.split("#else", 1)[1].split("#endif", 1)[0])
        splash = BOOT.split("private var splash: some View {", 1)[1].split("private var lockup", 1)[0]
        lockup = BOOT.split("private var lockup: some View {", 1)[1]
        self.assertIn('Image("DunebotSplash")', splash)
        self.assertIn('Image("DunebotLockup")', lockup)

    def test_the_image_is_read_from_the_app_catalog_not_a_package_bundle(self) -> None:
        self.assertNotIn("bundle: .module", BOOT,
                         "the image loader cannot see a package resource bundle by name")

    def test_no_bot_face_is_drawn_at_launch(self) -> None:
        self.assertNotIn("BotAvatarView(", BOOT,
                         "a bot's identity-derived body is not the brand artwork")

    def test_the_splash_fills_and_the_lockup_is_never_stretched(self) -> None:
        self.assertIn(".aspectRatio(contentMode: .fill)", BOOT, "the splash fills the screen")
        self.assertIn(".clipped()", BOOT, "…and is clipped rather than letterboxed")
        self.assertIn(".aspectRatio(contentMode: .fit)", BOOT, "the lockup is drawn whole")
        self.assertIn("artworkWidth", BOOT)


if __name__ == "__main__":
    unittest.main()
