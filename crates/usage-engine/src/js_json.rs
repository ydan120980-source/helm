use num_bigint::BigUint;
use serde_json::{Map, Value};

pub fn stringify(value: &Value) -> String {
    let mut out = String::with_capacity(256);
    write_value(value, &mut out);
    out
}

pub(crate) fn pretty(value: &Value) -> String {
    pretty_width(value, 1)
}

pub(crate) fn pretty_width(value: &Value, width: usize) -> String {
    fn write(value: &Value, out: &mut String, depth: usize, width: usize) {
        let indent = |out: &mut String, depth| {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', depth * width));
        };
        match value {
            Value::Object(map) if !map.is_empty() => {
                out.push('{');
                for (position, key) in ordered_keys(map).into_iter().enumerate() {
                    if position != 0 { out.push(','); }
                    indent(out, depth + 1);
                    write_string(key, out);
                    out.push_str(": ");
                    write(&map[key], out, depth + 1, width);
                }
                indent(out, depth);
                out.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                out.push('[');
                for (position, item) in items.iter().enumerate() {
                    if position != 0 { out.push(','); }
                    indent(out, depth + 1);
                    write(item, out, depth + 1, width);
                }
                indent(out, depth);
                out.push(']');
            }
            _ => write_value(value, out),
        }
    }
    let mut out = String::new();
    write(value, &mut out, 0, width);
    out
}

fn is_array_index(key: &str) -> bool {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if key.len() > 1 && key.starts_with('0') {
        return false;
    }
    key.parse::<u64>().map(|v| v <= 4_294_967_294).unwrap_or(false)
}

pub fn ordered_keys(map: &Map<String, Value>) -> Vec<&String> {
    let mut index: Vec<(u64, &String)> = Vec::new();
    let mut rest: Vec<&String> = Vec::new();
    for key in map.keys() {
        if is_array_index(key) {
            index.push((key.parse().unwrap(), key));
        } else {
            rest.push(key);
        }
    }
    index.sort_by_key(|(n, _)| *n);
    index.into_iter().map(|(_, k)| k).chain(rest).collect()
}

fn write_value(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(n, out),
        Value::String(s) => write_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => write_object(map, out),
    }
}

fn write_object(map: &Map<String, Value>, out: &mut String) {
    write_filtered_object(map, None, out);
}

pub(crate) fn stringify_without_field(value: &Value, field: &str) -> String {
    if let Value::Object(map) = value {
        let mut out = String::with_capacity(256);
        write_filtered_object(map, Some(field), &mut out);
        out
    } else {
        stringify(value)
    }
}

fn write_filtered_object(map: &Map<String, Value>, skip: Option<&str>, out: &mut String) {
    out.push('{');
    // Fast path: 99.9% of objects have no array-index keys — skip 3 Vec allocations in ordered_keys().
    let has_index_key = map
        .keys()
        .any(|k| k.as_bytes().first().is_some_and(u8::is_ascii_digit) && is_array_index(k));
    if !has_index_key {
        let mut wrote = false;
        for (key, val) in map {
            if Some(key.as_str()) == skip {
                continue;
            }
            if wrote {
                out.push(',');
            }
            wrote = true;
            write_string(key, out);
            out.push(':');
            write_value(val, out);
        }
        out.push('}');
        return;
    }
    for (i, key) in ordered_keys(map)
        .into_iter()
        .filter(|key| Some(key.as_str()) != skip)
        .enumerate()
    {
        if i > 0 {
            out.push(',');
        }
        write_string(key, out);
        out.push(':');
        write_value(&map[key], out);
    }
    out.push('}');
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    let bytes = text.as_bytes();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            0x08 => Some("\\b"),
            0x0c => Some("\\f"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < i {
            out.push_str(&text[start..i]);
        }
        if let Some(s) = esc {
            out.push_str(s);
        } else {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let buf = [
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[(b >> 4) as usize],
                HEX[(b & 0xf) as usize],
            ];
            // SAFETY: `buf` is strictly ASCII.
            out.push_str(unsafe { std::str::from_utf8_unchecked(&buf) });
        }
        start = i + 1;
    }
    if start < bytes.len() {
        out.push_str(&text[start..]);
    }
    out.push('"');
}

// ECMA-262 Number::toString formatting written directly into `out` with zero heap allocations.
fn write_number(n: &serde_json::Number, out: &mut String) {
    // Fast path for exact safe JS integers (|v| <= 2^53 - 1): identical to ECMA-262 Number::toString.
    if let Some(i) = n.as_i64() {
        if (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&i) {
            write_i64(i, out);
            return;
        }
    } else if let Some(u) = n.as_u64() {
        if u <= 9_007_199_254_740_991 {
            write_u64(u, out);
            return;
        }
    }
    write_js_f64(n.as_f64().unwrap(), out);
}

#[inline]
fn write_i64(v: i64, out: &mut String) {
    if v < 0 {
        out.push('-');
        write_u64(v.unsigned_abs(), out);
    } else {
        write_u64(v as u64, out);
    }
}

