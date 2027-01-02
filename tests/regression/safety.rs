use super::*;

fn edit(row: usize, left: usize, right: usize, replacement: &str) -> Json {
    obj! {"start":point(row,left),"end":point(row,right),"text":replacement}
}

#[test]
fn incremental_newlines_match_full_sync() {
    // 删除整行内容后，孤立的 CR 与 LF 可能合并。分别走选区替换与大文件压缩。
    for first in ["\n", "\r", "\r\n"] {
        for second in ["\n", "\r", "\r\n"] {
            let row = if first == "\r" && second == "\n" {
                2
            } else {
                3
            };
            for whole in [false, true] {
                let (padding, body, expected, range) = if whole {
                    (
                        "x".repeat(4100),
                        "a = [ 1, 2 ]\nb = 'abcdefg'",
                        "a = [ 1, 2, ]\nb = 'abcdefg'",
                        Json::Null,
                    )
                } else {
                    (
                        String::new(),
                        "a=[1]\nb=[2]",
                        "a=[1]\nb=[ 2, ]",
                        obj! {"start":point(row,2),"end":point(row,5)},
                    )
                };
                let src = format!("#{padding}{first}#x{second}{body}");
                let prefix = format!("#{padding}{first}{second}");
                let actual = format!("{prefix}{body}");
                let mut doc = Document::default();
                doc.update(&obj! {"revision":1,"text":src}, true).unwrap();
                doc.update(
                    &obj! {"revision":2,"baseRevision":1,"changes":vec![edit(1,0,2,"")]},
                    true,
                )
                .unwrap();
                assert_eq!(doc.text, actual);
                let mut fresh = Document::default();
                fresh
                    .update(&obj! {"revision":2,"text":actual.as_str()}, true)
                    .unwrap();
                let params = obj! {"revision":2,"range":range};
                let request =
                    |d: &Document| d.request("winc/format", &params, &Json::Null).unwrap();
                let result = request(&doc);
                assert_eq!(result, request(&fresh));
                assert_eq!(
                    apply(&actual, result["edits"].array()),
                    format!("{prefix}{expected}")
                );
            }
        }
    }
}

#[test]
fn newline_boundaries_in_one_batch() {
    let mut doc = Document::default();
    doc.update(&obj! {"revision":1,"text":"#😀\r#x\na=1\rb=2"}, true)
        .unwrap();
    let changes = vec![
        edit(1, 0, 2, ""),
        edit(1, 2, 3, "3"),
        edit(2, 0, 0, "\n"),
        edit(2, 2, 3, "4"),
        obj! {"start":point(0,2),"end":point(1,0),"text":"\r#注释\n"},
    ];
    doc.update(
        &obj! {"revision":2,"baseRevision":1,"changes":changes},
        true,
    )
    .unwrap();
    assert_eq!(doc.text, "#😀\r#注释\na=3\r\nb=4");
    assert!(doc.issue.is_none());
    assert!(
        doc.update(&obj! {"baseRevision":2,"revision":3}, true)
            .is_err()
    );
    assert_eq!(doc.revision, Json::from(2));
    let bad = obj! {"revision":2,"range":obj!{"start":point(0,0),"end":point(99,0)}};
    assert!(doc.request("winc/format", &bad, &Json::Null).is_err());
}

#[test]
fn verify_rejects_modified_values_spellings_and_ranges() {
    for (before, after) in [
        ("a=1", "a=2"),
        ("a=1", "a=1.0"),
        ("a=1", "a=+1"),
        ("a=-0.0", "a=0.0"),
        ("a='字'", "a=\"字\""),
        ("a=[1,2]", "a=[2,1]"),
        ("a=[1,2]", "a=[1 2]"),
        ("a={x=1,y=2}", "a={y=2,x=1}"),
        ("#x", "#y"),
        ("## x", "# # x"),
        ("###", "# ##"),
        ("/* #x */", "/* # x */"),
    ] {
        let edits = [edit(0, 0, before.chars().count(), after)];
        assert!(edits::verify(before, &edits, 0..before.len(), false, true).is_err());
    }
    let change = [edit(0, 0, 2, "# x")];
    assert!(edits::verify("#x", &change, 0..2, false, false).is_err());
    assert!(edits::verify("#x", &change, 0..2, false, true).is_ok());
    assert!(edits::verify("#x", &change, 1..2, false, true).is_err());
    assert!(edits::verify("a=1", &[edit(1, 0, 0, "#")], 0..3, true, false).is_err());
    assert!(
        edits::verify(
            "a=1",
            &[edit(0, 1, 2, "="), edit(0, 1, 2, "=")],
            0..3,
            false,
            false
        )
        .is_err()
    );
}

fn dictionary(source: &str, remote: bool) -> Document {
    let mut doc = Document::default();
    if remote {
        doc.location
            .insert("remote".into(), obj! {"host":"dev","path":"/ice.dict.imc"});
    } else {
        doc.location
            .insert("path".into(), Json::from("ice.dict.imc"));
    }
    doc.update(&obj! {"revision":1,"text":source}, true)
        .unwrap();
    doc
}

