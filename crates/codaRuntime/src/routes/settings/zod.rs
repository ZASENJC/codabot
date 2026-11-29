//! 复刻 Zod 4 内置多语言文案中本批接口会触发的几类问题（类型不符、枚举、过长、过大过小、未知键、正则）。
//! 文案与取值取自 `zod/locales` 的 `zh-CN`、`zh-TW`、`en`、`ja`、`ko`、`ru`，与 `validateFields` 的 `字段 路径 文案` 拼接方式一致。
use super::super::Fail;
use crate::{dispatch::LocaleService, turn::TurnError};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tongue {
    ZhCn,
    ZhTw,
    En,
    Ja,
    Ko,
    Ru,
}
fn tongue(language: &str) -> Tongue {
    match language {
        "zh-CN" => Tongue::ZhCn,
        "zh-TW" => Tongue::ZhTw,
        "ja" => Tongue::Ja,
        "ko" => Tongue::Ko,
        "ru" => Tongue::Ru,
        _ => Tongue::En,
    }
}

/// Zod `parsedType`：JSON 值的类型名；缺失为 `undefined`。
pub(super) fn typeName(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn word(t: Tongue, name: &str) -> String {
    let mapped = match (t, name) {
        (Tongue::ZhCn, "number") => "数字",
        (Tongue::ZhCn, "array") => "数组",
        (Tongue::ZhCn, "null") => "空值(null)",
        (Tongue::Ja, "number") => "数値",
        (Tongue::Ja, "array") => "配列",
        (Tongue::Ru, "number") => "число",
        (Tongue::Ru, "array") => "массив",
        _ => name,
    };
    mapped.to_owned()
}

fn quoted(values: &[&str], separator: &str) -> String {
    values
        .iter()
        .map(|v| serde_json::to_string(v).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(separator)
}

fn russianCharacters(n: u64) -> &'static str {
    match (n % 10, n % 100) {
        (1, r) if r != 11 => "символ",
        (2..=4, r) if !(12..=14).contains(&r) => "символа",
        _ => "символов",
    }
}

pub(super) fn invalidType(language: &str, expected: &str, received: &str) -> String {
    let t = tongue(language);
    let (e, r) = (word(t, expected), word(t, received));
    match t {
        Tongue::ZhCn => format!("无效输入：期望 {e}，实际接收 {r}"),
        Tongue::ZhTw => format!("無效的輸入值：預期為 {e}，但收到 {r}"),
        Tongue::En => format!("Invalid input: expected {e}, received {r}"),
        Tongue::Ja => format!("無効な入力: {e}が期待されましたが、{r}が入力されました"),
        Tongue::Ko => format!("잘못된 입력: 예상 타입은 {e}, 받은 타입은 {r}입니다"),
        Tongue::Ru => format!("Неверный ввод: ожидалось {e}, получено {r}"),
    }
}

/// 枚举取值不止一个时的文案。
pub(super) fn invalidOption(language: &str, values: &[&str]) -> String {
    match tongue(language) {
        Tongue::ZhCn => format!("无效选项：期望以下之一 {}", quoted(values, "|")),
        Tongue::ZhTw => format!("無效的選項：預期為以下其中之一 {}", quoted(values, "|")),
        Tongue::En => format!("Invalid option: expected one of {}", quoted(values, "|")),
        Tongue::Ja => format!("無効な選択: {}のいずれかである必要があります", quoted(values, "、")),
        Tongue::Ko => format!("잘못된 옵션: {} 중 하나여야 합니다", quoted(values, "또는 ")),
        Tongue::Ru => format!("Неверный вариант: ожидалось одно из {}", quoted(values, "|")),
    }
}

pub(super) fn tooBigString(language: &str, max: u64) -> String {
    match tongue(language) {
        Tongue::ZhCn => format!("数值过大：期望 string <={max} 字符"),
        Tongue::ZhTw => format!("數值過大：預期 string 應為 <={max} 字元"),
        Tongue::En => format!("Too big: expected string to have <={max} characters"),
        Tongue::Ja => format!("大きすぎる値: stringは{max}文字以下である必要があります"),
        Tongue::Ko => format!("string이 너무 큽니다: {max}문자 이하여야 합니다"),
        Tongue::Ru => format!(
            "Слишком большое значение: ожидалось, что string будет иметь <={max} {}",
            russianCharacters(max)
        ),
    }
}

/// `origin` 为 `number` 或 `int`。
pub(super) fn tooBigNumber(language: &str, origin: &str, max: &str) -> String {
    match tongue(language) {
        Tongue::ZhCn => format!("数值过大：期望 {origin} <={max}"),
        Tongue::ZhTw => format!("數值過大：預期 {origin} 應為 <={max}"),
        Tongue::En => format!("Too big: expected {origin} to be <={max}"),
        Tongue::Ja => format!("大きすぎる値: {origin}は{max}以下である必要があります"),
        Tongue::Ko => format!("{origin}이 너무 큽니다: {max} 이하여야 합니다"),
        Tongue::Ru => format!("Слишком большое значение: ожидалось, что {origin} будет <={max}"),
    }
}

pub(super) fn tooSmallNumber(language: &str, origin: &str, min: &str) -> String {
    match tongue(language) {
        Tongue::ZhCn => format!("数值过小：期望 {origin} >={min}"),
        Tongue::ZhTw => format!("數值過小：預期 {origin} 應為 >={min}"),
        Tongue::En => format!("Too small: expected {origin} to be >={min}"),
        Tongue::Ja => format!("小さすぎる値: {origin}は{min}以上である必要があります"),
        Tongue::Ko => format!("{origin}이 너무 작습니다: {min} 이상이어야 합니다"),
        Tongue::Ru => format!("Слишком маленькое значение: ожидалось, что {origin} будет >={min}"),
    }
}

pub(super) fn unrecognizedKeys(language: &str, keys: &[&str]) -> String {
    let t = tongue(language);
    let many = keys.len() > 1;
    let separator = if matches!(t, Tongue::ZhTw | Tongue::Ja) { "、" } else { ", " };
    let list = quoted(keys, separator);
    match t {
        Tongue::ZhCn => format!("出现未知的键(key): {list}"),
        Tongue::ZhTw => format!("無法識別的鍵值{}：{list}", if many { "們" } else { "" }),
        Tongue::En => format!("Unrecognized key{}: {list}", if many { "s" } else { "" }),
        Tongue::Ja => format!("認識されていないキー{}: {list}", if many { "群" } else { "" }),
        Tongue::Ko => format!("인식할 수 없는 키: {list}"),
        Tongue::Ru => format!(
            "{}: {list}",
            if many { "Нераспознанные ключи" } else { "Нераспознанный ключ" }
        ),
    }
}

pub(super) fn invalidPattern(language: &str, pattern: &str) -> String {
    match tongue(language) {
        Tongue::ZhCn => format!("无效字符串：必须满足正则表达式 {pattern}"),
        Tongue::ZhTw => format!("無效的字串：必須符合格式 {pattern}"),
        Tongue::En => format!("Invalid string: must match pattern {pattern}"),
        Tongue::Ja => format!("無効な文字列: パターン{pattern}に一致する必要があります"),
        Tongue::Ko => format!("잘못된 문자열: 정규식 {pattern} 패턴과 일치해야 합니다"),
        Tongue::Ru => format!("Неверная строка: должна соответствовать шаблону {pattern}"),
    }
}

/// 收集 `validateFields` 风格的问题行，并记录是否出现会让 `refine` 跳过的“中断型”问题（类型不符、枚举不符、未知键）。
pub(super) struct Issues<'a> {
    language: &'a str,
    locale: &'a dyn LocaleService,
    lines: Vec<String>,
    aborted: bool,
}
impl<'a> Issues<'a> {
    pub(super) fn new(language: &'a str, locale: &'a dyn LocaleService) -> Self {
        Self {
            language,
            locale,
            lines: Vec::new(),
            aborted: false,
        }
    }
    pub(super) fn language(&self) -> &str {
        self.language
    }
    /// `message` 是 Zod 文案或已写好的自定义文案；与 `translateMessage(issue.message)` 一样再过一遍词典。
    pub(super) fn push(&mut self, path: &str, message: &str, aborting: bool) {
        let template = self.locale.translate(self.language, "字段 {0} {1}");
        let text = self.locale.translate(self.language, message);
        self.lines
            .push(template.replacen("{0}", path, 1).replacen("{1}", &text, 1));
        self.aborted |= aborting;
    }
    pub(super) fn aborted(&self) -> bool {
        self.aborted
    }
    pub(super) fn isEmpty(&self) -> bool {
        self.lines.is_empty()
    }
    pub(super) fn into_fail(self) -> Fail {
        Fail {
            error: TurnError::bad("参数错误"),
            data: Some(Box::new(json!(self.lines))),
        }
    }
}
