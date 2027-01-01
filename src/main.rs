//! Winc Imc 插件主进程。只通过标准输入输出与宿主通信。
#![forbid(unsafe_code)]

#[macro_use]
mod json;
mod align;
mod diagnostics;
mod edits;
mod format;
mod layout;
mod style;
mod text;
mod width;

use json::Json;
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, BufRead, Read, Write},
};

const OUT_OF_SYNC: &str = "Imc document out of sync";
const MAX_REPLY: usize = 1 << 20;

#[derive(Default)]
struct Document {
    location: BTreeMap<String, Json>,
    text: String,
    config_len: usize,
    revision: Json,
    issue: Option<Json>,
}

impl Document {
    fn update(&mut self, p: &Json, zh: bool) -> Result<(), String> {
        let text = if let Some(s) = p["text"].text() {
            s.to_owned()
        } else {
            if p["baseRevision"] != self.revision {
                return Err(OUT_OF_SYNC.into());
            }
            // 整批应用成功后才替换快照，错误的区间不能污染后续请求。
            let Json::Array(changes) = &p["changes"] else {
                return Err(OUT_OF_SYNC.into());
            };
            let mut snapshot = self.text.clone();
            for edit in changes {
                text::replace(&mut snapshot, edit)?
            }
            snapshot
        };
        let dictionary = self
            .location
            .get("path")
            .and_then(Json::text)
            .or_else(|| self.location.get("remote")?["path"].text())
            .is_some_and(|path| path.ends_with(".dict.imc"));
        let config = text::config(&text, dictionary);
        self.config_len = config.len();
        let header = config.len() != text.len();
        let view = text::view(config, header);
        self.issue = if dictionary && !header {
            Some(diagnostics::header_error(false, zh))
        } else if header && view.split('\n').count() > text::MAX_HEADER_LINES {
            Some(diagnostics::header_error(true, zh))
        } else {
            diagnostics::validate(&view, zh)
        };
        self.revision = p["revision"].clone();
        self.text = text;
        Ok(())
    }

    fn report(&self, closing: bool) -> Option<Json> {
        if self.location.is_empty() {
            return None;
        }
        let mut file = self.location.clone();
        let mut items = vec![];
        if !closing {
            file.insert("revision".into(), self.revision.clone());
            items.extend(self.issue.clone());
        }
        file.insert("items".into(), Json::Array(items));
        Some(
            obj! {"jsonrpc":"2.0","method":"winc/setDiagnostics","params":obj!{"files":vec![Json::Object(file)]}},
        )
    }

    fn request(&self, method: &str, p: &Json, settings: &Json) -> Result<Json, String> {
        if self.revision != p["revision"] {
            return Err(OUT_OF_SYNC.into());
        }
        let config = &self.text[..self.config_len];
        let header = self.config_len != self.text.len();
        if method == "winc/completion" {
            if header && config.is_empty() {
                return Ok(obj! {"items":vec![]});
            }
            let view = text::view(config, header);
            let items = text::complete(&view.split('\n').collect::<Vec<_>>(), &p["position"])?;
            return Ok(obj! {"items":items});
        }
        if let Some(issue) = &self.issue {
            return Err(issue["message"].text().unwrap_or_default().into());
        }
        let edits = format::format(config, header, p, settings)?;
        Ok(obj! {"edits":edits})
    }
}

struct Server {
    docs: HashMap<usize, Document>,
    zh: bool,
    settings: Json,
}

fn error(id: &Json, code: i32, message: &str) -> Json {
    obj! {"jsonrpc":"2.0","id":id.clone(),"error":obj!{"code":code,"message":message}}
}

impl Server {
    fn handle(&mut self, msg: &Json) -> Result<Option<Json>, String> {
        let p = &msg["params"];
        let id = &msg["id"];
        let key = || p["document"].number().ok_or("Missing document");
        let Some(method) = msg["method"].text() else {
            return Ok(None);
        };
        match method {
            "winc/initialize" | "winc/settingsChanged" => {
                self.settings = p["settings"].clone();
                if method == "winc/initialize" {
                    self.zh = p["locale"].text().unwrap_or("zh").starts_with("zh")
                }
            }
            "winc/documentOpened" => {
                let mut doc = Document::default();
                for field in ["path", "remote"] {
                    if p[field] != Json::Null && p[field].text() != Some("") {
                        doc.location.insert(field.into(), p[field].clone());
                    }
                }
                doc.update(p, self.zh)?;
                let report = doc.report(false);
                self.docs.insert(key()?, doc);
                return Ok(report);
            }
            "winc/documentChanged" => {
                let doc = self.docs.get_mut(&key()?).ok_or(OUT_OF_SYNC)?;
                doc.update(p, self.zh)?;
                return Ok(doc.report(false));
            }
            "winc/documentClosed" => {
                return Ok(self.docs.remove(&key()?).and_then(|doc| doc.report(true)));
            }
            "winc/format" | "winc/completion" => {
                let doc = self.docs.get(&key()?).ok_or(OUT_OF_SYNC)?;
                let result = doc.request(method, p, &self.settings)?;
                return Ok(Some(obj! {"jsonrpc":"2.0","id":id.clone(),"result":result}));
            }
            _ if *id != Json::Null => return Ok(Some(error(id, -32601, "Method not found"))),
            _ => {}
        }
        Ok(None)
    }
    fn reply(&mut self, msg: &Json) -> Option<String> {
        let id = &msg["id"];
        let response = match self.handle(msg) {
            Ok(value) => value?,
            Err(message) if *id != Json::Null => error(id, -32000, &message),
            Err(message) => {
                eprintln!("Imc: {message}");
                return None;
            }
        };
        let body = response.encode();
        if body.len() > MAX_REPLY {
            let message = if self.zh {
                "格式化改动超过 Winc 的 1 MiB 限制，请分段格式化。"
            } else {
                "Winc's 1 MiB reply limit was exceeded. Format smaller selections."
            };
            return Some(error(id, -32000, message).encode());
        }
        Some(body)
    }
}

fn read_frame(input: &mut impl BufRead) -> io::Result<Option<Json>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid Content-Length");
    let mut size = None;
    let mut header = String::new();
    loop {
        header.clear();
        if input.by_ref().take(8192).read_line(&mut header)? == 0 {
            return Ok(None);
        }
        if !header.ends_with('\n') {
            return Err(invalid());
        }
        if header.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = header.split_once(':')
            && k.eq_ignore_ascii_case("Content-Length")
        {
            size = v.trim().parse::<usize>().ok();
        }
    }
    let mut data = vec![0; size.filter(|&n| n <= 128 << 20).ok_or_else(invalid)?];
    input.read_exact(&mut data)?;
    let body = std::str::from_utf8(&data).map_err(io::Error::other)?;
    Json::parse(body).map(Some).map_err(io::Error::other)
}

fn main() -> io::Result<()> {
    let mut server = Server {
        docs: HashMap::new(),
        zh: true,
        settings: Json::Null,
    };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some(msg) = read_frame(&mut input)? {
        if msg["method"].text() == Some("winc/exit") {
            break;
        }
        if let Some(body) = server.reply(&msg) {
            write!(output, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/regression/mod.rs"]
mod regression;
