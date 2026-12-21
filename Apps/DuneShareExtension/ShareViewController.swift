import UIKit
import MobileCoreServices
import UniformTypeIdentifiers

/// "Share to Dunebot": collects the shared text or link, then opens Dunebot with it staged as
/// the composer draft for the chat that was last open (or the first bot). The app owns pairing
/// and the transcript, so the extension stays tiny and needs no credentials of its own.
@objc(ShareViewController)
final class ShareViewController: UIViewController {
    private let titleLabel = UILabel()
    private let preview = UITextView()
    private let openButton = UIButton(type: .system)
    private let cancelButton = UIButton(type: .system)
    private var sharedText: String = ""

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        titleLabel.text = "Share to Dunebot"
        titleLabel.font = .preferredFont(forTextStyle: .headline)
        titleLabel.textAlignment = .center

        preview.isEditable = false
        preview.font = .preferredFont(forTextStyle: .body)
        preview.backgroundColor = .secondarySystemBackground
        preview.layer.cornerRadius = 12
        preview.textContainerInset = UIEdgeInsets(top: 12, left: 10, bottom: 12, right: 10)
        preview.text = "Reading what you shared…"

        openButton.setTitle("Open Dunebot", for: .normal)
        openButton.titleLabel?.font = .preferredFont(forTextStyle: .headline)
        openButton.addTarget(self, action: #selector(openTapped), for: .touchUpInside)
        openButton.isEnabled = false

        cancelButton.setTitle("Cancel", for: .normal)
        cancelButton.addTarget(self, action: #selector(cancelTapped), for: .touchUpInside)

        let buttons = UIStackView(arrangedSubviews: [cancelButton, openButton])
        buttons.axis = .horizontal
        buttons.distribution = .fillEqually
        buttons.spacing = 12

        let stack = UIStackView(arrangedSubviews: [titleLabel, preview, buttons])
        stack.axis = .vertical
        stack.spacing = 14
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 18),
            stack.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -18),
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 18),
            stack.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -18),
            preview.heightAnchor.constraint(greaterThanOrEqualToConstant: 160),
        ])
        loadSharedItem()
    }

    private func loadSharedItem() {
        let items = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        let providers = items.flatMap { $0.attachments ?? [] }
        let group = DispatchGroup()
        var pieces: [String] = []
        let lock = NSLock()
        func append(_ piece: String) {
            let trimmed = piece.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return }
            lock.lock(); defer { lock.unlock() }
            if !pieces.contains(trimmed) { pieces.append(trimmed) }
        }
        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, _ in
                    if let url = item as? URL { append(url.absoluteString) }
                    else if let url = item as? NSURL { append(url.absoluteString ?? "") }
                    group.leave()
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { item, _ in
                    if let text = item as? String { append(text) }
                    group.leave()
                }
            }
        }
        group.notify(queue: .main) { [weak self] in
            guard let self else { return }
            var text = pieces.joined(separator: "\n")
            if text.count > 4000 { text = String(text.prefix(4000)) }
            self.sharedText = text
            self.preview.text = text.isEmpty ? "Nothing shareable was found. Share text or a link." : text
            self.openButton.isEnabled = !text.isEmpty
        }
    }

    @objc private func cancelTapped() {
        extensionContext?.cancelRequest(withError: NSError(domain: "dev.dunebot.app.share", code: 0))
    }

    @objc private func openTapped() {
        var comps = URLComponents()
        comps.scheme = "dunebot"
        comps.host = "share"
        comps.queryItems = [URLQueryItem(name: "text", value: sharedText)]
        guard let url = comps.url else { return }
        openInDunebot(url)
    }

    private func openInDunebot(_ url: URL) {
        guard let context = extensionContext else { return }
        context.open(url) { [weak self] success in
            guard let self else { return }
            if !success { self.openViaResponder(url) }
            guard !self.didComplete else { return }
            self.didComplete = true
            self.extensionContext?.completeRequest(returningItems: nil)
        }
        // If the system refuses `open` (some share-extension hosts do), try the responder chain.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
            guard let self, !self.didComplete else { return }
            self.openViaResponder(url)
            self.extensionContext?.completeRequest(returningItems: nil)
        }
    }

    private var didComplete = false

    private func openViaResponder(_ url: URL) {
        guard !didComplete else { return }
        didComplete = true
        var responder: UIResponder? = self
        let selector = NSSelectorFromString("openURL:")
        while let current = responder {
            if current.responds(to: selector) {
                current.perform(selector, with: url)
                break
            }
            responder = current.next
        }
    }
}
