import UIKit

private final class ToolValue: UITextView {
    private var measuredWidth: CGFloat = 0
    private lazy var height = heightAnchor.constraint(equalToConstant: 22)

    private static func formatted(_ value: Any) -> String? {
        guard let data = try? JSONSerialization.data(withJSONObject: value, options: [
            .prettyPrinted, .sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed
        ]) else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    private static func resultText(_ text: String, tool: String) -> String {
        // 网页读取在正文前附加来源、状态和外部内容提示，原样保留这部分。
        var start = text.startIndex
        if tool == "web_fetch", text.hasPrefix("URL: "), let separator = text.range(of: "\n\n") {
            start = separator.upperBound
        }
        let body = text[start...]
        guard let first = body.first(where: { !$0.isWhitespace }), first == "{" || first == "[",
              let object = try? JSONSerialization.jsonObject(with: Data(body.utf8)),
              let pretty = formatted(object) else { return text }
        return String(text[..<start]) + pretty
    }

    init(_ value: Any?, resultTool: String?, diff: Bool = false) {
        super.init(frame: .zero, textContainer: nil)
        isEditable = false
        backgroundColor = .clear
        textContainerInset = .zero
        textContainer.lineFragmentPadding = 0
        font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedSystemFont(ofSize: 13, weight: .regular))
        adjustsFontForContentSizeCategory = true
        if diff, let string = value as? String, let font {
            attributedText = diffText(string, font: font)
        } else if let string = value as? String {
            let content = resultTool.map { Self.resultText(string, tool: $0) } ?? string
            text = content.isEmpty ? "\"\"" : content
        } else if let value, let pretty = Self.formatted(value) {
            text = pretty
        } else {
            text = "未提供"
            textColor = .secondaryLabel
        }
    }
    required init?(coder: NSCoder) { nil }

    func measure(_ width: CGFloat) {
        guard width > 0, measuredWidth != width else { return }
        measuredWidth = width
        let fit = ceil(sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height)
        height.constant = min(220, fit)
        height.priority = UILayoutPriority(999)
        height.isActive = true
        isScrollEnabled = fit > 220
    }
}

/// 对话里除文字气泡以外的内容都用这一种卡片：图标、标题与说明、右侧状态，下面按需接内容或按钮。
/// 左缘与回复气泡对齐，用户发出的附件靠右。
final class MessageCardCell: UITableViewCell {
    var toggle: (() -> Void)?
    var toggleStep: ((String) -> Void)?
    var respond: (() -> Void)?
    var removeMessage: (() -> Void)? {
        didSet {
            accessibilityCustomActions = removeMessage.map { remove in
                [UIAccessibilityCustomAction(name: "删除消息") { _ in remove(); return true }]
            }
        }
    }

    /// 编程会话里步骤很多：思考和工具只占一行小字，点开才出现内容框。
    var compact = false
    private var flat = false
    private let words = UIStackView()
    private var tileSize: [NSLayoutConstraint] = []
    private var padding: [NSLayoutConstraint] = []
    private var headerHeight: NSLayoutConstraint!

    private static let lead: CGFloat = 52, edge: CGFloat = 16, inset: CGFloat = 12, tileInset: CGFloat = 10
    private let card = UIStackView()
    private let header = UIButton(type: .custom)
    private let tile = UIView()
    private let symbol = UIImageView()
    private let title = UILabel()
    private let detail = UILabel()
    private let state = UILabel()
    private let mark = UIImageView()
    private let spinner = UIActivityIndicatorView(style: .medium)
    private let arrow = UIImageView()
    private let message = UILabel()
    private let action = UIButton(configuration: .filled())
    private var values: [ToolValue] = []
    private var extras: [UIView] = []
    private var amap: AmapToolCard?
    private var amapCalls: [Record] = []
    private var received: [NSLayoutConstraint] = []
    private var sent: [NSLayoutConstraint] = []

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        card.axis = .vertical
        card.spacing = 12
        card.isLayoutMarginsRelativeArrangement = true
        card.directionalLayoutMargins = .init(top: 0, leading: Self.inset, bottom: 0, trailing: Self.inset)
        card.backgroundColor = .secondarySystemBackground
        card.layer.cornerRadius = 16
        card.layer.cornerCurve = .continuous

