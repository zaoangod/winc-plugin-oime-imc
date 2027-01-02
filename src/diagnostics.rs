use crate::{
    Json,
    text::{point, tokens},
};
use oime_imc::{ErrorKind, MAX_DEPTH, parse};

fn type_name(name: &str) -> &str {
    match name {
        "array" => "数组",
        "object" => "对象",
        "integer" => "整数",
        "float" => "浮点数",
        "boolean" => "布尔值",
        "string" => "字符串",
        other => other,
    }
}

fn bare_hint(value: &str) -> &'static str {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if ["nan", "inf", "infinity"]
        .iter()
        .any(|s| digits.eq_ignore_ascii_case(s))
    {
        "请使用有限数值，不支持 NaN 或无穷大"
    } else if digits.contains(['e', 'E']) && value.parse::<f64>().is_ok() {
        "不支持科学计数法，请改用十进制整数或小数"
    } else if !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        if matches!(
            digits.as_bytes(),
            [b'0'..=b'9', ..] | [b'.', b'0'..=b'9', ..]
        ) {
            "数字只能使用十进制数字和小数点，带单位的文本请加引号"
        } else {
            "无效的值，请使用十进制数、true、false 或带引号的字符串"
        }
    } else if matches!(digits, "" | ".") {
        "数值中缺少数字"
    } else if matches!(digits.as_bytes(), [b'0', b'0'..=b'9', ..]) {
        "整数部分不能有前导零，如需保留请加引号"
    } else {
        // 解析库已拒绝此值。格式正确的十进制数字只可能是数值越界。
        match digits.split_once('.') {
            Some((_, fraction)) if fraction.contains('.') => "一个数值只能有一个小数点",
            Some(("", _)) => "小数点前缺少数字",
            Some((_, "")) => "小数点后缺少数字",
            Some(_) => "浮点数超出有限范围",
            None => "整数超出 i64 范围",
        }
    }
}

fn chinese(kind: &ErrorKind) -> String {
    use ErrorKind::*;
    match kind {
        EmptyKey => "键名不能为空".into(),
        InvalidKeyCharacter('.') => "键名不能含点号，请用 { } 定义嵌套对象".into(),
        InvalidKeyCharacter('\u{feff}') => "请将文件保存为不带 BOM 的 UTF-8".into(),
        InvalidKeyCharacter(c) => format!("键名中不能使用 {c:?}"),
        ExpectEqualSign => "键名后需要等号 =".into(),
        ExpectValue => "此处需要一个值".into(),
        InvalidBareValue(value) => bare_hint(value).into(),
        ExpectComma => "请用逗号分隔元素，或闭合当前对象或数组".into(),
        DelimiterMismatch { target, actual } => {
            format!("括号不匹配，应为 {target}，实际为 {actual}")
        }
        TrailingCharacter(c) => format!("值后出现了 {c:?}，顶层键值对之间需要换行"),
        NestingTooDeep => format!("对象和数组最多嵌套 {MAX_DEPTH} 层"),
        InputTooLarge { limit, .. } => format!("文档超过 {limit} 字节"),
        MissingClosingQuote => "字符串缺少结束引号".into(),
        MissingClosingBlockComment => "块注释缺少结束符 */".into(),
        IncompleteEscape => "反斜杠后缺少转义字符".into(),
        InvalidEscape(c) if c.is_control() || c.is_whitespace() => {
            format!("反斜杠后不能直接使用 U+{:04X}", *c as u32)
        }
        InvalidEscape(c) => format!("不支持的转义字符 {c:?}，原始文本可用单引号包裹"),
        InvalidUnicodeEscape => r"请使用有效的 Unicode 标量转义 \uXXXX 或 \UXXXXXXXX".into(),
        RawControlCharacter(c) => format!("字符串中的 U+{:04X} 必须转义", *c as u32),
        MissingClosingBrace => "对象缺少结束符 }".into(),
        MissingClosingBracket => "数组缺少结束符 ]".into(),
        DuplicateKey(key) => format!(
            "同一层级内键名重复：{}",
            key.chars().take(80).collect::<String>()
        ),
        ArrayElementTypeMismatch { target, actual } => format!(
            "数组元素类型必须一致，期望{}，实际为{}",
            type_name(target),
            type_name(actual)
        ),
    }
}

pub fn validate(text: &str, zh: bool) -> Option<Json> {
    let error = parse(text).err()?;
    let row = error.line.saturating_sub(1);
    let col = error.column.saturating_sub(1);
    let line = text.split('\n').nth(row).unwrap_or_default();
    let at_error = || line.char_indices().nth(col).map_or("", |(i, _)| &line[i..]);
    let width = match &error.kind {
        ErrorKind::DuplicateKey(word) | ErrorKind::InvalidBareValue(word) => word.chars().count(),
        ErrorKind::InvalidEscape(_) | ErrorKind::MissingClosingBlockComment => 2,
        ErrorKind::InvalidUnicodeEscape => {
            // 标出整个转义，截断时保留后面的引号或下一段转义。
            let escape = at_error();
            let digits = if escape.starts_with("\\U") { 8 } else { 4 };
            2 + escape
                .chars()
                .skip(2)
                .take(digits)
                .take_while(|c| c.is_ascii_hexdigit())
                .count()
        }
        ErrorKind::ArrayElementTypeMismatch { .. } => tokens(at_error())
            .next()
            .map_or(0, |t| t.text.chars().count()),
        _ => 1,
    };
    let message = if zh {
        chinese(&error.kind)
    } else {
        error.kind.to_string()
    };
    Some(
        obj! {"start":point(row,col),"end":point(row,(col+width).min(line.chars().count())),
        "severity":"error","message":message.chars().take(512).collect::<String>()},
    )
}

pub fn header_error(too_long: bool, zh: bool) -> Json {
    let message = match (too_long, zh) {
        (true, true) => "词典头部不能超过 200 行",
        (true, false) => "Dictionary header exceeds 200 lines",
        (false, true) => "词典缺少独立的 --- 分隔行",
        (false, false) => "Missing --- dictionary separator line",
    };
    let row = if too_long {
        crate::text::MAX_HEADER_LINES
    } else {
        0
    };
    obj! {"start":point(row,0),"end":point(row,0),"severity":"error","message":message}
}
