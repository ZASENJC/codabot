//! Claude Code 的屏幕模式串（设计 §5.3）。最后实测的 CLI 版本：2.1.337
//! （主题引导、登录方式选择、信任文件夹、API 密钥确认、空闲输入框已在该版本实机截取；
//! 「正在运行」于 2026-12-06 在 110 列与 44 列、auto 与 bypass 权限模式下实机截取：转圈行在输入框上方，
//! 如 `* Spelunking… (3s · thinking)`、`✢ Envisioning… (17s · ↓ 1.8k tokens · still thinking)`，结束后变为 `✻ Crunched for 12s · done …`；
//! 页脚 `⏵⏵ <模式> on · esc to interrupt` 在窄终端被截断为 `esc to inter…`，空闲时没有该片段；
//! 权限菜单依据公开文档与既有行为，未能实机复核）。

use super::adapter::Patterns;
use super::api::DialogKind;

pub(crate) const patterns: Patterns = Patterns {
    promptGlyph: '❯',
    busy: &["esc to interrupt"],
    spinnerGlyphs: &['·', '✢', '✳', '✶', '✻', '✽', '*'],
    // 工作中排队后输入框的占位文字（TV0 实测，harnessTermViewDesign §13）
    placeholders: &["press up to edit queued messages"],
    placeholderPrefixes: &["try \""],
    dialogKinds: &[
        (DialogKind::Trust, &["do you trust", "one you trust", "trust this folder", "trust the files"]),
        (DialogKind::SignIn, &["login method", "sign in", "log in", "api key", "oauth", "authenticate"]),
        (
            DialogKind::Permission,
            &[
                "do you want to proceed",
                "do you want to make this edit",
                "do you want to create",
                "do you want to allow",
                "do you want to run",
                "bypass permissions",
                "yes, i accept",
                "no, and tell claude",
                "don't ask again",
            ],
        ),
        (DialogKind::Resume, &["resume session", "resume conversation", "resume this", "select a session"]),
        (DialogKind::Onboarding, &["text style", "theme", "let's get started", "security notes", "terminal setup", "welcome to claude"]),
    ],
    textOnly: &[
        (DialogKind::SignIn, "paste code here"),
        (DialogKind::SignIn, "use the url below to sign in"),
        (DialogKind::SignIn, "browser didn't open"),
    ],
    pasted: "[pasted text #",
    pastedNumbered: true,
    image: "[image #",
    mediaAttached: false,
    statusDock: false,
    approvalBanner: false,
};
