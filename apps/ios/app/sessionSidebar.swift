import UIKit

/// 仅处理应用页面的水平手势。输入、终端和有独立横向操作的控件保留自身手势。
protocol SessionSwipeExclusion: AnyObject {}

final class SessionSidebar: NSObject, UIViewControllerTransitioningDelegate, UIViewControllerAnimatedTransitioning, UIGestureRecognizerDelegate {
    private weak var root: RootTabs?
    private weak var panel: SessionPanel?
    private let show = UIPanGestureRecognizer()
    private var interaction: UIPercentDrivenInteractiveTransition?
    private var direction: CGFloat = -1

    init(_ root: RootTabs) {
        self.root = root
        super.init()
        show.maximumNumberOfTouches = 1
        show.delegate = self
        show.addTarget(self, action: #selector(pan))
    }

    func attach(to window: UIWindow) {
        if show.view !== window { window.addGestureRecognizer(show) }
    }

    // 允许从普通导航列表和只读详情返回会话，不越过确认框、未保存的编辑或系统选择器。
    private var presenter: UIViewController? {
        guard let root, root.viewIfLoaded?.window != nil, root.transitionCoordinator == nil else { return nil }
        guard let modal = root.presentedViewController else { return root }
        guard let nav = modal as? UINavigationController, !nav.isBeingDismissed, !nav.isBeingPresented,
              nav.presentedViewController == nil, !nav.isModalInPresentation, nav.transitionCoordinator == nil,
              let page = nav.topViewController, !page.isModalInPresentation,
              page is ListPage || page is ChatFindPage || (page as? TextPage)?.editor.isEditable == false else { return nil }
        return nav
    }

    func sourceChanged() {
        guard let panel else { return }
        panel.cards.request?.cancel()
        panel.cards.sections = []
        panel.perform = nil
        if panel.isBeingPresented {
            panel.transitionCoordinator?.animate(alongsideTransition: nil) { [weak panel] _ in panel?.close() }
        } else { panel.close() }
    }

    func open() {
        guard panel == nil, let root, let host = presenter, let bot = root.sessionOwner,
              (try? bot.api.validate()) != nil else { return }
        let page = bot.sessionPanel(column: false)
        page.perform = { [weak self, weak root, weak bot, weak host, weak page] destination in
            guard let page, page.transitionCoordinator == nil else { return }
            page.dismiss(animated: true) {
                guard let self, let root, let bot, let host, self.presenter === host, root.sessionOwner === bot else { return }
                if host === root {
                    root.routeSession(destination, from: bot)
                } else if case .settings = destination, (host as? UINavigationController)?.topViewController is SettingsPage {
                    return
                } else {
                    host.dismiss(animated: true) { root.routeSession(destination, from: bot) }
                }
            }
        }
        panel = page
        page.modalPresentationStyle = .custom
        page.transitioningDelegate = self
        let close = UIPanGestureRecognizer(target: self, action: #selector(pan))
        close.maximumNumberOfTouches = 1
        close.delegate = self
        page.view.addGestureRecognizer(close)
        page.cards.tableView.panGestureRecognizer.require(toFail: close)
        host.view.endEditing(true)
        host.present(page, animated: true)
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard gestureRecognizer === show else { return true }
        guard panel == nil, let host = presenter, let target = touch.view, target.isDescendant(of: host.view) else { return false }
        var ancestor: UIView? = target
        while let view = ancestor {
            if view is ModuleDock || view is AttachmentStrip || view is SessionSwipeExclusion ||
                view is UITextField || view is UISlider || (view as? UITextView)?.isEditable == true { return false }
            if let scroll = view as? UIScrollView, scroll.isScrollEnabled,
               scroll.contentSize.width > scroll.bounds.width + 1 { return false }
            ancestor = view.superview
        }
        return true
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let pan = gestureRecognizer as? UIPanGestureRecognizer, interaction == nil else { return false }
        let velocity = pan.velocity(in: nil)
        let delta = pan.translation(in: nil)
        let vector = velocity == .zero ? delta : velocity
        guard abs(vector.x) > abs(vector.y) * 1.4 else { return false }
        if pan === show {
            guard panel == nil, let host = presenter else { return false }
            // 页面任意位置左滑打开。仍允许从左边缘右滑，给系统返回手势留出优先权。
            if vector.x > 0 {
                guard pan.location(in: nil).x - delta.x <= 24, host === root, root?.allowsEdgeOpen == true else { return false }
            }
            direction = vector.x < 0 ? -1 : 1
            return true
        }
        direction = 1
        return vector.x > 0 && panel?.transitionCoordinator == nil && panel?.presentedViewController == nil
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === show, let scroll = other.view as? UIScrollView else { return false }
        return other === scroll.panGestureRecognizer
    }

    @objc private func pan(_ gesture: UIPanGestureRecognizer) {
        let distance = max(1, min(390, gesture.view?.window?.bounds.width ?? 390))
        let progress = direction * gesture.translation(in: nil).x / distance
        switch gesture.state {
        case .began:
            let driver = UIPercentDrivenInteractiveTransition()
            driver.completionCurve = .easeOut
            interaction = driver
            if gesture === show { open() }
            else { panel?.dismiss(animated: true) }
        case .changed:
            interaction?.update(min(1, max(0, progress)))
        case .ended, .cancelled, .failed:
            guard let interaction else { return }
            let velocity = direction * gesture.velocity(in: nil).x
            if gesture.state == .ended && (velocity > 520 || (progress > 0.32 && velocity > -480)) {
                interaction.finish()
            } else { interaction.cancel() }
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
        UIAccessibility.isReduceMotionEnabled ? 0.16 : 0.32
    }

    func animateTransition(using context: UIViewControllerContextTransitioning) {
        guard let panel else { context.completeTransition(false); return }
        let opening = context.viewController(forKey: .to) === panel
        if opening {
            panel.view.frame = context.finalFrame(for: panel)
            context.containerView.addSubview(panel.view)
            panel.view.layoutIfNeeded()
        }
        panel.reveal(!opening)
        UIView.animate(withDuration: transitionDuration(using: context), delay: 0,
                       options: context.isInteractive ? .curveLinear : .curveEaseOut) {
            panel.reveal(opening)
        } completion: { [weak self] _ in
            let completed = !context.transitionWasCancelled
            if opening != completed {
                panel.view.removeFromSuperview()
                self?.panel = nil
            } else if !completed { panel.reveal(true) }
            if completed && context.isInteractive { TouchFeedback.play(.selection) }
            context.completeTransition(completed)
        }
    }
}

private final class SidebarPresentation: UIPresentationController {
    override var shouldRemovePresentersView: Bool { false }
    override var frameOfPresentedViewInContainerView: CGRect { containerView?.bounds ?? .zero }
}
