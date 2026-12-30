//! Minimal zero-dependency JSON parser for `cargo metadata --no-deps` and Tarjan SCC detector.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug)]
enum JsonVal {
    Null,
    Bool,
    Number,
    Str(String),
    Array(Vec<JsonVal>),
    Object(BTreeMap<String, JsonVal>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl JsonParser<'_> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if !b.is_ascii_whitespace() {
                break;
            }
            self.pos += 1;
        }
    }

    fn parse_val(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err("unexpected EOF in JSON".into());
        };
        match b {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => self.parse_str().map(JsonVal::Str),
            b't' => self.expect_lit(b"true", JsonVal::Bool),
            b'f' => self.expect_lit(b"false", JsonVal::Bool),
            b'n' => self.expect_lit(b"null", JsonVal::Null),
            b'-' | b'0'..=b'9' => self.skip_num(),
            _ => Err(format!("unexpected JSON byte {b:#x} at {}", self.pos)),
        }
    }

    fn expect_lit(&mut self, lit: &[u8], val: JsonVal) -> Result<JsonVal, String> {
        let end = self.pos.saturating_add(lit.len());
        if self.bytes.get(self.pos..end) == Some(lit) {
            self.pos = end;
            Ok(val)
        } else {
            Err(format!("invalid JSON literal at {}", self.pos))
        }
    }

    fn skip_num(&mut self) -> Result<JsonVal, String> {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(JsonVal::Number)
    }

    fn parse_hex_u16(&mut self) -> Result<u16, String> {
        let end = self
            .pos
            .checked_add(4)
            .ok_or_else(|| "overflow in \\u escape offset".to_string())?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| "truncated \\u escape".to_string())?;
        let text = std::str::from_utf8(slice).map_err(|_| "invalid utf-8 in \\u escape")?;
        self.pos = end;
        u16::from_str_radix(text, 16).map_err(|_| format!("bad hex escape: {text}"))
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let code = self.parse_hex_u16()?;
        if (0xDC00..=0xDFFF).contains(&code) {
            return Err(format!("unpaired low surrogate \\u{code:04x}"));
        }
        let combined = if (0xD800..=0xDBFF).contains(&code) {
            let next_end = self
                .pos
                .checked_add(2)
                .ok_or_else(|| format!("unpaired high surrogate \\u{code:04x}"))?;
            if self.bytes.get(self.pos..next_end) != Some(b"\\u") {
                return Err(format!("unpaired high surrogate \\u{code:04x}"));
            }
            self.pos = next_end;
            let low = self.parse_hex_u16()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(format!(
                    "expected low surrogate after \\u{code:04x}, got \\u{low:04x}"
                ));
            }
            0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00))
        } else {
            u32::from(code)
        };
        char::from_u32(combined).ok_or_else(|| format!("invalid Unicode scalar {combined:#x}"))
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => self.push_escape(&mut out)?,
                _ if b < 0x80 => out.push(b as char),
                _ => self.push_utf8_lead(b, &mut out)?,
            }
        }
        Err("unterminated JSON string".into())
    }

    fn push_escape(&mut self, out: &mut String) -> Result<(), String> {
        let Some(&esc) = self.bytes.get(self.pos) else {
            return Err("truncated JSON escape".into());
        };
        self.pos += 1;
        let ch = match esc {
            b'"' | b'\\' | b'/' => esc as char,
            b'b' => '\u{0008}',
            b'f' => '\u{000c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => self.parse_unicode_escape()?,
            _ => return Err(format!("unknown JSON escape byte {esc:#x}")),
        };
        out.push(ch);
        Ok(())
    }

    fn push_utf8_lead(&mut self, first: u8, out: &mut String) -> Result<(), String> {
        let start = self.pos - 1;
        let width = match first {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => return Err("invalid UTF-8 lead byte in JSON".into()),
        };
        let end = start + width;
        let slice = self
            .bytes
            .get(start..end)
            .ok_or_else(|| "truncated UTF-8 in JSON".to_string())?;
        let s = std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 sequence in JSON")?;
        out.push_str(s);
        self.pos = end;
        Ok(())
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(JsonVal::Array(items));
        }
        loop {
            items.push(self.parse_val()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(JsonVal::Object(map));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err(format!("expected object key string at {}", self.pos));
            }
            let key = self.parse_str()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            self.pos += 1;
            map.insert(key, self.parse_val()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Object(map));
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }
}

