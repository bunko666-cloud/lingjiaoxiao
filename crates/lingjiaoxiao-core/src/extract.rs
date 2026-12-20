//! Group B: Text Extraction, Cleaning, Per-Page Breakdown, and Key-Value Extraction.

use std::collections::{BTreeMap, BTreeSet};

use lopdf::content::Content;
use lopdf::{Document, Object, ObjectId};
use serde_json::{json, Value};

use crate::error::{validate_opts_keys, ParamError, Result};
use crate::cmap::{build_page_font_map, extract_text_with_font, sanitize_extracted_text};
use crate::pdf_util::{
    dict_get_string, get_page_content_safe, is_diagonal_text_matrix, load_pdf, obj_as_f64,
    page_ext_gstates, strip_nul,
};

pub struct ExtractOpts {
    pub clean_noise: bool,
    pub strip_watermarks: bool,
    pub strip_headers_footers: bool,
    pub normalize_whitespace: bool,
    pub watermark_patterns: Vec<String>,
}

impl ExtractOpts {
    pub fn from_json(val: &Value) -> Result<Self> {
        let obj = match val {
            Value::Object(m) => m,
            Value::Null => {
                return Ok(Self {
                    clean_noise: true,
                    strip_watermarks: true,
                    strip_headers_footers: false,
                    normalize_whitespace: true,
                    watermark_patterns: Vec::new(),
                });
            }
            _ => return Err(ParamError::new("opts must be a JSON object")),
        };

        validate_opts_keys(
            obj,
            &[
                "clean_noise",
                "strip_watermarks",
                "strip_headers_footers",
                "normalize_whitespace",
                "watermark_patterns",
            ],
            &[
                ("patterns", "watermark_patterns"),
                ("pattern", "watermark_patterns"),
                ("text_patterns", "watermark_patterns"),
            ],
        )?;

        let clean_noise = obj
            .get("clean_noise")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let strip_watermarks = obj
            .get("strip_watermarks")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let strip_headers_footers = obj
            .get("strip_headers_footers")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let normalize_whitespace = obj
            .get("normalize_whitespace")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let mut watermark_patterns = Vec::new();
        if let Some(arr) = obj.get("watermark_patterns") {
            let items = arr
                .as_array()
                .ok_or_else(|| ParamError::new("watermark_patterns must be a JSON array"))?;
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| ParamError::new("watermark_patterns elements must be strings"))?;
                if !s.is_empty() {
                    watermark_patterns.push(s.to_string());
                }
            }
        }

        Ok(Self {
            clean_noise,
            strip_watermarks,
            strip_headers_footers,
            normalize_whitespace,
            watermark_patterns,
        })
    }
}

