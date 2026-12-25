import UIKit

/// 普通段落共用一个文本视图，只有需要独立滚动的代码和表格才拆开。
final class MarkdownBody: UIView {
    private var pieces: [MarkdownPiece] = []
    private(set) var preferredWidth: CGFloat = 0
    private let gap: CGFloat = 10

    func apply(_ blocks: [MessageMarkdown.Block], mine: Bool, selectable: Bool,
               delegate: UITextViewDelegate, reset: Bool) {
        while pieces.count > blocks.count { pieces.removeLast().removeFromSuperview() }
        preferredWidth = 0
        for (index, block) in blocks.enumerated() {
            if index == pieces.count || pieces[index].kind != block.kind {
                if index < pieces.count { pieces.remove(at: index).removeFromSuperview() }
                let piece = MarkdownPiece(kind: block.kind)
                pieces.insert(piece, at: index)
                addSubview(piece)
            }
            let piece = pieces[index]
            piece.update(block, mine: mine, selectable: selectable, delegate: delegate, reset: reset)
            preferredWidth = max(preferredWidth, piece.preferredWidth)
        }
        setNeedsLayout()
    }

    func setActions(_ actions: [UIAccessibilityCustomAction]?) {
        for piece in pieces { piece.text.accessibilityCustomActions = actions }
    }

    func height(for width: CGFloat) -> CGFloat {
        pieces.reduce(0) { $0 + $1.height(for: width) } + CGFloat(max(0, pieces.count - 1)) * gap
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0 else { return }
        var top: CGFloat = 0
        for piece in pieces {
            let height = piece.height(for: bounds.width)
            piece.frame = CGRect(x: 0, y: top, width: bounds.width, height: height)
            top += height + gap
        }
    }
}

private final class MarkdownPiece: UIView {
    let kind: MessageMarkdown.Block.Kind
    let text = UITextView()
    private let scroll: UIScrollView?
    private let language: UILabel?
    private let copyButton: UIButton?
    private var gallery: ImageRail?
    private var measuredWidth: CGFloat = 0
    private var measuredHeight: CGFloat = 0
    private var lineWidth: CGFloat = 0
    private var previous: NSAttributedString?
    private var restoreIcon: Task<Void, Never>?
    private var headerHeight: CGFloat { copyButton == nil ? 0 : max(44, ceil((language?.font.lineHeight ?? 0) + 12)) }
    private(set) var preferredWidth: CGFloat = 0

    init(kind: MessageMarkdown.Block.Kind) {
        self.kind = kind
        switch kind {
        case .code: scroll = UIScrollView(); language = UILabel(); copyButton = UIButton(type: .system)
        case .table: scroll = UIScrollView(); language = nil; copyButton = nil
        default: scroll = nil; language = nil; copyButton = nil
        }
        super.init(frame: .zero)
        if kind == .rule {
            isUserInteractionEnabled = false
            return
        }
        if case .images(let links) = kind {
            let rail = ImageRail(links)
            addSubview(rail)
            gallery = rail
            return
        }
        text.isScrollEnabled = false
        text.isEditable = false
        text.backgroundColor = .clear
        text.textContainer.lineFragmentPadding = 0
        text.textContainerInset = .zero
        text.dataDetectorTypes = []
        if let scroll {
            layer.cornerCurve = .continuous
            layer.cornerRadius = 13
            clipsToBounds = true
            scroll.showsVerticalScrollIndicator = false
            scroll.isDirectionalLockEnabled = true
            scroll.contentInsetAdjustmentBehavior = .never
            addSubview(scroll)
            scroll.addSubview(text)
        } else { addSubview(text) }
        if let language, let copyButton {
            language.font = .preferredFont(forTextStyle: .caption1)
            language.adjustsFontForContentSizeCategory = true
            language.lineBreakMode = .byTruncatingTail
            copyButton.accessibilityLabel = "复制代码"
            copyButton.setPreferredSymbolConfiguration(.init(pointSize: 15, weight: .medium), forImageIn: .normal)
            copyButton.setImage(icon("doc.on.doc"), for: .normal)
            copyButton.addAction(UIAction { [weak self] _ in self?.copyCode() }, for: .primaryActionTriggered)
            addSubview(language)
            addSubview(copyButton)
        }
    }
    required init?(coder: NSCoder) { nil }
    deinit { restoreIcon?.cancel() }

