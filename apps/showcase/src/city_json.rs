//! Minimal strict recursive-descent JSON parser for glTF 2.0 binary (`.glb`) chunks.

pub(crate) const MAX_JSON_DEPTH: usize = 64;

#[derive(Clone, Debug)]
pub(crate) enum JsonVal {
    Null,
    Bool,
    Num(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn as_usize(&self) -> Option<usize> {
        let v = self.as_f64()?;
        (v >= 0.0 && v <= usize::MAX as f64).then_some(v as usize)
    }

    pub(crate) fn as_u32(&self) -> Option<u32> {
        let v = self.as_f64()?;
        (v >= 0.0 && v <= u32::MAX as f64).then_some(v as u32)
    }
}

pub(crate) fn parse_json_chunk(src: &[u8]) -> Result<JsonVal, String> {
    JsonParser::new(src).parse_root()
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a [u8]) -> Self {
        Self { bytes: src, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_root(mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let val = self.parse_value(0)?;
        self.skip_ws();
        Ok(val)
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonVal, String> {
        if depth > MAX_JSON_DEPTH {
            return Err("glTF JSON nesting depth exceeded limit".to_string());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonVal::Str),
            Some(b't') => self.parse_literal(b"true", JsonVal::Bool),
            Some(b'f') => self.parse_literal(b"false", JsonVal::Bool),
            Some(b'n') => self.parse_literal(b"null", JsonVal::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(b) => Err(format!(
                "unexpected JSON byte 0x{b:02x} at offset {}",
                self.pos
            )),
            None => Err("unexpected EOF in glTF JSON chunk".to_string()),
        }
    }

    fn parse_literal(&mut self, lit: &[u8], val: JsonVal) -> Result<JsonVal, String> {
        let end = self.pos.saturating_add(lit.len());
        if self.bytes.get(self.pos..end) == Some(lit) {
            self.pos = end;
            Ok(val)
        } else {
            Err(format!("invalid JSON literal at offset {}", self.pos))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' in JSON object at {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(entries));
                }
                _ => {
                    return Err(format!(
                        "expected ',' or '}}' in JSON object at {}",
                        self.pos
                    ));
                }
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonVal, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(items));
        }
        loop {
            let val = self.parse_value(depth)?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(items));
                }
                _ => return Err(format!("expected ',' or ']' in JSON array at {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at offset {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => self.parse_escape(&mut out)?,
                c if c < 0x80 => out.push(c as char),
                _ => {
                    let start = self.pos - 1;
                    while let Some(&nb) = self.bytes.get(self.pos) {
                        if (0x80..0xC0).contains(&nb) {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    let slice = self
                        .bytes
                        .get(start..self.pos)
                        .ok_or_else(|| "invalid UTF-8 slice in JSON string".to_string())?;
                    let s = std::str::from_utf8(slice)
                        .map_err(|_| "invalid UTF-8 in glTF JSON string".to_string())?;
                    out.push_str(s);
                }
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_escape(&mut self, out: &mut String) -> Result<(), String> {
        let esc = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| "unterminated escape in JSON string".to_string())?;
        self.pos += 1;
        match esc {
            b'"' | b'\\' | b'/' => out.push(esc as char),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let end = self.pos.saturating_add(4);
                let hex = self
                    .bytes
                    .get(self.pos..end)
                    .ok_or_else(|| "short \\u escape in JSON string".to_string())?;
                let hex_str = std::str::from_utf8(hex)
                    .map_err(|_| "non-ASCII \\u escape in JSON string".to_string())?;
                let code = u32::from_str_radix(hex_str, 16)
                    .map_err(|_| "invalid \\u hex in JSON string".to_string())?;
                self.pos = end;
                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            }
            _ => return Err(format!("invalid JSON escape \\{}", esc as char)),
        }
        Ok(())
    }

    fn parse_number(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        let slice = self
            .bytes
            .get(start..self.pos)
            .ok_or_else(|| "invalid number slice".to_string())?;
        let text = std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 number".to_string())?;
        let n = text
            .parse::<f64>()
            .map_err(|_| format!("invalid JSON number `{text}`"))?;
        Ok(JsonVal::Num(n))
    }
}
