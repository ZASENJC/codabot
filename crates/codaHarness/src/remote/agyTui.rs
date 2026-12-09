//! Antigravity CLI（`agy`）的屏幕模式串（设计 §5.3）。最后实测的 CLI 版本：Antigravity CLI 1.5.27
//! （未登录选择方式、信任工作区对话框、默认 / accept-edits / auto / plan 空闲输入框及 44 列窄终端截断占位符、
//! 「esc to cancel」运行中页脚、命令执行权限菜单、子代理/工具权限横幅 `<agent> needs approval for <Tool>` +
//! `ctrl+k approve · alt+j manage`、`/resume` 会话列表、`[Pasted text #1 +N lines]` 折叠粘贴与
//! 输入框上方 `▸ 📎 N media attached` 媒体附件提示均已在该版本实机截取）。

use super::adapter::Patterns;
use super::api::DialogKind;

pub(crate) const patterns: Patterns = Patterns {
    promptGlyph: '>',
    busy: &["esc to cancel", "esc to interrupt"],
    spinnerGlyphs: &[],
    placeholders: &[
        "accept-edits mode: file edits auto-approved (shift+tab to cycle)",
        "plan mode: research & plan only (shift+tab to cycle)",
        "auto mode: edits & safe commands auto-approved (shift+tab to cycle)",
    ],
    placeholderPrefixes: &[],
    dialogKinds: &[
        (DialogKind::Trust, &["do you trust", "trust this folder", "trust the contents"]),
        (DialogKind::SignIn, &["select login method", "login method", "google oauth", "sign in", "log in", "authenticate"]),
        (
            DialogKind::Permission,
            &[
                "requesting permission",
                "needs approval",
                "need approval",
                "run this command?",
                "yes, run command",
                "allow in this conversation",
                "always allow",
                "allow once",
                "yes, allow",
                "do you want to",
            ],
        ),
        (DialogKind::Resume, &["type to search conversations", "resume conversation", "select a conversation", "resume session"]),
        (DialogKind::Onboarding, &["welcome to the antigravity cli", "welcome to antigravity", "choose a theme", "release notes", "what's new"]),
    ],
    // 启动横幅中的 `You are currently not signed in.` 在自动完成登录后仍会留在历史行中，不能放进 `textOnly`
    textOnly: &[
        (DialogKind::SignIn, "paste the authorization code"),
        (DialogKind::SignIn, "paste code here"),
        (DialogKind::SignIn, "enter the code"),
        (DialogKind::SignIn, "open the following url"),
        (DialogKind::SignIn, "browser didn't open"),
    ],
    pasted: "[pasted text #",
    pastedNumbered: true,
    image: "[image #",
    mediaAttached: true,
    statusDock: true,
    approvalBanner: true,
};
