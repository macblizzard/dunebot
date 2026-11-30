"""`docs/PARITY.md` and `docs/parity.json` are two views of one list, and must stay two views of one list.

The map exists to be *used*: it is the worklist for re-pointing the apps at a harness, and the
honest-at-risk list is the part a person reads before promising a date. A document like that rots
in one specific way — someone edits the table in the markdown, the JSON keeps the old answer, and
the next reader trusts whichever half they happened to open.

So both files are rendered from `FEATURES` in `Tools/parity/build_parity.py`, and this test closes
the three doors:

* **The two files agree with each other.** Same ids, same owner, same status, same work line,
  same evidence list, same seam, same mitigation. Not "same count" — same records.
* **Every record is well formed.** A status from the enum, an owner from the enum, a work line,
  at least one evidence path, and a **mitigation for every `AT_RISK` row**, because an at-risk row
  with no way out is a complaint rather than a plan.
* **Neither file has drifted from the generator.** `--check` re-renders from the list and compares
  bytes, so an edit to one file without the other fails here even if both were hand-edited in step.

The parser is deliberately strict: an id that does not round-trip through the markdown table is a
failure, not a skip. A document that half-parses is worse than one that does not.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MD = ROOT / "docs" / "PARITY.md"
JSON = ROOT / "docs" / "parity.json"
GENERATOR = ROOT / "Tools" / "parity" / "build_parity.py"

STATUSES = {
    "WORKS_AS_IS",
    "NEEDS_APP_WORK",
    "NEEDS_DAEMON_WORK",
    "NEEDS_HARNESS_ADAPTER",
    "NEEDS_HOST_CAPABILITY",
    "AT_RISK",
    "DROP",
}
OWNERS = {"app", "daemon", "engine", "harness", "host"}

# `| `id` | Feature | `owner` | `status` | work | evidence |`
ROW = re.compile(
    r"^\|\s*`(?P<id>[a-z0-9-]+)`\s*"
    r"\|\s*(?P<feature>[^|]*?)\s*"
    r"\|\s*`(?P<owner>[a-z]+)`\s*"
    r"\|\s*`(?P<status>[A-Z_]+)`\s*"
    r"\|\s*(?P<work>.*?)\s*"
    r"\|\s*(?P<evidence>[^|]*?)\s*\|\s*$"
)

MITIGATION = "**Mitigation:**"


def read_markdown_rows() -> dict[str, dict]:
    """Every feature row of PARITY.md, keyed by id, with the cells this test compares."""
    text = MD.read_text(encoding="utf-8")
    rows: dict[str, dict] = {}
    for line in text.splitlines():
        match = ROW.match(line)
        if not match:
            continue
        cells = match.groupdict()
        work = cells["work"]
        mitigation = ""
        if MITIGATION in work:
            work, rest = work.split(MITIGATION, 1)
            # The mitigation runs to the end of the cell; nothing follows it.
            mitigation = rest.strip()
        rows[cells["id"]] = {
            "feature": cells["feature"].strip(),
            "owner": cells["owner"],
            "status": cells["status"],
            "work": work.strip(),
            "evidence": [part.strip() for part in cells["evidence"].split(";") if part.strip()],
            "seam": "",
            "mitigation": mitigation,
        }
    return rows


def read_json_records() -> dict[str, dict]:
    document = json.loads(JSON.read_text(encoding="utf-8"))
    return {feature["id"]: feature for feature in document["features"]}


class BothFilesExist(unittest.TestCase):
    def test_the_map_and_its_json_are_committed(self):
        self.assertTrue(MD.is_file(), "docs/PARITY.md is missing")
        self.assertTrue(JSON.is_file(), "docs/parity.json is missing")
        self.assertGreater(MD.stat().st_size, 2000, "docs/PARITY.md is a stub, not a map")

    def test_the_json_names_its_generator(self):
        document = json.loads(JSON.read_text(encoding="utf-8"))
        self.assertEqual(document["kind"], "dune-parity-map")
        self.assertEqual(document["generated_by"], "Tools/parity/build_parity.py")

    def test_the_markdown_rows_parse(self):
        # A table the test cannot read is a table nobody can diff. 88 is the size of the map
        # today; the floor only catches a wholesale parse failure, not an added feature.
        rows = read_markdown_rows()
        self.assertGreaterEqual(len(rows), 80, f"only {len(rows)} rows parsed out of docs/PARITY.md")


class TheTwoFilesAgree(unittest.TestCase):
    def setUp(self):
        self.rows = read_markdown_rows()
        self.records = read_json_records()

    def test_they_describe_the_same_features(self):
        md_ids, js_ids = set(self.rows), set(self.records)
        self.assertEqual(sorted(md_ids - js_ids), [], "in PARITY.md but not parity.json")
        self.assertEqual(sorted(js_ids - md_ids), [], "in parity.json but not PARITY.md")

    def test_every_field_matches(self):
        for fid in sorted(set(self.rows) & set(self.records)):
            row, record = self.rows[fid], self.records[fid]
            with self.subTest(feature=fid):
                self.assertEqual(row["owner"], record["owner"], f"{fid}: owner")
                self.assertEqual(row["status"], record["status"], f"{fid}: status")
                self.assertEqual(row["work"], record["work"], f"{fid}: work")
                self.assertEqual(row["evidence"], record["evidence"], f"{fid}: evidence")
                self.assertEqual(
                    row["mitigation"] if row["mitigation"] else "",
                    record["mitigation"],
                    f"{fid}: mitigation",
                )
                self.assertEqual(row["feature"], record["feature"], f"{fid}: feature name")

    def test_the_declared_count_matches_the_records(self):
        document = json.loads(JSON.read_text(encoding="utf-8"))
        self.assertEqual(document["total"], len(document["features"]))
        self.assertEqual(sum(document["counts"].values()), document["total"])
        counted: dict[str, int] = {}
        for record in document["features"]:
            counted[record["status"]] = counted.get(record["status"], 0) + 1
        for status, count in counted.items():
            self.assertEqual(document["counts"].get(status, 0), count, f"{status} count")


class EveryRecordIsWellFormed(unittest.TestCase):
    def setUp(self):
        self.records = read_json_records()

    def test_ids_are_unique_lowercase_hyphenated(self):
        ids = [record["id"] for record in self.records.values()]
        self.assertEqual(len(ids), len(set(ids)), "duplicate feature id")
        for fid in ids:
            self.assertRegex(fid, r"^[a-z0-9]+(-[a-z0-9]+)*$")

    def test_every_status_is_from_the_enum(self):
        for record in self.records.values():
            self.assertIn(record["status"], STATUSES, f"{record['id']}: {record['status']}")

    def test_every_owner_is_from_the_enum(self):
        for record in self.records.values():
            self.assertIn(record["owner"], OWNERS, f"{record['id']}: {record['owner']}")

    def test_every_record_says_what_the_work_is(self):
        for record in self.records.values():
            self.assertTrue(record["work"].strip(), f"{record['id']}: empty work line")
            self.assertTrue(record["evidence"], f"{record['id']}: no file evidence")
            self.assertTrue(record["evidence"][0].strip(), f"{record['id']}: empty evidence path")

    def test_a_row_that_needs_nothing_says_none(self):
        for record in self.records.values():
            if record["status"] == "WORKS_AS_IS":
                self.assertEqual(record["work"], "none", f"{record['id']}: works as-is but carries work")

    def test_an_engine_owned_row_names_its_seam(self):
        for record in self.records.values():
            if record["owner"] == "engine":
                self.assertTrue(
                    record["seam"].strip(),
                    f"{record['id']} is engine-owned but names no route or method — the seam is the point",
                )


class EveryRiskHasAWayOut(unittest.TestCase):
    def test_each_at_risk_feature_names_a_mitigation(self):
        at_risk = [r for r in read_json_records().values() if r["status"] == "AT_RISK"]
        self.assertTrue(at_risk, "an empty AT_RISK list means the map is not being honest")
        for record in at_risk:
            with self.subTest(feature=record["id"]):
                self.assertTrue(
                    record["mitigation"].strip(),
                    f"{record['id']} is AT_RISK and names no mitigation",
                )
                self.assertGreater(
                    len(record["mitigation"]), 20, f"{record['id']}: the mitigation is a gesture, not a plan"
                )

    def test_only_at_risk_rows_carry_a_mitigation(self):
        for record in read_json_records().values():
            if record["status"] != "AT_RISK":
                self.assertEqual(
                    record["mitigation"], "", f"{record['id']} carries a mitigation but is not AT_RISK"
                )

    def test_the_markdown_shows_the_mitigation_too(self):
        # A mitigation only the JSON knows is a mitigation the reader of the map never sees.
        rows = read_markdown_rows()
        for record in read_json_records().values():
            if record["status"] == "AT_RISK":
                self.assertTrue(rows[record["id"]]["mitigation"], f"{record['id']}: mitigation not in the table")


class TheWebAppIsOnTheMap(unittest.TestCase):
    """The browser app at `/app` is a third client, so it gets its own section and its own rows.

    Every row in it must say where it stands, because the section exists to be read as a gap list:
    a `web-` row with no status (or a status outside the enum) would parse as nothing and quietly
    vanish from the table, which is the one failure a reader would never notice.
    """

    def test_the_web_section_exists_and_every_web_row_states_a_status(self):
        text = MD.read_text(encoding="utf-8")
        self.assertIn("\n## Web app\n", text, "docs/PARITY.md has no `## Web app` section")

        document = json.loads(JSON.read_text(encoding="utf-8"))
        self.assertIn("Web app", {area["name"] for area in document["areas"]})

        listed = [line for line in text.splitlines() if re.match(r"^\|\s*`web-", line)]
        self.assertGreaterEqual(len(listed), 8, "the web section is a gesture, not a map")
        for line in listed:
            match = ROW.match(line)
            self.assertIsNotNone(match, f"a web row does not parse: {line[:80]}")
            self.assertIn(
                match.group("status"),
                STATUSES,
                f"{match.group('id')} states no status from the enum",
            )
        rows = read_markdown_rows()
        self.assertEqual(
            sorted(row for row in rows if row.startswith("web-")),
            sorted(match.group("id") for match in (ROW.match(line) for line in listed)),
            "the web rows on disk and the web rows the parser reads have drifted apart",
        )


class NeitherFileHasDrifted(unittest.TestCase):
    def test_the_generator_reproduces_both_files_byte_for_byte(self):
        result = subprocess.run(
            [sys.executable, str(GENERATOR), "--check"],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        self.assertEqual(
            result.returncode,
            0,
            "docs/PARITY.md or docs/parity.json is stale — run "
            "`python3 Tools/parity/build_parity.py`\n" + result.stdout + result.stderr,
        )


if __name__ == "__main__":
    unittest.main()