/// Extract lines of text from a single page, optionally skipping watermark blocks.
fn extract_page_lines(
    doc: &Document,
    page_id: ObjectId,
    strip_watermarks: bool,
) -> (Vec<String>, usize) {
    let raw = get_page_content_safe(doc, page_id);
    if raw.is_empty() {
        return (Vec::new(), 0);
    }
    let Ok(content) = Content::decode(&raw) else {
        return (Vec::new(), 0);
    };

    let font_map = build_page_font_map(doc, page_id);
    let low_alpha_names: BTreeSet<String> = page_ext_gstates(doc, page_id)
        .into_iter()
        .filter(|(_, (ca, cap_ca))| *ca < 0.6 || *cap_ca < 0.6)
        .map(|(k, _)| k)
        .collect();

    let mut lines: Vec<String> = Vec::new();
    let mut removed_blocks = 0usize;

    // Graphics state stack: (low_alpha, current_font_resource_name)
    let mut gs_stack: Vec<(bool, Option<String>)> = vec![(false, None)];
    let mut mc_skip_depth: usize = 0;

    let mut in_bt = false;
    let mut bt_rotated = false;
    let mut bt_low_alpha = false;
    let mut bt_lines: Vec<String> = Vec::new();
    let mut cur_line = String::new();
    let mut last_y: Option<f64> = None;

    for op in &content.operations {
        match op.operator.as_str() {
            "q" => {
                let top = gs_stack.last().cloned().unwrap_or((false, None));
                gs_stack.push(top);
            }
            "Q" => {
                if gs_stack.len() > 1 {
                    gs_stack.pop();
                }
            }
            "gs" => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    let s = String::from_utf8_lossy(name);
                    if let Some(top) = gs_stack.last_mut() {
                        top.0 = low_alpha_names.contains(s.as_ref());
                    }
                }
            }
            "Tf" => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    if let Some(top) = gs_stack.last_mut() {
                        top.1 = Some(String::from_utf8_lossy(name).to_string());
                    }
                }
            }
            "BMC" | "BDC" => {
                if mc_skip_depth > 0 {
                    mc_skip_depth += 1;
                } else if strip_watermarks {
                    let mut is_wm = false;
                    if let Some(Object::Name(tag)) = op.operands.first() {
                        let tag_str = String::from_utf8_lossy(tag);
                        if tag_str == "Watermark" || tag_str == "OC" {
                            is_wm = true;
                        } else if tag_str == "Artifact" {
                            if let Some(Object::Dictionary(d)) = op.operands.get(1) {
                                if dict_get_string(doc, d, b"Subtype").as_deref()
                                    == Some("Watermark")
                                {
                                    is_wm = true;
                                }
                            }
                        }
                    }
                    if is_wm {
                        mc_skip_depth = 1;
                        removed_blocks += 1;
                    }
                }
            }
            "EMC" => {
                if mc_skip_depth > 0 {
                    mc_skip_depth -= 1;
                }
            }
            "BT" => {
                if mc_skip_depth == 0 {
                    in_bt = true;
                    bt_rotated = false;
                    bt_low_alpha = gs_stack.last().map(|s| s.0).unwrap_or(false);
                    bt_lines.clear();
                    cur_line.clear();
                    last_y = None;
                }
            }
            "Tm" if in_bt && op.operands.len() >= 6 => {
                let y = obj_as_f64(&op.operands[5]).unwrap_or(0.0);
                if is_diagonal_text_matrix(&op.operands) {
                    bt_rotated = true;
                }
                if let Some(prev_y) = last_y {
                    if (y - prev_y).abs() > 1.0 && !cur_line.is_empty() {
                        bt_lines.push(std::mem::take(&mut cur_line));
                    }
                }
                last_y = Some(y);
            }
            "Td" | "TD" if in_bt && op.operands.len() >= 2 => {
                let dy = obj_as_f64(&op.operands[1]).unwrap_or(0.0);
                if dy.abs() > 1.0 && !cur_line.is_empty() {
                    bt_lines.push(std::mem::take(&mut cur_line));
                }
                if let Some(prev_y) = last_y {
                    last_y = Some(prev_y + dy);
                }
            }
            "T*" if in_bt => {
                if !cur_line.is_empty() {
                    bt_lines.push(std::mem::take(&mut cur_line));
                }
            }
            "Tj" | "TJ" | "'" | "\"" if in_bt => {
                if (op.operator == "'" || op.operator == "\"") && !cur_line.is_empty() {
                    bt_lines.push(std::mem::take(&mut cur_line));
                }
                let dec = gs_stack
                    .last()
                    .and_then(|s| s.1.as_deref())
                    .and_then(|name| font_map.get(name));
                let piece = extract_text_with_font(&op.operator, &op.operands, dec);
                if !piece.is_empty() {
                    cur_line.push_str(&piece);
                }
            }
            "ET" if in_bt => {
                if !cur_line.is_empty() {
                    bt_lines.push(std::mem::take(&mut cur_line));
                }
                if strip_watermarks && (bt_rotated || bt_low_alpha) {
                    removed_blocks += bt_lines.len().max(1);
                } else {
                    lines.extend(bt_lines.drain(..));
                }
                in_bt = false;
                bt_rotated = false;
                bt_low_alpha = false;
                last_y = None;
            }
            _ => {}
        }
    }

    (lines, removed_blocks)
}

/// 7. lingjiaoxiao_pdf_clean_text(raw, opts) -> text
pub fn pdf_clean_text(raw: &str, opts_json: &Value) -> Result<String> {
    let opts = ExtractOpts::from_json(opts_json)?;
    Ok(clean_text_internal(raw, &opts).0)
}

