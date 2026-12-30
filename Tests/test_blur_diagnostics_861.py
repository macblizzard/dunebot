"""Regression guards: the production header must be a genuine native scroll-edge element."""
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
CTRL = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text()
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()

def test_native_effect_uses_actual_interactive_header():
    assert "interaction.scrollView = table" in CTRL
    assert "interaction.edge = .top" in CTRL
    assert "headerContainer.addInteraction(interaction)" in CTRL
    assert "table.topEdgeEffect.style = .soft" in CTRL
    assert "table.topEdgeEffect.isHidden = false" in CTRL
    assert "header: AnyView(floatingTop.environmentObject(app))" in SCREEN
    assert "transcript.headerContainer.addSubview(headerHost.view)" in CTRL
    assert "addChild(headerHost)" in CTRL

def test_no_diagnostic_material_overlays_or_flipped_coordinates():
    assert "table.transform =" not in CTRL
    assert "plainBlur" not in CTRL
    assert "topEdgeElement" not in CTRL
    assert "return rows.reversed().map" in SCREEN
    assert "standIn.isHidden = true" in CTRL
    assert "standIn.isHidden = false" in CTRL