#[test]
fn dictionary_preserves_bom_separator_and_tsv() {
    for remote in [false, true] {
        for header in [
            "",
            "\u{feff}",
            "sort='original'",
            "\u{feff}column=['text','code']",
            "external=['cn/base']",
        ] {
            let suffix = "\r\n \t----- \t\r字\t\t0  \n#词\r\nword=tr\n";
            let input = format!("{header}{suffix}");
            let doc = dictionary(&input, remote);
            assert_eq!(doc.config_len, header.len());
            assert!(doc.issue.is_none());
            let params = obj! {"revision":1,"range":obj!{"start":point(0,0),"end":point(4,7)}};
            let result = doc.request("winc/format", &params, &Json::Null).unwrap();
            let out = apply(&input, result["edits"].array());
            assert!(out.ends_with(suffix));
            assert_eq!(out, formatted_file(&input, true, &params, &Json::Null));
            assert_eq!(out.starts_with('\u{feff}'), header.starts_with('\u{feff}'));
            if header.contains("column") {
                assert_eq!(out, format!("\u{feff}column = [ 'text', 'code', ]{suffix}"));
            }
            let complete = obj! {"revision":1,"position":point(4,7)};
            assert_eq!(
                doc.request("winc/completion", &complete, &Json::Null)
                    .unwrap()["items"],
                json("[]")
            );
        }
    }
    let empty = dictionary("---\nword\t1", false);
    assert_eq!(empty.config_len, 0);
    let marker = obj! {"revision":1, "position":point(0,2),
    "range":obj!{"start":point(0,1),"end":point(1,0)}};
    for method in ["winc/format", "winc/completion"] {
        let result = empty.request(method, &marker, &Json::Null).unwrap();
        assert!(result["items"].array().is_empty() && result["edits"].array().is_empty());
    }
    assert!(dictionary("sort='original'", false).issue.is_some());
    let nested = "x={\nname='demo',\ncolumn=['text']\n}\n---\nzzz";
    assert_eq!(text::config(nested, false), nested);
    assert!(diagnostics::validate(nested, true).is_some());
}

#[test]
fn dictionary_line_limit_before_and_after_formatting() {
    let source = format!("{}column=['text']\n---\n字", "#\n".repeat(199));
    let doc = dictionary(&source, false);
    assert!(doc.issue.is_none());
    let params = obj! {"revision":1};
    assert!(doc.request("winc/format", &params, &Json::Null).is_ok());
    assert!(
        doc.request(
            "winc/format",
            &params,
            &obj! {"wrapArrays":Json::Bool(true)}
        )
        .is_err()
    );
    assert!(dictionary(&format!("#\n{source}"), false).issue.is_some());
}

// 固定种子使 CI 失败可重现。生成同型数组、嵌套对象、注释和随机 Unicode 选区。
#[test]
fn randomized_format_preserves_semantics_and_selection() {
    let mut seed = 77358_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % n
    };
    let gaps = [
        "",
        " ",
        "\t",
        "\n",
        "\n\n ",
        "# ] ,\n",
        " #😀\n\t#x\n",
        "/**/",
        "/* ] # , */",
        "/* ' \n  {,= \n\n*/",
    ];
    let values = [
        "-0.00",
        "+0",
        "true",
        "'# , ] 字😀'",
        r##""\u0022\"#\n""##,
        "[true,false]",
        r"{n=+1.00,s='C:\a\'}",
        "[[1,2],['a','b']]",
    ];
    let policies = ["always", "never", "multiline", "preserve"];
    for _ in 0..1500 {
        let mut source = String::from("data=[");
        for i in 0..=next(3) {
            if i > 0 {
                source.push(',');
            }
            source += gaps[next(gaps.len())];
            source += "{key=";
            source += values[next(values.len())];
            source += gaps[next(gaps.len())];
            source += ",longer=";
            source += values[next(values.len())];
            source += gaps[next(gaps.len())];
            source += "}";
            source += gaps[next(gaps.len())];
        }
        source += "]\n#尾注释\n";
        let mut settings = BTreeMap::new();
        for key in [
            "spaceAroundEquals",
            "wrapObjects",
            "wrapArrays",
            "alignComments",
            "alignObjectEquals",
            "alignArrayObjectFields",
            "spaceAfterCommentMarker",
            "spaceBeforeComma",
            "spaceAfterComma",
            "spaceInsideObjects",
            "spaceInsideArrays",
        ] {
            settings.insert(key.to_owned(), Json::Bool(next(2) == 0));
        }
        for key in ["arrayTrailingComma", "objectTrailingComma"] {
            settings.insert(key.to_owned(), Json::from(policies[next(4)]));
        }
        settings.insert("maxBlankLines".into(), Json::from(next(3) as i32 - 1));
        let settings = Json::Object(settings);
        formatted(&source, &obj! {"options":options()}, &settings);
        let mut row = 0;
        let mut col = 0;
        let mut points = vec![(0, 0, 0)];
        for (i, c) in source.char_indices() {
            if c == '\n' {
                row += 1;
                col = 0
            } else {
                col += 1
            }
            points.push((i + c.len_utf8(), row, col));
        }
        let a = next(points.len() - 1);
        let b = a + 1 + next(points.len() - a - 1);
        let (start, y, x) = points[a];
        let (end, v, u) = points[b];
        let params = obj! {"options":options(),"range":obj!{"start":point(y,x),"end":point(v,u)}};
        let out = formatted(&source, &params, &settings);
        assert!(out.starts_with(&source[..start]) && out.ends_with(&source[end..]));
    }
}
