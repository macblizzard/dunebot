"""Source wiring for the direct-chat-only debug blur experiment (not device evidence)."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CTRL = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text()
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()


def test_native_effect_follows_real_scrolling_table():
    assert "interaction.scrollView = table" in CTRL
    assert "interaction.edge = mode == .nativeBottom ? .bottom : .top" in CTRL
    assert "table.topEdgeEffect.isHidden = mode != .nativeTop" in CTRL
    assert "table.bottomEdgeEffect.isHidden = mode != .nativeBottom" in CTRL
    assert "edgeHost.topEdgeEffect.isHidden = true" in CTRL
    assert "edgeHost.bottomEdgeEffect.isHidden = true" in CTRL
    assert "interaction.scrollView = edgeHost" not in CTRL


def test_plain_probe_and_outer_probe_are_independent():
    assert "private let plainBlur = UIVisualEffectView(effect: UIBlurEffect(style: .systemMaterial))" in CTRL
    assert "plainBlur.alpha = 1" in CTRL
    assert "plainBlur.layer.mask" not in CTRL
    assert "standIn.isHidden = true" in CTRL
    assert "bringSubviewToFront(plainBlur)" in CTRL
    assert "Rectangle().fill(.regularMaterial)" in SCREEN
    assert "ProgressiveHeaderBackdrop(material: .systemMaterial)" in SCREEN
    assert "if backdropMode.usesSwiftUIOverlay" in SCREEN
    assert "backdropMode: backdropMode" in SCREEN


def test_selector_is_debug_only_and_reuses_same_transcript():
    assert '#if DEBUG\n    @AppStorage("dunebot.debug.chatBackdropMode")' in SCREEN
    assert "private let backdropMode: ChatBackdropMode = .legacy" in SCREEN
    assert 'accessibilityIdentifier("chatBackdropDiagnosticMenu")' in SCREEN
    assert "uiView.updateBackdropMode(backdropMode)" in CTRL
    assert "context.coordinator.apply(rows: rows)" in CTRL
    assert "guard mode != backdropMode else { return }" in CTRL
    assert "table.transform = CGAffineTransform(scaleX: 1, y: -1)" in CTRL
