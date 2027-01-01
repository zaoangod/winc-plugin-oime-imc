//! 内部切片按 UTF-8 字节计，Winc 行列从 1 开始，列按 Unicode 标量计。
use crate::Json;
use std::borrow::Cow;

// 文档快照始终保留原始换行。仅在读取配置区时生成 LF 视图。
// 词典的 BOM 占一个宿主列，用一个空格占位，格式化时将它留在编辑范围外。
pub fn view(text: &str, header: bool) -> Cow<'_, str> {
    let mut value = if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    };
    if header && text.starts_with('\u{feff}') {
        value.to_mut().replace_range(..'\u{feff}'.len_utf8(), " ");
    }
    value
}

// 每行的起始字节和不含行尾的内容。CRLF 只计一次，保留最后的空行。
fn physical_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut start = 0;
    std::iter::from_fn(move || {
        let rest = text.get(start..)?;
        let len = rest
            .bytes()
            .position(|b| matches!(b, b'\r' | b'\n'))
            .unwrap_or(rest.len());
        let line = (start, &rest[..len]);
        start += len
            + if rest[len..].starts_with("\r\n") {
                2
            } else {
                1
            };
        Some(line)
    })
}

pub fn point(row: usize, col: usize) -> Json {
    obj! {"line":row+1,"column":col+1}
}

const OUTSIDE: &str = "Position outside document";

pub fn position(pos: &Json) -> Result<(usize, usize), &'static str> {
    let row = pos["line"]
        .number()
        .and_then(|x| x.checked_sub(1))
        .ok_or(OUTSIDE)?;
    let col = pos["column"]
        .number()
        .and_then(|x| x.checked_sub(1))
        .ok_or(OUTSIDE)?;
    Ok((row, col))
}

fn byte_column(line: &str, col: usize) -> Result<usize, &'static str> {
    line.char_indices()
        .map(|(i, _)| i)
        .chain([line.len()])
        .nth(col)
        .ok_or(OUTSIDE)
}

pub fn offset(lines: &[&str], pos: &Json) -> Result<(usize, usize), &'static str> {
    let (row, col) = position(pos)?;
    Ok((row, byte_column(lines.get(row).ok_or(OUTSIDE)?, col)?))
}

pub fn replace(text: &mut String, edit: &Json) -> Result<(), &'static str> {
    let (first, left) = position(&edit["start"])?;
    let (last, right) = position(&edit["end"])?;
    if (last, right) < (first, left) {
        return Err("Inverted range");
    }
    // 一次扫描定位两个端点，编辑词典头时无需遍历后面的所有词条。
    let mut start = 0;
    let mut stop = None;
    for (row, (base, line)) in physical_lines(text).enumerate() {
        if row == first {
            start = base + byte_column(line, left)?;
        }
        if row == last {
            stop = Some(base + byte_column(line, right)?);
            break;
        }
    }
    text.replace_range(
        start..stop.ok_or(OUTSIDE)?,
        edit["text"].text().ok_or("Missing text")?,
    );
    Ok(())
}

pub const MAX_HEADER_LINES: usize = 200;

// *.dict.imc 用 OIME 的分隔规则。兼容旧式 .imc 词典时只认顶层字段。
pub fn config(text: &str, dictionary: bool) -> &str {
    let mut end = 0;
    for (start, line) in physical_lines(text) {
        let content = if start == 0 {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        let marker = content.trim_matches([' ', '\t']);
        if marker.len() >= 3 && marker.bytes().all(|b| b == b'-') {
            let header = &text[..end];
            if dictionary
                || (line == "---"
                    && oime_imc::parse(header.strip_prefix('\u{feff}').unwrap_or(header))
                        .is_ok_and(|doc| doc.get("name").is_some() && doc.get("column").is_some()))
            {
                return header;
            }
            break;
        }
        end = start + line.len();
    }
    text
}

#[derive(Clone, Copy)]
pub struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}

// 仅用于定位原文中的词、注释和空白。语法有效性由 oime-imc 判断。
pub fn tokens(input: &str) -> impl Iterator<Item = Token<'_>> {
    let b = input.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while matches!(b.get(i), Some(b' ' | b'\t' | b'\n')) {
            i += 1
        }
        let start = i;
        let first = *b.get(i)?;
        i += 1;
        match first {
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1
                }
            }
            b'\'' | b'"' => {
                while i < b.len() {
                    let c = b[i];
                    i += 1;
                    if c == first {
                        break;
                    }
                    if first == b'"' && c == b'\\' && i < b.len() {
                        i += 1
                    }
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b'=' => {}
            _ => {
                while i < b.len() && !b" \t\n{}[],=#\"'".contains(&b[i]) {
                    i += 1
                }
            }
        }
        Some(Token {
            text: &input[start..i],
            start,
            end: i,
        })
    })
}

fn key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}
pub fn key(s: &str) -> bool {
    !s.is_empty() && !s.as_bytes()[0].is_ascii_digit() && s.bytes().all(key_char)
}

pub fn complete(lines: &[&str], pos: &Json) -> Result<Vec<Json>, &'static str> {
    if pos["line"].number() > Some(lines.len()) {
        return Ok(vec![]);
    }
    let (row, byte) = offset(lines, pos)?;
    let (left, right) = lines[row].split_at(byte);
    let mut prior = (0..=row).rev().flat_map(|i| {
        tokens(if i == row { left } else { lines[i] })
            .filter(|t| i == row || !t.text.starts_with('#'))
            .map(|t| (i, t.text))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
    });
    let mut last = prior.next();
    let mut prefix = "";
    if let Some((i, s @ ("t" | "tr" | "tru" | "f" | "fa" | "fal" | "fals"))) = last
        && i == row
    {
        if !left.ends_with(s) {
            return Ok(vec![]);
        }
        prefix = s;
        last = prior.next();
    }
    let in_array = match last {
        Some((i, "=")) if i == row => {
            if !matches!(prior.next(), Some((j, k)) if j == row && key(k))
                || matches!(prior.next(), Some((j, s)) if j == row && !matches!(s, "{" | ","))
            {
                return Ok(vec![]);
            }
            false
        }
        Some((_, ",")) => {
            if !matches!(prior.next(), Some((_, "true" | "false")))
                || !matches!(prior.next(), Some((_, "[" | ",")))
            {
                return Ok(vec![]);
            }
            true
        }
        Some((_, "[")) => true,
        _ => return Ok(vec![]),
    };
    let remaining = &right[..right.bytes().take_while(|&b| key_char(b)).count()];
    let tail = &right[remaining.len()..];
    if in_array {
        // 注释和换行可出现在逗号两侧。避免在已有元素前插值，或给非布尔数组补布尔值。
        let mut next = std::iter::once(tail)
            .chain(lines[row + 1..].iter().copied())
            .flat_map(tokens)
            .map(|t| t.text)
            .filter(|s| !s.starts_with('#'));
        match next.next() {
            None | Some("]") => {}
            Some(",") if matches!(next.next(), None | Some("true" | "false" | "]")) => {}
            _ => return Ok(vec![]),
        }
    } else if tokens(tail)
        .next()
        .is_some_and(|t| !t.text.starts_with('#') && !matches!(t.text, "," | "}"))
    {
        return Ok(vec![]);
    }
    let col = left.chars().count();
    let range = obj! {"start":point(row,col-prefix.len()),"end":point(row,col+remaining.len())};
    let query = format!("{prefix}{remaining}");
    Ok(["true", "false"]
        .into_iter()
        .filter(|s| s.starts_with(&query))
        .map(|s| obj! {"label":s,"kind":12,"range":range.clone()})
        .collect())
}