fn clean_text_internal(raw: &str, opts: &ExtractOpts) -> (String, usize) {
    let mut text = strip_nul(raw.replace("\r\n", "\n").replace('\r', "\n"));
    if opts.clean_noise {
        text = sanitize_extracted_text(&text);
    }

    if opts.clean_noise {
        text = text
            .chars()
            .filter(|&c| {
                !matches!(
                    c,
                    '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}'
                )
            })
            .collect();

        let mut repaired = String::with_capacity(text.len());
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if (chars[i] == '-' || chars[i] == '\u{00AD}')
                && i > 0
                && chars[i - 1].is_alphabetic()
                && i + 2 < chars.len()
                && chars[i + 1] == '\n'
                && chars[i + 2].is_lowercase()
            {
                i += 2;
                continue;
            }
            if chars[i] == '\u{00AD}' {
                i += 1;
                continue;
            }
            repaired.push(chars[i]);
            i += 1;
        }
        text = repaired;
    }

    let patterns_lower: Vec<String> = opts
        .watermark_patterns
        .iter()
        .map(|p| p.to_lowercase())
        .collect();

    let mut out_lines: Vec<String> = Vec::new();
    let mut removed_lines = 0usize;

    for raw_line in text.lines() {
        let mut line = if opts.normalize_whitespace {
            raw_line
                .replace('\u{3000}', " ")
                .replace('\u{00A0}', " ")
                .replace('\t', " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            raw_line.trim_end().to_string()
        };

        if !patterns_lower.is_empty() {
            let lower = line.to_lowercase();
            if patterns_lower.iter().any(|p| lower.trim() == p.as_str()) {
                removed_lines += 1;
                continue;
            }
            for pat in &opts.watermark_patterns {
                if !pat.is_empty() {
                    line = remove_case_insensitive(&line, pat);
                }
            }
            if opts.normalize_whitespace {
                line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            }
        }

        if line.is_empty() {
            if out_lines.last().is_some_and(|prev| !prev.is_empty()) {
                out_lines.push(String::new());
            }
        } else {
            out_lines.push(line);
        }
    }

    while out_lines.last().is_some_and(|l| l.is_empty()) {
        out_lines.pop();
    }

    (out_lines.join("\n"), removed_lines)
}

fn remove_case_insensitive(haystack: &str, needle: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let lower_h = haystack.to_lowercase();
    let lower_n = needle.to_lowercase();
    if !lower_h.contains(&lower_n) {
        return haystack.to_string();
    }
    if lower_h.len() == haystack.len() {
        let mut out = String::with_capacity(haystack.len());
        let mut pos = 0;
        while let Some(idx) = lower_h[pos..].find(&lower_n) {
            out.push_str(&haystack[pos..pos + idx]);
            pos += idx + lower_n.len();
        }
        out.push_str(&haystack[pos..]);
        out
    } else {
        haystack.replace(needle, "")
    }
}

/// Extract per-page structured text data.
fn extract_pages_internal(doc: &Document, opts: &ExtractOpts) -> Vec<(u32, String, usize)> {
    let pages = doc.get_pages();
    let mut raw_pages: Vec<(u32, Vec<String>, usize)> = Vec::with_capacity(pages.len());

    for (&page_num, &page_id) in &pages {
        let (lines, removed_blocks) = extract_page_lines(doc, page_id, opts.strip_watermarks);
        raw_pages.push((page_num, lines, removed_blocks));
    }

    if opts.strip_headers_footers && raw_pages.len() >= 2 {
        let mut first_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut last_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (_, lines, _) in &raw_pages {
            if let Some(first) = lines.first().map(|s| s.trim().to_string()) {
                if !first.is_empty() {
                    *first_counts.entry(first).or_insert(0) += 1;
                }
            }
            if let Some(last) = lines.last().map(|s| s.trim().to_string()) {
                if !last.is_empty() {
                    *last_counts.entry(last).or_insert(0) += 1;
                }
            }
        }
        let threshold = (raw_pages.len() * 6).div_ceil(10).max(2);
        let repeated_headers: BTreeSet<String> = first_counts
            .into_iter()
            .filter(|(_, c)| *c >= threshold)
            .map(|(k, _)| k)
            .collect();
        let repeated_footers: BTreeSet<String> = last_counts
            .into_iter()
            .filter(|(_, c)| *c >= threshold)
            .map(|(k, _)| k)
            .collect();

        for (_, lines, removed) in &mut raw_pages {
            if lines
                .first()
                .is_some_and(|l| repeated_headers.contains(l.trim()))
            {
                lines.remove(0);
                *removed += 1;
            }
            if lines.last().is_some_and(|l| {
                let t = l.trim();
                repeated_footers.contains(t) || is_page_number_line(t)
            }) {
                lines.pop();
                *removed += 1;
            }
        }
    }

    raw_pages
        .into_iter()
        .map(|(page_num, lines, mut removed)| {
            let joined = lines.join("\n");
            let (cleaned, r2) = clean_text_internal(&joined, opts);
            removed += r2;
            (page_num, cleaned, removed)
        })
        .collect()
}

