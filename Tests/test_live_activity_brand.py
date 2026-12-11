from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
WIDGET = (ROOT / 'Apps' / 'DuneLiveActivity' / 'DuneTurnLiveActivity.swift').read_text(encoding='utf-8')


def test_live_activity_uses_dunebot_brand_and_reference_black_card():
    lock_screen = WIDGET[WIDGET.index('private struct DuneTurnLockScreen: View'):]
    assert 'Text("Dunebot")' in lock_screen
    assert 'Text("OpenBot")' not in lock_screen
    assert 'return "Dunebot.' in lock_screen
    assert '.activityBackgroundTint(Color.black)' in WIDGET
    assert 'case .card: return Color.white' in WIDGET
