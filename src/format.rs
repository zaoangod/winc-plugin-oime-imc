use crate::{
    Json,
    align::{self, Line},
    edits, layout,
    style::Style,
    text::{offset, point, tokens, tokens_from},
};

fn format_line(
    line: &str,
    begin: usize,
    end: usize,
    depth: &mut usize,
    in_block: &mut bool,
    style: &Style,
) -> Line {
    let mut level = *depth;
    let mut retained = *depth;
    let mut out = String::with_capacity(line.len());
    // 从上行延续的块注释保留原始缩进和空白。结束符之后恢复格式化。
    let continued = *in_block;
    let mut cursor = if continued {
        if let Some(end) = line.find("*/") {
            *in_block = false;
            end + 2
        } else {
            line.len()
        }
    } else {
        0
    };
    out.push_str(&line[..cursor]);
    let mut prev = continued.then_some("*/");
    for t in tokens_from(line, cursor) {
        *in_block = t.open_block();
        if matches!(t.text, "}" | "]") {
            *depth = depth.saturating_sub(1);
            retained = retained.min(*depth);
            if prev.is_none() {
                level = *depth
            }
        }
        // 选区恰好从两个相邻标记之间开始或结束时，保留边界间距。
        let edge = cursor == t.start && ((prev.is_some() && cursor == begin) || cursor == end);
        if begin <= cursor && t.start <= end && !edge {
            if let Some(p) = prev {
                if style.space(p, t.text) {
                    out.push(' ')
                }
            } else {
                for _ in 0..*depth {
                    out.push_str(&style.indent)
                }
            }
        } else {
            out.push_str(&line[cursor..t.start])
        }
        if style.space_after_comment_marker
            && t.start >= begin
            && t.end <= end
            && let Some(body) = t.text.strip_prefix('#')
        {
            out.push('#');
            let body = body.trim_start();
            if !body.is_empty() {
                out.push(' ');
                out.push_str(body);
            }
        } else {
            out.push_str(t.text);
        }
        if matches!(t.text, "{" | "[") {
            *depth += 1
        }
        cursor = t.end;
        prev = Some(t.text);
    }
    if cursor < begin || end < line.len() {
        out.push_str(&line[cursor..])
    }
    let full = begin == 0 && end == line.len();
    if !full {
        out.truncate(out.len() - (line.len() - end));
        out.drain(..begin);
    }
    Line {
        text: out,
        level: (full && !continued).then_some(level),
        retained,
    }
}

pub fn format(
    config: &str,
    header: bool,
    params: &Json,
    settings: &Json,
) -> Result<Vec<Json>, &'static str> {
    if config.is_empty() {
        return Ok(vec![]);
    }
    let bom = header && config.starts_with('\u{feff}');
    let config = crate::text::view(config, header);
    let lines: Vec<_> = config.split('\n').collect();
    let (mut first, mut left) = (0, 0);
    let (mut last, mut right) = (lines.len() - 1, lines.last().unwrap().len());
    let range = &params["range"];
    if *range != Json::Null {
        if range["start"]["line"].number() > Some(lines.len()) {
            return Ok(vec![]);
        }
        (first, left) = offset(&lines, &range["start"])?;
        if !header || range["end"]["line"].number() <= Some(lines.len()) {
            (last, right) = offset(&lines, &range["end"])?;
        }
    }
    if bom && first == 0 {
        left = left.max(1);
    }
    if (first, left) >= (last, right) {
        return Ok(vec![]);
    }
    let style = Style::new(settings, &params["options"]);
    let suffix = lines[last].len() - right;
    let original = lines[first..=last].join("\n");
    let base: usize = lines[..first].iter().map(|line| line.len() + 1).sum();
    let mut depth = 0usize;
    let mut in_block = false;
    for t in tokens(&config[..base]) {
        in_block = t.open_block();
        match t.text {
            "{" | "[" => depth += 1,
            "}" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let skip = if in_block {
        let Some(close) = original[..original.len() - suffix].find("*/") else {
            return Ok(vec![]);
        };
        close + 2
    } else {
        0
    };
    let rows = layout::layout(&original, left, suffix, skip, &style);
    let mut selected = vec![];
    let mut blanks = 0;
    let mut iter = rows.split('\n').enumerate().peekable();
    while let Some((i, line)) = iter.next() {
        let begin = if i == 0 { left } else { 0 };
        let final_row = iter.peek().is_none();
        let end = if final_row {
            line.len() - suffix
        } else {
            line.len()
        };
        // 最后的换行边界不作为空行计数。词典的分隔行留在选区外。
        if final_row && right == 0 && (!header || last < lines.len() - 1) {
            selected.push(Line {
                text: String::new(),
                level: None,
                retained: 0,
            });
            break;
        }
        if !in_block && begin == 0 && end == line.len() && line.trim_matches([' ', '\t']).is_empty()
        {
            blanks += 1;
            if blanks > style.max_blanks {
                continue;
            }
        } else {
            blanks = 0
        }
        selected.push(format_line(
            line,
            begin,
            end,
            &mut depth,
            &mut in_block,
            &style,
        ));
    }
    align::align(&mut selected, &style);
    let mut text = selected
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let before = &original[..original.len() - suffix];
    // 纯空白文件删除所有空行后也保留原有的末尾换行。
    if !header
        && first == 0
        && left == 0
        && last + 1 == lines.len()
        && suffix == 0
        && text.is_empty()
        && before.ends_with('\n')
    {
        text.push('\n');
    }
    if text == before[left..] {
        return Ok(vec![]);
    }
    let edits = if text.chars().take(4096).count() < 4096 {
        vec![
            obj! {"start":point(first,lines[first][..left].chars().count()),
            "end":point(last,lines[last][..right].chars().count()),"text":text},
        ]
    } else {
        let after = format!("{}{text}", &original[..left]);
        edits::compact(before, &after, first, left, skip)?
    };
    edits::verify(
        &config,
        &edits,
        base + left..base + before.len(),
        header,
        style.space_after_comment_marker,
    )?;
    Ok(edits)
}
