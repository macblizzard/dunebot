"""The web app's stylesheet and scripts can be replaced from the volume, without an image rebuild.

The compiled bytes stay the default; `<home>/web/<name>` wins when it exists. That is a promise
about two surfaces at once — the handler that answers a request, and the deploy script that needs to
know what is in force — so this file pins the parts a reader can check without a daemon:

* the three overridable names are the stylesheet and the two scripts, and nothing else;
* the lookup is under `<home>/web`, and the module never creates or writes it (an empty directory
  must change no byte served, and a host without one must gain nothing);
* an answer carries an `ETag` from mtime + size, `Cache-Control: no-cache`, and the
  `X-Dunebot-Asset: volume|compiled` header that proves which copy answered;
* a file is read whole and swapped only when its stamp is stable, so half a write is never served;
* the asset handler consults the overrides, and `POST /v1/web/assets/reload` exists, requires a
  credential, and answers `{reloaded, source}`;
* `docs/WEB-APP.md` documents the two paths, the header, the route and the rule that an override is
  a fast lane for a fix — the change still belongs in the repo and the next image.

The Rust tests in `duned/src/web/overrides.rs` and `duned/src/web/tests.rs` prove the behaviour
against a real filesystem and a real listener; this one keeps the contract from being edited away.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD = WEB / "mod.rs"
ASSETS = WEB / "assets.rs"
OVERRIDES = WEB / "overrides.rs"
DOC = ROOT / "docs" / "WEB-APP.md"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with its `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def handler_body(source: str, name: str) -> str:
    """The body of `async fn name(…)`, from its declaration to its top-level closing brace.

    rustfmt puts a handler's closing brace at column 0, so the next `\\n}\\n` is the end — safer
    than counting braces across a module that holds strings, comments and other functions.
    """
    start = source.index(f"async fn {name}(")
    end = source.index("\n}\n", start)
    return source[start : end + 3]


class TheOverridableSetIsTheStylesheetAndTheScripts(unittest.TestCase):
    def test_the_three_names_are_exactly_css_and_the_two_scripts(self) -> None:
        table = read(ASSETS)
        self.assertIn("pub const OVERRIDABLE:", table)
        names = re.findall(r'\("([a-z0-9.-]+)", (CSS|JS|BLOCKS_JS),', table)
        self.assertEqual(
            names,
            [("app.css", "CSS"), ("app.js", "JS"), ("blocks.js", "BLOCKS_JS")],
            "the override lane is the stylesheet and the two scripts",
        )
        # The brand marks stay compiled: an SVG is not a fix lane.
        self.assertNotIn("mark.svg\", MARK", table)
        self.assertNotIn("mark-blink.svg\", MARK_BLINK", table.split("pub const OVERRIDABLE:")[1])

    def test_each_name_carries_its_content_type(self) -> None:
        table = read(ASSETS).split("pub const OVERRIDABLE:")[1].split("];")[0]
        self.assertIn('"text/css; charset=utf-8"', table)
        self.assertEqual(table.count('"text/javascript; charset=utf-8"'), 2)


class TheLookupIsUnderHomeWebAndWritesNothing(unittest.TestCase):
    def setUp(self) -> None:
        # Production only: the tests in this module write their own scratch directories, and a
        # guard that read them would call the module a writer.
        production = read(OVERRIDES).split("\n#[cfg(test)]\nmod tests")[0]
        self.source = code(production)

    def test_the_path_is_home_web(self) -> None:
        self.assertIn('home: PathBuf', self.source)
        self.assertIn('Self {\n            root: home.join("web")', self.source)

    def test_nothing_creates_or_writes_the_directory(self) -> None:
        for forbidden in [
            "create_dir",
            "fs::write",
            "write_all",
            "File::create",
            "OpenOptions",
            "copy(",
            "rename(",
        ]:
            self.assertNotIn(
                forbidden,
                self.source,
                f"overrides.rs must never write: found {forbidden}",
            )

    def test_the_stamp_is_mtime_and_size(self) -> None:
        self.assertIn("struct Stamp", self.source)
        self.assertIn("len: u64", self.source)
        self.assertIn("mtime_ns: u128", self.source)

    def test_a_file_is_read_whole_and_swapped_only_when_stable(self) -> None:
        self.assertIn("fn read_whole(", self.source)
        self.assertIn("bytes.len() as u64 == after.len", self.source)
        # The stat-after-read is the half-written guard: without it a torn read is served.
        self.assertIn("let before = stamp_of(path)?;", self.source)
        self.assertIn("let after = stamp_of(path)?;", self.source)

    def test_a_missing_file_falls_back_to_the_compiled_bytes(self) -> None:
        self.assertIn("Bytes::from_static(compiled.as_bytes())", self.source)
        self.assertIn("volume: false", self.source)

    def test_an_answer_carries_the_validator_and_the_source_header(self) -> None:
        self.assertIn('pub const SOURCE_HEADER: &str = "x-dunebot-asset"', self.source)
        self.assertIn('const VOLUME: &str = "volume"', self.source)
        self.assertIn('const COMPILED: &str = "compiled"', self.source)
        self.assertIn('HeaderValue::from_static("no-cache")', self.source)
        self.assertIn("header::ETAG", self.source)
        self.assertIn("header::IF_NONE_MATCH", self.source)
        self.assertIn("StatusCode::NOT_MODIFIED", self.source)

    def test_the_etag_is_built_from_mtime_and_size(self) -> None:
        self.assertIn('etag: format!("\\"{:x}-{:x}\\"", stamp.mtime_ns, stamp.len)', self.source)

    def test_boot_warms_and_the_reload_route_re_statues(self) -> None:
        self.assertIn("pub fn warm(&self)", self.source)
        self.assertIn("pub fn reload(&self) -> Reloaded", self.source)
        self.assertIn("pub struct Reloaded", self.source)
        self.assertIn("pub names: Vec<&'static str>", self.source)
        self.assertIn('pub source: &\'static str', self.source)


class TheHandlerAndTheRouteAreWired(unittest.TestCase):
    def setUp(self) -> None:
        self.source = code(read(MOD))

    def test_the_web_holds_the_overrides_and_warms_them_at_boot(self) -> None:
        self.assertIn("pub overrides: overrides::Overrides", self.source)
        self.assertIn("Overrides::in_home(home.clone())", self.source)
        self.assertIn("overrides.warm();", self.source)

    def test_the_asset_handler_asks_the_overrides_first(self) -> None:
        body = handler_body(self.source, "asset")
        self.assertIn("web.overrides.answer(&file)", body)
        self.assertLess(
            body.index("overrides.answer"),
            body.index("assets::get"),
            "an override must win over the compiled copy",
        )

    def test_the_reload_route_exists_and_requires_a_credential(self) -> None:
        self.assertIn('"/v1/web/assets/reload"', self.source)
        body = handler_body(self.source, "reload_asset_overrides")
        self.assertIn("crate::routes::require_device(&web.app, &headers)", body)
        # A loopback caller is allowed, but only when a proxy did not forward it.
        self.assertIn("crate::routes::is_loopback(&peer)", body)
        self.assertIn("crate::routes::proxied(&headers)", body)
        self.assertIn('"reloaded": reloaded.names', body)
        self.assertIn('"source": reloaded.source', body)


class TheDocumentNamesTheLane(unittest.TestCase):
    def setUp(self) -> None:
        self.doc = read(DOC)

    def test_the_paths_the_header_and_the_route_are_documented(self) -> None:
        for mentioned in [
            "<home>/web/app.css",
            "/data/web/app.css",
            "<home>/web/app.js",
            "<home>/web/blocks.js",
            "X-Dunebot-Asset",
            "/v1/web/assets/reload",
            "no-cache",
            "ETag",
        ]:
            self.assertIn(mentioned, self.doc, f"docs/WEB-APP.md does not name {mentioned}")

    def test_the_fast_lane_rule_is_written_down(self) -> None:
        self.assertIn("fast lane", self.doc.lower())
        self.assertIn("still belongs in the repo", self.doc)
        self.assertIn("Nothing here writes", self.doc)


if __name__ == "__main__":
    unittest.main()
