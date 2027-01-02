use super::*;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};
use text::point;

mod safety;

fn json(s: &str) -> Json {
    Json::parse(s).unwrap()
}
fn server() -> Server {
    Server {
        docs: HashMap::new(),
        zh: true,
        settings: Json::Null,
    }
}
fn options() -> Json {
    obj! {"tabSize":4,"insertSpaces":Json::Bool(true)}
}

fn apply(input: &str, edits: &[Json]) -> String {
    let mut output = input.to_string();
    for edit in edits {
        text::replace(&mut output, edit).unwrap()
    }
    output
}

fn formatted(input: &str, params: &Json, settings: &Json) -> String {
    formatted_file(input, false, params, settings)
}

fn formatted_file(original: &str, dictionary: bool, params: &Json, settings: &Json) -> String {
    let config = text::config(original, dictionary);
    let header = config.len() != original.len();
    let edits = format::format(config, header, params, settings).unwrap();
    let result = apply(original, &edits);
    let new_config = text::config(&result, dictionary);
    assert_eq!(&original[config.len()..], &result[new_config.len()..]);
    assert_eq!(
        oime_imc::parse(&text::view(config, header)).unwrap(),
        oime_imc::parse(&text::view(new_config, header)).unwrap()
    );
    if params["range"] == Json::Null {
        assert!(
            format::format(new_config, header, params, settings)
                .unwrap()
                .is_empty(),
            "Non-idempotent formatting"
        );
    }
    result
}

#[test]
fn format_cases() {
    for c in json(include_str!("../format.json")).array() {
        assert_eq!(
            formatted(c["text"].text().unwrap(), &c["params"], &c["settings"]),
            c["expected"].text().unwrap(),
            "{:?}",
            c["name"]
        );
    }
}

#[test]
fn diagnostic_cases() {
    for c in json(include_str!("../diagnostics.json")).array() {
        let issue =
            diagnostics::validate(c["text"].text().unwrap(), c["locale"].text() == Some("zh"));
        assert_eq!(issue.as_slice(), c["expected"].array(), "{:?}", c["name"]);
    }
}

#[test]
fn completion_cases() {
    for c in json(include_str!("../completion.json")).array() {
        assert_eq!(
            text::complete(c["text"].text().unwrap(), &c["position"]).unwrap(),
            c["expected"].array(),
            "{:?}",
            c["text"]
        );
    }
}

#[test]
fn protocol_cases() {
    for c in json(include_str!("../protocol.json")).array() {
        let mut plugin = server();
        let replies: Vec<_> = c["messages"]
            .array()
            .iter()
            .filter_map(|m| plugin.reply(m).map(|s| json(&s)))
            .collect();
        assert_eq!(replies, c["expected"].array(), "{:?}", c["name"]);
    }
}