    private func copyCode() {
        guard let code = previous?.string, !code.isEmpty else { return }
        UIPasteboard.general.string = code
        TouchFeedback.play(.success)
        UIAccessibility.post(notification: .announcement, argument: "代码已复制")
        showCopied(true)
        restoreIcon?.cancel()
        restoreIcon = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1.2))
            if !Task.isCancelled { self?.showCopied(false) }
        }
    }

    private func showCopied(_ copied: Bool) {
        guard let copyButton else { return }
        copyButton.setImage(icon(copied ? "checkmark" : "doc.on.doc"), for: .normal)
        copyButton.accessibilityValue = copied ? "已复制" : nil
    }

    func update(_ block: MessageMarkdown.Block, mine: Bool, selectable: Bool,
                delegate: UITextViewDelegate, reset: Bool) {
        if kind == .rule {
            backgroundColor = mine ? .onBrandContainer.withAlphaComponent(0.3) : .separator
            preferredWidth = 220
            return
        }
        if let gallery { preferredWidth = gallery.preferredWidth; return }
        text.delegate = delegate
        text.isSelectable = selectable
        if reset {
            scroll?.contentOffset = .zero
            text.selectedRange = NSRange(location: 0, length: 0)
            restoreIcon?.cancel()
            showCopied(false)
        }
        if scroll != nil {
            backgroundColor = mine ? .onBrandContainer.withAlphaComponent(0.1) : .tertiarySystemFill
            if case .code(let name) = kind {
                language?.text = name
                language?.textColor = .secondaryLabel
                copyButton?.tintColor = .label
                copyButton?.isEnabled = block.text.length > 0
            }
        }
        guard reset || previous?.isEqual(to: block.text) != true else { return }
        previous = block.text
        text.linkTextAttributes = [.foregroundColor: mine ? UIColor.onBrandContainer : UIColor.link,
                                   .underlineStyle: NSUnderlineStyle.single.rawValue]
        text.attributedText = block.text
        measuredWidth = 0
        let limit = CGSize(width: scroll == nil ? 592 : MessageMarkdown.maxLineWidth, height: CGFloat.greatestFiniteMagnitude)
        let bounds = block.text.boundingRect(with: limit, options: [.usesLineFragmentOrigin, .usesFontLeading], context: nil)
        lineWidth = min(MessageMarkdown.maxLineWidth, max(block.width, ceil(bounds.width) + 2))
        preferredWidth = scroll == nil ? lineWidth : min(592, max(212, lineWidth + 24))
        setNeedsLayout()
    }

    private func textWidth(_ width: CGFloat) -> CGFloat {
        scroll == nil ? max(1, width) : max(1, width - 24, lineWidth)
    }

    // 短表格分配气泡内的余宽。始终从原始制表位计算，旋转和复用不累加偏移。
    private func fitColumns(_ width: CGFloat) {
        guard let previous, previous.length > 0,
              let original = previous.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle,
              original.tabStops.count > 1, let style = original.mutableCopy() as? NSMutableParagraphStyle else { return }
        let extra = min(74, max(0, width - lineWidth) / CGFloat(original.tabStops.count - 1))
        style.tabStops = original.tabStops.enumerated().map { index, stop in
            NSTextTab(textAlignment: stop.alignment, location: stop.location + extra * CGFloat(index))
        }
        text.textStorage.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: previous.length))
    }

    func height(for width: CGFloat) -> CGFloat {
        if kind == .rule { return 1 }
        if let gallery { return gallery.height }
        let fit = textWidth(width)
        if measuredWidth != fit {
            measuredWidth = fit
            if kind == .table { fitColumns(fit) }
            let size = text.sizeThatFits(CGSize(width: fit, height: CGFloat.greatestFiniteMagnitude))
            measuredHeight = max(20, ceil(size.height))
        }
        return measuredHeight + (scroll == nil ? 0 : headerHeight + (language == nil ? 22 : 12))
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if let gallery { gallery.frame = bounds; return }
        guard kind != .rule, bounds.width > 0 else { return }
        guard let scroll else { text.frame = bounds; return }
        let width = textWidth(bounds.width)
        let top = language == nil ? 10 : headerHeight
        language?.frame = CGRect(x: 12, y: 0, width: max(0, bounds.width - 62), height: headerHeight)
        copyButton?.frame = CGRect(x: bounds.width - 44, y: 0, width: 44, height: headerHeight)
        // 单行代码也能从标题区起滑，语言和复制按钮固定在滚动区上层。
        scroll.frame = bounds
        text.frame = CGRect(x: 12, y: top, width: width, height: measuredHeight)
        scroll.contentSize = CGSize(width: width + 24, height: scroll.bounds.height)
        scroll.isScrollEnabled = scroll.contentSize.width > bounds.width + 1
    }
}
