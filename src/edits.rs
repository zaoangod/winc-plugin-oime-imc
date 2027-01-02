//! 大文件只返回有改动的区域，遵守 Winc 的 1000 项编辑和 1 MiB 消息限制。
use crate::{
    Json,
    text::{Token, point, tokens, tokens_from},
};
use std::{cmp::Reverse, collections::BinaryHeap};

const MAX_EDITS: usize = 1000;

fn anchors(input: &str, left: usize, skip: usize) -> impl Iterator<Item = Token<'_>> {
    tokens_from(input, skip)
        .filter(|t| t.text != ",")
        .flat_map(|mut token| {
            // # 和正文（即使为空）分别作为锚点，只调整中间的空白，无需回传整段注释。
            let body = token.text.strip_prefix('#').map(|text| {
                let text = text.trim_start();
                let end = token.end;
                token.text = "#";
                token.end = token.start + 1;
                Token {
                    text,
                    start: end - text.len(),
                    end,
                }
            });
            std::iter::once(token).chain(body)
        })
        .filter(move |t| t.end > left)
}

pub fn compact(
    before: &str,
    after: &str,
    first: usize,
    left: usize,
    skip: usize,
) -> Result<Vec<Json>, &'static str> {
    // 非逗号标记作为锚点，按顺序比较相邻锚点间的空白和逗号。
    let mut old = anchors(before, left, skip);
    let mut new = anchors(after, left, skip);
    let (mut a, mut b) = (left.max(skip), left.max(skip));
    let mut start = None;
    let mut end = None;
    let mut cuts = BinaryHeap::new();
    loop {
        let pair = match (old.next(), new.next()) {
            (Some(x), Some(y)) if x.text == y.text => Some((x, y)),
            (None, None) => None,
            _ => return Err("Imc formatter changed a token"),
        };
        let (c, d) = pair.map_or((before.len(), after.len()), |(x, y)| (x.start, y.start));
        if c >= a && d >= b && before[a..c] != after[b..d] {
            start.get_or_insert((a, b));
            // 省略最大的未修改片段。短片段比新增一项编辑的 JSON 开销小。
            if let Some((prev, next)) = end
                && a - prev > 80
            {
                cuts.push(Reverse((a - prev, prev, a, next, b)));
                if cuts.len() >= MAX_EDITS {
                    cuts.pop();
                }
            }
            end = Some((c, d));
        }
        let Some((x, y)) = pair else { break };
        a = x.end;
        b = y.end;
    }
    let (Some((mut from, mut new_from)), Some((to, new_to))) = (start, end) else {
        return Ok(vec![]);
    };
    let mut cuts = cuts.into_vec();
    cuts.sort_unstable_by_key(|Reverse((_, stop, ..))| *stop);
    let (mut row, mut col, mut cursor) = (first, 0, 0);
    let mut position = |index: usize| {
        for ch in before[cursor..index].chars() {
            if ch == '\n' {
                row += 1;
                col = 0
            } else {
                col += 1
            }
        }
        cursor = index;
        point(row, col)
    };
    let mut edits = vec![];
    cuts.push(Reverse((0, to, to, new_to, new_to)));
    for Reverse((_, stop, resume, new_stop, new_resume)) in cuts {
        edits.push(
            obj! {"start":position(from),"end":position(stop),"text":&after[new_from..new_stop]},
        );
        from = resume;
        new_from = new_resume;
    }
    edits.reverse();
    Ok(edits)
}

// 按宿主的原文坐标重放最终编辑。由左至右扫描一次，避免对每项编辑重新遍历大文件。
// before 只包含配置，任何触及词典分隔行、正文或选区外字符的编辑都会失败。
pub fn verify(
    before: &str,
    edits: &[Json],
    allowed: std::ops::Range<usize>,
    header: bool,
    comment_space: bool,
) -> Result<(), &'static str> {
    const INVALID: &str = "Invalid Imc formatting edit";
    const CHANGED: &str = "Imc formatter changed document contents";
    let mut pos = (0, 0);
    let mut byte = 0;
    let mut locate = |p: &Json| {
        let target = crate::text::position(p)?;
        while pos < target {
            let c = before[byte..].chars().next().ok_or(INVALID)?;
            byte += c.len_utf8();
            if c == '\n' {
                pos = (pos.0 + 1, 0);
            } else {
                pos.1 += 1;
            }
        }
        (pos == target).then_some(byte).ok_or(INVALID)
    };
    let mut after = String::with_capacity(before.len());
    let mut cursor = 0;
    for edit in edits.iter().rev() {
        let start = locate(&edit["start"])?;
        let end = locate(&edit["end"])?;
        if start < allowed.start || end > allowed.end {
            return Err(INVALID);
        }
        after.push_str(&before[cursor..start]);
        after.push_str(edit["text"].text().ok_or(INVALID)?);
        cursor = end;
    }
    after.push_str(&before[cursor..]);
    if header && after.split('\n').count() > crate::text::MAX_HEADER_LINES {
        return Err("Formatting would exceed the 200-line dictionary header limit");
    }
    // 值树验证类型、顺序和嵌套结构。额外核对原词形，覆盖 -0.0、引号和转义等。
    let original = oime_imc::parse(before).map_err(|_| INVALID)?;
    if oime_imc::parse(&after).map_err(|_| CHANGED)? != original {
        return Err(CHANGED);
    }
    if !spellings(before, comment_space).eq(spellings(&after, comment_space)) {
        return Err(CHANGED);
    }
    Ok(())
}

fn spellings(input: &str, comment_space: bool) -> impl Iterator<Item = (bool, &str)> {
    tokens(input).filter(|t| t.text != ",").map(move |t| {
        if comment_space && let Some(body) = t.text.strip_prefix('#') {
            (true, body.trim_start())
        } else {
            (false, t.text)
        }
    })
}
