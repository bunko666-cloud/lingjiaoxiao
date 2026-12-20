//! Group E: Pure-Rust Excel (.xlsx) & CSV Inspection, Cleaning, Composition, Merging & Diffing.
//!
//! Uses \`calamine\` (reading), \`rust_xlsxwriter\` (writing + PNG image embedding),
//! and \`encoding_rs\` (Big5 / UTF-8 / UTF-16 / Windows-1252 auto-detection & repair),
//! with zero C/FFI dependencies and deterministic output across PostgreSQL and CLI.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use calamine::{Data, Reader, Xlsx};
use encoding_rs::{BIG5, UTF_16BE, UTF_16LE, WINDOWS_1252};
use rust_xlsxwriter::{
    Color, DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Image, Workbook,
    Worksheet,
};
use serde_json::{json, Map, Number, Value};

use crate::error::{validate_opts_keys, ParamError, Result};
use crate::pdf_util::sha256_hex;

/// Convert 0-based (row, col) to Excel A1 notation (e.g. (0, 0) -> "A1", (0, 26) -> "AA1").
pub fn to_a1(row: usize, col: usize) -> String {
    let mut c = col + 1;
    let mut letters = Vec::new();
    while c > 0 {
        let rem = (c - 1) % 26;
        letters.push((b'A' + rem as u8) as char);
        c = (c - 1) / 26;
    }
    letters.reverse();
    let col_str: String = letters.into_iter().collect();
    format!("{col_str}{}", row + 1)
}

fn open_xlsx(bytes: &[u8]) -> Result<Xlsx<Cursor<&[u8]>>> {
    if bytes.is_empty() {
        return Err(ParamError::new("xlsx input must not be empty"));
    }
    Xlsx::new(Cursor::new(bytes))
        .map_err(|e| ParamError::new(format!("invalid xlsx workbook: {e}")))
}

fn resolve_sheet_name(names: &[String], requested: Option<&str>) -> Result<String> {
    if names.is_empty() {
        return Err(ParamError::new("xlsx workbook contains no worksheets"));
    }
    match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if names.iter().any(|n| n == name) {
                Ok(name.to_string())
            } else {
                Err(ParamError::new(format!(
                    "worksheet '{name}' not found; available sheets: {}",
                    names.join(", ")
                )))
            }
        }
        None => Ok(names[0].clone()),
    }
}

fn data_to_json(cell: &Data, trim: bool) -> Value {
    match cell {
        Data::Empty => Value::Null,
        Data::String(s) => {
            let v = if trim { s.trim() } else { s.as_str() };
            Value::String(v.to_string())
        }
        Data::Int(i) => Value::Number(Number::from(*i)),
        Data::Float(f) => {
            if f.is_finite() {
                if f.fract() == 0.0 && *f >= (i64::MIN as f64) && *f <= (i64::MAX as f64) {
                    Value::Number(Number::from(*f as i64))
                } else {
                    Number::from_f64(*f)
                        .map(Value::Number)
                        .unwrap_or(Value::Null)
                }
            } else {
                Value::Null
            }
        }
        Data::Bool(b) => Value::Bool(*b),
        Data::DateTime(dt) => {
            if let Some(naive) = dt.as_datetime() {
                Value::String(naive.to_string())
            } else {
                Number::from_f64(dt.as_f64())
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => {
            let v = if trim { s.trim() } else { s.as_str() };
            Value::String(v.to_string())
        }
        Data::Error(e) => Value::String(format!("#{e:?}")),
    }
}

fn data_to_csv_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.is_finite() && f.fract() == 0.0 && *f >= (i64::MIN as f64) && *f <= (i64::MAX as f64) {
                (*f as i64).to_string()
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Data::DateTime(dt) => {
            if let Some(naive) = dt.as_datetime() {
                naive.to_string()
            } else {
                dt.as_f64().to_string()
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
    }
}

fn quote_csv_field(field: &str, delimiter: char) -> String {
    let needs_quote = field.contains(delimiter)
        || field.contains('"')
        || field.contains('\n')
        || field.contains('\r');
    if !needs_quote {
        return field.to_string();
    }
    let mut out = String::with_capacity(field.len() + 2);
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn dedup_headers(raw_headers: Vec<String>) -> Vec<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(raw_headers.len());
    for (idx, h) in raw_headers.into_iter().enumerate() {
        let base = if h.trim().is_empty() {
            format!("col_{}", idx + 1)
        } else {
            h.trim().to_string()
        };
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            out.push(base);
        } else {
            out.push(format!("{base}_{count}"));
        }
    }
    out
}

fn parse_hex_color(hex: &str, default_rgb: u32) -> Result<u32> {
    let s = hex.trim().trim_start_matches('#');
    if s.is_empty() {
        return Ok(default_rgb);
    }
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ParamError::new(format!(
            "invalid hex color '{hex}' (expected #RRGGBB)"
        )));
    }
    u32::from_str_radix(s, 16)
        .map_err(|_| ParamError::new(format!("invalid hex color '{hex}'")))
}

fn cjk_display_width(s: &str) -> f64 {
    let mut w = 0.0;
    for ch in s.chars() {
        let cp = ch as u32;
        if (0x1100..=0x115F).contains(&cp)
            || (0x2E80..=0xA4CF).contains(&cp)
            || (0xAC00..=0xD7A3).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
            || (0xFE10..=0xFE19).contains(&cp)
            || (0xFE30..=0xFE6F).contains(&cp)
            || (0xFF00..=0xFF60).contains(&cp)
            || (0xFFE0..=0xFFE6).contains(&cp)
            || (0x20000..=0x2FFFD).contains(&cp)
        {
            w += 2.0;
        } else {
            w += 1.0;
        }
    }
    w
}

