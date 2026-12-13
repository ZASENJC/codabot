import UIKit

/// 每个窗口共用一组 UIKit 反馈器。只响应明确操作，界面刷新和事件流不触发。
@MainActor
final class TouchFeedback {
    enum Cue { case tap, selection, press, stop, success, warning, error }

    private let tap: UIImpactFeedbackGenerator
    private let press: UIImpactFeedbackGenerator
    private let stop: UIImpactFeedbackGenerator
    private let selection: UISelectionFeedbackGenerator
    private let notification: UINotificationFeedbackGenerator
    private var lastPulse: CFTimeInterval = 0

    init(window: UIWindow) {
        tap = UIImpactFeedbackGenerator(style: .soft, view: window)
        press = UIImpactFeedbackGenerator(style: .medium, view: window)
        stop = UIImpactFeedbackGenerator(style: .rigid, view: window)
        selection = UISelectionFeedbackGenerator(view: window)
        notification = UINotificationFeedbackGenerator(view: window)
    }

    static func play(_ cue: Cue, from page: UIViewController? = nil) {
        guard !Task.isCancelled else { return }
        let scene: UIScene?
        if let page {
            guard !page.isBeingDismissed else { return }
            if let modal = page.presentedViewController, !modal.isBeingDismissed { return }
            scene = page.viewIfLoaded?.window?.windowScene
        } else {
            scene = UIApplication.shared.connectedScenes.first { $0.activationState == .foregroundActive }
        }
        guard scene?.activationState == .foregroundActive, let delegate = scene?.delegate as? SceneDelegate else { return }
        delegate.feedback?.emit(cue)
    }

    private func emit(_ cue: Cue) {
        // 同一次滑动松手可能紧接着触发主操作。仅合并相邻的轻反馈，保留明确的操作结果。
        let now = CACurrentMediaTime()
        if now - lastPulse < 0.06 && (cue == .tap || cue == .selection) { return }
        lastPulse = now
        switch cue {
        case .tap: tap.impactOccurred(intensity: 0.55)
        case .selection: selection.selectionChanged()
        case .press: press.impactOccurred()
        case .stop: stop.impactOccurred(intensity: 0.72)
        case .success: notification.notificationOccurred(.success)
        case .warning: notification.notificationOccurred(.warning)
        case .error: notification.notificationOccurred(.error)
        }
    }
}

@MainActor
func touchAction(_ cue: TouchFeedback.Cue = .tap, title: String = "", image: UIImage? = nil,
                 attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off,
                 handler: @escaping UIActionHandler) -> UIAction {
    UIAction(title: title, image: image, attributes: attributes, state: state) { action in
        TouchFeedback.play(cue)
        handler(action)
    }
}

@MainActor
func dialogAction(title: String, style: UIAlertAction.Style, handler: ((UIAlertAction) -> Void)? = nil) -> UIAlertAction {
    UIAlertAction(title: title, style: style) { action in
        TouchFeedback.play(style == .destructive ? .warning : .tap)
        handler?(action)
    }
}


extension UIButton {
    func enableTouchMenu() {
        showsMenuAsPrimaryAction = true
        addAction(UIAction { _ in TouchFeedback.play(.tap) }, for: .menuActionTriggered)
    }
}