#[test]
fn manifest() {
    let manifest = json(include_str!("../../plugins/oime-imc/plugin.json"));
    assert_eq!(manifest["version"].text(), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(
        manifest["main"]["command"].text(),
        Some("${plugin:dir}/.winc-bin/winc-imc")
    );
    assert_eq!(manifest["main"]["documents"], json(r#"["imc"]"#));
    assert_eq!(
        manifest["permissions"],
        json(
            r#"[{"kind":"file","scope":"workspace"},{"kind":"process","command":"${plugin:dir}/.winc-bin/winc-imc","args":[]}]"#
        )
    );
    let settings = manifest["contributes"]["settings"].array();
    assert_eq!(settings.len(), 25);
    assert!(settings.iter().any(|setting| {
        setting["key"].text() == Some("spaceAfterCommentMarker")
            && setting["default"] == Json::Bool(false)
    }));
}

#[test]
fn examples_and_snippet_defaults() {
    for path in fs::read_dir("plugins/oime-imc/examples").unwrap() {
        let path = path.unwrap().path();
        let path_is_dictionary = path.to_string_lossy().ends_with(".dict.imc");
        let s = fs::read_to_string(path).unwrap();
        oime_imc::parse(text::config(&s, path_is_dictionary)).unwrap();
    }
    let Json::Object(snippets) = json(include_str!("../../plugins/oime-imc/snippets/imc.json"))
    else {
        panic!()
    };
    assert_eq!(snippets.len(), 6);
    for snippet in snippets.values() {
        let body = &snippet["body"];
        let mut s = body
            .text()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                body.array()
                    .iter()
                    .map(|v| v.text().unwrap())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .replace("$0", "");
        while let Some(start) = s.find("${") {
            let end = start + s[start..].find('}').unwrap();
            let value = s[start..end].split_once(':').unwrap().1.to_owned();
            s.replace_range(start..=end, &value);
        }
        oime_imc::parse(&s).unwrap();
    }
}

#[test]
fn sparse_changes_over_one_mib() {
    let payload = format!("    \"{}\",\n", "字".repeat(640)).repeat(600);
    let middle = format!("lookup = [\n{payload}]\n");
    let source = format!("a=1\n{middle}b=2");
    assert!(source.len() > MAX_REPLY);
    let mut s = server();
    s.reply(&obj!{"method":"winc/documentOpened","params":obj!{"document":1,"revision":0,"text":source.as_str()}});
    let reply=s.reply(&obj!{"method":"winc/format","id":1,"params":obj!{"document":1,"revision":0,"options":options()}}).unwrap();
    assert!(reply.len() < 512);
    let reply = json(&reply);
    let edits = reply["result"]["edits"].array();
    assert_eq!(edits.len(), 2);
    assert_eq!(apply(&source, edits), format!("a = 1\n{middle}b = 2"));
}

#[test]
fn large_comment_spacing() {
    let body = "中文 #,  ".repeat(100_000);
    assert!(body.len() > MAX_REPLY);
    let source = format!("key = '#原文' #\t 注释  内容\n###{body}\n########\n#   \n#,");
    let params = obj! {"options":options()};
    let settings = obj! {"spaceAfterCommentMarker":Json::Bool(true)};
    let edits = format::format(&source, false, &params, &settings).unwrap();
    assert!(Json::Array(edits.clone()).encode().len() < 512);
    let expected = format!("key = '#原文' # 注释  内容\n### {body}\n########\n#\n# ,");
    assert_eq!(apply(&source, &edits), expected);
    assert!(
        format::format(&expected, false, &params, &settings)
            .unwrap()
            .is_empty()
    );
    assert!(
        format::format(&source, false, &params, &Json::Null)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn compact_rejects_comment_content_changes() {
    for changed in ["# 注释内容", "#\n注释  内容", "# 注释  内容!"] {
        assert!(edits::compact("#注释  内容", changed, 0, 0, 0).is_err());
    }
}

#[test]
fn large_comment_selection() {
    let body = "字".repeat(4096);
    let input = format!("#   开头\n#{body}\n#   末尾");
    let params = obj! {"range":obj!{"start":point(0,2),"end":point(2,5)}};
    let settings = obj! {"spaceAfterCommentMarker":Json::Bool(true)};
    assert_eq!(
        formatted(&input, &params, &settings),
        format!("#   开头\n# {body}\n#   末尾")
    );
}

#[test]
fn large_selection_starting_inside_block_comment() {
    let body = "中 # [ { , '".repeat(1000);
    let input = format!("a=[/*\n{body}\n*/true,false]");
    let params = obj! {"range":obj!{"start":point(1,1),"end":point(2,13)}};
    let edits = format::format(&input, false, &params, &Json::Null).unwrap();
    assert!(Json::Array(edits.clone()).encode().len() < 512);
    assert_eq!(
        apply(&input, &edits),
        format!("a=[/*\n{body}\n*/ true, false ]")
    );
}

#[test]
fn large_selection_inside_literal_and_wrap() {
    let prefix = format!("first='😀[x, # {}'", "雪".repeat(5000));
    let source = format!("{prefix}\n\narr=[1,2]\nlast=3");
    let params = obj! {"options":options(),"range":obj!{"start":point(0,9),"end":point(3,0)}};
    let style = obj! {"wrapArrays":Json::Bool(true),"maxBlankLines":0};
    assert_eq!(
        formatted(&source, &params, &style),
        format!("{prefix}\narr = [\n    1,\n    2,\n]\nlast=3")
    );
}

#[test]
fn limit_disjoint_edits() {
    let data = "v".repeat(100);
    let source = (0..1050)
        .map(|i| format!("k{i}='{data}'"))
        .collect::<Vec<_>>()
        .join("\n");
    let edits = format::format(&source, false, &obj! {"options":options()}, &Json::Null).unwrap();
    assert_eq!(edits.len(), 1000);
    assert_eq!(apply(&source, &edits), source.replace('=', " = "));
}

#[test]
fn oversized_reply_then_selection() {
    let data = "字".repeat(500);
    let source = (0..1800)
        .map(|i| format!("k{i}='{data}'"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut s = server();
    s.reply(&obj! {"method":"winc/initialize","params":obj!{"locale":"en-US"}});
    s.reply(&obj!{"method":"winc/documentOpened","params":obj!{"document":1,"revision":0,"text":source}});
    let mut request = |range| {
        json(&s.reply(&obj!{"method":"winc/format","id":1,"params":obj!{"document":1,"revision":0,"options":options(),"range":range}}).unwrap())
    };
    let large = request(Json::Null);
    assert!(large["error"]["message"].text().unwrap().contains("1 MiB"));
    assert_eq!(large["result"], Json::Null);
    assert!(
        !request(obj! {"start":point(0,0),"end":point(1,0)})["result"]["edits"]
            .array()
            .is_empty()
    );
}

// 用解压后的实际入口在无工具链的 PATH 和独立工作目录下跑完整协议。
#[test]
#[ignore = "由打包任务在临时目录中执行"]
fn packaged_plugin() {
    let folder = std::env::var("WINC_IMC_PACKAGE").unwrap();
    let root = Path::new(&folder);
    let manifest = json(&fs::read_to_string(root.join("plugin.json")).unwrap());
    let path = manifest["main"]["command"]
        .text()
        .unwrap()
        .replace("${plugin:dir}", &folder);
    assert_eq!(
        fs::read_dir(Path::new(&path).parent().unwrap())
            .unwrap()
            .count(),
        1
    );
    for c in json(include_str!("../protocol.json")).array() {
        let mut child = Command::new(&path)
            .current_dir(root.parent().unwrap())
            .env("PATH", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let exit = obj! {"method":"winc/exit","jsonrpc":"2.0"};
        for msg in c["messages"].array().iter().chain([&exit]) {
            let body = msg.encode();
            write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let mut stream = &output.stdout[..];
        let mut replies = vec![];
        while let Some(m) = read_frame(&mut stream).unwrap() {
            replies.push(m)
        }
        assert_eq!(replies, c["expected"].array());
    }
}

#[test]
#[ignore = "需指定本地 Imc 文件目录 WINC_IMC_FIXTURES"]
fn real_configs() {
    fn visit(root: &Path) -> usize {
        let mut count = 0;
        for item in fs::read_dir(root).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                count += visit(&path)
            } else if path.extension().is_some_and(|ext| ext == "imc") {
                eprintln!("{}", path.display());
                let input = fs::read_to_string(&path).unwrap();
                formatted_file(
                    &input,
                    path.to_string_lossy().ends_with(".dict.imc"),
                    &obj! {"options":options()},
                    &Json::Null,
                );
                count += 1;
            }
        }
        count
    }
    let count = visit(Path::new(&std::env::var("WINC_IMC_FIXTURES").unwrap()));
    assert!(count > 0);
    eprintln!("{count} configurations verified");
}

#[test]
fn every_selection_preserves_unicode_and_values() {
    let source = "a = { k='中😀', y = [1, 2] } # 文";
    let n = source.chars().count();
    let settings = json(r#"{"wrapObjects":true,"wrapArrays":true,"spaceAroundEquals":false}"#);
    for left in 0..n {
        for right in left + 1..=n {
            let params =
                obj! {"options":options(),"range":obj!{"start":point(0,left),"end":point(0,right)}};
            let out = formatted(source, &params, &settings);
            assert!(out.starts_with(&source.chars().take(left).collect::<String>()));
            assert!(out.ends_with(&source.chars().skip(right).collect::<String>()));
        }
    }
}

#[test]
fn invalid_batch_preserves_previous_revision() {
    let mut doc = Document::default();
    doc.update(&obj! {"revision":7,"text":"a='😀'\nb=1"}, true)
        .unwrap();
    let changes = vec![
        obj! {"start":point(0,3),"end":point(0,4),"text":"雪"},
        obj! {"start":point(1,0),"end":point(1,12),"text":""},
    ];
    assert!(
        doc.update(
            &obj! {"revision":8,"baseRevision":7,"changes":changes},
            true
        )
        .is_err()
    );
    assert_eq!(doc.text, "a='😀'\nb=1");
    assert_eq!(doc.revision, Json::from(7));
}

#[test]
fn dictionary_completion_excludes_body() {
    let mut doc = Document::default();
    doc.update(
        &obj! {"revision":1,"text":"name='demo'\ncolumn=['word']\n---\nword = tr"},
        true,
    )
    .unwrap();
    let req = obj! {"revision":1,"position":point(3,9)};
    assert_eq!(
        doc.request("winc/completion", &req, &Json::Null).unwrap(),
        json(r#"{"items":[]}"#)
    );
}
