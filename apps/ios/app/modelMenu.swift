import UIKit

/// 系统菜单沿用原按钮的玻璃、图标和尺寸。弹出后保留工具栏按钮，收起时回到原控件。
@MainActor
final class ModelPicker: UpperMenuAnchor {
    private weak var source: UIButton?
    private var dismissing = false
    private var nextMenu: (() -> Void)?

    func afterDismissal(_ action: @escaping () -> Void) {
        if isHidden && !dismissing { action() }
        else { nextMenu = action }
    }

    override func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                         willEndFor configuration: UIContextMenuConfiguration,
                                         animator: UIContextMenuInteractionAnimating?) {
        dismissing = true
        super.contextMenuInteraction(interaction, willEndFor: configuration, animator: animator)
        if let animator { animator.addCompletion { [weak self] in self?.finishDismissal() } }
        else { finishDismissal() }
    }

    private func finishDismissal() {
        dismissing = false
        let action = nextMenu
        nextMenu = nil
        action?()
    }

    func align(above button: UIButton) {
        isHidden = true
        source = button
        setContentHuggingPriority(.fittingSizeLevel, for: .horizontal)
        setContentCompressionResistancePriority(.fittingSizeLevel, for: .horizontal)
        translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            centerXAnchor.constraint(equalTo: button.centerXAnchor),
            bottomAnchor.constraint(equalTo: button.topAnchor, constant: -8),
            widthAnchor.constraint(equalTo: button.widthAnchor),
            heightAnchor.constraint(equalTo: button.heightAnchor)
        ])
        onClose = { [weak self] in self?.reset() }
    }

    func reveal() {
        guard let source, source.window != nil, source.isEnabled, isHidden else { return }
        let start = source.convert(source.bounds, to: superview)
        configuration = source.configuration
        isHidden = false
        guard !UIAccessibility.isReduceMotionEnabled else {
            performPrimaryAction()
            return
        }
        transform = CGAffineTransform(translationX: 0, y: start.midY - center.y)
        let fade = CAKeyframeAnimation(keyPath: "opacity")
        fade.values = [0, 0, 1]
        fade.keyTimes = [0, 0.54, 1]
        fade.duration = 0.33
        source.layer.add(fade, forKey: "modelMenuSource")
        UIView.animate(withDuration: 0.075, delay: 0, options: [.curveEaseIn, .beginFromCurrentState]) {
            self.transform = .identity
        } completion: { [weak self] finished in
            guard let self else { return }
            guard finished, window != nil, source.isEnabled, !source.isHidden else { reset(); return }
            performPrimaryAction()
        }
    }

    private func reset() {
        isHidden = true
        transform = .identity
        source?.layer.removeAnimation(forKey: "modelMenuSource")
    }

    override func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                         previewForDismissingMenuWithConfiguration configuration: UIContextMenuConfiguration) -> UITargetedPreview? {
        if let source, source.window != nil {
            source.layer.removeAnimation(forKey: "modelMenuSource")
            return UITargetedPreview(view: source)
        }
        return super.contextMenuInteraction(interaction, previewForDismissingMenuWithConfiguration: configuration)
    }
}

/// 模型列表每次打开时从当前执行端读取，避免把旧设备或旧会话的选择沿用到新页面。
@MainActor
enum ModelMenu {
    static func deferred(_ load: @escaping @MainActor () async throws -> [UIMenuElement]) -> UIDeferredMenuElement {
        UIDeferredMenuElement.uncached { complete in
            Task { @MainActor in
                do { complete(try await load()) }
                catch is CancellationError { complete([]) }
                catch {
                    complete([UIAction(title: error.localizedDescription, image: icon("exclamationmark.circle"),
                                       attributes: .disabled) { _ in }])
                }
            }
        }
    }

    static func choices(_ models: [ClientModel], selected: String = "",
                        choose: @escaping (String) -> Void) -> [UIMenuElement] {
        let groups = Dictionary(grouping: models, by: \.providerLabel)
        func action(_ model: ClientModel, subtitle: Bool) -> UIAction {
            let item = touchAction(.selection, title: model.label.nilIfEmpty ?? model.modelId,
                                image: ModelIcon.image(for: model.modelId) ?? ModelIcon.image(for: model.label),
                                state: model.modelId == selected ? .on : .off) { _ in choose(model.modelId) }
            if subtitle { item.subtitle = model.providerLabel.nilIfEmpty }
            return item
        }
        if models.count <= 12 || groups.count < 2 {
            return models.map { action($0, subtitle: true) }
        }
        var seen = Set<String>()
        return models.compactMap { model in
            let key = model.providerLabel
            guard seen.insert(key).inserted, let group = groups[key] else { return nil }
            return UIMenu(title: key.nilIfEmpty ?? "其他模型", image: group.contains { $0.modelId == selected } ? icon("checkmark") : nil,
                          options: .singleSelection, children: group.map { action($0, subtitle: false) })
        }
    }

    /// 勾选只修改本次菜单的草稿。点外部取消，点完成后才交给各页面保存。
    static func multiple(_ rows: [Item], selected: [String], title: String,
                         apply: @escaping ([String]) -> Void) -> [UIMenuElement] {
        var picked = selected
        let items = rows.map { row in
            let action = touchAction(.selection, title: row.title, attributes: .keepsMenuPresented,
                                  state: selected.contains(row.id) ? .on : .off) { item in
                if picked.contains(row.id) {
                    picked.removeAll { $0 == row.id }
                    item.state = .off
                } else {
                    picked.append(row.id)
                    item.state = .on
                }
            }
            if row.detail != row.title { action.subtitle = row.detail.nilIfEmpty }
            return action
        }
        let done = touchAction(.press, title: "完成", image: icon("checkmark")) { _ in apply(picked) }
        return [UIMenu(title: title, options: .displayInline, children: items), done]
    }
}
