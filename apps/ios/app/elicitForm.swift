import UIKit

/// 外部内核的表单提问，解析规则与桌面 `packages/harness/src/acp/acpElicitForm.ts` 一致。
struct ElicitField {
    enum Kind { case single, multi, text, number, integer, boolean }
    struct Choice {
        let value: Any
        let label: String
        let recommended: Bool
    }

    let key: String
    let title: String
    let detail: String
    let kind: Kind
    let choices: [Choice]
    let required: Bool
    let schema: Record
    /// 与本题配对的自由回答（`agy` 的 `<key>_other`）。
    var otherKey: String?

    var picks: Bool { kind == .single || kind == .multi }
    func limit(_ name: String) -> Double? { (schema[name] as? NSNumber)?.doubleValue }

    static func parse(_ schema: Record) -> [ElicitField] {
        let properties = schema.object("properties")
        let required = Set(schema["required"] as? [String] ?? [])
        // JSON 不保证属性顺序，按键名自然排序（q1、q2 … q10）。
        let keys = properties.keys.sorted { $0.compare($1, options: .numeric) == .orderedAscending }
        var paired = Set<String>()
        let fields = keys.compactMap { key -> ElicitField? in
            guard let item = properties[key] as? Record, var field = make(key, item, required.contains(key)) else { return nil }
            let other = key + "_other"
            if field.picks, let extra = properties[other] as? Record, extra.text("type") == "string", options(extra).isEmpty {
                field.otherKey = other
                paired.insert(other)
            }
            return field
        }
        return fields.filter { !paired.contains($0.key) }
    }

    /// Coda 自己的 `askUser` 表单，保持声明的顺序。
    static func ask(_ rows: [Record]) -> [ElicitField] {
        rows.map { row in
            let type = row.text("type")
            let kind: Kind = switch type {
            case "radio", "select": .single
            case "checkbox": .multi
            case "inputNumber": .number
            case "switch": .boolean
            default: .text
            }
            var schema: Record = ["maxLength": 8000]
            if let initial = row["defaultValue"] { schema["default"] = initial }
            let choices = (row["options"] as? [String] ?? []).map { Choice(value: $0, label: $0, recommended: false) }
            return ElicitField(key: row.text("field"), title: row.text("title"), detail: row.text("placeholder"),
                               kind: kind, choices: choices, required: row.flag("required"), schema: schema)
        }
    }

    private static func make(_ key: String, _ item: Record, _ required: Bool) -> ElicitField? {
        let type = item.text("type")
        let choices = options(type == "array" ? item.object("items") : item)
        let kind: Kind
        if type == "array" {
            guard !choices.isEmpty else { return nil }
            kind = .multi
        } else if !choices.isEmpty {
            kind = .single
        } else {
            switch type {
            case "boolean": kind = .boolean
            case "number": kind = .number
            case "integer": kind = .integer
            case "string": kind = .text
            default: return nil
            }
        }
        return ElicitField(key: key, title: item.text("title").trimmed.nilIfEmpty ?? key, detail: item.text("description").trimmed,
                           kind: kind, choices: choices, required: required, schema: item)
    }

    private static func options(_ item: Record) -> [Choice] {
        func choice(_ value: Any?, _ title: String?) -> Choice? {
            let plain: String
            if let text = value as? String { plain = text }
            else if let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() { plain = number.stringValue }
            else { return nil }
            let raw = title?.trimmed.nilIfEmpty ?? plain
            let label = raw.replacingOccurrences(of: "^\\s*[(（]\\s*(recommended|推荐)\\s*[)）]\\s*", with: "",
                                                 options: [.regularExpression, .caseInsensitive])
            return Choice(value: value as Any, label: label.nilIfEmpty ?? raw, recommended: label != raw)
        }
        if let titled = (item["oneOf"] ?? item["anyOf"]) as? [Record] {
            return titled.compactMap { choice($0["const"], $0["title"] as? String) }
        }
        let names = item["enumNames"] as? [Any] ?? []
        return (item["enum"] as? [Any] ?? []).enumerated().compactMap { index, value in
            choice(value, names.indices.contains(index) ? names[index] as? String : nil)
        }
    }
}

/// 提问页：选项点选，开关与输入各用系统控件。关闭页面等于「稍后」，卡片仍留在对话里。
final class ElicitPage: UITableViewController {
    private enum Row { case choice(Int), text(String), toggle, skip }
    private let fields: [ElicitField]
    private let message: String
    private let reply: (Record) -> Void
    private var picked: [String: Set<Int>] = [:]
    private var texts: [String: String] = [:]
    private var flags: [String: Bool] = [:]
    private var done: UIBarButtonItem!

