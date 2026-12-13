import UIKit

/// 供应商只在本机编辑。测试沿用宿主的模型目录与单模型探测，不先保存草稿。
final class ProviderEditor: UITableViewController, UITextFieldDelegate, UIAdaptivePresentationControllerDelegate {
    private enum Row { case name, format, address, secret, connection, models, catalog, test, remove }
    private struct ProbeStatus {
        let ok: Bool
        let detail: String
    }

    var onChange: (() -> Void)?
    private let record: Record
    private let name = UITextField()
    private let address = UITextField()
    private let secret = UITextField()
    private let models = UITextField()
    private let protocolPicker = UIButton(type: .system)
    private let formats = [("openai", "OpenAI 自动"), ("openaiCompletions", "Chat Completions"),
                           ("openaiResponses", "Responses"), ("anthropic", "Anthropic Messages")]
    private var selectedFormat = "openai"
    private var catalog: [Record] = []
    private var status: [Row: ProbeStatus] = [:]
    private var active: Row?
    private var probe: Task<Void, Never>?
    private var dirty = false
    private var saving = false
    private var groups: [[Row]] {
        var list: [[Row]] = [[.name, .format], [.address, .secret, .connection],
                             catalog.isEmpty ? [.models, .test] : [.models, .catalog, .test]]
        if !record.isEmpty { list.append([.remove]) }
        return list
    }
    private var ids: [String] {
        var seen = Set<String>()
        return (models.text ?? "").components(separatedBy: CharacterSet(charactersIn: ",，\n"))
            .compactMap { $0.trimmed.nilIfEmpty }.filter { seen.insert($0).inserted }
    }

