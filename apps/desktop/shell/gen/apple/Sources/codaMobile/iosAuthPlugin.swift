import Foundation
import SafariServices
import Tauri
import UIKit

private struct OpenAuthArgs: Decodable {
  let url: String
}

final class CodaIosAuthPlugin: Plugin, SFSafariViewControllerDelegate, UIAdaptivePresentationControllerDelegate {
  private weak var activeSafari: SFSafariViewController?
  private var programmaticDismiss = false

  @objc public func openAuth(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenAuthArgs.self)
    guard
      let url = URL(string: args.url),
      let scheme = url.scheme?.lowercased(),
      scheme == "https" || scheme == "http"
    else {
      invoke.reject("仅允许打开有效的登录地址")
      return
    }

    DispatchQueue.main.async { [weak self] in
      guard let self = self else {
        invoke.reject("登录插件已释放")
        return
      }
      guard let presenter = self.topPresenter() else {
        invoke.reject("无法获取当前界面控制器")
        return
      }

      let presentNew = {
        let config = SFSafariViewController.Configuration()
        config.entersReaderIfAvailable = false
        config.barCollapsingEnabled = false
        let safariVC = SFSafariViewController(url: url, configuration: config)
        safariVC.dismissButtonStyle = .cancel
        safariVC.delegate = self
        safariVC.presentationController?.delegate = self
        self.programmaticDismiss = false
        self.activeSafari = safariVC
        presenter.present(safariVC, animated: true) {
          invoke.resolve()
        }
      }

      if let existing = self.activeSafari {
        self.programmaticDismiss = true
        self.activeSafari = nil
        existing.dismiss(animated: false, completion: presentNew)
      } else {
        presentNew()
      }
    }
  }

  @objc public func dismissAuth(_ invoke: Invoke) {
    DispatchQueue.main.async { [weak self] in
      guard let self = self else {
        invoke.resolve()
        return
      }
      guard let existing = self.activeSafari else {
        invoke.resolve()
        return
      }
      self.programmaticDismiss = true
      self.activeSafari = nil
      existing.dismiss(animated: true) {
        self.programmaticDismiss = false
        invoke.resolve()
      }
    }
  }

  func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
    notifyUserDismissIfNeeded(controller)
  }

  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    if let safari = presentationController.presentedViewController as? SFSafariViewController {
      notifyUserDismissIfNeeded(safari)
    }
  }

  private func notifyUserDismissIfNeeded(_ controller: SFSafariViewController) {
    guard activeSafari === controller else { return }
    activeSafari = nil
    let wasProgrammatic = programmaticDismiss
    programmaticDismiss = false
    if !wasProgrammatic {
      trigger("authDismissed", data: [:])
    }
  }

  private func topPresenter() -> UIViewController? {
    var current = self.manager.viewController
      ?? UIApplication.shared.connectedScenes
        .compactMap { $0 as? UIWindowScene }
        .flatMap { $0.windows }
        .first(where: { $0.isKeyWindow })?.rootViewController
    while let presented = current?.presentedViewController {
      if presented === self.activeSafari {
        break
      }
      current = presented
    }
    return current
  }
}

@_cdecl("init_plugin_coda_ios_auth")
public func initPluginCodaIosAuth() -> Plugin {
  return CodaIosAuthPlugin()
}
