"""The release tooling ships the Dunebot mark and names its artifacts for Dunebot.

Two defects this pins:

* `Tools/release/make_app_icon.py` drew the retired Dune face. It wrote *into both asset
  catalogues*, so a routine run silently put the old artwork back after the brand had replaced it.
  The icon writers are copiers now, and running one is a no-op against the committed bytes.
* artifact names, DMG volume titles, release/appcast titles and AltStore source names were typed
  into five scripts. They read `project.yml` through one helper instead, and no release tool may
  hardcode an artifact named `Dune-…`.

The tests that need real bytes run the copier into a temporary directory: the repository is never
written to from a test.
"""

from __future__ import annotations

import hashlib
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from _legacy import LEGACY_NAMES

ROOT = Path(__file__).resolve().parents[1]
RELEASE = ROOT / "Tools" / "release"
BRAND = ROOT / "docs" / "brand" / "icons"

sys.path.insert(0, str(RELEASE))
import make_app_icon  # noqa: E402  (the icon copier under test)
import product_name as brand_name  # noqa: E402  (the one name reader)


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class TheProductNameIsReadFromTheProject(unittest.TestCase):
    def test_project_yml_names_the_product(self) -> None:
        self.assertEqual(brand_name.product_name(), "Dunebot")

    def test_a_renamed_project_is_followed_without_editing_a_tool(self) -> None:
        # Proves this is derivation, not a constant that happens to match today's brand: a project
        # that displays another name must make every caller say that name.
        with tempfile.TemporaryDirectory() as scratch:
            project = Path(scratch) / "project.yml"
            project.write_text(
                "targets:\n  App:\n    info:\n      properties:\n"
                "        CFBundleDisplayName: Sandpiper\n        CFBundleName: Sandpiper\n"
                "    settings:\n      base:\n        PRODUCT_NAME: SandpiperBundle\n",
                encoding="utf-8",
            )
            self.assertEqual(brand_name.product_name(project), "Sandpiper")

    def test_a_project_without_a_display_name_falls_back_to_the_bundle_name(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            project = Path(scratch) / "project.yml"
            project.write_text("settings:\n  base:\n    PRODUCT_NAME: Dunebot\n", encoding="utf-8")
            self.assertEqual(brand_name.product_name(project), "Dunebot")


class TheIconCopierReproducesTheCommittedBytes(unittest.TestCase):
    """The copier's whole contract: the output *is* `docs/brand/icons`, byte for byte."""

    def setUp(self) -> None:
        self.assertTrue(BRAND.is_dir(), "the approved brand renders are the source of truth")

    def run_copier(self, out_root: Path, *extra: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(RELEASE / "make_app_icon.py"), "--out-root", str(out_root), *extra],
            capture_output=True, text=True, check=False,
        )

    def test_every_target_is_the_approved_render(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch)
            done = self.run_copier(out)
            self.assertEqual(done.returncode, 0, done.stderr)
            for render, targets in make_app_icon.PLAN.items():
                approved = BRAND / render
                self.assertTrue(approved.is_file(), f"no approved render {render}")
                for relative in targets:
                    produced = out / relative
                    self.assertTrue(produced.is_file(), f"the copier did not write {relative}")
                    self.assertEqual(sha256(produced), sha256(approved),
                                     f"{relative} is not the approved {render}")

    def test_a_second_run_changes_nothing(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            out = Path(scratch)
            self.assertEqual(self.run_copier(out).returncode, 0)
            first = {p.relative_to(out): sha256(p) for p in out.rglob("*.png")}
            again = self.run_copier(out)
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertIn("already up to date", again.stdout)
            second = {p.relative_to(out): sha256(p) for p in out.rglob("*.png")}
            self.assertEqual(first, second)

    def test_check_mode_agrees_with_the_committed_tree(self) -> None:
        done = self.run_copier(ROOT, "--check")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("match", done.stdout)

    def test_the_bundle_identifier_compatibility_script_is_a_copier_too(self) -> None:
        # `make-app-icons.py` used to draw a squircle and a compact glyph of its own. It must now
        # delegate, or an old note that names it regenerates the retired artwork.
        done = subprocess.run([sys.executable, str(RELEASE / "make-app-icons.py"), "--check"],
                              capture_output=True, text=True, check=False)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)


