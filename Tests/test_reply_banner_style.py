"""The phone's reply-to strip is a lifted well inside the composer card, per the reference."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
COMPOSER = (ROOT / "Sources/DuneUI/Composer.swift").read_text(encoding="utf-8")
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")


class ReplyBannerStyleTests(unittest.TestCase):
    def test_composer_renders_the_reply_header_inside_its_card(self) -> None:
        self.assertIn("private let replyHeader: AnyView?", COMPOSER)
        self.assertIn("replyHeader: AnyView? = nil", COMPOSER)
        self.assertIn("if let replyHeader {", COMPOSER)
        self.assertLess(COMPOSER.index("if let replyHeader {"), COMPOSER.index("if queuedCount > 0"))

    def test_phone_passes_the_styled_reply_banner_into_the_composer(self) -> None:
        self.assertIn("replyHeader: model.replyTarget.map { AnyView(replyBanner(for: $0)) }", SCREEN)
        self.assertNotIn('Text("Replying to \\(reply.author): ', SCREEN)
        banner = SCREEN.split("private func replyBanner(for reply: AppModel.ReplyTarget)", 1)[1].split("private var composerAreaContent", 1)[0]
        self.assertIn(".fill(Tokens.accent)", banner)
        self.assertIn(".frame(width: 3, height: 34)", banner)
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", banner)
        self.assertIn('Text("Replying to \\(reply.author)")', banner)
        self.assertIn(".foregroundStyle(Tokens.accentText)", banner)
        self.assertIn("reply.snippet.replacingOccurrences(of: \"\\n\", with: \" \")", banner)
        self.assertIn('Image(systemName: "xmark")', banner)
        self.assertIn("Tokens.surfaceRaised.opacity(0.92)", banner)
        self.assertIn('accessibilityIdentifier("composerReplyBanner")', banner)
        self.assertIn('accessibilityIdentifier("composerReplyCancel")', banner)
        self.assertIn(".duneFocusQuiet()", banner)


if __name__ == "__main__":
    unittest.main()


class TopBarGlassEdgeTests(unittest.TestCase):
    def test_table_sits_in_hq_style_edge_host_with_soft_top_effect(self) -> None:
        table = (ROOT / "Apps/DuneMobile/Views/TranscriptTable.swift").read_text(encoding="utf-8")
        for text in ("final class TranscriptContainerView: UIView", "let edgeHost = UIScrollView()",
                     "edgeHost.isScrollEnabled = false", "edgeHost.contentInsetAdjustmentBehavior = .never",
                     "table.topEdgeEffect.isHidden = true", "table.bottomEdgeEffect.isHidden = true",
                     "edgeHost.topEdgeEffect.style = .soft", "edgeHost.topEdgeEffect.isHidden = true",
                     "UIScrollEdgeElementContainerInteraction()", "topEdge.scrollView = edgeHost",
                     "topEdge.edge = .top", "topEdgeElement.addInteraction(topEdge)"):
            self.assertIn(text, table)
        self.assertIn("func makeUIView(context: Context) -> TranscriptContainerView", table)
        self.assertIn("edgeHost.addSubview(table)", table)
        self.assertIn("install(table: TranscriptTableView, topInset: CGFloat, bottomInset: CGFloat)", table)
        self.assertNotIn("topEdgeHeight", table)
        self.assertIn("height: min(safeTop, bounds.height)", table)
        self.assertIn("topContentInset + safeTop", table)
        self.assertIn("container.install(table: table, topInset: topInset, bottomInset: bottomInset)", table)
        self.assertIn("private var bottomContentInset", table)
        self.assertIn("bottomContentInset + safeBottom", table)
        screen = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
        self.assertIn(".ignoresSafeArea(.container, edges: [.top, .bottom])", screen)
        self.assertIn("addSubview(topEdgeElement)", table)
        self.assertIn("topEdgeElement.frame = CGRect(x: 0, y: 0, width: bounds.width", table)
        self.assertIn("final class TranscriptEdgeStandIn: ProgressiveHeaderBackdropView", table)
        self.assertIn("super.init(frame: .zero, material: .systemThinMaterial)", table)
        self.assertIn("addSubview(standIn)", table)
        self.assertIn("ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop", table)
        self.assertIn("standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)", table)
        backdrop = (ROOT / "Sources/DuneUI/ProgressiveHeaderBackdrop.swift").read_text(encoding="utf-8")
        self.assertIn("effectView.layer.mask = fadeMaskLayer", backdrop)
        self.assertNotIn("blurHost.layer.mask", table + backdrop)
        self.assertIn("UIAccessibility.isReduceTransparencyEnabled", backdrop)
        self.assertNotIn("updateColorsSilently", table + backdrop)
        self.assertIn("fadeMaskLayer.locations = [0, 0.42, 0.72, 1]", backdrop)
        self.assertIn("wash.locations = [0, 0.65, 1]", backdrop)
        self.assertIn("edgeHost.bottomEdgeEffect.isHidden = true", table)
        self.assertNotIn("edgeHost.bottomEdgeEffect.style", table)
        self.assertNotIn("let feather: CGFloat = 34", table)