#[inline]
fn write_u64(mut v: u64, out: &mut String) {
    if v == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut idx = 20;
    while v > 0 {
        idx -= 1;
        buf[idx] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    // SAFETY: digits are strictly ASCII.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&buf[idx..]) });
}

fn write_js_f64(value: f64, out: &mut String) {
    if value == 0.0 {
        out.push('0');
        return;
    }
    if !value.is_finite() {
        out.push_str("null");
        return;
    }
    if value < 0.0 {
        out.push('-');
    }
    let mut rbuf = ryu::Buffer::new();
    let text = rbuf.format_finite(value.abs());
    let mut digit_buf = [0u8; 32];
    let mut dlen = 0usize;
    let n: i32;
    if let Some((mantissa, exponent)) = text.split_once('e') {
        for &b in mantissa.as_bytes() {
            if b != b'.' {
                digit_buf[dlen] = b;
                dlen += 1;
            }
        }
        while dlen > 0 && digit_buf[dlen - 1] == b'0' {
            dlen -= 1;
        }
        n = exponent.parse::<i32>().unwrap() + 1;
    } else {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let point = whole.len() as i32;
        let mut leading_zeros = 0i32;
        let mut started = false;
        for &b in whole.as_bytes().iter().chain(fraction.as_bytes().iter()) {
            if !started {
                if b == b'0' {
                    leading_zeros += 1;
                    continue;
                }
                started = true;
            }
            digit_buf[dlen] = b;
            dlen += 1;
        }
        while dlen > 0 && digit_buf[dlen - 1] == b'0' {
            dlen -= 1;
        }
        n = point - leading_zeros;
    }
    // SAFETY: `digit_buf[..dlen]` contains strictly ASCII digits.
    let digits = unsafe { std::str::from_utf8_unchecked(&digit_buf[..dlen]) };
    let k = dlen as i32;
    if k <= n && n <= 21 {
        out.push_str(digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let split = n as usize;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(digits);
    } else {
        let exponent = n - 1;
        out.push_str(&digits[..1]);
        if dlen > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        if exponent >= 0 {
            out.push('+');
            write_u64(exponent as u64, out);
        } else {
            out.push('-');
            write_u64(exponent.unsigned_abs() as u64, out);
        }
    }
}

/// Match JavaScript's fixed-decimal rounding on the exact binary value.
pub(crate) fn to_fixed(value: f64, decimals: u32) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "NaN"
        } else if value < 0.0 {
            "-Infinity"
        } else {
            "Infinity"
        }
        .to_owned();
    }
    if value.abs() >= 1e21 {
        let mut s = String::with_capacity(32);
        write_js_f64(value, &mut s);
        return s;
    }
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) as i32) - 1023;
    let fraction = bits & ((1 << 52) - 1);
    let (mantissa, shift) = if exponent == -1023 {
        (fraction, 1074)
    } else {
        (fraction | (1 << 52), 52 - exponent)
    };
    let scaled = BigUint::from(mantissa) * BigUint::from(10u8).pow(decimals);
    let integer = if shift > 0 {
        (scaled + (BigUint::from(1u8) << (shift - 1) as usize)) >> shift as usize
    } else {
        scaled << (-shift) as usize
    };
    let sign = if value < 0.0 { "-" } else { "" };
    let decimals = decimals as usize;
    if decimals == 0 {
        return format!("{sign}{integer}");
    }
    let digits = format!("{integer:0width$}", width = decimals + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    format!("{sign}{whole}.{fraction}")
}

struct Chunked<'a> {
    parts: Vec<String>,
    length: usize,
    write: &'a mut dyn FnMut(&str),
}

impl<'a> Chunked<'a> {
    fn append(&mut self, text: &str) {
        self.parts.push(text.to_string());
        self.length += text.len();
        if self.length >= 65536 {
            (self.write)(&self.parts.join(""));
            self.parts.clear();
            self.length = 0;
        }
    }

    fn object(&mut self, map: &Map<String, Value>, root: bool) {
        self.append("{");
        let mut first = true;
        for key in ordered_keys(map) {
            let item = &map[key];
            if root && key == "records" && item.is_object() {
                if !first {
                    self.append(",");
                }
                first = false;
                let mut head = String::new();
                write_string(key, &mut head);
                head.push(':');
                self.append(&head);
                self.object(item.as_object().unwrap(), false);
            } else {
                let text = stringify(item);
                if !first {
                    self.append(",");
                }
                first = false;
                let mut head = String::new();
                write_string(key, &mut head);
                head.push(':');
                head.push_str(&text);
                self.append(&head);
            }
        }
        self.append("}");
    }
}

pub fn write_statistics(value: &Value, write: &mut dyn FnMut(&str)) {
    match value.as_object() {
        None => write(&stringify(value)),
        Some(map) => {
            let mut chunked = Chunked { parts: Vec::new(), length: 0, write };
            chunked.object(map, true);
            if !chunked.parts.is_empty() {
                (chunked.write)(&chunked.parts.join(""));
            }
        }
    }
}
