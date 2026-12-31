"""Production group chat native soft scroll-edge structural regressions."""
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
GROUP = (ROOT / "Sources/DuneUI/GroupChatViews.swift").read_text()
APP = (ROOT / "Apps/DuneMobile/DuneMobileApp.swift").read_text()
BOT = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text()

def test_room_native_header_is_mounted_on_real_vertical_scroll_view():
    transcript = GROUP.split("private var transcript: some View", 1)[1].split("private func scrollToLatest", 1)[0]
    assert "ScrollView {" in transcript
    assert ".modifier(RoomNativeScrollEdge(enabled: usesNativeRoomEdge, header: nativeRoomHeader))" in transcript
    modifier = GROUP.split("private struct RoomNativeScrollEdge", 1)[1].split("private struct RoomBottomPreferenceKey", 1)[0]
    assert "if #available(iOS 26.0, *), enabled" in modifier
    assert ".safeAreaBar(edge: .top, spacing: 0) { header }" in modifier
    assert ".scrollEdgeEffectStyle(.soft, for: .top)" in modifier
    assert ".scrollEdgeEffectHidden(false, for: .top)" in modifier
    assert ".padding(.top, usesNativeRoomEdge ? 8 : Geometry.roomHeaderFade + 12)" in transcript

def test_room_header_owns_title_roster_and_actions():
    h = GROUP.split("private var nativeRoomHeader: some View", 1)[1].split("private var core", 1)[0]
    for token in ('dismiss()', 'Text(title.isEmpty ? room.name : title)', 'roster', 'renameBar',
                  'roomFindBar', 'roomReadOnlyBar', 'Group chat menu', 'session.refresh()', 'onDelete()'):
        assert token in h
    assert 'ProgressiveHeaderBackdrop()' not in h
    assert 'LinearGradient' not in h
    assert 'drawHierarchy' not in h
    assert 'accessibilityIdentifier("roomBackButton")' in h

def test_fallback_and_gesture_bridge_preserved():
    core = GROUP.split("private var core: some View", 1)[1].split("private static let maxAttachmentBytes", 1)[0]
    assert "if usesNativeRoomEdge {" in core
    assert "transcript" in core and "roomFindBar" in core and "roomReadOnlyBar" in core
    assert "Group {" in core
    assert "ProgressiveHeaderBackdrop()" in core
    assert "composer" in core
    assert "case .pushed, .sheet: return true" in GROUP
    assert "case .pane: return false" in GROUP
    assert ".toolbar(.hidden, for: .navigationBar)" in GROUP
    destination = APP.split(".navigationDestination(for: RoomSummary.self)", 1)[1].split(".task { roomVoice.transport", 1)[0]
    assert ".restoresSwipeBack()" in destination
    assert "ComposerGestureRegion().allowsHitTesting(false)" in GROUP
    assert "table.topEdgeEffect.style = .soft" in BOT

def test_room_session_and_history_still_use_same_scroll_reader():
    transcript = GROUP.split("private var transcript: some View", 1)[1].split("private func scrollToLatest", 1)[0]
    for token in ("ScrollViewReader", "LazyVStack", "session.loadOlder()", "proxy.scrollTo(anchor, anchor: .top)",
                  "nearBottom", "scrollToLatest(proxy, animated: true)", "hasNewBelow"):
        assert token in transcript
