use crate::Json;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Comma {
    Preserve,
    Always,
    Multiline,
    Never,
}

#[derive(Clone, Copy)]
pub struct Container {
    pub wrap: bool,
    pub comma: Comma,
    space: bool,
    empty_space: bool,
}

pub struct Style {
    pub indent: String,
    pub tab: usize,
    pub objects: Container,
    pub arrays: Container,
    pub max_blanks: usize,
    pub align_top: bool,
    pub align_object: bool,
    pub align_fields: bool,
    pub across_comments: bool,
    pub align_comments: bool,
    pub space_after_comment_marker: bool,
    equals: bool,
    before_comma: bool,
    after_comma: bool,
    before_comment: bool,
}

// 清单是设置类型、默认值和上下限的唯一来源。热更新传递整份设置快照。
static MANIFEST: LazyLock<Json> = LazyLock::new(|| {
    Json::parse(include_str!("../plugins/oime-imc/plugin.json")).expect("plugin.json")
});
fn integer(value: &Json) -> Option<i32> {
    let Json::Number(s) = value else { return None };
    let n = s.parse::<f64>().ok()?;
    (n == n as i32 as f64).then_some(n as i32)
}

impl Style {
    pub fn new(settings: &Json, options: &Json) -> Self {
        let get = |key: &str| {
            let spec = MANIFEST["contributes"]["settings"]
                .array()
                .iter()
                .find(|s| s["key"].text() == Some(key))
                .expect("missing setting");
            let v = &settings[key];
            let valid = match spec["type"].text() {
                Some("number") => integer(v).is_some_and(|n| {
                    n >= integer(&spec["min"]).unwrap() && n <= integer(&spec["max"]).unwrap()
                }),
                Some("choice") => spec["options"].array().contains(v),
                _ => matches!(v, Json::Bool(_)),
            };
            if valid { v } else { &spec["default"] }
        };
        let yes = |key: &str| get(key).yes();
        let policy = |add: &str, option: &str| {
            if yes("preserveTrailingCommas") {
                Comma::Preserve
            } else if !yes(add) {
                Comma::Never
            } else {
                match get(option).text() {
                    Some("always") => Comma::Always,
                    Some("multiline") => Comma::Multiline,
                    Some("never") => Comma::Never,
                    _ => Comma::Preserve,
                }
            }
        };
        let tab = options["tabSize"].number().unwrap_or(4).clamp(1, 256);
        let spaces = match get("indentStyle").text() {
            Some("spaces") => true,
            Some("tabs") => false,
            _ => options["insertSpaces"].yes(),
        };
        let size = integer(get("indentSize")).unwrap() as usize;
        let indent = if spaces {
            " ".repeat(if size == 0 { tab } else { size })
        } else {
            "\t".to_owned()
        };
        let (align_top, align_object) = match get("alignEquals").text() {
            Some("switches") => (yes("alignTopLevelEquals"), yes("alignObjectEquals")),
            Some("topLevel") => (true, false),
            Some("objects") => (false, true),
            Some("all") => (true, true),
            _ => (false, false),
        };
        Self {
            tab,
            indent,
            align_top,
            align_object,
            objects: Container {
                wrap: yes("wrapObjects"),
                comma: policy("addObjectTrailingComma", "objectTrailingComma"),
                space: yes("spaceInsideObjects"),
                empty_space: yes("spaceInsideEmptyObjects"),
            },
            arrays: Container {
                wrap: yes("wrapArrays"),
                comma: policy("addArrayTrailingComma", "arrayTrailingComma"),
                space: yes("spaceInsideArrays"),
                empty_space: yes("spaceInsideEmptyArrays"),
            },
            max_blanks: usize::try_from(integer(get("maxBlankLines")).unwrap())
                .unwrap_or(usize::MAX),
            align_fields: yes("alignArrayObjectFields"),
            across_comments: yes("alignAcrossComments"),
            align_comments: yes("alignComments"),
            equals: yes("spaceAroundEquals"),
            before_comma: yes("spaceBeforeComma"),
            after_comma: yes("spaceAfterComma"),
            before_comment: yes("spaceBeforeComment"),
            space_after_comment_marker: yes("spaceAfterCommentMarker"),
        }
    }

    pub fn space(&self, prev: &str, next: &str) -> bool {
        if next.starts_with('#') {
            return self.before_comment;
        }
        match (prev, next) {
            ("=", _) | (_, "=") => self.equals,
            (_, ",") => self.before_comma,
            ("{", "}") => self.objects.empty_space,
            ("[", "]") => self.arrays.empty_space,
            ("{", _) | (_, "}") => self.objects.space,
            ("[", _) | (_, "]") => self.arrays.space,
            (",", _) => self.after_comma,
            _ => true,
        }
    }
}