    init(_ title: String, message: String, fields: [ElicitField], reply: @escaping (Record) -> Void) {
        self.fields = fields
        self.reply = reply
        // 内核的默认套话与标题重复，不再显示。
        let generic = message.range(of: "^(the agent has (a|an|\\d+) questions?\\.?|codex 有 \\d+ 个问题)$", options: [.regularExpression, .caseInsensitive])
        self.message = generic == nil ? message.trimmed : ""
        super.init(style: .insetGrouped)
        self.title = title
        for field in fields {
            let initial = field.schema["default"]
            switch field.kind {
            case .single, .multi:
                let values = (field.kind == .multi ? initial as? [Any] : initial.map { [$0] }) ?? []
                picked[field.key] = Set(field.choices.indices.filter { index in
                    values.contains { ($0 as? NSObject) == (field.choices[index].value as? NSObject) }
                })
            case .boolean: flags[field.key] = initial as? Bool ?? false
            default: texts[field.key] = (initial as? String) ?? (initial as? NSNumber)?.stringValue ?? ""
            }
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.keyboardDismissMode = .interactive
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        done = UIBarButtonItem(title: "回答", primaryAction: touchAction { [weak self] _ in self?.submit() })
        done.style = .prominent
        navigationItem.rightBarButtonItem = done
        update()
    }

    private func rows(_ section: Int) -> [Row] {
        guard fields.indices.contains(section) else { return [.skip] }
        let field = fields[section]
        switch field.kind {
        case .single, .multi:
            return field.choices.indices.map { .choice($0) } + (field.otherKey.map { [.text($0)] } ?? [])
        case .boolean: return [.toggle]
        default: return [.text(field.key)]
        }
    }

    // MARK: 校验与提交

    private func number(_ field: ElicitField) -> NSNumber? {
        guard let value = Double((texts[field.key] ?? "").trimmed), value.isFinite,
              field.kind != .integer || value == value.rounded(),
              value >= field.limit("minimum") ?? -.infinity, value <= field.limit("maximum") ?? .infinity else { return nil }
        return field.kind == .integer && abs(value) < 9e15 ? NSNumber(value: Int64(value)) : NSNumber(value: value)
    }

    private func state(_ field: ElicitField) -> (valid: Bool, answered: Bool) {
        let count = picked[field.key]?.count ?? 0
        let text = (texts[field.key] ?? "").trimmed
        let other = field.otherKey.map { !(texts[$0] ?? "").trimmed.isEmpty } ?? false
        switch field.kind {
        case .single: return (count > 0 || !field.required, count > 0 || other)
        case .multi:
            let least = field.limit("minItems") ?? (field.required ? 1 : 0)
            let valid = (count == 0 && !field.required) || (Double(count) >= least && Double(count) <= field.limit("maxItems") ?? .infinity)
            return (valid, count > 0 || other)
        case .boolean: return (true, true)
        case .number, .integer: return (text.isEmpty ? !field.required : number(field) != nil, !text.isEmpty)
        case .text:
            let length = Double(text.unicodeScalars.count)
            let fits = length >= field.limit("minLength") ?? 0 && length <= field.limit("maxLength") ?? .infinity
            return (text.isEmpty ? !field.required : fits, !text.isEmpty)
        }
    }

    private func update() {
        let states = fields.map(state)
        done.isEnabled = states.allSatisfy(\.valid) && states.contains(where: \.answered)
    }

    private func submit() {
        view.endEditing(true)
        update()
        guard done.isEnabled else { return }
        var content: Record = [:]
        for field in fields {
            let values = (picked[field.key] ?? []).sorted().map { field.choices[$0].value }
            switch field.kind {
            case .single: if let value = values.first { content[field.key] = value }
            case .multi: if !values.isEmpty { content[field.key] = values }
            case .boolean: content[field.key] = flags[field.key] ?? false
            case .number, .integer: if let value = number(field) { content[field.key] = value }
            case .text:
                let text = (texts[field.key] ?? "").trimmed
                if !text.isEmpty || (field.limit("minLength") ?? 0) == 0 { content[field.key] = text }
            }
            if let other = field.otherKey { content[other] = (texts[other] ?? "").trimmed }
        }
        finish(["action": "accept", "content": content])
    }

    private func finish(_ answer: Record) {
        dismiss(animated: true) { [reply] in reply(answer) }
    }

    // MARK: 列表

    override func numberOfSections(in tableView: UITableView) -> Int { fields.count + 1 }
    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { rows(section).count }

    override func tableView(_ tableView: UITableView, viewForHeaderInSection section: Int) -> UIView? {
        guard fields.indices.contains(section) else { return nil }
        let field = fields[section]
        let header = UITableViewHeaderFooterView()
        var content = UIListContentConfiguration.header()
        let question = field.kind == .boolean ? "" : (fields.count > 1 ? "\(section + 1). " : "") + field.title
        content.text = [section == 0 ? message : "", question].filter { !$0.isEmpty }.joined(separator: "\n\n")
        content.secondaryText = [field.detail, field.kind == .multi ? "可多选" : ""].filter { !$0.isEmpty }.joined(separator: " · ").nilIfEmpty
        content.textProperties.font = .preferredFont(forTextStyle: .headline)
        content.textProperties.color = .label
        content.textProperties.numberOfLines = 0
        content.secondaryTextProperties.numberOfLines = 0
        header.contentConfiguration = content
        return header
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        cell.accessoryView = nil
        cell.accessoryType = .none
        cell.accessibilityTraits = []
        cell.selectionStyle = .default
        cell.contentView.subviews.filter { $0 is UITextField }.forEach { $0.removeFromSuperview() }
        var content = UIListContentConfiguration.cell()
        content.textProperties.numberOfLines = 0
        switch rows(indexPath.section)[indexPath.row] {
        case .choice(let index):
            let field = fields[indexPath.section], choice = field.choices[index]
            let on = picked[field.key]?.contains(index) == true
            content.text = choice.label
            content.secondaryText = choice.recommended ? "推荐" : nil
            content.secondaryTextProperties.color = .secondaryLabel
            cell.accessoryType = on ? .checkmark : .none
            cell.accessibilityTraits = on ? [.button, .selected] : .button
        case .toggle:
            let field = fields[indexPath.section]
            content.text = field.title
            cell.selectionStyle = .none
            let control = UISwitch()
            control.isOn = flags[field.key] ?? false
            control.accessibilityLabel = field.title
            control.addAction(UIAction { [weak self, weak control] _ in
                self?.flags[field.key] = control?.isOn ?? false
                self?.update()
            }, for: .valueChanged)
            cell.accessoryView = control
        case .text(let key):
            let field = fields[indexPath.section]
            cell.selectionStyle = .none
            let input = UITextField()
            input.text = texts[key]
            input.font = .preferredFont(forTextStyle: .body)
            input.adjustsFontForContentSizeCategory = true
            input.clearButtonMode = .whileEditing
            let other = key == field.otherKey
            input.placeholder = other ? "其他回答（可选）" : field.kind == .text ? "输入回答" : "输入数字"
            input.accessibilityLabel = other ? field.title + "，其他回答" : field.title
            if !other && field.kind != .text { input.keyboardType = .numbersAndPunctuation }
            input.addAction(UIAction { [weak self, weak input] _ in
                self?.texts[key] = input?.text ?? ""
                self?.update()
            }, for: .editingChanged)
            input.addAction(UIAction { [weak input] _ in input?.resignFirstResponder() }, for: .editingDidEndOnExit)
            input.translatesAutoresizingMaskIntoConstraints = false
            cell.contentConfiguration = nil
            cell.contentView.addSubview(input)
            NSLayoutConstraint.activate([
                input.leadingAnchor.constraint(equalTo: cell.contentView.layoutMarginsGuide.leadingAnchor),
                input.trailingAnchor.constraint(equalTo: cell.contentView.layoutMarginsGuide.trailingAnchor),
                input.topAnchor.constraint(equalTo: cell.contentView.topAnchor),
                input.bottomAnchor.constraint(equalTo: cell.contentView.bottomAnchor),
                input.heightAnchor.constraint(greaterThanOrEqualToConstant: 48)
            ])
            return cell
        case .skip:
            content.text = "跳过"
            content.textProperties.color = .systemRed
            content.textProperties.alignment = .center
            cell.accessibilityTraits = .button
        }
        cell.contentConfiguration = content
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        switch rows(indexPath.section)[indexPath.row] {
        case .skip:
            TouchFeedback.play(.tap)
            finish(["action": "decline"])
        case .choice(let index):
            let field = fields[indexPath.section]
            var current = picked[field.key] ?? []
            if current.remove(index) == nil {
                // 单选换成新选项，再点一次取消，好只用「其他回答」作答。多选到上限后不再增加。
                if field.kind == .single { current = [index] }
                else if Double(current.count) < field.limit("maxItems") ?? .infinity { current.insert(index) }
                else { return }
            }
            picked[field.key] = current
            TouchFeedback.play(.selection)
            tableView.reconfigureRows(at: field.choices.indices.map { IndexPath(row: $0, section: indexPath.section) })
            update()
        default: break
        }
    }
}
