#![allow(non_upper_case_globals)]
use super::LocaleService;
use serde_json::Value;
use std::sync::LazyLock;

pub(crate) struct Language;
static dictionaries: LazyLock<[Value; 5]> = LazyLock::new(|| {
    [
        include_str!("../../../../packages/i18n/src/locales/zhTw.json"),
        include_str!("../../../../packages/i18n/src/locales/en.json"),
        include_str!("../../../../packages/i18n/src/locales/ja.json"),
        include_str!("../../../../packages/i18n/src/locales/ko.json"),
        include_str!("../../../../packages/i18n/src/locales/ru.json"),
    ]
    .map(|dict| serde_json::from_str(dict).expect("内置翻译表无效"))
});
fn language(raw: &str) -> Option<&'static str> {
    let id = raw.trim().to_ascii_lowercase().replace('_', "-");
    let parts = id.split('-').collect::<Vec<_>>();
    match parts[0] {
        "zh" if parts.contains(&"hant")
            || parts.iter().any(|v| matches!(*v, "tw" | "hk" | "mo")) =>
        {
            Some("zh-TW")
        }
        "zh" => Some("zh-CN"),
        "en" => Some("en"),
        "ja" => Some("ja"),
        "ko" => Some("ko"),
        "ru" => Some("ru"),
        _ => None,
    }
}
impl LocaleService for Language {
    fn resolve(&self, header: Option<&str>) -> String {
        let mut selected = None;
        let mut weight = 0.0;
        for part in header.unwrap_or_default().split(',') {
            let mut fields = part.split(';');
            let Some(id) = fields.next().and_then(language) else {
                continue;
            };
            let q = fields.next().map_or(Some(1.0), |s| {
                s.trim().strip_prefix("q=")?.parse::<f64>().ok()
            });
            if let Some(q) = q
                && q > weight
                && q <= 1.0
                && fields.next().is_none()
            {
                selected = Some(id);
                weight = q;
            }
        }
        selected
            .or_else(|| {
                std::env::var("LANG")
                    .ok()
                    .and_then(|v| language(v.split('.').next()?))
            })
            .unwrap_or("en")
            .into()
    }
    fn translate(&self, locale: &str, text: &str) -> String {
        ["zh-TW", "en", "ja", "ko", "ru"]
            .iter()
            .position(|&l| l == locale)
            .and_then(|i| dictionaries[i][text].as_str())
            .unwrap_or(text)
            .into()
    }
}
