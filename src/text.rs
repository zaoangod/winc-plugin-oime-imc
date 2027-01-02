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

impl<'a> Token<'a> {
    // 只把开头连续的 # 视为标记，正文中的 # 和空白保持原样。
    pub fn line_comment(&self) -> Option<(&'a str, &'a str)> {
        let rest = self.text.strip_prefix('#')?.trim_start_matches('#');
        let marker = &self.text[..self.text.len() - rest.len()];
        Some((marker, rest.trim_start()))
    }

    pub fn is_comment(&self) -> bool {
        self.text.starts_with('#') || self.text.starts_with("/*")
    }

    pub fn open_block(&self) -> bool {
        self.text
            .strip_prefix("/*")
            .is_some_and(|body| !body.ends_with("*/"))
    }
}

// 仅用于定位原文中的词、注释和空白。语法有效性由 oime-imc 判断。
pub fn tokens(input: &str) -> impl Iterator<Item = Token<'_>> {
    tokens_from(input, 0)
}

// 选区首行可能从块注释内部开始，跳过上一行延续下来的注释正文。
pub fn tokens_from(input: &str, mut i: usize) -> impl Iterator<Item = Token<'_>> {
    let b = input.as_bytes();
    std::iter::from_fn(move || {
        while matches!(b.get(i), Some(b' ' | b'\t' | b'\n')) {
            i += 1
        }
        let start = i;
        let first = *b.get(i)?;
        i += 1;
        match first {
            b'/' if b.get(i) == Some(&b'*') => {
                i += 1;
                i = input[i..].find("*/").map_or(b.len(), |n| i + n + 2);
            }
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1
                }
            }
            b'\'' | b'"' => {
                while i < b.len() && b[i] != b'\n' {
                    let c = b[i];
                    i += 1;
                    if c == first {
                        break;
                    }
                    if first == b'"' && c == b'\\' && i < b.len() && b[i] != b'\n' {
                        i += 1
                    }
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b'=' => {}
            _ => {
                while i < b.len()
                    && !b[i..].starts_with(b"/*")
                    && !b" \t\n{}[],=#\"'".contains(&b[i])
                {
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

pub fn complete(input: &str, pos: &Json) -> Result<Vec<Json>, &'static str> {
    let (row, col) = position(pos)?;
    let Some((base, line)) = physical_lines(input).nth(row) else {
        return Ok(vec![]);
    };
    let byte = byte_column(line, col)?;
    let right = &line[byte..];
    // 向前扫描以识别跨行块注释。只需保留光标前最近的四个非注释标记。
    let cursor = base + byte;
    let mut prior = [None; 4];
    for t in tokens(&input[..cursor]) {
        if t.open_block() || (t.text.starts_with('#') && t.end == cursor) {
            return Ok(vec![]);
        }
        if !t.is_comment() {
            prior.rotate_right(1);
            prior[0] = Some(t);
        }
    }
    let mut prior = prior.into_iter().flatten();
    let mut last = prior.next();
    let mut prefix = "";
    if let Some(t) = last
        && t.start >= base
        && matches!(t.text, "t" | "tr" | "tru" | "f" | "fa" | "fal" | "fals")
    {
        if t.end != cursor {
            return Ok(vec![]);
        }
        prefix = t.text;
        last = prior.next();
    }
    let in_array = match last {
        Some(equal) if equal.text == "=" && equal.start >= base => {
            let Some(name) = prior.next() else {
                return Ok(vec![]);
            };
            // 键、等号和值之间只能有行内空白。
            if name.start < base
                || !key(name.text)
                || !input[name.end..equal.start]
                    .trim_matches([' ', '\t'])
                    .is_empty()
                || !input[equal.end..cursor - prefix.len()]
                    .trim_matches([' ', '\t'])
                    .is_empty()
                || prior
                    .next()
                    .is_some_and(|t| t.start >= base && !matches!(t.text, "{" | ","))
            {
                return Ok(vec![]);
            }
            false
        }
        Some(t) if t.text == "," => {
            if !matches!(prior.next().map(|t| t.text), Some("true" | "false"))
                || !matches!(prior.next().map(|t| t.text), Some("[" | ","))
            {
                return Ok(vec![]);
            }
            true
        }
        Some(t) if t.text == "[" => true,
        _ => return Ok(vec![]),
    };
    let remaining = &right[..right.bytes().take_while(|&b| key_char(b)).count()];
    let tail = &input[cursor + remaining.len()..];
    if in_array {
        // 注释和换行可出现在逗号两侧。避免在已有元素前插值，或给非布尔数组补布尔值。
        let mut next = tokens(tail).filter(|t| !t.is_comment()).map(|t| t.text);
        match next.next() {
            None | Some("]") => {}
            Some(",") if matches!(next.next(), None | Some("true" | "false" | "]")) => {}
            _ => return Ok(vec![]),
        }
    } else if tokens(tail)
        .find(|t| !t.is_comment())
        .is_some_and(|t| !tail[..t.start].contains('\n') && !matches!(t.text, "," | "}"))
    {
        return Ok(vec![]);
    }
    let range = obj! {"start":point(row,col-prefix.len()),"end":point(row,col+remaining.len())};
    let query = format!("{prefix}{remaining}");
    Ok(["true", "false"]
        .into_iter()
        .filter(|s| s.starts_with(&query))
        .map(|s| obj! {"label":s,"kind":12,"range":range.clone()})
        .collect())
}
