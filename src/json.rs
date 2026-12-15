//! A small std-only JSON reader (RFC 8259). Objects keep key order; a duplicate key is an error.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn err<T>(&self, at: usize, what: &str) -> Result<T, String> {
        let (mut line, mut col) = (1, 1);
        for &b in &self.s[..at.min(self.s.len())] {
            if b == b'\n' {
                line += 1;
                col = 1;
            } else if b & 0xC0 != 0x80 {
                col += 1;
            }
        }
        Err(format!("line {line} col {col}: {what}"))
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn lit(&mut self, word: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            Ok(v)
        } else {
            self.err(self.i, "invalid literal")
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 128 {
            return self.err(self.i, "nested too deeply");
        }
        self.ws();
        match self.peek() {
            None => self.err(self.i, "unexpected end of input"),
            Some(b'n') => self.lit("null", Json::Null),
            Some(b't') => self.lit("true", Json::Bool(true)),
            Some(b'f') => self.lit("false", Json::Bool(false)),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(Json::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Arr(v));
                        }
                        _ => return self.err(self.i, "expected , or ]"),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut v: Vec<(String, Json)> = Vec::new();
                // the keys again, sorted, once an object has too many to compare one by one
                let mut seen: Option<BTreeSet<String>> = None;
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(Json::Obj(v));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return self.err(self.i, "expected a string key");
                    }
                    let at = self.i;
                    let k = self.string()?;
                    if seen.is_none() && v.len() >= 32 {
                        seen = Some(v.iter().map(|(e, _)| e.clone()).collect());
                    }
                    let duplicate = match &mut seen {
                        Some(set) => !set.insert(k.clone()),
                        None => v.iter().any(|(e, _)| *e == k),
                    };
                    if duplicate {
                        return self.err(at, &format!("duplicate key {k}"));
                    }
                    self.ws();
                    if self.peek() != Some(b':') {
                        return self.err(self.i, "expected :");
                    }
                    self.i += 1;
                    let x = self.value(depth + 1)?;
                    v.push((k, x));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Obj(v));
                        }
                        _ => return self.err(self.i, "expected , or }"),
                    }
                }
            }
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            Some(_) => self.err(self.i, "unexpected character"),
        }
    }

    fn digits(&mut self) -> usize {
        let a = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        self.i - a
    }

    fn number(&mut self) -> Result<Json, String> {
        let a = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        if self.peek() == Some(b'0') {
            self.i += 1;
        } else if self.digits() == 0 {
            return self.err(self.i, "invalid number");
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if self.digits() == 0 {
                return self.err(self.i, "invalid number");
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                return self.err(self.i, "invalid number");
            }
        }
        let t = std::str::from_utf8(&self.s[a..self.i]).unwrap();
        match t.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(Json::Num(n)),
            _ => self.err(a, "invalid number"),
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut n = 0;
        for _ in 0..4 {
            match self.peek().and_then(|c| (c as char).to_digit(16)) {
                Some(d) => n = n * 16 + d,
                None => return self.err(self.i, "invalid \\u escape"),
            }
            self.i += 1;
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.i < self.s.len() && !matches!(self.s[self.i], b'"' | b'\\') && self.s[self.i] >= 0x20 {
                self.i += 1;
            }
            // input is a &str, so these bytes are valid UTF-8 on char boundaries
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).unwrap());
            match self.peek() {
                None => return self.err(self.i, "unterminated string"),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = self.peek();
                    self.i += 1;
                    match c {
                        Some(b'"') => out.push('"'),
                        Some(b'\\') => out.push('\\'),
                        Some(b'/') => out.push('/'),
                        Some(b'b') => out.push('\u{8}'),
                        Some(b'f') => out.push('\u{c}'),
                        Some(b'n') => out.push('\n'),
                        Some(b'r') => out.push('\r'),
                        Some(b't') => out.push('\t'),
                        Some(b'u') => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) {
                                if self.s[self.i..].starts_with(b"\\u") {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return self.err(self.i, "invalid surrogate pair");
                                    }
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    return self.err(self.i, "lone surrogate");
                                }
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return self.err(self.i, "lone surrogate");
                            } else {
                                hi
                            };
                            out.push(char::from_u32(cp).unwrap());
                        }
                        _ => return self.err(self.i - 1, "invalid escape"),
                    }
                }
                Some(_) => return self.err(self.i, "control character in string"),
            }
        }
    }
}

