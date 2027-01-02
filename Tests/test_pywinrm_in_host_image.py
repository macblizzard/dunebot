from __future__ import annotations
import re, unittest
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
DF = (ROOT / "deploy/docker/Dockerfile.full").read_text(encoding="utf-8")
class HostPywinrm(unittest.TestCase):
    def test_pywinrm_pinned_stage_and_runtime_copy(self) -> None:
        self.assertRegex(DF, r"(?m)^FROM python:3\.12-alpine AS pydeps$")
        self.assertIn('ARG PYWINRM_VERSION=0.5.0', DF)
        self.assertIn('RUN pip install --no-cache-dir --target /out/pydeps "pywinrm==${PYWINRM_VERSION}"', DF)
        runtime = re.split(r"(?m)^FROM ", DF)[-1]
        self.assertIn("COPY --from=pydeps /out/pydeps /usr/lib/python3.12/site-packages", runtime)
        self.assertIn("import winrm, requests_ntlm, spnego, cryptography", runtime)
        self.assertNotIn("pip install", runtime, "runtime must stay free of installers")
    def test_version_bumped(self) -> None:
        self.assertIn('ARG DUNED_VERSION=0.11.75', DF)
        self.assertIn('version = "0.11.75"', (ROOT / "duned/Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn('DUNED_VERSION: "0.11.75"', (ROOT / "deploy/docker/compose.yaml").read_text(encoding="utf-8"))
if __name__ == "__main__":
    unittest.main()
