import UIKit

/// 只将 Foundation 的语义映射成允许的文字样式。原始 Markdown 始终留在 Line。
struct MessageMarkdown {
    static let maxLineWidth: CGFloat = 8192

    struct Block {
        enum Kind: Equatable { case prose, code(String), table, rule, images([OnlineImage.Link]) }
        let kind: Kind
        let text: NSAttributedString
        var width: CGFloat = 0
    }

    let font: UIFont
    let mine: Bool
    private var color: UIColor { .label }
    private var muted: UIColor { .secondaryLabel }
    private var fill: UIColor { mine ? .onBrandContainer.withAlphaComponent(0.13) : .secondarySystemFill }

    // 引用只显示两行摘要。保留段落间隔，不把链接和图片动作带进定位按钮。
    static func preview(_ source: String) -> String {
        let excerpt = String(source.prefix(400))
        guard !excerpt.isEmpty, let parsed = try? AttributedString(markdown: excerpt,
            options: .init(allowsExtendedAttributes: false, interpretedSyntax: .full)) else { return excerpt }
        return parsed.runs[\.presentationIntent].map { _, range in
            String(parsed[range].characters)
        }.joined(separator: " ").replacingOccurrences(of: "\u{fffc}", with: "图片")
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    /// 已写完的段落按原文缓存。流式回复每次只重新解析最后一段，不随全文变长而变慢。
    private final class Parsed { let blocks: [Block]; init(_ blocks: [Block]) { self.blocks = blocks } }
    private static let cache: NSCache<NSString, Parsed> = {
        let cache = NSCache<NSString, Parsed>()
        cache.countLimit = 200
        return cache
    }()

    func blocks(_ source: String, sectioned: Bool = true) -> [Block] {
        let literal = [Block(kind: .prose, text: NSAttributedString(string: source, attributes: [.font: font, .foregroundColor: color]))]
        // ACT: 单条超长消息或过多独立面板回退完整原文。
        guard !source.isEmpty, source.utf8.count <= 256 * 1024 else { return literal }
        let sections = sectioned ? Self.sections(source) : [source[...]]
        var output: [Block] = []
        for (index, section) in sections.enumerated() {
            let text = String(section)
            let key = "\(mine)|\(font.pointSize)|\(text)" as NSString
            let last = index == sections.count - 1
            if !last, let known = Self.cache.object(forKey: key) {
                output += known.blocks
            } else {
                guard let made = parse(text) else { return literal }
                if !last { Self.cache.setObject(Parsed(made), forKey: key) }
                output += made
            }
            guard output.count <= 96 else { return literal }
        }
        return output.isEmpty ? literal : output
    }

    /// 只在空行之后、另起的普通段落或标题前切开，列表、表格、引用和代码块不会被拆散。
    /// 切点只取决于前文，流式追加时前面各段保持不变。
    private static func sections(_ source: String) -> [Substring] {
        guard source.utf8.count > 3000,
              source.range(of: "(?m)^ {0,3}\\[[^\\]\\n]+\\]:|<!--|<(pre|script|style|textarea)\\b",
                           options: [.regularExpression, .caseInsensitive]) == nil else { return [source[...]] }
        var result: [Substring] = []
        var start = source.startIndex
        var size = 0, total = 0
        var blank = false
        var fence: (mark: Character, count: Int, indent: Int)?
        for line in source.split(separator: "\n", omittingEmptySubsequences: false) {
            let body = line.drop { $0 == " " || $0 == "\t" }
            let indent = line.count - body.count
            if fence == nil, blank, size >= max(2400, total / 8), startsParagraph(line) {
                result.append(source[start..<line.startIndex])
                start = line.startIndex
                size = 0
            }
            if let mark = body.first, mark == "`" || mark == "~" {
                let run = body.prefix { $0 == mark }.count
                if let open = fence {
                    if open.mark == mark, run >= open.count, indent <= open.indent + 3, body.dropFirst(run).allSatisfy(\.isWhitespace) { fence = nil }
                } else if run >= 3, mark == "~" || !body.dropFirst(run).contains("`") { fence = (mark, run, indent) }
            }
            blank = body.isEmpty
            let bytes = line.utf8.count + 1
            size += bytes
            total += bytes
        }
        result.append(source[start...])
        return result
    }

    private static func startsParagraph(_ line: Substring) -> Bool {
        guard let first = line.first else { return false }
        return first.isLetter || first == "#" || (line.hasPrefix("**") && line.dropFirst(2).first?.isLetter == true)
    }

    private func parse(_ source: String) -> [Block]? {
        guard let parsed = try? AttributedString(markdown: source,
            options: .init(allowsExtendedAttributes: false, interpretedSyntax: .full)) else { return nil }
        var output: [Block] = []
        var paragraph = NSMutableAttributedString()
        var table: MarkdownTable?
        var previousItem: Int?
        func flushText() {
            guard paragraph.length > 0 else { return }
            output.append(Block(kind: .prose, text: paragraph))
            paragraph = NSMutableAttributedString()
        }
        // 相邻图片并成一行，中间只隔着图片说明时也算相邻。
        func add(_ images: [OnlineImage.Link]) {
            flushText()
            if case .images(let known)? = output.last?.kind {
                output[output.count - 1] = Block(kind: .images(known + images), text: NSAttributedString())
            } else { output.append(Block(kind: .images(images), text: NSAttributedString())) }
        }
        func flushTable() {
            if let table { output.append(table.block(font: font, color: color)) }
            table = nil
        }

        for (intent, range) in parsed.runs[\.presentationIntent] {
            let path = intent?.components ?? []
            let slice = parsed[range]
            guard output.count < 64 else { return nil }
            if case .tableCell(let column) = path.first?.kind, path.count >= 3,
               case .table(let columns) = path[2].kind {
                let row: Int
                switch path[1].kind {
                case .tableHeaderRow: row = 0
                case .tableRow(let index): row = index
                default: return nil
                }
                flushText()
                if table?.id != path[2].identity {
                    flushTable()
                    table = MarkdownTable(id: path[2].identity, columns: columns)
                }
                // 单元格里放不下图片，保留可点的「图片」。
                var ignored: [OnlineImage.Link]?
                let text = inline(slice, size: font.pointSize * 0.91, bold: row == 0, ink: color, images: &ignored)
                text.mutableString.replaceOccurrences(of: "\t", with: " ", options: [], range: NSRange(location: 0, length: text.length))
                guard let table, table.insert(text, row: row, column: column) else { return nil }
                continue
            }
            flushTable()
            switch path.first?.kind {
            case .codeBlock(let language):
                flushText()
                var code = String(slice.characters)
                if code.last == "\n" { code.removeLast() }
                let name = language?.split(whereSeparator: { $0.isWhitespace }).first.map { String($0.prefix(32)) } ?? "代码"
                let text = NSAttributedString(string: code, attributes: [
                    .font: UIFont.monospacedSystemFont(ofSize: font.pointSize * 0.87, weight: .regular),
                    .foregroundColor: color
                ])
                output.append(Block(kind: .code(name), text: text))
            case .thematicBreak:
                flushText()
                output.append(Block(kind: .rule, text: NSAttributedString(string: "⸻", attributes: [.font: font, .foregroundColor: muted])))
            default:
                var heading = 0
                var quote = false
                var depth = 0
                var marker = ""
                for (i, node) in path.enumerated() {
                    switch node.kind {
                    case .header(let level): heading = level
                    case .blockQuote: quote = true
                    case .listItem(let ordinal):
                        if depth == 0 {
                            if previousItem != node.identity, i + 1 < path.count {
                                if case .orderedList = path[i + 1].kind { marker = "\(ordinal)." }
                                else { marker = "•" }
                            }
                            previousItem = node.identity
                        }
                        depth += 1
                    default: break
                    }
                }
                let factor: CGFloat = switch heading {
                case 1: 1.38
                case 2: 1.23
                case 3: 1.12
                default: 1
                }
                var found: [OnlineImage.Link]? = []
                let text = inline(slice, size: font.pointSize * factor, bold: heading > 0, ink: quote ? muted : color, images: &found)
                var images = found ?? []
                if !images.isEmpty, heading == 0 {
                    // 图片旁只有短标签时用作说明，不再单独占一行。
                    let label = text.string.trimmingCharacters(in: .whitespacesAndNewlines.union(.init(charactersIn: "：:-–—·（）()")))
                    // 地址两侧各有空格时只留一个。
                    text.mutableString.replaceOccurrences(of: "  ", with: " ", options: [], range: NSRange(location: 0, length: text.length))
                    if label.count <= 24, !label.contains("\u{2028}") {
                        if images[0].caption.isEmpty { images[0].caption = label }
                        add(images)
                        continue
                    }
                }
                defer { if !images.isEmpty { add(images) } }
                if marker == "•", text.length >= 4 {
                    let prefix = (text.string as NSString).substring(to: 4).lowercased()
                    if prefix == "[x] " || prefix == "[ ] " {
                        marker = prefix == "[x] " ? "☑︎" : "☐"
                        text.deleteCharacters(in: NSRange(location: 0, length: 4))
                    }
                }
                let prefix = (quote ? "▎" : "") + (marker.isEmpty ? "" : marker + " ")
                let lead = NSAttributedString(string: prefix, attributes: [.font: font, .foregroundColor: quote ? muted : color])
                if prefix.isEmpty && text.length == 0 { continue }
                let style = NSMutableParagraphStyle()
                style.lineSpacing = 2
                style.paragraphSpacingBefore = paragraph.length == 0 ? 0 : heading > 0 ? 13 : depth > 0 ? 4 : 8
                style.firstLineHeadIndent = min(4, CGFloat(max(0, depth - 1))) * 14
                style.headIndent = style.firstLineHeadIndent + min(ceil(lead.size().width), 78)
                if paragraph.length > 0 { paragraph.append(NSAttributedString(string: "\n", attributes: [.font: font])) }
                let start = paragraph.length
                paragraph.append(lead)
                paragraph.append(text)
                paragraph.addAttribute(.paragraphStyle, value: style, range: NSRange(location: start, length: paragraph.length - start))
            }
        }
        flushTable()
        flushText()
        return output
    }

    private func inline(_ source: AttributedSubstring, size: CGFloat, bold: Bool, ink: UIColor, images: inout [OnlineImage.Link]?) -> NSMutableAttributedString {
        let result = NSMutableAttributedString()
        for run in source.runs {
            let intent = run.inlinePresentationIntent ?? []
            let code = intent.contains(.code)
            let strong = bold || intent.contains(.stronglyEmphasized)
            let weight: UIFont.Weight = strong ? .bold : .regular
            let face = code ? UIFont.monospacedSystemFont(ofSize: size * 0.9, weight: weight) :
                UIFont.systemFont(ofSize: size, weight: weight)
            var attributes: [NSAttributedString.Key: Any] = [.font: face, .foregroundColor: ink]
            if code { attributes[.backgroundColor] = fill }
            if intent.contains(.emphasized) { attributes[.obliqueness] = 0.18 }
            if intent.contains(.strikethrough) { attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
            var value = String(source[run.range].characters)
            if intent.contains(.softBreak) || intent.contains(.lineBreak) { value = "\u{2028}" }
            var target = run.link ?? run.imageURL
            // 图片地址换成图片本身，正文不留地址。
            let bare = value.trimmingCharacters(in: .whitespaces)
            if let file = target.flatMap(WorkFile.link) {
                target = file
                if run.imageURL != nil, images != nil {
                    images?.append(.init(url: file, caption: value == "\u{fffc}" ? "" : value))
                    continue
                }
                if run.imageURL != nil { value = "图片" }
            } else if let url = run.imageURL.flatMap(OnlineImage.accept) ?? OnlineImage.recognize(run.link ?? URL(string: bare, encodingInvalidCharacters: false)) {
                let named = run.imageURL == nil && URL(string: bare)?.scheme == nil
                if images != nil {
                    if images?.last?.url != url {
                        images?.append(.init(url: url, caption: run.imageURL == nil || value == "\u{fffc}" ? "" : value))
                    }
                    // 有文字的链接仍可点开原页面。
                    if !named { continue }
                }
                if !named { value = "图片"; attributes[.backgroundColor] = nil; target = url }
            } else if run.link == nil, !code, images != nil, value.contains("://") {
                let found = OnlineImage.find(in: value)
                for (range, _) in found.reversed() { value.removeSubrange(range) }
                images?.append(contentsOf: found.map { .init(url: $0.1, caption: "") })
            } else if run.imageURL != nil {
                value = value == "\u{fffc}" || value.isEmpty ? "图片" : "图片 · " + value
            }
            // 不执行 HTML，也不把文件路径或自定义 URL 交给系统。
            if let url = target, ["https", "http"].contains(url.scheme?.lowercased() ?? ""),
               let host = url.host, !host.isEmpty, url.user == nil, url.password == nil {
                link(url)
            } else if let url = target, WorkFile.path(url) != nil {
                link(url)
            }
            func link(_ url: URL) {
                attributes[.link] = url
                attributes[.foregroundColor] = mine ? UIColor.onBrandContainer : UIColor.link
                attributes[.underlineStyle] = NSUnderlineStyle.single.rawValue
            }
            result.append(NSAttributedString(string: value, attributes: attributes))
        }
        return result
    }
}

/// 以整列的实际字宽设置制表位，保留空单元格。整张表只用一个可选文字视图。
private final class MarkdownTable {
    let id: Int
    private static let columnGap: CGFloat = 20
    private let columns: [PresentationIntent.TableColumn]
    private var rows: [Int: [Int: NSAttributedString]] = [:]
    private var widths: [CGFloat]
    private var totalWidth: CGFloat

    init(id: Int, columns: [PresentationIntent.TableColumn]) {
        self.id = id
        self.columns = columns
        let minimum: CGFloat = 24
        widths = Array(repeating: minimum, count: columns.count)
        totalWidth = 5 + minimum * CGFloat(columns.count) + Self.columnGap * CGFloat(max(0, columns.count - 1))
    }

    func insert(_ text: NSAttributedString, row: Int, column: Int) -> Bool {
        guard !columns.isEmpty, columns.indices.contains(column), row >= 0, row < 8192 / columns.count else { return false }
        let width = max(widths[column], ceil(text.size().width) + 2)
        totalWidth += width - widths[column]
        guard totalWidth <= MessageMarkdown.maxLineWidth else { return false }
        widths[column] = width
        rows[row, default: [:]][column] = text
        return true
    }

    func block(font: UIFont, color: UIColor) -> MessageMarkdown.Block {
        let style = NSMutableParagraphStyle()
        style.paragraphSpacing = 7
        var width: CGFloat = 1
        style.tabStops = columns.enumerated().map { i, column in
            let alignment: NSTextAlignment
            let position: CGFloat
            switch column.alignment {
            case .center: alignment = .center; position = width + widths[i] / 2
            case .right: alignment = .right; position = width + widths[i]
            default: alignment = .left; position = width
            }
            width += widths[i] + Self.columnGap
            return NSTextTab(textAlignment: alignment, location: position)
        }
        let result = NSMutableAttributedString()
        let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        for row in 0...(rows.keys.max() ?? 0) {
            if row > 0 { result.append(NSAttributedString(string: "\n", attributes: attributes)) }
            for column in columns.indices {
                result.append(NSAttributedString(string: "\t", attributes: attributes))
                if let cell = rows[row]?[column] { result.append(cell) }
            }
        }
        result.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: result.length))
        return .init(kind: .table, text: result, width: totalWidth)
    }
}