        tile.backgroundColor = .tertiarySystemFill
        tile.layer.cornerRadius = 9
        tile.layer.cornerCurve = .continuous
        symbol.contentMode = .center
        symbol.preferredSymbolConfiguration = .init(pointSize: 14, weight: .medium)
        symbol.translatesAutoresizingMaskIntoConstraints = false
        tile.addSubview(symbol)

        for (label, style, color) in [(title, UIFont.TextStyle.subheadline, UIColor.label), (detail, .caption1, .secondaryLabel),
                                      (state, .caption1, .secondaryLabel), (message, .subheadline, .label)] {
            label.font = .preferredFont(forTextStyle: style)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = color
        }
        title.font = Self.titleFont
        title.numberOfLines = 2
        detail.lineBreakMode = .byTruncatingMiddle
        message.numberOfLines = 0
        for item in [mark, arrow] {
            item.tintColor = .tertiaryLabel
            item.preferredSymbolConfiguration = .init(textStyle: .caption1, scale: .medium)
        }
        spinner.transform = CGAffineTransform(scaleX: 0.8, y: 0.8)
        for item in [title, detail] { words.addArrangedSubview(item) }
        title.setContentHuggingPriority(.defaultLow + 1, for: .horizontal)
        detail.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        words.axis = .vertical
        words.spacing = 1
        let summary = UIStackView(arrangedSubviews: [tile, words, state, spinner, mark, arrow])
        summary.alignment = .center
        summary.spacing = 8
        summary.setCustomSpacing(10, after: tile)
        summary.isUserInteractionEnabled = false
        summary.translatesAutoresizingMaskIntoConstraints = false
        for item in [state, spinner, mark, arrow] {
            item.setContentHuggingPriority(.required, for: .horizontal)
            item.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        header.addSubview(summary)
        header.addAction(touchAction { [weak self] _ in self?.toggle?() }, for: .touchUpInside)

        action.configuration?.cornerStyle = .capsule
        action.configuration?.baseBackgroundColor = .label
        action.configuration?.baseForegroundColor = .systemBackground
        action.configuration?.titleLineBreakMode = .byWordWrapping
        action.addAction(UIAction { [weak self] _ in self?.respond?() }, for: .touchUpInside)
        for item in [header, message, action] { card.addArrangedSubview(item) }
        card.setCustomSpacing(4, after: header)

        card.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(card)
        let fill = card.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -Self.edge)
        fill.priority = .defaultHigh
        let bottom = card.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -4)
        bottom.priority = UILayoutPriority(999)
        received = [card.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: Self.lead), fill]
        sent = [card.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -Self.edge),
                card.widthAnchor.constraint(lessThanOrEqualTo: contentView.widthAnchor, multiplier: 0.78)]
        let top = card.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 4)
        padding = [top, bottom]
        tileSize = [tile.widthAnchor.constraint(equalToConstant: 30), tile.heightAnchor.constraint(equalToConstant: 30)]
        headerHeight = header.heightAnchor.constraint(greaterThanOrEqualToConstant: 48)
        NSLayoutConstraint.activate(tileSize + [
            top, bottom, headerHeight,
            card.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -Self.edge),
            card.widthAnchor.constraint(lessThanOrEqualToConstant: 620),
            symbol.centerXAnchor.constraint(equalTo: tile.centerXAnchor), symbol.centerYAnchor.constraint(equalTo: tile.centerYAnchor),
            summary.leadingAnchor.constraint(equalTo: header.leadingAnchor), summary.trailingAnchor.constraint(equalTo: header.trailingAnchor),
            summary.topAnchor.constraint(equalTo: header.topAnchor, constant: 8),
            summary.bottomAnchor.constraint(equalTo: header.bottomAnchor, constant: -8)
        ])
    }
    required init?(coder: NSCoder) { nil }

    private static var titleFont: UIFont { UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .medium)) }

    private func restyle(_ value: Bool) {
        guard flat != value else { return }
        flat = value
        words.axis = value ? .horizontal : .vertical
        words.spacing = value ? 6 : 1
        title.font = value ? .preferredFont(forTextStyle: .footnote) : Self.titleFont
        title.numberOfLines = value ? 1 : 2
        symbol.preferredSymbolConfiguration = .init(pointSize: value ? 12 : 14, weight: .medium)
        tile.backgroundColor = value ? .clear : .tertiarySystemFill
        for item in tileSize { item.constant = value ? 18 : 30 }
        headerHeight.constant = value ? 40 : 48
        padding[0].constant = value ? 0 : 4
        padding[1].constant = value ? 0 : -4
        card.backgroundColor = value ? .clear : .secondarySystemBackground
        card.directionalLayoutMargins.leading = value ? 0 : Self.inset
        card.directionalLayoutMargins.trailing = value ? 0 : Self.inset
    }

    override func systemLayoutSizeFitting(_ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                         verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        let width = min(620, targetSize.width - Self.lead - Self.edge) - 2 * ((flat ? 0 : Self.inset) + Self.tileInset)
        for value in values { value.measure(width) }
        return super.systemLayoutSizeFitting(targetSize, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical)
    }

    func apply(_ line: Line, restriction: String?, expanded: Set<String>) {
        NSLayoutConstraint.deactivate(line.mine ? received : sent)
        NSLayoutConstraint.activate(line.mine ? sent : received)
        for view in extras { view.removeFromSuperview() }
        extras.removeAll()
        values.removeAll()
        let tool = line.role == "tool"
        if !tool { dropMap() }
        header.isUserInteractionEnabled = tool
        header.isAccessibilityElement = tool
        isAccessibilityElement = false
        accessibilityTraits = []
        symbol.tintColor = .secondaryLabel
        message.textColor = .label
        message.text = nil
        action.isHidden = true
        title.lineBreakMode = .byTruncatingTail
        setState(nil)
        arrow.image = nil

        if tool {
            if line.steps.isEmpty { applyTool(line, expanded: expanded.contains(line.id)) }
            else { applySteps(line, expanded: expanded) }
        } else if let question = line.question {
            let permission = question.flag("permission")
            symbol.image = icon(permission ? "hand.raised" : "questionmark.bubble")
            title.text = line.name
            detail.text = [line.note.nilIfEmpty, restriction].compactMap { $0 }.joined(separator: " · ")
            message.text = line.text == line.name ? nil : line.text
            action.isHidden = respond == nil
            action.configuration?.title = question.flag("terminalOnly") ? "打开终端" : question.flag("panel") ? "打开面板" : permission ? "允许…" : "回答…"
            action.configuration?.showsActivityIndicator = false
            action.accessibilityHint = permission ? "打开授权选项，可选择允许或拒绝" : nil
        } else if line.role == "codaSearch" {
            symbol.image = icon("globe")
            title.text = line.text
            detail.text = nil
            message.text = line.name
            message.textColor = .secondaryLabel
            action.isHidden = respond == nil
            action.configuration?.title = line.note == "signedOut" ? "登录 Coda" : line.note == "unknown" ? "重试" : "改用 Coda 搜索"
            action.configuration?.showsActivityIndicator = line.note == "switching"
            action.accessibilityHint = nil
        } else if line.role == "error" {
            symbol.image = icon("exclamationmark.triangle")
            symbol.tintColor = .systemRed
            title.text = line.name.nilIfEmpty ?? "本轮未完成"
            detail.text = nil
            message.text = line.text == title.text ? nil : line.text
            message.textColor = .secondaryLabel
        } else {
            let kind = (line.text as NSString).pathExtension
            symbol.image = icon(Self.fileSymbol(kind.lowercased()))
            title.text = line.text
            title.lineBreakMode = .byTruncatingMiddle
            detail.text = kind.isEmpty || kind.count > 5 ? "附件" : kind.uppercased()
            if line.file != nil {
                arrow.image = icon("chevron.right")
                isAccessibilityElement = true
                accessibilityLabel = "附件，\(line.text)"
                accessibilityTraits = .button
            }
        }
        // 地图、路线和天气有自己的画面，照旧用整张卡。
        restyle(compact && tool && amap == nil)
        if flat { mark.isHidden = true }
        detail.isHidden = detail.text?.nilIfEmpty == nil
        message.isHidden = message.text?.nilIfEmpty == nil
        arrow.isHidden = arrow.image == nil
        let bare = message.isHidden && action.isHidden && extras.isEmpty && amap == nil
        card.directionalLayoutMargins.bottom = bare ? 0 : flat ? 8 : Self.inset
        if flat { for view in extras { view.backgroundColor = .secondarySystemBackground } }
    }

    private func dropMap() {
        amap?.removeFromSuperview()
        amap = nil
        amapCalls = []
    }

    /// 完成只留一个淡勾，进行中转圈，失败和中断写出文字。
    private func setState(_ status: String?) {
        state.text = ["error": "失败", "interrupted": "已中断"][status ?? ""]
        state.textColor = status == "error" ? .systemRed : .secondaryLabel
        state.isHidden = state.text == nil
        mark.image = icon("checkmark")
        mark.isHidden = status != "success"
        spinner.isHidden = status != "running"
        if status == "running" { spinner.startAnimating() } else { spinner.stopAnimating() }
    }

    private func applyTool(_ line: Line, expanded: Bool) {
        let call = line.calls.last ?? [:]
        // 还没有结果时不画空地图。
        if line.note == "success", call["result"] != nil {
            let calls = line.isTrip ? line.calls : [call]
            if amap == nil || !(amapCalls as NSArray).isEqual(to: calls) {
                dropMap()
                if let map = AmapToolCard(tools: calls) {
                    amap = map
                    amapCalls = calls
                    card.insertArrangedSubview(map, at: 1)
                }
            }
        } else { dropMap() }
        symbol.image = icon(amap?.symbol ?? Self.toolSymbol(line.name))
        title.text = amap?.title ?? line.text
        let count = line.calls.count
        detail.text = amap?.detail ?? Self.summary(line)
        setState(line.note)
        describe(line.note, expanded: expanded)
        guard expanded else { return }
        for views in details(line, numbered: count > 1) { addTile([views]) }
    }

    private func describe(_ note: String, expanded: Bool) {
        arrow.image = icon(expanded ? "chevron.up" : "chevron.down")
        header.accessibilityLabel = [title.text, detail.text?.nilIfEmpty, Self.status(note)].compactMap { $0 }.joined(separator: "，")
        header.accessibilityValue = expanded ? "已展开" : "已折叠"
        header.accessibilityHint = expanded ? "收起调用详情" : "展开调用详情"
    }

    private func applySteps(_ line: Line, expanded: Set<String>) {
        dropMap()
        symbol.image = icon(line.note == "running" ? Self.toolSymbol(line.steps.last { $0.note == "running" }?.name ?? "") : "square.stack.3d.up")
        title.text = line.text
        detail.text = line.name
        setState(line.note)
        let open = expanded.contains(line.id)
        describe(line.note, expanded: open)
        guard open else { return }
        var rows: [UIView] = []
        for step in line.steps {
            let shown = expanded.contains(step.id)
            let row = StepRow(symbol: Self.toolSymbol(step.name), title: step.text, detail: Self.summary(step), note: step.note, expanded: shown)
            row.accessibilityLabel = [step.text, Self.summary(step).nilIfEmpty, Self.status(step.note)].compactMap { $0 }.joined(separator: "，")
            row.addAction(touchAction { [weak self] _ in self?.toggleStep?(step.id) }, for: .touchUpInside)
            rows.append(row)
            if shown { rows += details(step, numbered: step.calls.count > 1) }
        }
        addTile(rows, inset: 2)
    }

    private func addTile(_ views: [UIView], inset: CGFloat = 8) {
        let tile = UIStackView(arrangedSubviews: views)
        tile.axis = .vertical
        tile.isLayoutMarginsRelativeArrangement = true
        tile.directionalLayoutMargins = .init(top: inset, leading: Self.tileInset, bottom: inset, trailing: Self.tileInset)
        tile.backgroundColor = .tertiarySystemBackground
        tile.layer.cornerRadius = 12
        tile.layer.cornerCurve = .continuous
        extras.append(tile)
        card.addArrangedSubview(tile)
    }

    private func details(_ line: Line, numbered: Bool) -> [UIView] {
        line.calls.enumerated().flatMap { index, call -> [UIView] in
            var parts = [("args", "调用参数"), ("result", "返回结果")]
            if call.flag("detail") {
                // 接力会话的全文点开时才读取，只列有内容的部分。
                parts = [("thinking", "思考"), ("args", "调用参数"), ("diff", "改动"), ("result", "返回结果")].filter { call.keys.contains($0.0) }
                if !call.flag("loaded") { parts = [("loading", "正在读取…")] }
                else if parts.isEmpty { parts = [("loading", "没有更多内容")] }
            }
            return parts.map { key, caption in
                // 思考是给人读的文字：卡片标题已写明，直接显示正文。
                if key == "thinking", let text = call["thinking"] as? String, text.count <= 8000 {
                    let body = UILabel()
                    body.font = .preferredFont(forTextStyle: .footnote)
                    body.adjustsFontForContentSizeCategory = true
                    body.textColor = .secondaryLabel
                    body.numberOfLines = 0
                    body.text = text.trimmed
                    return body
                }
                let label = UILabel()
                label.font = .preferredFont(forTextStyle: .caption1)
                label.adjustsFontForContentSizeCategory = true
                label.textColor = .secondaryLabel
                label.text = numbered ? "第 \(index + 1) 次 · \(caption)" : caption
                if key == "loading" { return label }
                let value = ToolValue(call[key], resultTool: key == "result" ? line.name : nil, diff: key == "diff")
                values.append(value)
                let block = UIStackView(arrangedSubviews: [label, value])
                block.axis = .vertical
                block.spacing = 4
                block.isLayoutMarginsRelativeArrangement = true
                block.directionalLayoutMargins = .init(top: 0, leading: 0, bottom: line.calls.isEmpty ? 0 : 6, trailing: 0)
                return block
            }
        }
    }

    private static func status(_ note: String) -> String {
        ["success": "已完成", "running": "进行中", "error": "失败", "interrupted": "已中断"][note] ?? "工具调用"
    }

    private static func summary(_ line: Line) -> String {
        let count = line.calls.count
        let subject = subject(line.calls.last ?? [:])
        return [count > 1 ? "\(count) 次" : nil, subject.nilIfEmpty.flatMap { line.text.contains($0) ? nil : $0 }]
            .compactMap { $0 }.joined(separator: " · ")
    }

    /// 折叠时说明这次调用针对什么：命令、路径、网址或关键词。
    private static func subject(_ call: Record) -> String {
        var args = call.object("args")
        if args.isEmpty, let text = call["args"] as? String,
           let parsed = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? Record { args = parsed }
        for key in ["command", "path", "file_path", "url", "query", "pattern", "keywords"] {
            if let text = args.text(key).nilIfEmpty {
                return String(text.prefix(200)).split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
            }
        }
        return ""
    }

    private static func toolSymbol(_ name: String) -> String {
        let name = name.lowercased()
        for (words, symbol) in [(["thinking"], "brain"), (["maps_"], "map"), (["askuser"], "questionmark.bubble"), (["bilieyes", "generatevideo"], "play.rectangle"),
                                (["generateaudio"], "waveform"), (["music"], "music.note"), (["web", "browse", "url"], "globe"), (["bash", "shell", "terminal", "command"], "terminal"),
                                (["write", "edit", "patch"], "square.and.pencil"), (["search", "grep", "glob", "find"], "magnifyingglass"),
                                (["image", "photo"], "photo"), (["memory"], "brain"), (["read", "doc"], "doc.text"), (["ls", "list"], "folder")]
        where words.contains(where: { $0 == "ls" ? name == $0 : name.contains($0) }) { return symbol }
        return "wrench.and.screwdriver"
    }

    private static func fileSymbol(_ kind: String) -> String {
        switch kind {
        case "png", "jpg", "jpeg", "heic", "gif", "webp": "photo"
        case "mp3", "wav", "m4a", "aac", "flac": "waveform"
        case "mp4", "mov", "webm": "film"
        case "csv", "xlsx", "xls": "tablecells"
        case "zip", "gz", "tar": "doc.zipper"
        default: "doc.text"
        }
    }
}

