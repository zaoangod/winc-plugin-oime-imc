use crate::{
    style::Style,
    text::{key, tokens},
    width,
};

pub struct Line {
    pub text: String,
    pub level: Option<usize>,
    // 本行始终未闭合的外层容器数。同一行可能关闭对象后又打开另一个对象。
    pub retained: usize,
}

fn column(text: &str, tab: usize, initial: usize) -> usize {
    text.chars().fold(initial, |pos, c| {
        pos + if c == '\t' {
            tab - pos % tab
        } else {
            width::width(c)
        }
    })
}

fn padding(target: usize, width: usize) -> usize {
    // 超长字面量不应使整个块都右移数百列。
    let n = target - width;
    if n > 256 { 0 } else { n }
}

#[derive(Default)]
struct Group {
    entries: Vec<(usize, usize, usize)>,
    target: usize,
}
impl Group {
    fn add(&mut self, row: usize, index: usize, text: &str, tab: usize) {
        let width = column(&text[..index], tab, 0);
        self.target = self.target.max(width);
        self.entries.push((row, index, width));
    }
    fn flush(&mut self, lines: &mut [Line]) {
        for (row, index, width) in self.entries.drain(..) {
            let spaces = padding(self.target, width);
            if spaces > 0 {
                lines[row].text.insert_str(index, &" ".repeat(spaces))
            }
        }
        self.target = 0;
    }
}

fn assignments(lines: &mut [Line], style: &Style) {
    // 嵌套值仍属于父字段。退出子容器时只结束子层的对齐组。
    let mut groups: Vec<Group> = vec![];
    for row in 0..lines.len() {
        let level = lines[row].level;
        while groups.len() > level.map_or(0, |n| n + 1) {
            groups.pop().unwrap().flush(lines)
        }
        let Some(level) = level else { continue };
        let enabled = if level == 0 {
            style.align_top
        } else {
            style.align_object
        };
        if enabled {
            groups.resize_with(level + 1, Group::default);
            let text = &lines[row].text;
            if let Some((left, _)) = text.split_once('=')
                && key(left.trim())
            {
                groups[level].add(row, left.len(), text, style.tab);
            } else if !text.trim_start().starts_with(['}', ']']) {
                groups[level].flush(lines);
            }
        }
        while groups.len() > lines[row].retained + 1 {
            groups.pop().unwrap().flush(lines);
        }
    }
    for mut group in groups {
        group.flush(lines)
    }
}

fn comments(lines: &mut [Line], tab: usize) {
    let mut group = Group::default();
    for row in 0..lines.len() {
        let line = &lines[row];
        let index = if line.level.is_some() && line.text.contains('#') {
            tokens(&line.text)
                .find(|t| t.text.starts_with('#') && !line.text[..t.start].trim().is_empty())
                .map(|t| t.start)
        } else {
            None
        };
        if index.is_none() || row > 0 && line.level != lines[row - 1].level {
            group.flush(lines)
        }
        if let Some(index) = index {
            group.add(row, index, &lines[row].text, tab)
        }
    }
    group.flush(lines);
}

// 收集独占一行的对象中直属字段的位置。引号或嵌套容器里的逗号不分列。
fn fields(text: &str) -> Option<(Vec<usize>, bool)> {
    let mut iter = tokens(text);
    if iter.next()?.text != "{" {
        return None;
    }
    let mut depth = 1usize;
    let mut starts = vec![];
    let mut comment = false;
    let mut field = true;
    for token in iter {
        if token.is_comment() {
            comment |= depth == 0;
            continue;
        }
        match token.text {
            _ if depth == 0 => {
                if token.text != "," {
                    return None;
                }
            }
            "{" | "[" => depth += 1,
            "}" | "]" => depth = depth.checked_sub(1)?,
            s if depth == 1 => {
                if field && key(s) {
                    starts.push(token.start)
                }
                field = s == ",";
            }
            _ => {}
        }
    }
    (depth == 0 && !starts.is_empty()).then_some((starts, comment))
}

struct FieldRow {
    row: usize,
    starts: Vec<usize>,
    part: String,
    offset: usize,
    width: usize,
}

fn flush_fields(lines: &mut [Line], rows: &mut Vec<FieldRow>, tab: usize) {
    // 按字段序号从左到右计算，前一列的填充会改变后续 Tab 的实际宽度。
    let mut active: Vec<_> = rows.iter_mut().collect();
    let mut column_index = 1;
    loop {
        active.retain(|r| r.starts.len() > column_index);
        if active.len() < 2 {
            break;
        }
        let mut target = 0;
        for r in &mut active {
            let end = r.starts[column_index];
            let slice = &lines[r.row].text[r.offset..end];
            r.width = column(slice, tab, r.width);
            target = target.max(r.width);
            r.part.push_str(slice);
            r.offset = end;
        }
        for r in &mut active {
            let n = padding(target, r.width);
            r.part.extend(std::iter::repeat_n(' ', n));
            r.width += n;
        }
        column_index += 1;
    }
    for mut r in rows.drain(..) {
        if r.offset > 0 {
            r.part.push_str(&lines[r.row].text[r.offset..]);
            lines[r.row].text = r.part;
        }
    }
}

fn object_fields(lines: &mut [Line], style: &Style) {
    let mut rows = vec![];
    for row in 0..lines.len() {
        let content = lines[row].text.trim_start();
        let nested = lines[row].level.is_some_and(|level| level > 0);
        if nested && style.across_comments && content.starts_with('#') {
            continue;
        }
        if nested
            && content.starts_with('{')
            && let Some((starts, trailing)) = fields(&lines[row].text)
        {
            rows.push(FieldRow {
                row,
                starts,
                part: String::new(),
                offset: 0,
                width: 0,
            });
            if !trailing || style.across_comments {
                continue;
            }
        }
        flush_fields(lines, &mut rows, style.tab);
    }
    flush_fields(lines, &mut rows, style.tab);
}

pub fn align(lines: &mut [Line], style: &Style) {
    if style.align_top || style.align_object {
        assignments(lines, style)
    }
    if style.align_fields && !style.objects.wrap {
        object_fields(lines, style)
    }
    if style.align_comments {
        comments(lines, style.tab)
    }
}
