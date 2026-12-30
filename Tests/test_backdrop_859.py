from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def read(*p: str) -> str:
    return ROOT.joinpath(*p).read_text(encoding="utf-8")

BACKDROP = read("Sources", "DuneUI", "ProgressiveHeaderBackdrop.swift")
TABLE = read("Apps", "DuneMobile", "Views", "TranscriptTable.swift")
CTRL = read("Apps", "DuneMobile", "Chat", "ChatTranscriptController.swift")
SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
GROUP = read("Sources", "DuneUI", "GroupChatViews.swift")
LAYOUT = read("Sources", "DuneKit", "ChatRowLayout.swift")
REPORT = read("docs", "UIUX-BACKDROP-859.md")



class LayerMaskFollowup860(unittest.TestCase):
    def test_direct_layer_mask_not_uiview_mask(self) -> None:
        self.assertIn("effectView.layer.mask = fadeMaskLayer", BACKDROP)
        self.assertIn("effectView.layer.mask = nil", BACKDROP)
        self.assertNotIn("effectView.mask =", BACKDROP)
        self.assertNotIn("HeaderFadeMaskView", BACKDROP)
        self.assertIn("headerContainer.addInteraction(interaction)", CTRL)
        self.assertIn("standIn.isHidden = false", CTRL)
        self.assertIn("fadeMaskLayer", REPORT + BACKDROP)
        self.assertIn("0.1.860", read("CHANGELOG.md"))

class DirectMaskBackdrop(unittest.TestCase):
    def test_mask_is_direct_not_ancestor(self) -> None:
        self.assertIn("effectView.layer.mask = fadeMaskLayer", BACKDROP)
        self.assertIn("effectView.layer.mask = nil", BACKDROP)
        self.assertNotIn("layer.mask", TABLE + CTRL + SCREEN)
        self.assertIn("effectView.layer.mask = fadeMaskLayer", BACKDROP)
        self.assertNotIn("blurHost", TABLE + BACKDROP)
        self.assertNotIn("blurHost.layer.mask", TABLE + CTRL + SCREEN)
        self.assertNotIn("blurHost.layer.mask = solid ? nil : blurMask", TABLE)
        self.assertIn("CATransaction.setDisableActions(true)", BACKDROP)
        self.assertIn("lastMaskSize != size", BACKDROP)
        self.assertIn("CATransaction.commit()", BACKDROP)

    def test_live_blur_and_honest_taper(self) -> None:
        for token in ("UIVisualEffectView(effect: UIBlurEffect(style: material))",
                      "UIBlurEffect.Style = .systemThinMaterial", "effectView.alpha = 1",
                      "effectView.backgroundColor = .clear", "backgroundColor = .clear",
                      "isUserInteractionEnabled = false", "accessibilityElementsHidden = true",
                      "fadeMaskLayer.locations = [0, 0.42, 0.72, 1]",
                      "UIColor.black.withAlphaComponent(0.45).cgColor", "UIColor.clear.cgColor",
                      "effectView.layer.mask = fadeMaskLayer", "fadeMaskLayer.frame = effectView.bounds"):
            self.assertIn(token, BACKDROP)
        self.assertNotIn("CIFilter", BACKDROP)
        self.assertNotIn("snapshotView", BACKDROP)
        self.assertNotIn("drawHierarchy", BACKDROP)
        self.assertNotIn("privateFilter", BACKDROP)
        self.assertIn("alpha taper", BACKDROP)

    def test_accessibility_modes(self) -> None:
        for token in ("case .blur:", "case .blurWithContrastVeil:", "case .solidFallback:",
                      "effectView.isHidden = true", "effectView.isHidden = false",
                      "UIAccessibility.isReduceTransparencyEnabled",
                      "UIAccessibility.isDarkerSystemColorsEnabled",
                      "UIAccessibility.reduceTransparencyStatusDidChangeNotification",
                      "UIAccessibility.darkerSystemColorsStatusDidChangeNotification",
                      "traitCollectionDidChange"):
            self.assertIn(token, BACKDROP)
        for token in ("headerBackdropMode(", "if reduceTransparency { return .solidFallback }",
                      "if increaseContrast { return .blurWithContrastVeil }",
                      "return .blur"):
            self.assertIn(token, LAYOUT)

    def test_geometry_uses_measured_header_and_window_safe_area(self) -> None:
        for token in ("headerBackdropHeight(safeTop: CGFloat, headerHeight: CGFloat",
                      "min(max(0, tail), 28)"):
            self.assertIn(token, LAYOUT)
        self.assertIn("max(safeAreaInsets.top, window?.safeAreaInsets.top ?? 0)", TABLE)
        self.assertIn("max(safeAreaInsets.top, window?.safeAreaInsets.top ?? 0)", CTRL)
        self.assertIn("headerContentHeight: CGFloat", CTRL)
        self.assertIn("headerHost.sizeThatFits", CTRL)
        self.assertIn("container.physicalSafeTop + container.headerContentHeight + parent.topInset", CTRL)
        self.assertIn("standIn.isHidden = true", CTRL)
        self.assertIn("ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop", CTRL)
        self.assertIn("ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop", TABLE)
        self.assertNotIn("safeTop + 92", CTRL + TABLE)
        self.assertIn("header: AnyView(floatingTop.environmentObject(app))", SCREEN)
        self.assertIn("headerLayoutKey:", SCREEN)
        # Effect must not change layout clearance/insets.
        self.assertIn("private var transcriptTopPadding: CGFloat { 8 }", SCREEN)
        self.assertNotIn("standIn", SCREEN)

    def test_group_rooms_retain_legacy_backdrop_only_for_fallback(self) -> None:
        self.assertIn("ProgressiveHeaderBackdrop()", GROUP)
        self.assertIn("Geometry.roomHeaderFade + 16", GROUP)
        self.assertIn(".allowsHitTesting(false)", GROUP)
        self.assertIn(".accessibilityHidden(true)", GROUP)
        self.assertIn(".navigationTitle(title.isEmpty ? room.name : title)", GROUP)
        self.assertIn(".safeAreaBar(edge: .top, spacing: 0)", GROUP)
        self.assertIn(".scrollEdgeEffectStyle(.soft, for: .top)", GROUP)
        self.assertIn("public struct ProgressiveHeaderBackdrop: UIViewRepresentable", BACKDROP)

    def test_device_evidence_is_explicitly_pending(self) -> None:
        for token in ("NOT RUN / AWAITING DEVICE VALIDATION", "No physical iPhone evidence",
                      "masked uniform blur, not true variable-radius blur", "Phase B"):
            self.assertIn(token, REPORT)
        self.assertIn("headerBackdropHeight", read("Tests", "DuneKitTests", "ChatReimplementationTests.swift"))
        self.assertIn(".blurWithContrastVeil", read("Tests", "DuneKitTests", "ChatReimplementationTests.swift"))
        self.assertIn(".solidFallback", read("Tests", "DuneKitTests", "ChatReimplementationTests.swift"))


if __name__ == "__main__":
    unittest.main()
