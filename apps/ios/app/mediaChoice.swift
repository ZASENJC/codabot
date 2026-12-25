import UIKit

/// 生成图片、视频、语音或音乐前的模型选择页。选中并确认即授权这一次生成，关闭页面等于「稍后」。
final class MediaChoicePage: UITableViewController {
    private let models: [String]
    private let params: Record
    private let message: String
    private let reply: (Record) -> Void
    private var selected = 0
    private var values: [String: String] = [:]
    private var fields: [Record] { params.rows(models[selected]) }

    init(_ q: Record, models: [String], reply: @escaping (Record) -> Void) {
        self.models = models
        self.reply = reply
        params = q.object("modelParams")
        message = q.text("question")
        super.init(style: .insetGrouped)
        title = q.text("title", "选择模型")
        useDefaults()
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        let done = UIBarButtonItem(title: "生成", primaryAction: touchAction { [weak self] _ in self?.submit() })
        done.style = .prominent
        navigationItem.rightBarButtonItem = done
    }

    /// 换模型后改用新模型的默认参数，宿主已按原请求换算好。
    private func useDefaults() {
        values = [:]
        for field in fields {
            values[field.text("field")] = field.text("defaultValue", (field["options"] as? [String])?.first ?? "")
        }
    }

    private func submit() {
        var answer: Record = ["answer": models[selected]]
        if !values.isEmpty { answer["values"] = values }
        finish(answer)
    }

    private func finish(_ answer: Record) {
        dismiss(animated: true) { [reply] in reply(answer) }
    }

    override func numberOfSections(in tableView: UITableView) -> Int { 3 }
    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        section == 0 ? models.count : section == 1 ? fields.count : 1
    }
    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        section == 0 ? message : section == 1 && !fields.isEmpty ? "参数" : nil
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        var content = UIListContentConfiguration.cell()
        cell.accessoryView = nil
        cell.accessoryType = .none
        cell.accessibilityTraits = .button
        cell.selectionStyle = .default
        switch indexPath.section {
        case 0:
            content.text = models[indexPath.row]
            if indexPath.row == selected {
                cell.accessoryType = .checkmark
                cell.accessibilityTraits = [.button, .selected]
            }
        case 1:
            let field = fields[indexPath.row], key = field.text("field")
            content.text = field.text("title")
            cell.selectionStyle = .none
            cell.accessibilityTraits = []
            let button = UIButton(configuration: .plain())
            button.showsMenuAsPrimaryAction = true
            button.changesSelectionAsPrimaryAction = true
            button.menu = UIMenu(children: (field["options"] as? [String] ?? []).map { option in
                UIAction(title: option, state: option == values[key] ? .on : .off) { [weak self] _ in self?.values[key] = option }
            })
            button.accessibilityLabel = field.text("title")
            button.sizeToFit()
            cell.accessoryView = button
        default:
            content.text = "不生成"
            content.textProperties.color = .systemRed
            content.textProperties.alignment = .center
        }
        cell.contentConfiguration = content
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        if indexPath.section == 2 {
            TouchFeedback.play(.tap)
            finish(["skipped": true])
        } else if indexPath.section == 0, indexPath.row != selected {
            selected = indexPath.row
            useDefaults()
            TouchFeedback.play(.selection)
            tableView.reloadData()
        }
    }
}