/// 合并卡展开后的一步。
private final class StepRow: UIButton {
    init(symbol: String, title: String, detail: String, note: String, expanded: Bool) {
        super.init(frame: .zero)
        let glyph = UIImageView(image: icon(symbol))
        glyph.tintColor = .secondaryLabel
        glyph.contentMode = .center
        glyph.preferredSymbolConfiguration = .init(textStyle: .caption1)
        let name = UILabel()
        name.text = title
        name.font = .preferredFont(forTextStyle: .footnote)
        name.setContentCompressionResistancePriority(.defaultHigh + 1, for: .horizontal)
        name.setContentHuggingPriority(.defaultHigh, for: .horizontal)
        let subject = UILabel()
        subject.text = detail
        subject.font = .preferredFont(forTextStyle: .caption1)
        subject.textColor = .secondaryLabel
        subject.lineBreakMode = .byTruncatingMiddle
        subject.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let state: UIView
        if note == "running" {
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.transform = CGAffineTransform(scaleX: 0.7, y: 0.7)
            spinner.startAnimating()
            state = spinner
        } else if note == "error" || note == "interrupted" {
            let label = UILabel()
            label.text = note == "error" ? "失败" : "已中断"
            label.font = .preferredFont(forTextStyle: .caption1)
            label.textColor = note == "error" ? .systemRed : .secondaryLabel
            label.adjustsFontForContentSizeCategory = true
            state = label
        } else {
            let mark = UIImageView(image: icon("checkmark"))
            mark.tintColor = .tertiaryLabel
            mark.preferredSymbolConfiguration = .init(textStyle: .caption2)
            state = mark
        }
        let arrow = UIImageView(image: icon(expanded ? "chevron.up" : "chevron.down"))
        arrow.tintColor = .tertiaryLabel
        arrow.preferredSymbolConfiguration = .init(textStyle: .caption2)
        for item in [state, arrow] {
            item.setContentHuggingPriority(.required, for: .horizontal)
            item.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        for label in [name, subject] { label.adjustsFontForContentSizeCategory = true }
        let row = UIStackView(arrangedSubviews: [glyph, name, subject, state, arrow])
        row.alignment = .center
        row.spacing = 8
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            glyph.widthAnchor.constraint(equalToConstant: 22),
            row.leadingAnchor.constraint(equalTo: leadingAnchor), row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 8), row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
        ])
        accessibilityValue = expanded ? "已展开" : "已折叠"
    }
    required init?(coder: NSCoder) { nil }
}
