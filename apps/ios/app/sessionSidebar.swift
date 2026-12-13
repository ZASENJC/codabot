import UIKit

/// 紧凑宽度沿用同一份会话列表，转场仅覆盖左侧，保留原对话的草稿和滚动位置。
final class SessionSidebar: NSObject, UIViewControllerTransitioningDelegate, UIViewControllerAnimatedTransitioning, UIGestureRecognizerDelegate {
    private weak var owner: BotPage?
    private weak var panel: UINavigationController?
    private let edge = UIScreenEdgePanGestureRecognizer()
    private var interaction: UIPercentDrivenInteractiveTransition?

    init(_ owner: BotPage) {
        self.owner = owner
        super.init()
        edge.edges = .left
        edge.delegate = self
        edge.addTarget(self, action: #selector(pan))
        owner.view.addGestureRecognizer(edge)
    }

    private var canOpen: Bool {
        guard let owner else { return false }
        return owner.viewIfLoaded?.window != nil && owner.presentedViewController == nil
            && owner.splitViewController?.isCollapsed != false && panel == nil
    }

    func open() {
        guard canOpen, let owner else { return }
        let list = owner.sessionList(sidebar: false)
        let navigation = UINavigationController(rootViewController: list)
        panel = navigation
        navigation.modalPresentationStyle = .custom
        navigation.transitioningDelegate = self
        navigation.view.accessibilityViewIsModal = true
        navigation.view.cornerConfiguration = .uniformRightRadius(.fixed(28))
        navigation.view.clipsToBounds = true
        list.navigationItem.leftBarButtonItem = buttonItem("sidebar.left", "收起会话侧栏") { [weak navigation] in
            navigation?.dismiss(animated: true)
        }
        let close = UIPanGestureRecognizer(target: self, action: #selector(pan))
        close.maximumNumberOfTouches = 1
        close.delegate = self
        navigation.view.addGestureRecognizer(close)
        list.tableView.panGestureRecognizer.require(toFail: close)
        owner.view.endEditing(true)
        owner.present(navigation, animated: true)
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let pan = gestureRecognizer as? UIPanGestureRecognizer, interaction == nil else { return false }
        let velocity = pan.velocity(in: nil)
        if pan === edge { return canOpen }
        return panel?.transitionCoordinator == nil && panel?.presentedViewController == nil && -velocity.x > abs(velocity.y)
    }

    // 从左边缘起手时优先响应侧栏，其他位置仍由消息列表和开场滚动。
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === edge, let scroll = other.view as? UIScrollView else { return false }
        return other === scroll.panGestureRecognizer
    }

    @objc private func pan(_ gesture: UIPanGestureRecognizer) {
        let opening = gesture === edge
        let direction: CGFloat = opening ? 1 : -1
        switch gesture.state {
        case .began:
            let driver = UIPercentDrivenInteractiveTransition()
            driver.completionCurve = .easeOut
            interaction = driver
            if opening { open() } else { panel?.dismiss(animated: true) }
        case .changed:
            guard let width = panel?.view.bounds.width, width > 0 else { return }
            interaction?.update(min(1, max(0, direction * gesture.translation(in: nil).x / width)))
        case .ended, .cancelled, .failed:
            guard let interaction else { return }
            let velocity = direction * gesture.velocity(in: nil).x
            let offset = direction * gesture.translation(in: nil).x
            let width = panel?.view.bounds.width ?? 0
            let finish = velocity > 480 || (width > 0 && offset > width * 0.4 && velocity > -480)
            if gesture.state == .ended && finish { interaction.finish() }
            else { interaction.cancel() }
            self.interaction = nil
        default: break
        }
    }

    func presentationController(forPresented presented: UIViewController, presenting: UIViewController?,
                                source: UIViewController) -> UIPresentationController? {
        SidebarPresentation(presentedViewController: presented, presenting: presenting)
    }

    func animationController(forPresented presented: UIViewController, presenting: UIViewController,
                             source: UIViewController) -> UIViewControllerAnimatedTransitioning? { self }
    func animationController(forDismissed dismissed: UIViewController) -> UIViewControllerAnimatedTransitioning? { self }
    func interactionControllerForPresentation(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? { interaction }
    func interactionControllerForDismissal(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? { interaction }

    func transitionDuration(using context: UIViewControllerContextTransitioning?) -> TimeInterval {
        UIAccessibility.isReduceMotionEnabled ? 0.16 : 0.31
    }

    func animateTransition(using context: UIViewControllerContextTransitioning) {
        guard let panel else { context.completeTransition(false); return }
        let opening = context.viewController(forKey: .to) === panel
        guard let view = context.view(forKey: opening ? .to : .from) else { context.completeTransition(false); return }
        if opening {
            view.frame = context.finalFrame(for: panel)
            context.containerView.addSubview(view)
        }
        let fade = UIAccessibility.isReduceMotionEnabled
        func reveal(_ visible: Bool) {
            view.transform = visible || fade ? .identity : CGAffineTransform(translationX: -view.bounds.width, y: 0)
            view.alpha = visible || !fade ? 1 : 0
        }
        reveal(!opening)
        UIView.animate(withDuration: transitionDuration(using: context), delay: 0,
                       options: context.isInteractive ? .curveLinear : .curveEaseOut) {
            reveal(opening)
        } completion: { _ in
            let completed = !context.transitionWasCancelled
            if opening != completed { view.removeFromSuperview() }
            else if !completed { reveal(true) }
            context.completeTransition(completed)
        }
    }
}

private final class SidebarPresentation: UIPresentationController {
    private let shade = UIControl()

    override var frameOfPresentedViewInContainerView: CGRect {
        guard let containerView else { return .zero }
        let bounds = containerView.bounds
        let width = min(bounds.width - 48, min(360, bounds.width * 0.84) + containerView.safeAreaInsets.left)
        return CGRect(x: 0, y: 0, width: max(0, width), height: bounds.height)
    }

    override func containerViewWillLayoutSubviews() {
        super.containerViewWillLayoutSubviews()
        let frame = frameOfPresentedViewInContainerView
        presentedView?.bounds.size = frame.size
        presentedView?.center = CGPoint(x: frame.midX, y: frame.midY)
    }

    override func presentationTransitionWillBegin() {
        guard let containerView else { return }
        shade.frame = containerView.bounds
        shade.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        shade.backgroundColor = .black.withAlphaComponent(0.27)
        shade.alpha = 0
        shade.isAccessibilityElement = false
        shade.addAction(UIAction { [weak self] _ in self?.presentedViewController.dismiss(animated: true) }, for: .touchUpInside)
        containerView.insertSubview(shade, at: 0)
        presentedViewController.transitionCoordinator?.animate(alongsideTransition: { _ in self.shade.alpha = 1 })
    }

    override func dismissalTransitionWillBegin() {
        presentedViewController.transitionCoordinator?.animate(alongsideTransition: { _ in self.shade.alpha = 0 })
    }
}