/// Parse one JSON document; anything after it (except whitespace) is an error.
pub fn parse(s: &str) -> Result<Json, String> {
    let mut p = P { s: s.as_bytes(), i: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.i != p.s.len() {
        return p.err(p.i, "trailing characters");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_basics() {
        let j = parse(r#" {"a":[1,{"b":null}],"s":"q\"\\\u00e9","n":-1.5e2,"t":true} "#).unwrap();
        let Json::Obj(o) = j else { panic!("object") };
        assert_eq!(o[0].0, "a");
        assert_eq!(o[0].1, Json::Arr(vec![Json::Num(1.0), Json::Obj(vec![("b".into(), Json::Null)])]));
        assert_eq!(o[1].1, Json::Str("q\"\\\u{e9}".into()));
        assert_eq!(o[2].1, Json::Num(-150.0));
        assert_eq!(o[3].1, Json::Bool(true));
        assert!(parse(r#"{"a":1,"a":2}"#).unwrap_err().contains("duplicate"));
        assert!(parse("[1,]").unwrap_err().contains("line 1 col"));
        assert!(parse("[1] x").unwrap_err().contains("trailing"));
        assert!(parse("\"\\ud83d\\ude00\"").is_ok());
        assert!(parse("01").is_err());
    }

    #[test]
    fn json_hostile_input_is_an_error_not_a_panic() {
        // deep nesting ends with an error instead of a stack overflow
        for open in ["[", "{\"a\":"] {
            let e = parse(&open.repeat(200_000)).unwrap_err();
            assert!(e.contains("nested too deeply"), "{e}");
        }
        assert!(parse(&format!("{}1{}", "[".repeat(100), "]".repeat(100))).is_ok());
        // every way a string can stop early
        for (text, what) in [
            ("\"abc", "unterminated string"),
            ("\"abc\\", "invalid escape"),
            ("\"\\x\"", "invalid escape"),
            ("\"\\u12", "invalid \\u escape"),
            ("\"\\u12g4\"", "invalid \\u escape"),
            ("\"\\ud83d", "lone surrogate"),
            ("\"\\ud83d\\u", "invalid \\u escape"),
            ("\"\\ud83d\\u0041\"", "invalid surrogate pair"),
            ("\"\\ude00\"", "lone surrogate"),
            ("\"a\tb\"", "control character"),
            ("", "unexpected end of input"),
            ("[", "unexpected end of input"),
            ("{\"a\"", "expected :"),
            ("{\"a\":1", "expected , or }"),
            ("{1:2}", "expected a string key"),
            ("nul", "invalid literal"),
            ("-", "invalid number"),
            ("1.", "invalid number"),
            ("1e", "invalid number"),
            ("1e999", "invalid number"),
            ("+1", "unexpected character"),
            ("\u{feff}1", "unexpected character"),
        ] {
            let e = parse(text).expect_err(text);
            assert!(e.contains(what), "{text:?}: {e}");
        }
        // a document cut at any character, and with any character replaced, never panics
        let doc = "{\"parts\": [{\"shape\": \"blade\", \"n\": -1.5e2, \"ok\": [true, false, null]}], \"s\": \"q\\\"\\u00e9\\ud83d\\ude00 \u{e9}\u{1f600}\"}";
        assert!(parse(doc).is_ok());
        let chars: Vec<char> = doc.chars().collect();
        for cut in 0..chars.len() {
            let t: String = chars[..cut].iter().collect();
            assert!(parse(&t).is_err(), "cut at {cut}");
            for put in ['"', '\\', '{', '[', ']', '}', ',', ':', 'u', '0', '-', 'e', '.', '\u{0}', '\u{1f600}'] {
                let mut c = chars.clone();
                c[cut] = put;
                let _ = parse(&c.iter().collect::<String>());
            }
        }
        // errors give the line and the column in characters, not bytes
        assert_eq!(parse("[\n  \"\u{e9}\u{e9}\", x]").unwrap_err(), "line 2 col 9: unexpected character");
    }

    #[test]
    fn json_many_keys_stay_fast() {
        // 200 000 distinct keys: the duplicate check must not compare every pair
        let mut t = String::from("{");
        for i in 0..200_000 {
            t.push_str(&format!("\"k{i}\":{i},"));
        }
        let t0 = std::time::Instant::now();
        let Json::Obj(o) = parse(&format!("{t}\"last\":0}}")).unwrap() else { panic!("object") };
        assert_eq!(o.len(), 200_001);
        assert_eq!(o[199_999], ("k199999".to_string(), Json::Num(199_999.0)));
        assert!(t0.elapsed().as_secs() < 5, "{:?}", t0.elapsed());
        // and a duplicate is still found, wherever it is
        let e = parse(&format!("{t}\"k7\":0}}")).unwrap_err();
        assert!(e.contains("duplicate key k7"), "{e}");
        let e = parse(&format!("{t}\"k150000\":0}}")).unwrap_err();
        assert!(e.contains("duplicate key k150000"), "{e}");
    }
}