class NoScriptCanRegenerateTheRetiredArtwork(unittest.TestCase):
    """Any tool that touches an AppIcon set must be copying the brand, never drawing."""

    DRAWING = ("ImageDraw", "blob_mask", "squircle_mask", "bar_w, bar_h")

    def scripts_touching_icons(self) -> list[Path]:
        found = []
        for base in (ROOT / "Tools", ROOT / "scripts"):
            for path in base.rglob("*"):
                if path.suffix not in (".py", ".sh") or not path.is_file():
                    continue
                text = path.read_text(encoding="utf-8", errors="replace")
                if "AppIcon.appiconset" in text:
                    found.append(path)
        return found

    def test_the_only_icon_writers_copy_the_approved_brand(self) -> None:
        writers = self.scripts_touching_icons()
        self.assertTrue(writers, "expected at least the icon copier to name the catalogues")
        for path in writers:
            text = path.read_text(encoding="utf-8", errors="replace")
            self.assertIn("docs", text, f"{path.name} does not read from docs/brand")
            self.assertIn("brand", text, f"{path.name} does not read from docs/brand")
            for drawing in self.DRAWING:
                self.assertNotIn(drawing, text, f"{path.name} still draws: {drawing}")

    def test_the_retired_palette_is_gone(self) -> None:
        # `FACE_TOP`/`PLATE_TOP` were the old bot face's colours; a script that reintroduces them is
        # reintroducing the drawing.
        for path in self.scripts_touching_icons():
            text = path.read_text(encoding="utf-8", errors="replace")
            for retired in ("FACE_TOP", "PLATE_TOP", "EYE ="):
                self.assertNotIn(retired, text, f"{path.name} still carries the retired palette")


class ArtifactNamesAreDerivedAndNeverDune(unittest.TestCase):
    #: Every place a release is named or built. `.github/workflows` is included because the CI job
    #: produces the same artifacts as `build_on_mac.sh`.
    SCAN = (ROOT / "Tools", ROOT / "scripts", ROOT / "deploy", ROOT / ".github" / "workflows")

    def files(self) -> list[Path]:
        found = []
        for base in self.SCAN:
            for path in base.rglob("*"):
                if path.is_file() and path.suffix in (".py", ".sh", ".yml", ".yaml", ".service", ".plist"):
                    found.append(path)
        return found

    def test_no_release_artifact_is_named_dune(self) -> None:
        offenders = []
        for path in self.files():
            text = path.read_text(encoding="utf-8", errors="replace")
            for line_no, line in enumerate(text.splitlines(), 1):
                if re.search(r"Dune[-_]", line):
                    offenders.append(f"{path.relative_to(ROOT)}:{line_no}: {line.strip()}")
        self.assertEqual(offenders, [], "release artifacts must be named for the product:\n" +
                         "\n".join(offenders))

    def test_the_release_modules_share_one_name(self) -> None:
        import publish_dist
        import sync_store
        import publish_altstore

        self.assertEqual(publish_dist.SOURCE_NAME, "Dunebot")
        self.assertEqual(sync_store.SOURCE_NAME, publish_dist.SOURCE_NAME)
        self.assertEqual(publish_altstore.SOURCE_NAME, publish_dist.SOURCE_NAME)
        self.assertTrue(publish_dist.STABLE_DMG_ALIAS.startswith("Dunebot-"))

    def test_the_asset_template_uses_the_name_not_a_literal(self) -> None:
        text = (RELEASE / "publish_altstore.py").read_text(encoding="utf-8")
        self.assertIn('asset_name = f"{SOURCE_NAME}-', text)
        dist = (RELEASE / "publish_dist.py").read_text(encoding="utf-8")
        self.assertIn('ipa_name = f"{SOURCE_NAME}-{version}-b{build}.ipa"', dist)
        self.assertIn('dmg_name = f"{SOURCE_NAME}-macOS-{version}.dmg"', dist)

    def test_the_shell_builders_read_the_project_too(self) -> None:
        build = (RELEASE / "build_on_mac.sh").read_text(encoding="utf-8")
        self.assertIn('PRODUCT="$(python3 Tools/release/product_name.py)"', build)
        self.assertIn('hdiutil create -volname "$PRODUCT"', build)
        ci = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        self.assertIn("PRODUCT=$(python3 Tools/release/product_name.py)", ci)


