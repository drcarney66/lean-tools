//! Zero-dependency JSON writer, `window.LTV_DATA` wrapper writer, and metadata parser.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

pub fn push_str(out: &mut String, s: &str) {
  out.push('"');
  for ch in s.chars() {
    match ch {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\x08' => out.push_str("\\b"),
      '\x0c' => out.push_str("\\f"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      c if (c as u32) < 0x20 => {
        let _ = write!(out, "\\u{:04x}", c as u32);
      }
      c => out.push(c),
    }
  }
  out.push('"');
}

pub fn format_str(s: &str) -> String {
  let mut out = String::with_capacity(s.len() + 2);
  push_str(&mut out, s);
  out
}

pub fn write_ltv_js(path: &Path, key: &str, json_body: &str) -> Result<(), String> {
  if let Some(parent) = path.parent()
    && !parent.as_os_str().is_empty()
  {
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", path.display()))?;
  }
  let mut out = String::with_capacity(json_body.len() + key.len() + 80);
  out.push_str("window.LTV_DATA = window.LTV_DATA || {};\nwindow.LTV_DATA[");
  push_str(&mut out, key);
  out.push_str("] = ");
  out.push_str(json_body);
  out.push_str(";\n");
  fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum JsonVal {
  Null,
  Bool(bool),
  Int(i64),
  UInt(u64),
  Str(String),
  Arr(Vec<JsonVal>),
  Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
  pub fn as_str(&self) -> Option<&str> {
    match self {
      JsonVal::Str(s) => Some(s),
      _ => None,
    }
  }

  pub fn as_u64(&self) -> Option<u64> {
    match self {
      JsonVal::UInt(n) => Some(*n),
      JsonVal::Int(n) if *n >= 0 => Some(*n as u64),
      _ => None,
    }
  }

  pub fn as_bool(&self) -> Option<bool> {
    match self {
      JsonVal::Bool(b) => Some(*b),
      _ => None,
    }
  }

  pub fn as_arr(&self) -> Option<&[JsonVal]> {
    match self {
      JsonVal::Arr(a) => Some(a),
      _ => None,
    }
  }

  pub fn as_obj(&self) -> Option<&[(String, JsonVal)]> {
    match self {
      JsonVal::Obj(o) => Some(o),
      _ => None,
    }
  }

  pub fn get(&self, key: &str) -> Option<&JsonVal> {
    self
      .as_obj()?
      .iter()
      .find(|(k, _)| k == key)
      .map(|(_, v)| v)
  }

  pub fn write_to(&self, out: &mut String) {
    match self {
      JsonVal::Null => out.push_str("null"),
      JsonVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
      JsonVal::Int(n) => {
        let _ = write!(out, "{n}");
      }
      JsonVal::UInt(n) => {
        let _ = write!(out, "{n}");
      }
      JsonVal::Str(s) => push_str(out, s),
      JsonVal::Arr(items) => {
        out.push('[');
        for (i, item) in items.iter().enumerate() {
          if i > 0 {
            out.push(',');
          }
          item.write_to(out);
        }
        out.push(']');
      }
      JsonVal::Obj(pairs) => {
        out.push('{');
        for (i, (k, v)) in pairs.iter().enumerate() {
          if i > 0 {
            out.push(',');
          }
          push_str(out, k);
          out.push(':');
          v.write_to(out);
        }
        out.push('}');
      }
    }
  }

  pub fn to_compact_string(&self) -> String {
    let mut out = String::new();
    self.write_to(&mut out);
    out
  }
}

pub fn parse_json(src: &str) -> Result<JsonVal, String> {
  let mut p = Parser {
    b: src.as_bytes(),
    i: 0,
  };
  p.skip_ws();
  let val = p.parse_val()?;
  p.skip_ws();
  if p.i != p.b.len() {
    return Err(format!("trailing bytes in JSON at byte {}", p.i));
  }
  Ok(val)
}

pub fn read_ltv_js_json(path: &Path) -> Result<JsonVal, String> {
  let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  let marker = "] = ";
  let pos = text
    .find(marker)
    .ok_or_else(|| format!("{}: missing LTV_DATA assignment", path.display()))?;
  let rest = text[pos + marker.len()..].trim();
  let trimmed = rest.strip_suffix(';').unwrap_or(rest).trim();
  parse_json(trimmed)
}

struct Parser<'a> {
  b: &'a [u8],
  i: usize,
}

impl<'a> Parser<'a> {
  fn skip_ws(&mut self) {
    while let Some(&c) = self.b.get(self.i) {
      if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
        self.i += 1;
      } else {
        break;
      }
    }
  }

  fn peek(&self) -> Option<u8> {
    self.b.get(self.i).copied()
  }

  fn expect(&mut self, ch: u8) -> Result<(), String> {
    match self.peek() {
      Some(c) if c == ch => {
        self.i += 1;
        Ok(())
      }
      other => Err(format!(
        "at byte {}: expected {:?}, got {:?}",
        self.i,
        ch as char,
        other.map(|x| x as char)
      )),
    }
  }

  fn parse_val(&mut self) -> Result<JsonVal, String> {
    self.skip_ws();
    match self.peek() {
      Some(b'"') => self.parse_str().map(JsonVal::Str),
      Some(b'{') => self.parse_obj(),
      Some(b'[') => self.parse_arr(),
      Some(b't') => self.expect_lit(b"true").map(|()| JsonVal::Bool(true)),
      Some(b'f') => self.expect_lit(b"false").map(|()| JsonVal::Bool(false)),
      Some(b'n') => self.expect_lit(b"null").map(|()| JsonVal::Null),
      Some(b'-' | b'0'..=b'9') => self.parse_num(),
      other => Err(format!(
        "at byte {}: unexpected {:?}",
        self.i,
        other.map(|x| x as char)
      )),
    }
  }

  fn expect_lit(&mut self, lit: &[u8]) -> Result<(), String> {
    if self.b.get(self.i..self.i + lit.len()) == Some(lit) {
      self.i += lit.len();
      Ok(())
    } else {
      Err(format!(
        "at byte {}: expected {}",
        self.i,
        std::str::from_utf8(lit).unwrap_or("?")
      ))
    }
  }

  fn parse_num(&mut self) -> Result<JsonVal, String> {
    let start = self.i;
    let neg = self.peek() == Some(b'-');
    if neg {
      self.i += 1;
    }
    while let Some(b'0'..=b'9') = self.peek() {
      self.i += 1;
    }
    let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|e| e.to_string())?;
    if neg {
      s.parse::<i64>().map(JsonVal::Int).map_err(|e| e.to_string())
    } else {
      s.parse::<u64>().map(JsonVal::UInt).map_err(|e| e.to_string())
    }
  }

  fn parse_str(&mut self) -> Result<String, String> {
    self.expect(b'"')?;
    let mut out = String::new();
    while let Some(c) = self.peek() {
      self.i += 1;
      if c == b'"' {
        return Ok(out);
      }
      if c == b'\\' {
        let esc = self.peek().ok_or("unterminated string escape")?;
        self.i += 1;
        match esc {
          b'"' => out.push('"'),
          b'\\' => out.push('\\'),
          b'/' => out.push('/'),
          b'b' => out.push('\x08'),
          b'f' => out.push('\x0c'),
          b'n' => out.push('\n'),
          b'r' => out.push('\r'),
          b't' => out.push('\t'),
          b'u' => {
            let hex = self
              .b
              .get(self.i..self.i + 4)
              .ok_or("short \\u escape")?;
            let hex_s = std::str::from_utf8(hex).map_err(|e| e.to_string())?;
            let code = u16::from_str_radix(hex_s, 16).map_err(|e| e.to_string())?;
            self.i += 4;
            if (0xD800..=0xDBFF).contains(&code)
              && self.b.get(self.i..self.i + 2) == Some(b"\\u")
            {
              let hex2 = self
                .b
                .get(self.i + 2..self.i + 6)
                .ok_or("short surrogate \\u escape")?;
              let hex2_s = std::str::from_utf8(hex2).map_err(|e| e.to_string())?;
              let low = u16::from_str_radix(hex2_s, 16).map_err(|e| e.to_string())?;
              if (0xDC00..=0xDFFF).contains(&low) {
                self.i += 6;
                let cp = 0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                if let Some(ch) = char::from_u32(cp) {
                  out.push(ch);
                  continue;
                }
              }
            }
            out.push(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}'));
          }
          other => return Err(format!("invalid escape \\{}", other as char)),
        }
      } else if c < 0x80 {
        out.push(c as char);
      } else {
        // UTF-8 multi-byte sequence starting at self.i - 1
        let first = self.i - 1;
        let width = if c < 0xE0 {
          2
        } else if c < 0xF0 {
          3
        } else {
          4
        };
        let end = first + width;
        let slice = self.b.get(first..end).ok_or("truncated UTF-8")?;
        let s = std::str::from_utf8(slice).map_err(|e| e.to_string())?;
        out.push_str(s);
        self.i = end;
      }
    }
    Err("unterminated JSON string".to_string())
  }

  fn parse_arr(&mut self) -> Result<JsonVal, String> {
    self.expect(b'[')?;
    self.skip_ws();
    let mut items = Vec::new();
    if self.peek() == Some(b']') {
      self.i += 1;
      return Ok(JsonVal::Arr(items));
    }
    loop {
      items.push(self.parse_val()?);
      self.skip_ws();
      match self.peek() {
        Some(b',') => {
          self.i += 1;
          self.skip_ws();
        }
        Some(b']') => {
          self.i += 1;
          return Ok(JsonVal::Arr(items));
        }
        _ => return Err(format!("at byte {}: expected ',' or ']'", self.i)),
      }
    }
  }

  fn parse_obj(&mut self) -> Result<JsonVal, String> {
    self.expect(b'{')?;
    self.skip_ws();
    let mut pairs = Vec::new();
    if self.peek() == Some(b'}') {
      self.i += 1;
      return Ok(JsonVal::Obj(pairs));
    }
    loop {
      self.skip_ws();
      let k = self.parse_str()?;
      self.skip_ws();
      self.expect(b':')?;
      let v = self.parse_val()?;
      pairs.push((k, v));
      self.skip_ws();
      match self.peek() {
        Some(b',') => {
          self.i += 1;
          self.skip_ws();
        }
        Some(b'}') => {
          self.i += 1;
          return Ok(JsonVal::Obj(pairs));
        }
        _ => return Err(format!("at byte {}: expected ',' or '}}'", self.i)),
      }
    }
  }
}