fn collect_normal_build_deps(
    raw_deps: &[JsonVal],
    ws_names: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    for dep in raw_deps {
        let JsonVal::Object(dobj) = dep else { continue };
        let Some(JsonVal::Str(dname)) = dobj.get("name") else {
            continue;
        };
        if !ws_names.contains(dname) {
            continue;
        }
        let is_normal_or_build = match dobj.get("kind") {
            None | Some(JsonVal::Null) => true,
            Some(JsonVal::Str(k)) => k == "build",
            Some(_) => false,
        };
        if is_normal_or_build {
            deps.insert(dname.clone());
        }
    }
    deps
}

fn parse_metadata_packages(json: &str) -> Result<Vec<BTreeMap<String, JsonVal>>, String> {
    let mut parser = JsonParser {
        bytes: json.as_bytes(),
        pos: 0,
    };
    let JsonVal::Object(mut root) = parser.parse_val()? else {
        return Err("metadata root must be JSON object".into());
    };
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!("trailing bytes in JSON at {}", parser.pos));
    }
    let Some(JsonVal::Array(pkgs)) = root.remove("packages") else {
        return Err("metadata missing packages array".into());
    };
    Ok(pkgs
        .into_iter()
        .filter_map(|p| match p {
            JsonVal::Object(obj) => Some(obj),
            _ => None,
        })
        .collect())
}

pub(crate) fn parse_internal_deps(
    json: &str,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let pkgs = parse_metadata_packages(json)?;
    let ws_names: BTreeSet<String> = pkgs
        .iter()
        .filter_map(|obj| match obj.get("name") {
            Some(JsonVal::Str(n)) => Some(n.clone()),
            _ => None,
        })
        .collect();
    let mut graph = BTreeMap::new();
    for obj in &pkgs {
        let Some(JsonVal::Str(name)) = obj.get("name") else {
            continue;
        };
        let Some(JsonVal::Array(raw)) = obj.get("dependencies") else {
            return Err(format!("package `{name}` missing dependencies array"));
        };
        graph.insert(name.clone(), collect_normal_build_deps(raw, &ws_names));
    }
    Ok(graph)
}

/// Returns the set of workspace crate names that define a `proc-macro` target.
pub(crate) fn parse_proc_macro_crates(json: &str) -> Result<BTreeSet<String>, String> {
    let pkgs = parse_metadata_packages(json)?;
    let mut proc_macros = BTreeSet::new();
    for obj in &pkgs {
        let Some(JsonVal::Str(name)) = obj.get("name") else {
            continue;
        };
        let Some(JsonVal::Array(targets)) = obj.get("targets") else {
            continue;
        };
        let has_proc_macro = targets.iter().any(|t| {
            let JsonVal::Object(tobj) = t else {
                return false;
            };
            matches!(tobj.get("kind"), Some(JsonVal::Array(kinds)) if kinds.iter().any(|k| matches!(k, JsonVal::Str(s) if s == "proc-macro")))
        });
        if has_proc_macro {
            proc_macros.insert(name.clone());
        }
    }
    Ok(proc_macros)
}

/// Returns a copy of `graph` with edges into `proc_macros` removed so transitive runtime
/// reachability checks ignore compile-time proc-macro host crates (e.g. `ui-macros`).
pub(crate) fn filter_out_proc_macro_edges(
    graph: &BTreeMap<String, BTreeSet<String>>,
    proc_macros: &BTreeSet<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    graph
        .iter()
        .map(|(pkg, deps)| {
            let kept = deps
                .iter()
                .filter(|d| !proc_macros.contains(d.as_str()))
                .cloned()
                .collect();
            (pkg.clone(), kept)
        })
        .collect()
}

