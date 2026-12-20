//! Font /ToUnicode CMap parser, /Encoding + /Differences fallback, and text operand decoding.

use std::collections::BTreeMap;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::pdf_util::{decode_pdf_string, deref_dict, deref_obj, page_resources, strip_nul, winansi_to_char};

/// Parsed PDF /ToUnicode CMap supporting 1-byte and 2-byte codes, bfchar, bfrange (single & array),
/// UTF-16BE decoding (including surrogate pairs), and NUL stripping.
#[derive(Debug, Clone, Default)]
pub struct ToUnicodeCMap {
    pub single_byte: BTreeMap<u8, String>,
    pub two_byte: BTreeMap<u16, String>,
    pub one_byte_ranges: Vec<(u8, u8)>,
    pub two_byte_ranges: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CMapToken {
    Hex(Vec<u8>, usize), // (decoded bytes, raw hex digit count)
    ArrayStart,
    ArrayEnd,
    Word(String),
}

fn tokenize_cmap(data: &[u8]) -> Vec<CMapToken> {
    let mut tokens = Vec::new();
    let len = data.len();
    let mut i = 0;

    while i < len {
        let b = data[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < len && data[i] != b'\n' && data[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if b == b'<' && i + 1 < len && data[i + 1] == b'<' {
            i += 2;
            continue;
        }
        if b == b'>' && i + 1 < len && data[i + 1] == b'>' {
            i += 2;
            continue;
        }
        if b == b'<' {
            i += 1;
            let mut hex_chars = Vec::new();
            while i < len && data[i] != b'>' {
                if data[i].is_ascii_hexdigit() {
                    hex_chars.push(data[i]);
                }
                i += 1;
            }
            if i < len && data[i] == b'>' {
                i += 1;
            }
            let digit_count = hex_chars.len();
            if hex_chars.len() % 2 == 1 {
                hex_chars.push(b'0');
            }
            let mut bytes = Vec::with_capacity(hex_chars.len() / 2);
            for pair in hex_chars.chunks_exact(2) {
                let hi = hex_val(pair[0]);
                let lo = hex_val(pair[1]);
                bytes.push((hi << 4) | lo);
            }
            tokens.push(CMapToken::Hex(bytes, digit_count));
            continue;
        }
        if b == b'[' {
            tokens.push(CMapToken::ArrayStart);
            i += 1;
            continue;
        }
        if b == b']' {
            tokens.push(CMapToken::ArrayEnd);
            i += 1;
            continue;
        }
        if b == b'(' {
            i += 1;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if data[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if data[i] == b'(' {
                    depth += 1;
                } else if data[i] == b')' {
                    depth -= 1;
                }
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < len
            && !data[i].is_ascii_whitespace()
            && !matches!(data[i], b'<' | b'>' | b'[' | b']' | b'(' | b')' | b'%')
        {
            i += 1;
        }
        if i > start {
            tokens.push(CMapToken::Word(
                String::from_utf8_lossy(&data[start..i]).to_string(),
            ));
        } else {
            i += 1;
        }
    }

    tokens
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

/// Decode UTF-16BE bytes (or single byte if length == 1) to a String, stripping NUL bytes.
fn decode_utf16be_clean(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() == 1 {
        let ch = bytes[0] as char;
        return if ch == '\0' {
            String::new()
        } else {
            ch.to_string()
        };
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    strip_nul(String::from_utf16_lossy(&units))
}

/// Increment the last UTF-16BE code unit (or single byte) of a hex target by offset.
fn increment_target_bytes(base: &[u8], offset: u32) -> Vec<u8> {
    if base.is_empty() || offset == 0 {
        return base.to_vec();
    }
    let mut out = base.to_vec();
    if out.len() == 1 {
        out[0] = out[0].wrapping_add(offset as u8);
        return out;
    }
    let n = out.len();
    let last_u16 = u16::from_be_bytes([out[n - 2], out[n - 1]]);
    let incremented = last_u16.wrapping_add(offset as u16);
    let [hi, lo] = incremented.to_be_bytes();
    out[n - 2] = hi;
    out[n - 1] = lo;
    out
}

fn bytes_to_u16(bytes: &[u8]) -> u16 {
    match bytes.len() {
        0 => 0,
        1 => bytes[0] as u16,
        _ => u16::from_be_bytes([bytes[0], bytes[1]]),
    }
}

impl ToUnicodeCMap {
    pub fn parse(data: &[u8]) -> Self {
        let mut cmap = Self::default();
        let tokens = tokenize_cmap(data);
        let len = tokens.len();
        let mut i = 0;

        while i < len {
            match &tokens[i] {
                CMapToken::Word(w) if w == "begincodespacerange" => {
                    i += 1;
                    while i < len {
                        if matches!(&tokens[i], CMapToken::Word(e) if e == "endcodespacerange") {
                            i += 1;
                            break;
                        }
                        if i + 1 < len {
                            if let (CMapToken::Hex(lo, lo_d), CMapToken::Hex(hi, hi_d)) =
                                (&tokens[i], &tokens[i + 1])
                            {
                                if *lo_d <= 2 && *hi_d <= 2 && !lo.is_empty() && !hi.is_empty() {
                                    cmap.one_byte_ranges.push((lo[0], hi[0]));
                                } else if lo.len() >= 2 && hi.len() >= 2 {
                                    cmap.two_byte_ranges
                                        .push((bytes_to_u16(lo), bytes_to_u16(hi)));
                                }
                                i += 2;
                                continue;
                            }
                        }
                        i += 1;
                    }
                }
                CMapToken::Word(w) if w == "beginbfchar" => {
                    i += 1;
                    while i < len {
                        if matches!(&tokens[i], CMapToken::Word(e) if e == "endbfchar") {
                            i += 1;
                            break;
                        }
                        if i + 1 < len {
                            if let (CMapToken::Hex(src, src_d), CMapToken::Hex(dst, _)) =
                                (&tokens[i], &tokens[i + 1])
                            {
                                let decoded = decode_utf16be_clean(dst);
                                if *src_d <= 2 && !src.is_empty() {
                                    cmap.single_byte.insert(src[0], decoded);
                                } else if src.len() >= 2 {
                                    cmap.two_byte.insert(bytes_to_u16(src), decoded);
                                }
                                i += 2;
                                continue;
                            }
                        }
                        i += 1;
                    }
                }
                CMapToken::Word(w) if w == "beginbfrange" => {
                    i += 1;
                    while i < len {
                        if matches!(&tokens[i], CMapToken::Word(e) if e == "endbfrange") {
                            i += 1;
                            break;
                        }
                        if i + 2 < len {
                            if let (CMapToken::Hex(lo, lo_d), CMapToken::Hex(hi, _)) =
                                (&tokens[i], &tokens[i + 1])
                            {
                                let is_single = *lo_d <= 2 && lo.len() == 1 && hi.len() == 1;
                                let start_code = if is_single {
                                    lo[0] as u32
                                } else {
                                    bytes_to_u16(lo) as u32
                                };
                                let end_code = if is_single {
                                    hi[0] as u32
                                } else {
                                    bytes_to_u16(hi) as u32
                                };

                                match &tokens[i + 2] {
                                    CMapToken::Hex(dst_base, _) => {
                                        if end_code >= start_code && end_code - start_code <= 65535 {
                                            for code in start_code..=end_code {
                                                let off = code - start_code;
                                                let target = increment_target_bytes(dst_base, off);
                                                let decoded = decode_utf16be_clean(&target);
                                                if is_single {
                                                    cmap.single_byte.insert(code as u8, decoded);
                                                } else {
                                                    cmap.two_byte.insert(code as u16, decoded);
                                                }
                                            }
                                        }
                                        i += 3;
                                        continue;
                                    }
                                    CMapToken::ArrayStart => {
                                        let mut j = i + 3;
                                        let mut off = 0u32;
                                        while j < len {
                                            match &tokens[j] {
                                                CMapToken::ArrayEnd => {
                                                    j += 1;
                                                    break;
                                                }
                                                CMapToken::Hex(dst, _) => {
                                                    let code = start_code.saturating_add(off);
                                                    if code <= end_code {
                                                        let decoded = decode_utf16be_clean(dst);
                                                        if is_single {
                                                            cmap.single_byte
                                                                .insert(code as u8, decoded);
                                                        } else {
                                                            cmap.two_byte
                                                                .insert(code as u16, decoded);
                                                        }
                                                    }
                                                    off += 1;
                                                    j += 1;
                                                }
                                                _ => {
                                                    j += 1;
                                                }
                                            }
                                        }
                                        i = j;
                                        continue;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        i += 1;
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }

        cmap
    }

    pub fn is_empty(&self) -> bool {
        self.single_byte.is_empty() && self.two_byte.is_empty()
    }

    fn prefer_two_byte(&self) -> bool {
        !self.two_byte.is_empty() && self.single_byte.is_empty()
    }

    fn in_two_byte_codespace(&self, code: u16) -> bool {
        self.two_byte_ranges
            .iter()
            .any(|&(lo, hi)| code >= lo && code <= hi)
    }

    pub fn decode_with_fallback<F>(&self, bytes: &[u8], fallback_byte: F) -> String
    where
        F: Fn(u8) -> Option<String>,
    {
        let mut out = String::with_capacity(bytes.len());
        let mut i = 0;
        let prefer_2 = self.prefer_two_byte();
        let has_2 = !self.two_byte.is_empty() || !self.two_byte_ranges.is_empty();

        while i < bytes.len() {
            if has_2 && i + 1 < bytes.len() {
                let code16 = u16::from_be_bytes([bytes[i], bytes[i + 1]]);
                if let Some(s) = self.two_byte.get(&code16) {
                    out.push_str(s);
                    i += 2;
                    continue;
                }
                if prefer_2 || (self.single_byte.is_empty() && self.in_two_byte_codespace(code16)) {
                    i += 2;
                    continue;
                }
            }

            let b = bytes[i];
            if let Some(s) = self.single_byte.get(&b) {
                out.push_str(s);
            } else if let Some(s) = fallback_byte(b) {
                out.push_str(&s);
            }
            i += 1;
        }

        sanitize_extracted_text(&out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseEncoding {
    WinAnsi,
    MacRoman,
    Standard,
    Identity,
}

/// Complete decoder for a single PDF font resource.
#[derive(Debug, Clone)]
pub struct FontDecoder {
    pub cmap: Option<ToUnicodeCMap>,
    pub base_encoding: BaseEncoding,
    pub differences: BTreeMap<u8, String>,
    pub is_cid: bool,
}

impl Default for FontDecoder {
    fn default() -> Self {
        Self {
            cmap: None,
            base_encoding: BaseEncoding::WinAnsi,
            differences: BTreeMap::new(),
            is_cid: false,
        }
    }
}

impl FontDecoder {
    fn decode_single_byte(&self, b: u8) -> Option<String> {
        if let Some(s) = self.differences.get(&b) {
            return Some(s.clone());
        }
        let ch = match self.base_encoding {
            BaseEncoding::WinAnsi | BaseEncoding::Standard => winansi_to_char(b),
            BaseEncoding::MacRoman => macroman_to_char(b),
            BaseEncoding::Identity => b as char,
        };
        if is_disallowed_control(ch) {
            None
        } else {
            Some(ch.to_string())
        }
    }

    pub fn decode(&self, bytes: &[u8]) -> String {
        if let Some(cmap) = &self.cmap {
            if !cmap.is_empty() {
                return cmap.decode_with_fallback(bytes, |b| {
                    if self.is_cid {
                        None
                    } else {
                        self.decode_single_byte(b)
                    }
                });
            }
        }

        if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
            return sanitize_extracted_text(&decode_pdf_string(bytes));
        }

        if self.is_cid && self.base_encoding == BaseEncoding::Identity && bytes.len() % 2 == 0 {
            return sanitize_extracted_text(&decode_utf16be_clean(bytes));
        }

        let mut out = String::with_capacity(bytes.len());
        for &b in bytes {
            if let Some(s) = self.decode_single_byte(b) {
                out.push_str(&s);
            }
        }
        sanitize_extracted_text(&out)
    }
}

pub type PageFontMap = BTreeMap<String, FontDecoder>;

/// Build a map of font resource name (e.g. "F1", "R7") -> FontDecoder for a page.
/// Build a map of font resource name -> FontDecoder from an explicit Resources dictionary.
pub fn build_resources_font_map(doc: &Document, res: &Dictionary) -> PageFontMap {
    let mut map = PageFontMap::new();
    let Some(font_dict) = res.get(b"Font").ok().and_then(|o| deref_dict(doc, o)) else {
        return map;
    };

    for (fname, fobj) in font_dict.iter() {
        let Some(fdict) = deref_dict(doc, fobj) else {
            continue;
        };
        let decoder = build_font_decoder(doc, fdict);
        map.insert(String::from_utf8_lossy(fname).to_string(), decoder);
    }

    map
}

/// Build a map of font resource name (e.g. "F1", "R7") -> FontDecoder for a page.
pub fn build_page_font_map(doc: &Document, page_id: ObjectId) -> PageFontMap {
    let Some(res) = page_resources(doc, page_id) else {
        return PageFontMap::new();
    };
    build_resources_font_map(doc, res)
}

fn build_font_decoder(doc: &Document, fdict: &Dictionary) -> FontDecoder {
    let mut decoder = FontDecoder::default();

    if let Ok(Object::Name(sub)) = fdict.get(b"Subtype") {
        if sub.as_slice() == b"Type0" {
            decoder.is_cid = true;
        }
    }

    if let Some(Object::Stream(st)) = fdict.get(b"ToUnicode").ok().and_then(|o| deref_obj(doc, o)) {
        let raw = st
            .decompressed_content()
            .unwrap_or_else(|_| st.content.clone());
        let cmap = ToUnicodeCMap::parse(&raw);
        if !cmap.is_empty() {
            decoder.cmap = Some(cmap);
        }
    }

    if let Some(enc_obj) = fdict.get(b"Encoding").ok().and_then(|o| deref_obj(doc, o)) {
        match enc_obj {
            Object::Name(n) => {
                decoder.base_encoding = parse_base_encoding(n);
            }
            Object::Dictionary(d) => {
                if let Ok(Object::Name(base)) = d.get(b"BaseEncoding") {
                    decoder.base_encoding = parse_base_encoding(base);
                }
                if let Some(Object::Array(diffs)) =
                    d.get(b"Differences").ok().and_then(|o| deref_obj(doc, o))
                {
                    let mut code: u32 = 0;
                    for item in diffs {
                        match item {
                            Object::Integer(n) if *n >= 0 => {
                                code = *n as u32;
                            }
                            Object::Name(glyph) => {
                                if code <= 255 {
                                    let gname = String::from_utf8_lossy(glyph);
                                    if let Some(mapped) = agl_name_to_str(&gname) {
                                        decoder.differences.insert(code as u8, mapped);
                                    }
                                }
                                code = code.saturating_add(1);
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    decoder
}

fn parse_base_encoding(name: &[u8]) -> BaseEncoding {
    match name {
        b"MacRomanEncoding" => BaseEncoding::MacRoman,
        b"StandardEncoding" => BaseEncoding::Standard,
        b"Identity-H" | b"Identity-V" => BaseEncoding::Identity,
        _ => BaseEncoding::WinAnsi,
    }
}

/// Extract text from a Tj / TJ / ' / " operator using the active font decoder.
pub fn extract_text_with_font(
    operator: &str,
    operands: &[Object],
    decoder: Option<&FontDecoder>,
) -> String {
    let decode_bytes = |bytes: &[u8]| -> String {
        match decoder {
            Some(dec) => dec.decode(bytes),
            None => sanitize_extracted_text(&decode_pdf_string(bytes)),
        }
    };

    match operator {
        "Tj" | "'" => {
            if let Some(Object::String(bytes, _)) = operands.first() {
                decode_bytes(bytes)
            } else {
                String::new()
            }
        }
        "\"" => {
            if let Some(Object::String(bytes, _)) = operands.get(2) {
                decode_bytes(bytes)
            } else {
                String::new()
            }
        }
        "TJ" => {
            let mut buf = String::new();
            if let Some(Object::Array(items)) = operands.first() {
                for item in items {
                    match item {
                        Object::String(bytes, _) => buf.push_str(&decode_bytes(bytes)),
                        Object::Integer(n) if *n < -120 => {
                            if !buf.is_empty() && !buf.ends_with(' ') {
                                buf.push(' ');
                            }
                        }
                        Object::Real(n) if *n < -120.0 => {
                            if !buf.is_empty() && !buf.ends_with(' ') {
                                buf.push(' ');
                            }
                        }
                        _ => {}
                    }
                }
            }
            buf
        }
        _ => String::new(),
    }
}

fn is_disallowed_control(c: char) -> bool {
    let u = c as u32;
    u == 0 || (u < 0x20 && !matches!(c, '\n' | '\r' | '\t')) || u == 0x7F
}

pub fn sanitize_extracted_text(s: &str) -> String {
    if !s.chars().any(is_disallowed_control) {
        return s.to_string();
    }
    s.chars().filter(|&c| !is_disallowed_control(c)).collect()
}

/// Map MacRoman byte to Unicode char.
pub fn macroman_to_char(b: u8) -> char {
    if b < 0x80 {
        return b as char;
    }
    const TABLE: [char; 128] = [
        '\u{00C4}', '\u{00C5}', '\u{00C7}', '\u{00C9}', '\u{00D1}', '\u{00D6}', '\u{00DC}', '\u{00E1}',
        '\u{00E0}', '\u{00E2}', '\u{00E4}', '\u{00E3}', '\u{00E5}', '\u{00E7}', '\u{00E9}', '\u{00E8}',
        '\u{00EA}', '\u{00EB}', '\u{00ED}', '\u{00EC}', '\u{00EE}', '\u{00EF}', '\u{00F1}', '\u{00F3}',
        '\u{00F2}', '\u{00F4}', '\u{00F6}', '\u{00F5}', '\u{00FA}', '\u{00F9}', '\u{00FB}', '\u{00FC}',
        '\u{2020}', '\u{00B0}', '\u{00A2}', '\u{00A3}', '\u{00A7}', '\u{2022}', '\u{00B6}', '\u{00DF}',
        '\u{00AE}', '\u{00A9}', '\u{2122}', '\u{00B4}', '\u{00A8}', '\u{2260}', '\u{00C6}', '\u{00D8}',
        '\u{221E}', '\u{00B1}', '\u{2264}', '\u{2265}', '\u{00A5}', '\u{00B5}', '\u{2202}', '\u{2211}',
        '\u{220F}', '\u{03C0}', '\u{222B}', '\u{00AA}', '\u{00BA}', '\u{03A9}', '\u{00E6}', '\u{00F8}',
        '\u{00BF}', '\u{00A1}', '\u{00AC}', '\u{221A}', '\u{0192}', '\u{2248}', '\u{2206}', '\u{00AB}',
        '\u{00BB}', '\u{2026}', '\u{00A0}', '\u{00C0}', '\u{00C3}', '\u{00D5}', '\u{0152}', '\u{0153}',
        '\u{2013}', '\u{2014}', '\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}', '\u{00F7}', '\u{25CA}',
        '\u{00FF}', '\u{0178}', '\u{2044}', '\u{20AC}', '\u{2039}', '\u{203A}', '\u{FB01}', '\u{FB02}',
        '\u{2021}', '\u{00B7}', '\u{201A}', '\u{201E}', '\u{2030}', '\u{00C2}', '\u{00CA}', '\u{00C1}',
        '\u{00CB}', '\u{00C8}', '\u{00CD}', '\u{00CE}', '\u{00CF}', '\u{00CC}', '\u{00D3}', '\u{00D4}',
        '\u{F8FF}', '\u{00D2}', '\u{00DA}', '\u{00DB}', '\u{00D9}', '\u{0131}', '\u{02C6}', '\u{02DC}',
        '\u{00AF}', '\u{02D8}', '\u{02D9}', '\u{02DA}', '\u{00B8}', '\u{02DD}', '\u{02DB}', '\u{02C7}',
    ];
    TABLE[(b - 0x80) as usize]
}

/// Map common Adobe Glyph List (AGL) glyph names (used in /Differences) to Unicode strings.
fn agl_name_to_str(name: &str) -> Option<String> {
    if name.len() == 1 {
        let ch = name.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(name.to_string());
        }
    }
    let s = match name {
        "space" | "nbspace" => " ",
        "exclam" => "!",
        "quotedbl" => "\"",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "ampersand" => "&",
        "quotesingle" => "'",
        "parenleft" => "(",
        "parenright" => ")",
        "asterisk" => "*",
        "plus" => "+",
        "comma" => ",",
        "hyphen" | "sfthyphen" => "-",
        "minus" => "\u{2212}",
        "period" => ".",
        "slash" | "fraction" => "/",
        "zero" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "colon" => ":",
        "semicolon" => ";",
        "less" => "<",
        "equal" => "=",
        "greater" => ">",
        "question" => "?",
        "at" => "@",
        "bracketleft" => "[",
        "backslash" => "\\",
        "bracketright" => "]",
        "asciicircum" => "^",
        "underscore" => "_",
        "grave" => "\x60",
        "braceleft" => "{",
        "bar" => "|",
        "braceright" => "}",
        "asciitilde" => "~",
        "quoteleft" => "\u{2018}",
        "quoteright" => "\u{2019}",
        "quotedblleft" => "\u{201C}",
        "quotedblright" => "\u{201D}",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "bullet" => "\u{2022}",
        "ellipsis" => "\u{2026}",
        "copyright" => "\u{00A9}",
        "registered" => "\u{00AE}",
        "trademark" => "\u{2122}",
        "Euro" => "\u{20AC}",
        "dagger" => "\u{2020}",
        "daggerdbl" => "\u{2021}",
        "section" => "\u{00A7}",
        "paragraph" => "\u{00B6}",
        "degree" => "\u{00B0}",
        "plusminus" => "\u{00B1}",
        "fi" => "fi",
        "fl" => "fl",
        "ff" => "ff",
        "ffi" => "ffi",
        "ffl" => "ffl",
        _ => {
            if let Some(hex_str) = name.strip_prefix("uni") {
                if hex_str.len() == 4 {
                    if let Ok(cp) = u32::from_str_radix(hex_str, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            if ch != '\0' {
                                return Some(ch.to_string());
                            }
                        }
                    }
                }
            }
            return None;
        }
    };
    Some(s.to_string())
}