fn is_page_number_line(s: &str) -> bool {
    let lower = s.to_lowercase();
    if let Some(rest) = lower.strip_prefix("page ") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2
            && parts[0].trim().chars().all(|c| c.is_ascii_digit())
            && parts[1].trim().chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// 5. lingjiaoxiao_pdf_extract_text(pdf, opts) -> text
pub fn pdf_extract_text(pdf: &[u8], opts_json: &Value) -> Result<String> {
    let doc = load_pdf(pdf)?;
    let opts = ExtractOpts::from_json(opts_json)?;
    let pages = extract_pages_internal(&doc, &opts);
    let non_empty: Vec<String> = pages
        .into_iter()
        .map(|(_, text, _)| text)
        .filter(|t| !t.is_empty())
        .collect();
    Ok(non_empty.join("\n\n"))
}

/// 6. lingjiaoxiao_pdf_extract_pages(pdf, opts) -> jsonb
pub fn pdf_extract_pages(pdf: &[u8], opts_json: &Value) -> Result<Value> {
    let doc = load_pdf(pdf)?;
    let opts = ExtractOpts::from_json(opts_json)?;
    let pages = extract_pages_internal(&doc, &opts);
    let arr: Vec<Value> = pages
        .into_iter()
        .map(|(page, text, removed_lines)| {
            let line_count = if text.is_empty() {
                0
            } else {
                text.lines().count()
            };
            let char_count = text.chars().count();
            json!({
                "page": page,
                "text": text,
                "line_count": line_count,
                "char_count": char_count,
                "removed_lines": removed_lines,
            })
        })
        .collect();
    Ok(Value::Array(arr))
}

/// 8. lingjiaoxiao_pdf_extract_kv(pdf, keys) -> jsonb
pub fn pdf_extract_kv(pdf: &[u8], keys: &[Option<String>]) -> Result<Value> {
    if keys.is_empty() {
        return Err(ParamError::new("keys array must not be empty"));
    }
    let mut clean_keys = Vec::with_capacity(keys.len());
    for k in keys {
        let s = k
            .as_deref()
            .ok_or_else(|| ParamError::new("keys array must not contain NULL elements"))?
            .trim();
        if s.is_empty() {
            return Err(ParamError::new("keys array must not contain empty strings"));
        }
        clean_keys.push(s.to_string());
    }

    let text = pdf_extract_text(pdf, &json!({}))?;
    let mut result = serde_json::Map::new();

    for key in &clean_keys {
        let key_lower = key.to_lowercase();
        let mut found: Option<String> = None;

        for line in text.lines() {
            let trimmed = line.trim();
            for sep in [':', '：', '='] {
                if let Some((lhs, rhs)) = trimmed.split_once(sep) {
                    if lhs.trim().to_lowercase() == key_lower {
                        let val = rhs.trim();
                        if !val.is_empty() {
                            found = Some(val.to_string());
                            break;
                        }
                    }
                }
            }
            if found.is_some() {
                break;
            }
        }

        result.insert(
            key.clone(),
            found.map(Value::String).unwrap_or(Value::Null),
        );
    }

    Ok(Value::Object(result))
}