fn sanitize_sheet_name(raw: &str, used: &mut BTreeSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    let base = if trimmed.is_empty() { "Sheet" } else { trimmed };
    let truncate_to = |s: &str, max_chars: usize| -> String {
        s.chars().take(max_chars).collect()
    };

    let candidate = truncate_to(base, 31);
    if used.insert(candidate.clone()) {
        return candidate;
    }
    for n in 2..=9999 {
        let suffix = format!("_{n}");
        let prefix = truncate_to(base, 31usize.saturating_sub(suffix.len()));
        let next = format!("{prefix}{suffix}");
        if used.insert(next.clone()) {
            return next;
        }
    }
    let fallback = format!("Sheet_{}", used.len() + 1);
    used.insert(fallback.clone());
    fallback
}

fn new_deterministic_workbook(title: Option<&str>, author: Option<&str>) -> Result<Workbook> {
    let mut wb = Workbook::new();
    let fixed_dt = ExcelDateTime::from_ymd(2026, 1, 1)
        .map_err(|e| ParamError::new(format!("excel datetime init failed: {e}")))?;
    let mut props = DocProperties::new().set_creation_datetime(&fixed_dt);
    if let Some(t) = title {
        props = props.set_title(t);
    }
    if let Some(a) = author {
        props = props.set_author(a);
    }
    wb.set_properties(&props);
    Ok(wb)
}

fn write_json_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    val: &Value,
    fmt: &Format,
) -> Result<String> {
    let display = match val {
        Value::Null => {
            ws.write_blank(row, col, fmt)
                .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
            String::new()
        }
        Value::Bool(b) => {
            ws.write_boolean_with_format(row, col, *b, fmt)
                .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
            if *b { "true" } else { "false" }.to_string()
        }
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                ws.write_number_with_format(row, col, f, fmt)
                    .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
                n.to_string()
            } else {
                let s = n.to_string();
                ws.write_string_with_format(row, col, &s, fmt)
                    .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
                s
            }
        }
        Value::String(s) => {
            ws.write_string_with_format(row, col, s, fmt)
                .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
            s.clone()
        }
        other => {
            let s = other.to_string();
            ws.write_string_with_format(row, col, &s, fmt)
                .map_err(|e| ParamError::new(format!("xlsx write error: {e}")))?;
            s
        }
    };
    Ok(display)
}

// =========================================================================
// 17. lingjiaoxiao_xlsx_inspect(xlsx bytea) -> jsonb
// =========================================================================

pub fn xlsx_inspect(xlsx: &[u8]) -> Result<Value> {
    let mut wb = open_xlsx(xlsx)?;
    let sheet_names = wb.sheet_names();
    let mut sheets_info = Vec::with_capacity(sheet_names.len());
    let mut total_cells: usize = 0;

    for name in &sheet_names {
        let range = wb
            .worksheet_range(name)
            .map_err(|e| ParamError::new(format!("failed to read sheet '{name}': {e}")))?;
        let (rows, cols) = range.get_size();
        let non_empty: usize = range
            .rows()
            .flat_map(|r| r.iter())
            .filter(|c| !matches!(c, Data::Empty))
            .count();
        total_cells += non_empty;
        sheets_info.push(json!({
            "name": name,
            "rows": rows,
            "cols": cols,
            "non_empty_cells": non_empty,
        }));
    }

    Ok(json!({
        "sheet_count": sheet_names.len(),
        "sheet_names": sheet_names,
        "sheets": sheets_info,
        "total_cells": total_cells,
        "byte_len": xlsx.len(),
        "sha256": sha256_hex(xlsx),
    }))
}

// =========================================================================
// 18. lingjiaoxiao_xlsx_read_sheet(xlsx bytea, sheet_name text, opts jsonb) -> jsonb
// =========================================================================

