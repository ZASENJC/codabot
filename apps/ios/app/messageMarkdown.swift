import UIKit

/// 只将 Foundation 的语义映射成允许的文字样式。原始 Markdown 始终留在 Line。
struct MessageMarkdown {
    static let maxLineWidth: CGFloat = 8192

    struct Block {
        enum Kind: Equatable { case prose, code(String), table, rule }
        let kind: Kind
        let text: NSAttributedString
        var width: CGFloat = 0
    }

    let font: UIFont
    let mine: Bool
    private var color: UIColor { mine ? .white : .label }
    private var muted: UIColor { mine ? UIColor.white.withAlphaComponent(0.9) : .secondaryLabel }
    private var fill: UIColor { mine ? UIColor.black.withAlphaComponent(0.18) : .secondarySystemFill }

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

    func blocks(_ source: String) -> [Block] {
        func literal() -> [Block] {
            [Block(kind: .prose, text: NSAttributedString(string: source, attributes: [.font: font, .foregroundColor: color]))]
        }
        // ACT: 单条超长消息或过多独立面板回退完整原文。更大文档需要分段排版。
        guard !source.isEmpty, source.utf8.count <= 256 * 1024, let parsed = try? AttributedString(markdown: source,
            options: .init(allowsExtendedAttributes: false, interpretedSyntax: .full)) else { return literal() }
        var output: [Block] = []
        var paragraph = NSMutableAttributedString()
        var table: MarkdownTable?
        var previousItem: Int?
        func flushText() {
            guard paragraph.length > 0 else { return }
            output.append(Block(kind: .prose, text: paragraph))
            paragraph = NSMutableAttributedString()
        }
        func flushTable() {
            if let table { output.append(table.block(font: font, color: color)) }
            table = nil
        }

        for (intent, range) in parsed.runs[\.presentationIntent] {
            let path = intent?.components ?? []
            let slice = parsed[range]
            guard output.count < 64 else { return literal() }
            if case .tableCell(let column) = path.first?.kind, path.count >= 3,
               case .table(let columns) = path[2].kind {
                let row: Int
                switch path[1].kind {
                case .tableHeaderRow: row = 0
                case .tableRow(let index): row = index
                default: return literal()
                }
                flushText()
                if table?.id != path[2].identity {
                    flushTable()
                    table = MarkdownTable(id: path[2].identity, columns: columns)
                }
                let text = inline(slice, size: font.pointSize * 0.91, bold: row == 0, ink: color)
                text.mutableString.replaceOccurrences(of: "\t", with: " ", options: [], range: NSRange(location: 0, length: text.length))
                guard let table, table.insert(text, row: row, column: column) else { return literal() }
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
                let text = inline(slice, size: font.pointSize * factor, bold: heading > 0, ink: quote ? muted : color)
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
        return output.isEmpty ? literal() : output
    }

    private func inline(_ source: AttributedSubstring, size: CGFloat, bold: Bool, ink: UIColor) -> NSMutableAttributedString {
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
            if run.imageURL != nil {
                value = value == "\u{fffc}" || value.isEmpty ? "图片" : "图片 · " + value
            }
            // 不执行 HTML，不按图片地址取资源，也不把文件路径或自定义 URL 交给系统。
            if let url = run.link ?? run.imageURL, ["https", "http"].contains(url.scheme?.lowercased() ?? ""),
               let host = url.host, !host.isEmpty, url.user == nil, url.password == nil {
                attributes[.link] = url
                attributes[.foregroundColor] = mine ? UIColor.white : UIColor.link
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

extension String {
    /// 连续阅读页沿用相同的文字样式，编辑器仍读取未修改的原文。
    func renderedMarkdown(font: UIFont) -> NSAttributedString {
        let result = NSMutableAttributedString()
        for block in MessageMarkdown(font: font, mine: false).blocks(self) {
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