# The retired daemon's names, built from the needles: this guard has to *spell* what it forbids, and
# building them is what keeps the file out of `test_no_legacy_name.py`'s ENGINE list.
OLD_DAEMON = LEGACY_NAMES[1] + "d"                  # the old binary and crate directory
OLD_UNIT = f"{OLD_DAEMON}.service"
OLD_PLIST = f"com.{OLD_DAEMON}.plist"
OLD_DOWNLOADS = LEGACY_NAMES[1] + "-downloads"      # the old public download repo
OLD_DAEMON_TOKENS = re.compile(rf"{OLD_DAEMON.upper()}_|{OLD_DAEMON}-v|{OLD_DAEMON}\.(service|prev|new)")


class TheDaemonIsDuned(unittest.TestCase):
    """The host service's own rename, where it surfaces in install and release tooling."""

    def test_the_crate_and_binary_are_duned(self) -> None:
        manifest = (ROOT / "duned" / "Cargo.toml").read_text(encoding="utf-8")
        self.assertIn('name = "duned"', manifest)
        self.assertIn('[package]\nname = "duned"', manifest)
        self.assertIn('[[bin]]\nname = "duned"', manifest)

    def test_the_service_units_are_duned(self) -> None:
        self.assertTrue((ROOT / "deploy" / "duned.service").is_file())
        self.assertTrue((ROOT / "deploy" / "com.duned.plist").is_file())
        self.assertFalse((ROOT / "deploy" / OLD_UNIT).exists())
        self.assertFalse((ROOT / "deploy" / OLD_PLIST).exists())
        unit = (ROOT / "deploy" / "duned.service").read_text(encoding="utf-8")
        self.assertIn("ExecStart=/opt/dune/bin/duned", unit)
        self.assertIn("EnvironmentFile=-/etc/dune/duned.env", unit)
        self.assertIn("ReadWritePaths=/var/lib/duned", unit)

    def test_the_installer_installs_duned(self) -> None:
        install = (ROOT / "setup" / "install.sh").read_text(encoding="utf-8")
        for needle in ("/opt/dune/bin/duned", "DUNED_PORT", "DUNE_HOME", "duned-v"):
            self.assertIn(needle, install)

    def test_no_release_tool_still_uses_the_old_daemon_names(self) -> None:
        offenders = []
        # `Tools/site` is the documentation-site generator: its body is prose owned by the docs
        # worker, not release tooling. Everything that installs or ships the daemon is covered.
        for base in (ROOT / "Tools", ROOT / "scripts", ROOT / "deploy"):
            for path in base.rglob("*"):
                if not path.is_file() or path.suffix in (".png", ".jpg", ".pyc"):
                    continue
                if "Tools/site" in path.as_posix():
                    continue
                text = path.read_text(encoding="utf-8", errors="replace")
                if OLD_DAEMON_TOKENS.search(text):
                    offenders.append(str(path.relative_to(ROOT)))
        self.assertEqual(offenders, [])

    def test_the_public_downloads_repo_is_the_dunebot_one(self) -> None:
        wrapper = (RELEASE / "publish_github.sh").read_text(encoding="utf-8")
        self.assertIn("macblizzard/dunebot-downloads", wrapper)
        for base in (ROOT / "Tools", ROOT / "scripts", ROOT / "deploy"):
            for path in base.rglob("*"):
                if not path.is_file() or path.suffix in (".png", ".jpg", ".pyc"):
                    continue
                self.assertNotIn(OLD_DOWNLOADS, path.read_text(encoding="utf-8", errors="replace"),
                                 f"{path.relative_to(ROOT)} still points at the old downloads repo")


if __name__ == "__main__":
    unittest.main()