pub fn xlsx_read_sheet(
    xlsx: &[u8],
    sheet_name: Option<&str>,
    opts_json: &Value,
) -> Result<Value> {
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &["has_header", "max_rows", "trim"],
                &[("header", "has_header"), ("limit", "max_rows")],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let has_header = obj
        .and_then(|m| m.get("has_header"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let trim = obj
        .and_then(|m| m.get("trim"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let max_rows = match obj.and_then(|m| m.get("max_rows")) {
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| ParamError::new("max_rows must be a non-negative integer"))?;
            Some(n as usize)
        }
        None => None,
    };

    let mut wb = open_xlsx(xlsx)?;
    let names = wb.sheet_names();
    let target = resolve_sheet_name(&names, sheet_name)?;
    let range = wb
        .worksheet_range(&target)
        .map_err(|e| ParamError::new(format!("failed to read sheet '{target}': {e}")))?;

    let mut all_rows = range.rows();
    let mut headers: Vec<String> = Vec::new();
    let mut out_rows: Vec<Value> = Vec::new();

    if has_header {
        if let Some(first) = all_rows.next() {
            let raw_h: Vec<String> = first
                .iter()
                .map(|c| {
                    let s = data_to_csv_cell(c);
                    if trim { s.trim().to_string() } else { s }
                })
                .collect();
            headers = dedup_headers(raw_h);
        }
        for row in all_rows {
            if let Some(limit) = max_rows {
                if out_rows.len() >= limit {
                    break;
                }
            }
            let mut map = Map::new();
            for (ci, h) in headers.iter().enumerate() {
                let val = row
                    .get(ci)
                    .map(|c| data_to_json(c, trim))
                    .unwrap_or(Value::Null);
                map.insert(h.clone(), val);
            }
            out_rows.push(Value::Object(map));
        }
    } else {
        for row in all_rows {
            if let Some(limit) = max_rows {
                if out_rows.len() >= limit {
                    break;
                }
            }
            let arr: Vec<Value> = row.iter().map(|c| data_to_json(c, trim)).collect();
            out_rows.push(Value::Array(arr));
        }
    }

    Ok(json!({
        "sheet": target,
        "headers": headers,
        "rows": out_rows,
        "row_count": out_rows.len(),
    }))
}

// =========================================================================
// 19. lingjiaoxiao_xlsx_to_csv(xlsx bytea, sheet_name text, opts jsonb) -> text
// =========================================================================

pub fn xlsx_to_csv(
    xlsx: &[u8],
    sheet_name: Option<&str>,
    opts_json: &Value,
) -> Result<String> {
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &["delimiter", "include_bom"],
                &[("bom", "include_bom"), ("sep", "delimiter")],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let delimiter_str = obj
        .and_then(|m| m.get("delimiter"))
        .and_then(Value::as_str)
        .unwrap_or(",");
    let mut chars = delimiter_str.chars();
    let delimiter = match (chars.next(), chars.next()) {
        (Some(c), None) => c,
        _ => {
            return Err(ParamError::new(
                "delimiter must be a single character (e.g. ',' or '\\t')",
            ))
        }
    };
    let include_bom = obj
        .and_then(|m| m.get("include_bom"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut wb = open_xlsx(xlsx)?;
    let names = wb.sheet_names();
    let target = resolve_sheet_name(&names, sheet_name)?;
    let range = wb
        .worksheet_range(&target)
        .map_err(|e| ParamError::new(format!("failed to read sheet '{target}': {e}")))?;

    let mut out = String::new();
    if include_bom {
        out.push('\u{FEFF}');
    }
    for row in range.rows() {
        for (idx, cell) in row.iter().enumerate() {
            if idx > 0 {
                out.push(delimiter);
            }
            let s = data_to_csv_cell(cell);
            out.push_str(&quote_csv_field(&s, delimiter));
        }
        out.push('\n');
    }

    Ok(out)
}

// =========================================================================
// 20. lingjiaoxiao_csv_clean(raw bytea, opts jsonb) -> jsonb
// =========================================================================

fn decode_csv_bytes(raw: &[u8], forced_encoding: Option<&str>) -> Result<(String, &'static str, bool)> {
    if let Some(enc) = forced_encoding.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = enc.to_lowercase();
        let (cow, label, had_bom) = match lower.as_str() {
            "utf-8" | "utf8" => {
                let (slice, had_bom) = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
                    (&raw[3..], true)
                } else {
                    (raw, false)
                };
                (String::from_utf8_lossy(slice), "utf-8", had_bom)
            }
            "big5" | "cp950" => {
                let (cow, _, _) = BIG5.decode(raw);
                (cow, "big5", false)
            }
            "utf-16le" | "utf16le" => {
                let (slice, had_bom) = if raw.starts_with(&[0xFF, 0xFE]) {
                    (&raw[2..], true)
                } else {
                    (raw, false)
                };
                let (cow, _) = UTF_16LE.decode_without_bom_handling(slice);
                (cow, "utf-16le", had_bom)
            }
            "utf-16be" | "utf16be" => {
                let (slice, had_bom) = if raw.starts_with(&[0xFE, 0xFF]) {
                    (&raw[2..], true)
                } else {
                    (raw, false)
                };
                let (cow, _) = UTF_16BE.decode_without_bom_handling(slice);
                (cow, "utf-16be", had_bom)
            }
            "latin1" | "latin-1" | "iso-8859-1" | "windows-1252" | "cp1252" => {
                let (cow, _) = WINDOWS_1252.decode_without_bom_handling(raw);
                (cow, "windows-1252", false)
            }
            _ => {
                return Err(ParamError::new(format!(
                    "unsupported encoding '{enc}' (supported: utf-8, big5, utf-16le, utf-16be, windows-1252)"
                )))
            }
        };
        return Ok((cow.into_owned(), label, had_bom));
    }

    // Auto-detect BOM first
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let slice = &raw[3..];
        if let Ok(s) = std::str::from_utf8(slice) {
            return Ok((s.to_string(), "utf-8", true));
        }
        return Ok((String::from_utf8_lossy(slice).into_owned(), "utf-8", true));
    }
    if raw.starts_with(&[0xFF, 0xFE]) {
        let (cow, _) = UTF_16LE.decode_without_bom_handling(&raw[2..]);
        return Ok((cow.into_owned(), "utf-16le", true));
    }
    if raw.starts_with(&[0xFE, 0xFF]) {
        let (cow, _) = UTF_16BE.decode_without_bom_handling(&raw[2..]);
        return Ok((cow.into_owned(), "utf-16be", true));
    }

    // Valid UTF-8 without BOM
    if let Ok(s) = std::str::from_utf8(raw) {
        return Ok((s.to_string(), "utf-8", false));
    }

    // Try Big5 strict (no replacement characters)
    if let Some(cow) = BIG5.decode_without_bom_handling_and_without_replacement(raw) {
        return Ok((cow.into_owned(), "big5", false));
    }

    // Heuristic: if high bytes look predominantly like Big5 lead+trail pairs, prefer Big5; otherwise Windows-1252
    let (big5_cow, big5_had_errors) = BIG5.decode_without_bom_handling(raw);
    let cjk_count = big5_cow
        .chars()
        .filter(|&c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        .count();
    if !big5_had_errors || cjk_count >= 2 {
        return Ok((big5_cow.into_owned(), "big5", false));
    }

    let (w1252_cow, _) = WINDOWS_1252.decode_without_bom_handling(raw);
    Ok((w1252_cow.into_owned(), "windows-1252", false))
}

fn strip_invisible_chars(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\0'
            )
        })
        .collect()
}