    init(_ record: Record) {
        self.record = record
        super.init(style: .insetGrouped)
        title = record.isEmpty ? "添加供应商" : "编辑供应商"
        selectedFormat = record.text("protocol", "openai")
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: touchAction { [weak self] _ in self?.close() })
    }
    required init?(coder: NSCoder) { nil }
    deinit { probe?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.keyboardDismissMode = .interactive
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 54
        let save = UIBarButtonItem(image: icon("checkmark"), primaryAction: touchAction(title: "保存") { [weak self] _ in self?.save() })
        save.style = .prominent
        save.tintColor = .systemBlue
        save.accessibilityLabel = "保存供应商"
        navigationItem.rightBarButtonItem = save
        navigationController?.presentationController?.delegate = self
        for (field, text) in [(name, "供应商名称"), (address, "https://…/v1"), (secret, "可选"), (models, "输入模型 ID")] {
            field.placeholder = text
            field.font = .preferredFont(forTextStyle: .body)
            field.adjustsFontForContentSizeCategory = true
            field.autocorrectionType = .no
            field.autocapitalizationType = .none
            field.smartDashesType = .no
            field.smartQuotesType = .no
            field.spellCheckingType = .no
            field.clearButtonMode = .whileEditing
            field.returnKeyType = field === models ? .done : .next
            field.delegate = self
            field.addTarget(self, action: #selector(changed), for: .editingChanged)
        }
        name.text = record.text("name")
        address.text = record.text("baseUrl")
        address.keyboardType = .URL
        secret.isSecureTextEntry = true
        if record.flag("hasApiKey") { secret.placeholder = "留空沿用已保存的密钥" }
        models.text = record.rows("models").filter { $0.text("type", "text") == "text" }.map { $0.text("id") }.joined(separator: ", ")
        protocolPicker.enableTouchMenu()
        protocolPicker.contentHorizontalAlignment = .trailing
        protocolPicker.tintColor = .secondaryLabel
        configureMenu()
        updateSave()
    }

    private func configureMenu() {
        var style = UIButton.Configuration.plain()
        style.title = formats.first { $0.0 == selectedFormat }?.1 ?? selectedFormat
        style.image = icon("chevron.up.chevron.down")
        style.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(textStyle: .caption1, scale: .small)
        style.imagePlacement = .trailing
        style.imagePadding = 6
        style.contentInsets = .zero
        protocolPicker.configuration = style
        protocolPicker.accessibilityLabel = "接口协议"
        protocolPicker.accessibilityValue = style.title
        protocolPicker.menu = UIMenu(children: formats.map { key, title in
            UIAction(title: title, state: key == selectedFormat ? .on : .off) { [weak self] _ in
                guard let self, selectedFormat != key else { return }
                TouchFeedback.play(.selection)
                selectedFormat = key
                configureMenu()
                changed(address)
            }
        })
    }

    private func editor(_ title: String, _ control: UIControl) -> UITableViewCell {
        let cell = UITableViewCell(style: .default, reuseIdentifier: nil)
        cell.selectionStyle = .none
        let label = UILabel()
        label.text = title
        label.font = .preferredFont(forTextStyle: .body)
        label.adjustsFontForContentSizeCategory = true
        label.setContentCompressionResistancePriority(.required, for: .horizontal)
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        control.accessibilityLabel = title
        let vertical = traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        let stack = UIStackView(arrangedSubviews: [label, control])
        stack.axis = vertical ? .vertical : .horizontal
        stack.alignment = vertical ? .fill : .center
        stack.spacing = vertical ? 4 : 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        cell.contentView.addSubview(stack)
        let m = cell.contentView.layoutMarginsGuide
        if !vertical {
            label.setContentHuggingPriority(.required, for: .horizontal)
            label.widthAnchor.constraint(greaterThanOrEqualToConstant: 72).isActive = true
        }
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: m.leadingAnchor), stack.trailingAnchor.constraint(equalTo: m.trailingAnchor),
            stack.topAnchor.constraint(equalTo: cell.contentView.topAnchor, constant: 5),
            stack.bottomAnchor.constraint(equalTo: cell.contentView.bottomAnchor, constant: -5),
            control.heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
        ])
        return cell
    }

    override func numberOfSections(in tableView: UITableView) -> Int { groups.count }
    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { groups[section].count }
    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        ["基本信息", "连接", "文本模型", nil][section]
    }
    override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
        switch section {
        case 1: return "密钥保存在本机钥匙串。测试连接只读取模型列表。"
        case 2: return "多个 ID 用逗号分隔。测试模型会发送一条简短请求，可能产生费用。"
        default: return nil
        }
    }
    override func tableView(_ tableView: UITableView, cellForRowAt index: IndexPath) -> UITableViewCell {
        let row = groups[index.section][index.row]
        switch row {
        case .name: return editor("名称", name)
        case .format: return editor("协议", protocolPicker)
        case .address: return editor("服务地址", address)
        case .secret: return editor("API Key", secret)
        case .models: return editor("模型 ID", models)
        default: break
        }
        let cell = UITableViewCell(style: .default, reuseIdentifier: nil)
        var config = cell.defaultContentConfiguration()
        let tone: UIColor = row == .remove ? .systemRed : .systemBlue
        config.textProperties.color = tone
        config.imageProperties.tintColor = tone
        cell.accessibilityTraits.insert(.button)
        switch row {
        case .connection: config.text = "测试连接"; config.image = icon("network")
        case .test: config.text = "测试模型"; config.image = icon("play.circle")
        case .catalog:
            config.text = "从列表选择模型"; config.image = icon("list.bullet")
            cell.accessoryView = modelPicker(for: .catalog)
        case .remove: config.text = "删除供应商"; config.image = icon("trash")
        default: break
        }
        if row == .test && ids.count > 1 { cell.accessoryView = modelPicker(for: .test) }
        if active == row {
            config.text = "正在测试…"
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            cell.accessoryView = spinner
        } else if let result = status[row] {
            config.image = icon(result.ok ? "checkmark.circle.fill" : "exclamationmark.circle.fill")
            config.imageProperties.tintColor = result.ok ? .systemGreen : .systemOrange
            config.secondaryText = result.detail
            config.secondaryTextProperties.numberOfLines = 0
            config.secondaryTextProperties.color = .secondaryLabel
        }
        cell.contentConfiguration = config
        return cell
    }
    override func tableView(_ tableView: UITableView, didSelectRowAt index: IndexPath) {
        tableView.deselectRow(at: index, animated: true)
        let row = groups[index.section][index.row]
        switch row {
        case .name: name.becomeFirstResponder()
        case .address: address.becomeFirstResponder()
        case .secret: secret.becomeFirstResponder()
        case .models: models.becomeFirstResponder()
        case .format: protocolPicker.performPrimaryAction()
        case .connection: if active == nil { test(row) }
        case .test, .catalog:
            guard active == nil else { return }
            if let button = tableView.cellForRow(at: index)?.accessoryView as? UIButton {
                button.performPrimaryAction()
            } else if row == .test { test(row) }
        case .remove: removeProvider()
        }
    }

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
        let fields = [name, address, secret, models]
        if let i = fields.firstIndex(of: field), i + 1 < fields.count { fields[i + 1].becomeFirstResponder() }
        else { view.endEditing(true) }
        return true
    }

    @objc private func changed(_ field: UITextField) {
        dirty = true
        navigationController?.isModalInPresentation = true
        if field !== name {
            let old = active != nil || status[.test] != nil || (field !== models && (status[.connection] != nil || !catalog.isEmpty))
            probe?.cancel()
            active = nil
            status.removeValue(forKey: .test)
            if field !== models { status.removeAll(); catalog.removeAll() }
            if old { refreshResults() }
            else if field === models, let row = groups[2].firstIndex(of: .test),
                    let cell = tableView.cellForRow(at: IndexPath(row: row, section: 2)) {
                if ids.count > 1 && cell.accessoryView == nil { cell.accessoryView = modelPicker(for: .test) }
                if ids.count <= 1 { cell.accessoryView = nil }
            }
        }
        updateSave()
    }

    private func updateSave() {
        navigationItem.rightBarButtonItem?.isEnabled = !saving && active == nil &&
            name.text?.trimmed.nilIfEmpty != nil && address.text?.trimmed.nilIfEmpty != nil && !ids.isEmpty
    }

    private func refreshResults() {
        let focus = [address, secret, models].first { $0.isFirstResponder }
        UIView.performWithoutAnimation {
            tableView.reloadSections(IndexSet(integersIn: 1...2), with: .none)
            if let focus { focus.becomeFirstResponder() }
        }
        updateSave()
    }

    private func modelPicker(for row: Row) -> UIButton {
        let button = UIButton(type: .system)
        button.setImage(icon("chevron.up.chevron.down"), for: .normal)
        button.frame.size = CGSize(width: 44, height: 44)
        button.accessibilityLabel = row == .catalog ? "选择文本模型" : "选择要测试的模型"
        button.enableTouchMenu()
        button.preferredMenuElementOrder = .fixed
        button.menu = UIMenu(children: [ModelMenu.deferred { [weak self] in
            guard let self, active == nil else { return [] }
            if row == .test {
                return ids.map { id in touchAction(.selection, title: id) { [weak self] _ in self?.test(.test, model: id) } }
            }
            let rows = catalog.map { Item($0.text("label", $0.text("id")), $0.text("id"), id: $0.text("id")) }
            return ModelMenu.multiple(rows, selected: ids, title: "选择文本模型") { [weak self] selected in
                guard let self else { return }
                models.text = selected.joined(separator: ", ")
                changed(models)
            }
        }])
        return button
    }

    private func test(_ row: Row, model: String? = nil) {
        view.endEditing(true)
        guard let endpoint = address.text?.trimmed.nilIfEmpty else { TouchFeedback.play(.warning); address.becomeFirstResponder(); return }
        TouchFeedback.play(.tap)
        let probe = ProviderProbe(baseUrl: endpoint, protocol: selectedFormat, id: record.text("id").nilIfEmpty,
                                  apiKey: secret.text?.trimmed.nilIfEmpty)
        if row == .connection { run(probe, row: row); return }
        guard let id = model ?? ids.first, ids.contains(id) else { models.becomeFirstResponder(); return }
        confirm("测试模型？", "将向 \(id) 发送一条简短消息，可能产生费用。", button: "测试") { [weak self] in
            var request = probe
            request.modelId = id
            request.modelType = "text"
            self?.run(request, row: row)
        }
    }

    private func run(_ input: ProviderProbe, row: Row) {
        guard active == nil else { return }
        active = row
        status.removeValue(forKey: row)
        refreshResults()
        probe = Task { [weak self] in
            do {
                if row == .connection {
                    let reply = try await API().json(.desktopProvidersFetchModels, input.fields())
                    try Task.checkCancellation()
                    guard let self else { return }
                    catalog = reply.rows("items").filter { $0.text("type", "text") == "text" }
                    let message = catalog.isEmpty ? "已连接，目录未返回文本模型，请手动输入 ID" : "连接成功，共 \(catalog.count) 个文本模型"
                    status[row] = ProbeStatus(ok: true, detail: message)
                } else {
                    let result: ProviderTestResult = try await API().typed(.desktopProvidersTestModel, body: input.fields())
                    try Task.checkCancellation()
                    let info = result.detail.nilIfEmpty ?? (result.ok ? "模型可用" : "模型不可用")
                    self?.status[row] = ProbeStatus(ok: result.ok, detail: "\(input.modelId ?? "") · \(result.latencyMs) ms\n\(info)")
                }
            } catch is CancellationError { return }
            catch {
                guard !Task.isCancelled else { return }
                if row == .connection { self?.catalog.removeAll() }
                self?.status[row] = ProbeStatus(ok: false, detail: error.localizedDescription)
            }
            self?.active = nil
            self?.refreshResults()
            if let self, let result = status[row] {
                TouchFeedback.play(result.ok ? .success : .error, from: self)
                UIAccessibility.post(notification: .announcement, argument: result.detail)
            }
        }
    }

    func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) { close() }
    private func close() {
        guard !saving else { return }
        if dirty {
            confirm("放弃更改？", "尚未保存的内容会丢失。", button: "放弃", destructive: true) { [weak self] in self?.dismiss(animated: true) }
        } else { dismiss(animated: true) }
    }
    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed || navigationController?.isBeingDismissed == true { probe?.cancel(); secret.text = nil }
    }

    private func removeProvider() {
        confirm("删除供应商？", "此设备保存的密钥也将移除。", button: "删除", destructive: true) { [weak self] in
            guard let self else { return }
            persist(.desktopProvidersRemove, ["id": record.text("id")])
        }
    }
    private func save() {
        let old = record.rows("models")
        var entries = old.filter { $0.text("type", "text") != "text" }
        entries += ids.map { id in old.first { $0.text("id") == id } ?? ["id": id, "label": String(id.prefix(128)), "type": "text"] }
        var input: Record = ["name": name.text?.trimmed ?? "", "baseUrl": address.text?.trimmed ?? "",
                             "protocol": selectedFormat, "enabled": record.flag("enabled", true), "models": entries]
        input["id"] = record["id"]
        input["apiKey"] = secret.text?.trimmed.nilIfEmpty
        persist(.desktopProvidersSave, input)
    }
    private func persist(_ endpoint: Endpoint, _ body: Record) {
        guard !saving else { return }
        view.endEditing(true)
        probe?.cancel()
        active = nil
        saving = true
        navigationController?.isModalInPresentation = true
        tableView.isUserInteractionEnabled = false
        updateSave()
        performTask { [self] in
            defer {
                saving = false
                navigationController?.isModalInPresentation = dirty
                tableView.isUserInteractionEnabled = true
                refreshResults()
            }
            _ = try await API().json(endpoint, body)
            TouchFeedback.play(.success, from: self)
            secret.text = nil
            dirty = false
            dismiss(animated: true, completion: onChange)
        }
    }
}