/// 设计令牌 `--uiBrandContainer` 与 `--uiOnBrandContainer`，用于用户消息的淡蓝底。
extension UIColor {
    static let brandContainer = UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(red: 28 / 255, green: 59 / 255, blue: 99 / 255, alpha: 1) : UIColor(red: 222 / 255, green: 239 / 255, blue: 1, alpha: 1) }
    static let onBrandContainer = UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(red: 197 / 255, green: 228 / 255, blue: 1, alpha: 1) : UIColor(red: 32 / 255, green: 83 / 255, blue: 141 / 255, alpha: 1) }
}

extension String {
    /// 连续阅读页沿用相同的文字样式，编辑器仍读取未修改的原文。
    func renderedMarkdown(font: UIFont) -> NSAttributedString {
        let result = NSMutableAttributedString()
        for block in MessageMarkdown(font: font, mine: false).blocks(self, sectioned: false) {
            if result.length > 0 { result.append(NSAttributedString(string: "\n\n", attributes: [.font: font])) }
            if case .code = block.kind {
                let code = NSMutableAttributedString(attributedString: block.text)
                code.addAttribute(.backgroundColor, value: UIColor.secondarySystemFill, range: NSRange(location: 0, length: code.length))
                result.append(code)
            } else if block.kind == .table {
                // 阅读页没有独立横向滚动区，用分隔线代替超出正文宽度的制表位。
                let table = NSMutableAttributedString(attributedString: block.text)
                let range = NSRange(location: 0, length: table.length)
                table.removeAttribute(.paragraphStyle, range: range)
                table.mutableString.replaceOccurrences(of: "\t", with: " │ ", options: [], range: range)
                result.append(table)
            } else { result.append(block.text) }
        }
        return result
    }
}