fn parse_rfc4180_csv(input: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur_field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur_field.push(ch);
            }
        } else if ch == '"' && cur_field.is_empty() {
            in_quotes = true;
        } else if ch == delimiter {
            cur_row.push(std::mem::take(&mut cur_field));
        } else if ch == '\n' {
            cur_row.push(std::mem::take(&mut cur_field));
            rows.push(std::mem::take(&mut cur_row));
        } else {
            cur_field.push(ch);
        }
    }

    if !cur_field.is_empty() || !cur_row.is_empty() {
        cur_row.push(cur_field);
        rows.push(cur_row);
    }

    // Drop trailing completely empty rows
    while rows
        .last()
        .is_some_and(|r| r.iter().all(|c| c.trim().is_empty()))
    {
        rows.pop();
    }

    rows
}

pub fn csv_clean(raw: &[u8], opts_json: &Value) -> Result<Value> {
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &["encoding", "delimiter", "has_header", "trim", "max_rows"],
                &[
                    ("sep", "delimiter"),
                    ("header", "has_header"),
                    ("limit", "max_rows"),
                ],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let forced_encoding = obj.and_then(|m| m.get("encoding")).and_then(Value::as_str);
    let delimiter_str = obj
        .and_then(|m| m.get("delimiter"))
        .and_then(Value::as_str)
        .unwrap_or(",");
    let mut dchars = delimiter_str.chars();
    let delimiter = match (dchars.next(), dchars.next()) {
        (Some(c), None) => c,
        _ => {
            return Err(ParamError::new(
                "delimiter must be a single character (e.g. ',' or '\\t')",
            ))
        }
    };
    let has_header = obj
        .and_then(|m| m.get("has_header"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let trim = obj
        .and_then(|m| m.get("trim"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let max_rows = match obj.and_then(|m| m.get("max_rows")) {
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| ParamError::new("max_rows must be a non-negative integer"))?;
            Some(n as usize)
        }
        None => None,
    };

    let (decoded, detected_encoding, had_bom) = decode_csv_bytes(raw, forced_encoding)?;
    let normalized = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned_text = strip_invisible_chars(&normalized);

    let mut parsed = parse_rfc4180_csv(&cleaned_text, delimiter);
    if trim {
        for row in &mut parsed {
            for cell in row.iter_mut() {
                let t = cell.trim().to_string();
                *cell = t;
            }
        }
    }

    let col_count = parsed.iter().map(Vec::len).max().unwrap_or(0);

    // Emit normalized RFC 4180 UTF-8 CSV
    let mut clean_csv = String::new();
    for row in &parsed {
        for (idx, cell) in row.iter().enumerate() {
            if idx > 0 {
                clean_csv.push(delimiter);
            }
            clean_csv.push_str(&quote_csv_field(cell, delimiter));
        }
        clean_csv.push('\n');
    }

    let mut headers: Vec<String> = Vec::new();
    let mut out_rows: Vec<Value> = Vec::new();

    if has_header && !parsed.is_empty() {
        headers = dedup_headers(parsed[0].clone());
        for row in parsed.iter().skip(1) {
            if let Some(limit) = max_rows {
                if out_rows.len() >= limit {
                    break;
                }
            }
            let mut map = Map::new();
            for (ci, h) in headers.iter().enumerate() {
                let val = row
                    .get(ci)
                    .map(|s| Value::String(s.clone()))
                    .unwrap_or(Value::Null);
                map.insert(h.clone(), val);
            }
            out_rows.push(Value::Object(map));
        }
    } else {
        for row in &parsed {
            if let Some(limit) = max_rows {
                if out_rows.len() >= limit {
                    break;
                }
            }
            out_rows.push(Value::Array(
                row.iter().map(|s| Value::String(s.clone())).collect(),
            ));
        }
    }

    Ok(json!({
        "detected_encoding": detected_encoding,
        "had_bom": had_bom,
        "row_count": out_rows.len(),
        "col_count": col_count,
        "headers": headers,
        "rows": out_rows,
        "clean_csv": clean_csv,
    }))
}

// =========================================================================
// 21. lingjiaoxiao_xlsx_from_json(rows jsonb, opts jsonb) -> bytea
// =========================================================================

pub fn xlsx_from_json(rows_json: &Value, opts_json: &Value) -> Result<Vec<u8>> {
    let rows_arr = rows_json
        .as_array()
        .ok_or_else(|| ParamError::new("rows must be a JSON array"))?;

    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &[
                    "sheet_name",
                    "title",
                    "header_color",
                    "freeze_header",
                    "auto_filter",
                    "columns",
                ],
                &[
                    ("sheet", "sheet_name"),
                    ("color", "header_color"),
                    ("accent_color", "header_color"),
                    ("freeze", "freeze_header"),
                ],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let sheet_name_raw = obj
        .and_then(|m| m.get("sheet_name"))
        .and_then(Value::as_str)
        .unwrap_or("Data");
    let title = obj.and_then(|m| m.get("title")).and_then(Value::as_str);
    let header_color_hex = obj
        .and_then(|m| m.get("header_color"))
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");
    let header_rgb = parse_hex_color(header_color_hex, 0x0F766E)?;
    let freeze_header = obj
        .and_then(|m| m.get("freeze_header"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auto_filter = obj
        .and_then(|m| m.get("auto_filter"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    // Determine columns
    let mut columns: Vec<String> = Vec::new();
    if let Some(cols_val) = obj.and_then(|m| m.get("columns")) {
        let arr = cols_val
            .as_array()
            .ok_or_else(|| ParamError::new("columns must be a JSON array of strings"))?;
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| ParamError::new("columns elements must be strings"))?;
            columns.push(s.to_string());
        }
    } else if let Some(first) = rows_arr.first() {
        match first {
            Value::Object(_) => {
                let mut seen = BTreeSet::new();
                for row in rows_arr {
                    if let Some(m) = row.as_object() {
                        for k in m.keys() {
                            if seen.insert(k.clone()) {
                                columns.push(k.clone());
                            }
                        }
                    }
                }
            }
            Value::Array(arr) => {
                for i in 0..arr.len() {
                    columns.push(format!("col_{}", i + 1));
                }
            }
            _ => {
                return Err(ParamError::new(
                    "rows elements must be JSON objects or JSON arrays",
                ))
            }
        }
    }

    let mut wb = new_deterministic_workbook(title, Some("lingjiaoxiao"))?;
    let ws = wb.add_worksheet();
    let mut used = BTreeSet::new();
    let clean_name = sanitize_sheet_name(sheet_name_raw, &mut used);
    ws.set_name(&clean_name)
        .map_err(|e| ParamError::new(format!("invalid sheet name: {e}")))?;

    let title_fmt = Format::new()
        .set_bold()
        .set_font_size(14.0)
        .set_font_color(Color::RGB(header_rgb))
        .set_background_color(Color::RGB(0xF0FDFA))
        .set_align(FormatAlign::VerticalCenter);
    let header_fmt = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(header_rgb))
        .set_border_bottom(FormatBorder::Thin)
        .set_align(FormatAlign::VerticalCenter);
    let row_even_fmt = Format::new().set_border_bottom(FormatBorder::Hair);
    let row_odd_fmt = Format::new()
        .set_background_color(Color::RGB(0xF8FAFC))
        .set_border_bottom(FormatBorder::Hair);

    let mut cur_row: u32 = 0;
    if let Some(t) = title {
        let span = columns.len().max(1) as u16;
        if span > 1 {
            ws.merge_range(0, 0, 0, span - 1, t, &title_fmt)
                .map_err(|e| ParamError::new(format!("xlsx title merge failed: {e}")))?;
        } else {
            ws.write_string_with_format(0, 0, t, &title_fmt)
                .map_err(|e| ParamError::new(format!("xlsx title write failed: {e}")))?;
        }
        ws.set_row_height(0, 26.0)
            .map_err(|e| ParamError::new(format!("xlsx row height failed: {e}")))?;
        cur_row = 1;
    }

    let header_row = cur_row;
    let mut col_widths: Vec<f64> = columns
        .iter()
        .map(|h| cjk_display_width(h) + 4.0)
        .collect();

    for (ci, col_name) in columns.iter().enumerate() {
        ws.write_string_with_format(header_row, ci as u16, col_name, &header_fmt)
            .map_err(|e| ParamError::new(format!("xlsx header write failed: {e}")))?;
    }
    if !columns.is_empty() {
        ws.set_row_height(header_row, 22.0)
            .map_err(|e| ParamError::new(format!("xlsx header row height failed: {e}")))?;
    }
    cur_row += 1;

    for (ri, row_val) in rows_arr.iter().enumerate() {
        let fmt = if ri % 2 == 0 {
            &row_even_fmt
        } else {
            &row_odd_fmt
        };
        match row_val {
            Value::Object(m) => {
                for (ci, col_name) in columns.iter().enumerate() {
                    let v = m.get(col_name).unwrap_or(&Value::Null);
                    let disp = write_json_cell(ws, cur_row, ci as u16, v, fmt)?;
                    let w = cjk_display_width(&disp) + 3.0;
                    if w > col_widths[ci] {
                        col_widths[ci] = w;
                    }
                }
            }
            Value::Array(arr) => {
                for (ci, v) in arr.iter().enumerate() {
                    if ci >= col_widths.len() {
                        col_widths.push(10.0);
                    }
                    let disp = write_json_cell(ws, cur_row, ci as u16, v, fmt)?;
                    let w = cjk_display_width(&disp) + 3.0;
                    if w > col_widths[ci] {
                        col_widths[ci] = w;
                    }
                }
            }
            _ => {
                return Err(ParamError::new(format!(
                    "rows[{ri}] must be a JSON object or JSON array"
                )))
            }
        }
        cur_row += 1;
    }

    for (ci, w) in col_widths.iter().enumerate() {
        let clamped = w.clamp(8.0, 60.0);
        ws.set_column_width(ci as u16, clamped)
            .map_err(|e| ParamError::new(format!("xlsx column width failed: {e}")))?;
    }

    if freeze_header && !columns.is_empty() {
        ws.set_freeze_panes(header_row + 1, 0)
            .map_err(|e| ParamError::new(format!("xlsx freeze panes failed: {e}")))?;
    }

    if auto_filter && !columns.is_empty() && !rows_arr.is_empty() {
        ws.autofilter(header_row, 0, cur_row - 1, (columns.len() - 1) as u16)
            .map_err(|e| ParamError::new(format!("xlsx autofilter failed: {e}")))?;
    }

    wb.save_to_buffer()
        .map_err(|e| ParamError::new(format!("xlsx serialization failed: {e}")))
}

// =========================================================================
// 22. lingjiaoxiao_xlsx_compose(spec jsonb, images bytea[]) -> bytea
// =========================================================================

pub fn xlsx_compose(spec_json: &Value, images: &[Option<Vec<u8>>]) -> Result<Vec<u8>> {
    let spec = spec_json
        .as_object()
        .ok_or_else(|| ParamError::new("spec must be a JSON object"))?;

    validate_opts_keys(
        spec,
        &["title", "author", "accent_color", "sheets"],
        &[("color", "accent_color")],
    )?;

    let wb_title = spec.get("title").and_then(Value::as_str);
    let wb_author = spec
        .get("author")
        .and_then(Value::as_str)
        .or(Some("lingjiaoxiao"));
    let accent_hex = spec
        .get("accent_color")
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");
    let accent_rgb = parse_hex_color(accent_hex, 0x0F766E)?;

    let sheets = spec
        .get("sheets")
        .and_then(Value::as_array)
        .ok_or_else(|| ParamError::new("spec.sheets must be a non-empty JSON array"))?;
    if sheets.is_empty() {
        return Err(ParamError::new("spec.sheets must not be empty"));
    }

    let mut wb = new_deterministic_workbook(wb_title, wb_author)?;
    let mut used_names = BTreeSet::new();

    let title_fmt = Format::new()
        .set_bold()
        .set_font_size(15.0)
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(accent_rgb))
        .set_align(FormatAlign::VerticalCenter);
    let subtitle_fmt = Format::new()
        .set_italic()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(0x475569))
        .set_background_color(Color::RGB(0xF1F5F9));
    let kpi_label_fmt = Format::new()
        .set_bold()
        .set_font_size(9.0)
        .set_font_color(Color::RGB(0x64748B))
        .set_background_color(Color::RGB(0xF8FAFC))
        .set_border_top(FormatBorder::Thin)
        .set_border_left(FormatBorder::Thin)
        .set_border_right(FormatBorder::Thin);
    let kpi_value_fmt = Format::new()
        .set_bold()
        .set_font_size(13.0)
        .set_font_color(Color::RGB(accent_rgb))
        .set_background_color(Color::RGB(0xF8FAFC))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_left(FormatBorder::Thin)
        .set_border_right(FormatBorder::Thin);
    let header_fmt = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(accent_rgb))
        .set_border_bottom(FormatBorder::Thin)
        .set_align(FormatAlign::VerticalCenter);
    let row_even_fmt = Format::new().set_border_bottom(FormatBorder::Hair);
    let row_odd_fmt = Format::new()
        .set_background_color(Color::RGB(0xF8FAFC))
        .set_border_bottom(FormatBorder::Hair);

    for (si, sheet_val) in sheets.iter().enumerate() {
        let s_obj = sheet_val
            .as_object()
            .ok_or_else(|| ParamError::new(format!("spec.sheets[{si}] must be a JSON object")))?;
        validate_opts_keys(
            s_obj,
            &[
                "name",
                "title",
                "subtitle",
                "kpis",
                "headers",
                "rows",
                "freeze_header",
                "auto_filter",
                "images",
            ],
            &[("sheet_name", "name")],
        )?;

        let raw_name = s_obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Sheet");
        let clean_name = sanitize_sheet_name(raw_name, &mut used_names);

        let ws = wb.add_worksheet();
        ws.set_name(&clean_name)
            .map_err(|e| ParamError::new(format!("invalid sheet name '{clean_name}': {e}")))?;

        let rows_arr = s_obj
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // Headers: explicit or inferred from first object row
        let mut headers: Vec<String> = Vec::new();
        if let Some(h_arr) = s_obj.get("headers").and_then(Value::as_array) {
            for h in h_arr {
                headers.push(h.as_str().unwrap_or("").to_string());
            }
        } else if let Some(Value::Object(_)) = rows_arr.first() {
            let mut seen = BTreeSet::new();
            for row in &rows_arr {
                if let Some(m) = row.as_object() {
                    for k in m.keys() {
                        if seen.insert(k.clone()) {
                            headers.push(k.clone());
                        }
                    }
                }
            }
        }

        let kpis_arr = s_obj
            .get("kpis")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let banner_cols = headers.len().max(kpis_arr.len()).max(4) as u16;
        let mut cur_row: u32 = 0;

        if let Some(stitle) = s_obj.get("title").and_then(Value::as_str) {
            ws.merge_range(cur_row, 0, cur_row, banner_cols - 1, stitle, &title_fmt)
                .map_err(|e| ParamError::new(format!("xlsx title merge failed: {e}")))?;
            ws.set_row_height(cur_row, 28.0)
                .map_err(|e| ParamError::new(format!("xlsx row height failed: {e}")))?;
            cur_row += 1;
        }
        if let Some(sub) = s_obj.get("subtitle").and_then(Value::as_str) {
            ws.merge_range(cur_row, 0, cur_row, banner_cols - 1, sub, &subtitle_fmt)
                .map_err(|e| ParamError::new(format!("xlsx subtitle merge failed: {e}")))?;
            cur_row += 1;
        }

        let mut col_widths: Vec<f64> = vec![12.0; banner_cols as usize];

        // KPI cards
        if !kpis_arr.is_empty() {
            cur_row += 1; // spacer
            for (ki, kpi) in kpis_arr.iter().enumerate() {
                if let Some(ko) = kpi.as_object() {
                    let label = ko.get("label").and_then(Value::as_str).unwrap_or("");
                    let value = ko
                        .get("value")
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    let delta = ko.get("delta").and_then(Value::as_str);
                    let display_val = match delta {
                        Some(d) if !d.is_empty() => format!("{value} ({d})"),
                        _ => value,
                    };
                    let col = ki as u16;
                    ws.write_string_with_format(cur_row, col, label, &kpi_label_fmt)
                        .map_err(|e| ParamError::new(format!("xlsx kpi write failed: {e}")))?;
                    ws.write_string_with_format(cur_row + 1, col, &display_val, &kpi_value_fmt)
                        .map_err(|e| ParamError::new(format!("xlsx kpi write failed: {e}")))?;
                    if ki >= col_widths.len() {
                        col_widths.push(12.0);
                    }
                    let w = cjk_display_width(label).max(cjk_display_width(&display_val)) + 4.0;
                    if w > col_widths[ki] {
                        col_widths[ki] = w;
                    }
                }
            }
            ws.set_row_height(cur_row + 1, 22.0)
                .map_err(|e| ParamError::new(format!("xlsx row height failed: {e}")))?;
            cur_row += 3; // KPI 2 rows + spacer
        }

        // Data table
        let mut table_header_row: Option<u32> = None;
        if !headers.is_empty() {
            if col_widths.len() < headers.len() {
                col_widths.resize(headers.len(), 12.0);
            }
            table_header_row = Some(cur_row);
            for (ci, h) in headers.iter().enumerate() {
                ws.write_string_with_format(cur_row, ci as u16, h, &header_fmt)
                    .map_err(|e| ParamError::new(format!("xlsx header write failed: {e}")))?;
                let w = cjk_display_width(h) + 4.0;
                if w > col_widths[ci] {
                    col_widths[ci] = w;
                }
            }
            ws.set_row_height(cur_row, 22.0)
                .map_err(|e| ParamError::new(format!("xlsx row height failed: {e}")))?;
            cur_row += 1;
        }

        let table_start = cur_row;
        for (ri, rval) in rows_arr.iter().enumerate() {
            let fmt = if ri % 2 == 0 {
                &row_even_fmt
            } else {
                &row_odd_fmt
            };
            match rval {
                Value::Array(arr) => {
                    for (ci, v) in arr.iter().enumerate() {
                        if ci >= col_widths.len() {
                            col_widths.push(12.0);
                        }
                        let disp = write_json_cell(ws, cur_row, ci as u16, v, fmt)?;
                        let w = cjk_display_width(&disp) + 3.0;
                        if w > col_widths[ci] {
                            col_widths[ci] = w;
                        }
                    }
                }
                Value::Object(m) => {
                    for (ci, h) in headers.iter().enumerate() {
                        let v = m.get(h).unwrap_or(&Value::Null);
                        let disp = write_json_cell(ws, cur_row, ci as u16, v, fmt)?;
                        let w = cjk_display_width(&disp) + 3.0;
                        if w > col_widths[ci] {
                            col_widths[ci] = w;
                        }
                    }
                }
                _ => {
                    return Err(ParamError::new(format!(
                        "spec.sheets[{si}].rows[{ri}] must be a JSON array or object"
                    )))
                }
            }
            cur_row += 1;
        }

        for (ci, w) in col_widths.iter().enumerate() {
            ws.set_column_width(ci as u16, w.clamp(8.0, 60.0))
                .map_err(|e| ParamError::new(format!("xlsx column width failed: {e}")))?;
        }

        let freeze_header = s_obj
            .get("freeze_header")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let auto_filter = s_obj
            .get("auto_filter")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if let Some(hrow) = table_header_row {
            if freeze_header {
                ws.set_freeze_panes(hrow + 1, 0)
                    .map_err(|e| ParamError::new(format!("xlsx freeze panes failed: {e}")))?;
            }
            if auto_filter && cur_row > table_start {
                ws.autofilter(hrow, 0, cur_row - 1, (headers.len() - 1) as u16)
                    .map_err(|e| ParamError::new(format!("xlsx autofilter failed: {e}")))?;
            }
        }

        // Embed PNG images (e.g. baseniao v0.2.0 charts / QR codes)
        if let Some(img_specs) = s_obj.get("images").and_then(Value::as_array) {
            let mut next_img_row = cur_row + 1;
            for (ii, ispec) in img_specs.iter().enumerate() {
                let io = ispec.as_object().ok_or_else(|| {
                    ParamError::new(format!("spec.sheets[{si}].images[{ii}] must be a JSON object"))
                })?;
                let img_idx = io
                    .get("image_index")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        ParamError::new(format!(
                            "spec.sheets[{si}].images[{ii}].image_index is required"
                        ))
                    })? as usize;
                let png_bytes = images
                    .get(img_idx)
                    .and_then(|o| o.as_ref())
                    .ok_or_else(|| {
                        ParamError::new(format!(
                            "image_index {img_idx} out of range or NULL (images length: {})",
                            images.len()
                        ))
                    })?;
                let mut img = Image::new_from_buffer(png_bytes).map_err(|e| {
                    ParamError::new(format!("invalid image at index {img_idx}: {e}"))
                })?;
                if let Some(scale) = io.get("scale").and_then(Value::as_f64) {
                    let s = scale.clamp(0.05, 4.0);
                    img = img.set_scale_width(s).set_scale_height(s);
                }
                if let Some(alt) = io.get("alt_text").and_then(Value::as_str) {
                    img = img.set_alt_text(alt);
                }
                let row = io
                    .get("row")
                    .and_then(Value::as_u64)
                    .map(|r| r as u32)
                    .unwrap_or(next_img_row);
                let col = io.get("col").and_then(Value::as_u64).unwrap_or(0) as u16;
                ws.insert_image(row, col, &img)
                    .map_err(|e| ParamError::new(format!("xlsx insert_image failed: {e}")))?;
                next_img_row = row + 18;
            }
        }
    }

    wb.save_to_buffer()
        .map_err(|e| ParamError::new(format!("xlsx compose serialization failed: {e}")))
}