/// Returns `pkg -> is_unpublished` where Cargo represents `publish = false` as `"publish": []`.
pub(crate) fn parse_publish_flags(json: &str) -> Result<BTreeMap<String, bool>, String> {
    let pkgs = parse_metadata_packages(json)?;
    let mut flags = BTreeMap::new();
    for obj in &pkgs {
        let Some(JsonVal::Str(name)) = obj.get("name") else {
            continue;
        };
        let unpublished = matches!(obj.get("publish"), Some(JsonVal::Array(arr)) if arr.is_empty());
        flags.insert(name.clone(), unpublished);
    }
    Ok(flags)
}

struct Tarjan<'a> {
    graph: &'a BTreeMap<String, BTreeSet<String>>,
    next_idx: usize,
    ids: BTreeMap<String, usize>,
    low: BTreeMap<String, usize>,
    stack: Vec<String>,
    on_stack: BTreeSet<String>,
    sccs: Vec<Vec<String>>,
}

impl Tarjan<'_> {
    fn visit(&mut self, node: &str) {
        let my_id = self.next_idx;
        self.next_idx += 1;
        self.ids.insert(node.to_string(), my_id);
        self.low.insert(node.to_string(), my_id);
        self.stack.push(node.to_string());
        self.on_stack.insert(node.to_string());
        self.visit_neighbors(node);
        if self.low.get(node) == Some(&my_id) {
            self.pop_scc(node);
        }
    }

    fn visit_neighbors(&mut self, node: &str) {
        let Some(neighbors) = self.graph.get(node) else {
            return;
        };
        for next in neighbors {
            if !self.graph.contains_key(next) {
                continue;
            }
            let cand = if !self.ids.contains_key(next) {
                self.visit(next);
                self.low.get(next).copied()
            } else if self.on_stack.contains(next) {
                self.ids.get(next).copied()
            } else {
                None
            };
            if let (Some(c), Some(slot)) = (cand, self.low.get_mut(node)) {
                *slot = (*slot).min(c);
            }
        }
    }

    fn pop_scc(&mut self, root: &str) {
        let mut comp = Vec::new();
        while let Some(w) = self.stack.pop() {
            self.on_stack.remove(&w);
            let done = w == root;
            comp.push(w);
            if done {
                break;
            }
        }
        if comp.len() > 1 {
            comp.sort();
            self.sccs.push(comp);
        }
    }
}

pub(crate) fn find_sccs(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut t = Tarjan {
        graph,
        next_idx: 0,
        ids: BTreeMap::new(),
        low: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        sccs: Vec::new(),
    };
    for node in graph.keys() {
        if !t.ids.contains_key(node) {
            t.visit(node);
        }
    }
    t.sccs
}

pub(crate) fn find_transitive_path(
    graph: &BTreeMap<String, BTreeSet<String>>,
    start: &str,
    target: &str,
) -> Option<Vec<String>> {
    if !graph.contains_key(start) {
        return None;
    }
    let mut visited = BTreeSet::new();
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut queue = VecDeque::new();
    visited.insert(start.to_string());
    queue.push_back(start.to_string());

    while let Some(curr) = queue.pop_front() {
        let Some(neighbors) = graph.get(&curr) else {
            continue;
        };
        for next in neighbors {
            if !visited.insert(next.clone()) {
                continue;
            }
            parent.insert(next.clone(), curr.clone());
            if next == target {
                let mut path = vec![target.to_string()];
                let mut cursor = target.to_string();
                while let Some(prev) = parent.get(&cursor) {
                    path.push(prev.clone());
                    cursor = prev.clone();
                }
                path.reverse();
                return Some(path);
            }
            queue.push_back(next.clone());
        }
    }
    None
}
