"""The native test graduated to the actual conversation; reject expensive frame capture."""
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
CTRL = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text()
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()

def test_no_snapshot_blur_or_fixture():
    for forbidden in ("CIFilter.maskedVariableBlur", "drawHierarchy", "CADisplayLink",
                      "variableBackdrop"):
        assert forbidden not in CTRL
    assert "NativeChatBlurFixture" not in SCREEN
    assert "ChatBackdropMode" not in SCREEN
    assert "headerLayoutKey" in SCREEN

def test_cell_containment_and_committed_height():
    cell = CTRL.split("final class ChatTranscriptCell", 1)[1].split("struct ChatCellRoot", 1)[0]
    assert "contentView.clipsToBounds = true" in cell
    assert "controller.view.clipsToBounds = true" in cell
    assert "host.view.invalidateIntrinsicContentSize()" in cell
    assert "heightTable.updateHeight(rowID: row.id, to: row.height)" in CTRL

def test_upright_coordinates_use_existing_anchor_policy():
    assert "ChatUprightGeometry.reflectedOffset" in CTRL
    assert "ChatUprightGeometry.endOffset" in CTRL
    assert "rows.reversed().map { ChatRowHeight" in CTRL
    assert "ChatTranscriptAnchorKeeper.restore" in CTRL
    assert "rect.minY + (memberCenterFromTop" in CTRL
