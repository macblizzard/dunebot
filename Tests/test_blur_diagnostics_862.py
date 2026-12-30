"""Wiring guards for the 862 debug experiment; screenshots/performance require a device."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CTRL = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text()
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()


def test_variable_radius_samples_transcript_only():
    assert "variableBackdrop.source = edgeHost" in CTRL
    assert "variableBackdrop.scrollView = table" in CTRL
    assert "CIFilter.maskedVariableBlur()" in CTRL
    assert "mask.color0 = CIColor.black" in CTRL
    assert "mask.color1 = CIColor.white" in CTRL
    assert "filter.radius = Float(21 * format.scale)" in CTRL
    assert "source.drawHierarchy" in CTRL
    assert "link.preferredFramesPerSecond = 30" in CTRL
    assert "uiView.stopVariableBackdrop()" in CTRL
    assert "displayLink?.invalidate()" in CTRL
    assert "UIAccessibility.isReduceTransparencyEnabled" in CTRL


def test_unflipped_native_fixture_uses_actual_bar():
    fixture = SCREEN.split("private struct NativeChatBlurFixture: View", 1)[1]
    assert "ScrollView {" in fixture
    assert ".safeAreaBar(edge: .top" in fixture
    assert ".scrollEdgeEffectStyle(.soft, for: .top)" in fixture
    assert ".scrollEdgeEffectHidden(!useSoft, for: .top)" in fixture
    assert "Button { useSoft.toggle() }" in fixture
    assert ".scaleEffect" not in fixture
    assert 'Button("Open native blur test"' in SCREEN
    assert "private let backdropMode: ChatBackdropMode = .legacy" in SCREEN


def test_cell_containment():
    cell = CTRL.split("final class ChatTranscriptCell", 1)[1].split("struct ChatCellRoot", 1)[0]
    assert "contentView.clipsToBounds = true" in cell
    assert "controller.view.clipsToBounds = true" in cell
    assert "host.view.invalidateIntrinsicContentSize()" in cell
