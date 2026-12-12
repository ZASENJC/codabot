//! Codex 的屏幕模式串（设计 §5.3）。最后实测的 CLI 版本：codex-cli 0.174.0
//! （登录方式选择与空闲输入框、「esc to interrupt」状态行已在该版本实机截取；
//! 信任目录与命令审批菜单依据开源仓库的文案，未能在无登录环境下实机复核）。

use super::adapter::Patterns;
use super::api::DialogKind;

pub(crate) const patterns: Patterns = Patterns {
    promptGlyph: '›',
    busy: &["esc to interrupt", "waiting for startup"],
    spinnerGlyphs: &[],
    placeholders: &[
        "ask codex to do anything",
        "explain this codebase",
        "summarize recent commits",
        "implement {feature}",
        "find and fix a bug in @filename",
        "write tests for @filename",
        "improve documentation in @filename",
        "run /review on my current changes",
        "use /skills to list available skills",
    ],
    placeholderPrefixes: &[],
    dialogKinds: &[
        (DialogKind::Trust, &["trust the contents", "do you trust"]),
        (DialogKind::SignIn, &["sign in", "log in", "api key", "device code"]),
        (
            DialogKind::Permission,
            &[
                "would you like to run",
                "would you like to make the following edits",
                "allow codex to",
                "yes, proceed",
                "don't ask again",
                "tell codex what to do differently",
            ],
        ),
        (DialogKind::Resume, &["resume a previous session", "choose a session", "resume session"]),
        (DialogKind::Onboarding, &["welcome to codex", "choose how you want", "release notes", "what's new"]),
    ],
    textOnly: &[(DialogKind::SignIn, "finish signing in"), (DialogKind::SignIn, "enter this one-time code")],
    pasted: "[pasted content ",
    pastedNumbered: false,
    image: "[image #",
    mediaAttached: false,
    statusDock: false,
    approvalBanner: false,
};
