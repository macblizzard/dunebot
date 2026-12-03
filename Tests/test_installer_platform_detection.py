"""The installer has to pick the image for the host it is running on.

An amd64 image on an arm64 host does not fail at pull time — Docker pulls the list, then the container
dies with "exec format error" long after the installer has said it worked. So the installer asks the
registry what the tag really carries and falls back to a per-platform tag when the plain one is a
single-arch build.
"""

from __future__ import annotations

import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
INSTALLER = REPO / "setup" / "install-container.sh"


def _text() -> str:
    return INSTALLER.read_text()


def test_the_installer_parses():
    subprocess.run(["sh", "-n", str(INSTALLER)], check=True)


def test_it_names_both_architectures():
    text = _text()
    assert "x86_64|amd64" in text, "an amd64 host is not recognised"
    assert "aarch64|arm64" in text, "an arm64 host is not recognised"


def test_an_unknown_architecture_stops_with_a_sentence():
    text = _text()
    assert "only amd64 and arm64 hosts are supported" in text, (
        "an unknown arch would fall through and pull something that cannot run"
    )


def test_it_prefers_the_multi_arch_tag_and_falls_back():
    text = _text()
    assert "docker manifest inspect" in text, "the installer never asks what the tag carries"
    assert '"$tag-$plat"' in text, "there is no per-platform fallback tag"


def test_the_pull_says_which_image_and_which_host():
    text = _text()
    assert 'Pulling $IMAGE:$TAG ($PLATFORM host)' in text, (
        "the user is not told which image was chosen for which machine"
    )


def test_the_sidecar_gets_the_same_treatment():
    text = _text()
    assert 'tag_for_host "$DESKTOP_IMAGE" "$DESKTOP_TAG"' in text, (
        "the sidecar would still be pulled as a single-arch image on an arm64 host"
    )


def test_a_sidecar_without_the_hosts_architecture_is_skipped_out_loud():
    """Starting a foreign binary fails later with "exec format error"; saying so now is the honest move."""
    text = _text()
    assert "carries_platform" in text, "the installer never checks whether the sidecar has this arch"
    assert "no $PLATFORM build yet" in text, "the skip would be silent"
    assert "installs the host without it" in text, "the owner is not told what they still get"