// =========================================================================
// 23. lingjiaoxiao_xlsx_merge(workbooks bytea[], opts jsonb) -> bytea
// =========================================================================

pub fn xlsx_merge(workbooks: &[Option<Vec<u8>>], opts_json: &Value) -> Result<Vec<u8>> {
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &["prefix_sheets", "header_color", "freeze_header"],
                &[("prefix", "prefix_sheets"), ("color", "header_color")],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let prefix_sheets = obj
        .and_then(|m| m.get("prefix_sheets"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let header_color_hex = obj
        .and_then(|m| m.get("header_color"))
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");
    let header_rgb = parse_hex_color(header_color_hex, 0x0F766E)?;
    let freeze_header = obj
        .and_then(|m| m.get("freeze_header"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let non_null: Vec<&[u8]> = workbooks
        .iter()
        .filter_map(|o| o.as_deref())
        .collect();
    if non_null.is_empty() {
        return Err(ParamError::new(
            "workbooks array must contain at least one non-NULL xlsx",
        ));
    }

    let mut out_wb = new_deterministic_workbook(Some("Merged Workbook"), Some("lingjiaoxiao"))?;
    let mut used_names = BTreeSet::new();
    let header_fmt = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(header_rgb));
    let body_fmt = Format::new();

    for (wi, wb_bytes) in non_null.iter().enumerate() {
        let mut src = open_xlsx(wb_bytes)?;
        let names = src.sheet_names();
        for orig_name in &names {
            let range = src
                .worksheet_range(orig_name)
                .map_err(|e| ParamError::new(format!("failed to read sheet '{orig_name}': {e}")))?;
            let raw_target = if prefix_sheets {
                format!("wb{}_{orig_name}", wi + 1)
            } else {
                orig_name.clone()
            };
            let target_name = sanitize_sheet_name(&raw_target, &mut used_names);
            let ws = out_wb.add_worksheet();
            ws.set_name(&target_name)
                .map_err(|e| ParamError::new(format!("invalid sheet name '{target_name}': {e}")))?;

            let mut col_widths: Vec<f64> = Vec::new();
            let mut has_rows = false;
            for (ri, row) in range.rows().enumerate() {
                has_rows = true;
                let fmt = if ri == 0 { &header_fmt } else { &body_fmt };
                for (ci, cell) in row.iter().enumerate() {
                    if ci >= col_widths.len() {
                        col_widths.push(10.0);
                    }
                    let jv = data_to_json(cell, false);
                    let disp = write_json_cell(ws, ri as u32, ci as u16, &jv, fmt)?;
                    let w = cjk_display_width(&disp) + 3.0;
                    if w > col_widths[ci] {
                        col_widths[ci] = w;
                    }
                }
            }
            for (ci, w) in col_widths.iter().enumerate() {
                ws.set_column_width(ci as u16, w.clamp(8.0, 60.0))
                    .map_err(|e| ParamError::new(format!("xlsx column width failed: {e}")))?;
            }
            if freeze_header && has_rows {
                ws.set_freeze_panes(1, 0)
                    .map_err(|e| ParamError::new(format!("xlsx freeze panes failed: {e}")))?;
            }
        }
    }

    out_wb
        .save_to_buffer()
        .map_err(|e| ParamError::new(format!("xlsx merge serialization failed: {e}")))
}

// =========================================================================
// 24. lingjiaoxiao_xlsx_diff(xlsx_a bytea, xlsx_b bytea, sheet_name text) -> jsonb
// =========================================================================

pub fn xlsx_diff(
    xlsx_a: &[u8],
    xlsx_b: &[u8],
    sheet_name: Option<&str>,
) -> Result<Value> {
    let mut wb_a = open_xlsx(xlsx_a)?;
    let mut wb_b = open_xlsx(xlsx_b)?;
    let names_a = wb_a.sheet_names();
    let names_b = wb_b.sheet_names();

    let (target_sheets, only_a, only_b): (Vec<String>, Vec<String>, Vec<String>) =
        if let Some(req) = sheet_name.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = resolve_sheet_name(&names_a, Some(req))?;
            let _ = resolve_sheet_name(&names_b, Some(req))?;
            (vec![req.to_string()], Vec::new(), Vec::new())
        } else {
            let set_a: BTreeSet<&String> = names_a.iter().collect();
            let set_b: BTreeSet<&String> = names_b.iter().collect();
            let common: Vec<String> = names_a
                .iter()
                .filter(|n| set_b.contains(n))
                .cloned()
                .collect();
            let oa: Vec<String> = names_a
                .iter()
                .filter(|n| !set_b.contains(n))
                .cloned()
                .collect();
            let ob: Vec<String> = names_b
                .iter()
                .filter(|n| !set_a.contains(n))
                .cloned()
                .collect();
            (common, oa, ob)
        };

    let mut changes: Vec<Value> = Vec::new();
    let mut added: usize = 0;
    let mut removed: usize = 0;
    let mut changed: usize = 0;

    for sname in &target_sheets {
        let ra = wb_a
            .worksheet_range(sname)
            .map_err(|e| ParamError::new(format!("failed to read sheet '{sname}' in A: {e}")))?;
        let rb = wb_b
            .worksheet_range(sname)
            .map_err(|e| ParamError::new(format!("failed to read sheet '{sname}' in B: {e}")))?;

        let (rows_a, cols_a) = ra.get_size();
        let (rows_b, cols_b) = rb.get_size();
        let max_r = rows_a.max(rows_b);
        let max_c = cols_a.max(cols_b);

        for r in 0..max_r {
            for c in 0..max_c {
                let va = ra
                    .get((r, c))
                    .map(|d| data_to_json(d, false))
                    .unwrap_or(Value::Null);
                let vb = rb
                    .get((r, c))
                    .map(|d| data_to_json(d, false))
                    .unwrap_or(Value::Null);
                if va != vb {
                    let kind = match (&va, &vb) {
                        (Value::Null, _) => {
                            added += 1;
                            "added"
                        }
                        (_, Value::Null) => {
                            removed += 1;
                            "removed"
                        }
                        _ => {
                            changed += 1;
                            "changed"
                        }
                    };
                    changes.push(json!({
                        "sheet": sname,
                        "cell": to_a1(r, c),
                        "row": r + 1,
                        "col": c + 1,
                        "kind": kind,
                        "old": va,
                        "new": vb,
                    }));
                }
            }
        }
    }

    let identical = changes.is_empty() && only_a.is_empty() && only_b.is_empty();
    Ok(json!({
        "identical": identical,
        "compared_sheets": target_sheets,
        "sheets_only_in_a": only_a,
        "sheets_only_in_b": only_b,
        "summary": {
            "total_changes": changes.len(),
            "added": added,
            "removed": removed,
            "changed": changed,
        },
        "changes": changes,
    }))
}
