import UIKit

/// 仅处理应用页面的水平手势。输入、终端和有独立横向操作的控件保留自身手势。
protocol SessionSwipeExclusion: AnyObject {}

final class SessionSidebar: NSObject, UIViewControllerTransitioningDelegate, UIViewControllerAnimatedTransitioning, UIGestureRecognizerDelegate {
    private weak var root: RootTabs?
    private weak var panel: SessionPanel?
    private let show = UIPanGestureRecognizer()
    private var interaction: UIPercentDrivenInteractiveTransition?
    private var touchDown = CGPoint.zero
    private var panOrigin: CGFloat = 0
    private var travel: CGFloat { min(260, max(160, (show.view?.bounds.width ?? 390) * 0.55)) }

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
        guard interaction == nil, gestureRecognizer.numberOfTouches == 0 else { return false }
        touchDown = touch.location(in: nil)
        guard gestureRecognizer === show else { return true }
        guard panel == nil, let host = presenter, let target = touch.view, target.isDescendant(of: host.view) else { return false }
        var ancestor: UIView? = target
        while let view = ancestor {
            if view is ModuleDock || view is AttachmentStrip || view is SessionSwipeExclusion || view is UISlider { return false }
            if view.isFirstResponder && (view is UITextField || (view as? UITextView)?.isEditable == true) { return false }
            if let scroll = view as? UIScrollView, scroll.isScrollEnabled,
               scroll.contentSize.width > scroll.bounds.width + 1 { return false }
            ancestor = view.superview
        }
        return true
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let pan = gestureRecognizer as? UIPanGestureRecognizer, interaction == nil else { return false }
        let velocity = pan.velocity(in: nil)
        let point = pan.location(in: nil)
        let delta = CGPoint(x: point.x - touchDown.x, y: point.y - touchDown.y)
        // 刚起手的瞬时速度容易受抖动影响。已有明确位移时按位移锁定方向。
        let vector = max(abs(delta.x), abs(delta.y)) >= 4 ? delta : velocity
        guard abs(vector.x) > abs(vector.y) * 1.15 else { return false }
        if pan === show { return vector.x > 0 && panel == nil && presenter != nil }
        return vector.x < 0 && panel?.transitionCoordinator == nil && panel?.presentedViewController == nil
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === show else { return false }
        if let scroll = other.view as? UIScrollView, other === scroll.panGestureRecognizer { return true }
        // 二级页面也从任意位置右滑展开。仅在侧栏能响应的区域优先于系统返回，保留导航栏返回按钮。
        var responder: UIResponder? = other.view
        while let current = responder {
            if let nav = current as? UINavigationController {
                return other === nav.interactivePopGestureRecognizer || other === nav.interactiveContentPopGestureRecognizer
            }
            responder = current.next
        }
        return false
    }

    @objc private func pan(_ gesture: UIPanGestureRecognizer) {
        let direction: CGFloat = gesture === show ? 1 : -1
        let translation = gesture.translation(in: nil).x
        // 手势在第一帧就跨过识别阈值时，UIKit 的平移量仍可能是零。
        if gesture.state == .began {
            panOrigin = gesture.location(in: nil).x - touchDown.x - translation
        }
        let offset = direction * (panOrigin + translation)
        let progress = min(1, max(0, offset / travel))
        switch gesture.state {
        case .began:
            let driver = UIPercentDrivenInteractiveTransition()
            driver.completionCurve = .easeOut
            interaction = driver
            if gesture === show { open() }
            else { panel?.dismiss(animated: true) }
            guard panel != nil else { interaction = nil; return }
            driver.update(progress)
        case .changed:
            interaction?.update(progress)
        case .ended, .cancelled, .failed:
            guard let interaction else { return }
            let velocity = direction * gesture.velocity(in: nil).x
            // 短促的划动也能打开，拖回起点或反向甩手则撤销。
            let projected = offset + max(-80, min(80, velocity * 0.14))
            let flick = velocity >= 460 && offset >= 0
            let dragged = offset >= 12 && velocity > -320 && projected >= travel * 0.26
            let finish = gesture.state == .ended && (flick || dragged)
            interaction.completionSpeed = min(2, max(1, abs(velocity) / 700))
            if finish { interaction.finish() } else { interaction.cancel() }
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
        let interactive = context.isInteractive
        // 内容始终停在左侧，右划拉出、左划送回。位置和进度使用同一段行程。
        let offset = interactive ? -travel : -min(120, panel.view.bounds.width * 0.32)
        panel.reveal(!opening, offset: offset)
        UIView.animate(withDuration: transitionDuration(using: context), delay: 0,
                       options: interactive ? .curveLinear : .curveEaseOut) {
            panel.reveal(opening, offset: offset)
        } completion: { [weak self] _ in
            let completed = !context.transitionWasCancelled
            if opening != completed {
                panel.view.removeFromSuperview()
                self?.panel = nil
            } else if !completed { panel.reveal(true) }
            if completed && interactive { TouchFeedback.play(.selection) }
            context.completeTransition(completed)
        }
    }
}

private final class SidebarPresentation: UIPresentationController {
    override var shouldRemovePresentersView: Bool { false }
    override var frameOfPresentedViewInContainerView: CGRect { containerView?.bounds ?? .zero }
}
