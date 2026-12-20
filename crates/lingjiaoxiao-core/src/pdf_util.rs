//! Shared PDF loading (with empty-password auto-decryption), safe content stream reading/writing,
//! deterministic serialization, resource resolution, and text helpers.

use std::collections::BTreeMap;
use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use sha2::{Digest, Sha256};

use crate::error::{ParamError, Result};

/// Strip NUL (U+0000) characters so PostgreSQL text/jsonb never throws
/// unsupported Unicode escape sequence \u0000.
pub fn strip_nul(s: String) -> String {
    if s.contains('\0') {
        s.replace('\0', "")
    } else {
        s
    }
}

/// Strictly validate and load a PDF from bytes, returning (doc, was_encrypted).
///
/// If the PDF is encrypted, attempts standard empty-user-password decryption
/// (used by copy-protected / DRM PDFs). If decryption fails (a real user password
/// is required), returns SQLSTATE 22023 immediately instead of silently processing
/// ciphertext as plaintext.
pub fn load_pdf_with_meta(bytes: &[u8]) -> Result<(Document, bool)> {
    if bytes.is_empty() {
        return Err(ParamError::new("PDF input is empty"));
    }
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(ParamError::new(
            "invalid PDF: missing %PDF- header signature",
        ));
    }
    let mut doc = Document::load_mem(bytes)
        .map_err(|e| ParamError::new(format!("invalid PDF: {e}")))?;

    let was_encrypted = doc.is_encrypted();
    if was_encrypted {
        doc.decrypt("").map_err(|e| {
            ParamError::new(format!(
                "PDF is encrypted and requires a user password ({e})"
            ))
        })?;
        // Ensure /Encrypt is removed from trailer so re-serialization outputs a clean decrypted PDF.
        doc.trailer.remove(b"Encrypt");
    }

    Ok((doc, was_encrypted))
}

/// Strictly validate, load, and auto-decrypt (if empty-password encrypted) a PDF from bytes.
pub fn load_pdf(bytes: &[u8]) -> Result<Document> {
    load_pdf_with_meta(bytes).map(|(doc, _)| doc)
}

/// Deterministically compress and serialize a PDF document.
/// Removes volatile trailer IDs and any residual /Encrypt entry so output is 100% reproducible
/// and cleanly readable by all PDF viewers.
pub fn save_deterministic(doc: &mut Document) -> Result<Vec<u8>> {
    doc.trailer.remove(b"ID");
    doc.trailer.remove(b"Encrypt");
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| ParamError::new(format!("failed to serialize PDF: {e}")))?;
    Ok(out)
}

/// Safely concatenate all /Contents streams of a page, inserting a newline separator
/// between consecutive streams so lexical tokens at stream boundaries (e.g., Q + Q)
/// are never concatenated into invalid operators like QQ.
pub fn get_page_content_safe(doc: &Document, page_id: ObjectId) -> Vec<u8> {
    let mut out = Vec::new();
    let stream_ids = doc.get_page_contents(page_id);
    for sid in stream_ids {
        if let Ok(st) = doc.get_object(sid).and_then(Object::as_stream) {
            let chunk = st
                .decompressed_content()
                .unwrap_or_else(|_| st.content.clone());
            if chunk.is_empty() {
                continue;
            }
            if !out.is_empty() && !matches!(out.last(), Some(b'\n' | b'\r' | b' ' | b'\t')) {
                out.push(b'\n');
            }
            out.extend_from_slice(&chunk);
        }
    }
    out
}

/// Safely encode a sequence of content stream operations, guaranteeing every operator
/// is separated by a newline (never concatenating adjacent operators like QQ).
pub fn encode_operations_safe(operations: &[Operation]) -> Result<Vec<u8>> {
    let encoded = Content { operations }
        .encode()
        .map_err(|e| ParamError::new(format!("failed to encode content stream: {e}")))?;
    Ok(encoded)
}

/// Compute lowercase hex SHA-256 of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Compress raw bytes with zlib (PDF FlateDecode).
pub fn flate_compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| ParamError::new(format!("flate write error: {e}")))?;
    encoder
        .finish()
        .map_err(|e| ParamError::new(format!("flate finish error: {e}")))
}

/// Dereference an Object if it is a Reference.
pub fn deref_obj<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => doc.get_object(*id).ok(),
        other => Some(other),
    }
}

/// Dereference an Object to a Dictionary.
pub fn deref_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    deref_obj(doc, obj).and_then(|o| o.as_dict().ok())
}

/// Resolve an inheritable attribute (e.g., b"Resources" or b"MediaBox") from a Page up its /Parent chain.
pub fn resolve_inherited<'a>(doc: &'a Document, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut current_id = page_id;
    for _ in 0..32 {
        let dict = doc.get_dictionary(current_id).ok()?;
        if let Ok(val) = dict.get(key) {
            return deref_obj(doc, val);
        }
        match dict.get(b"Parent") {
            Ok(Object::Reference(parent_id)) => current_id = *parent_id,
            _ => break,
        }
    }
    None
}

/// Return the effective /Resources dictionary for a page (if any).
pub fn page_resources<'a>(doc: &'a Document, page_id: ObjectId) -> Option<&'a Dictionary> {
    resolve_inherited(doc, page_id, b"Resources").and_then(|o| o.as_dict().ok())
}

/// Return the effective /MediaBox [x0, y0, x1, y1] for a page, defaulting to A4.
pub fn page_media_box(doc: &Document, page_id: ObjectId) -> [f64; 4] {
    if let Some(Object::Array(arr)) = resolve_inherited(doc, page_id, b"MediaBox") {
        if arr.len() >= 4 {
            let vals: Vec<f64> = arr.iter().take(4).filter_map(obj_as_f64).collect();
            if vals.len() == 4 {
                return [vals[0], vals[1], vals[2], vals[3]];
            }
        }
    }
    [0.0, 0.0, 595.28, 841.89]
}

/// Extract a numeric value from a PDF Object (Integer or Real).
pub fn obj_as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r as f64),
        _ => None,
    }
}

/// Decode a PDF string object (UTF-16BE with BOM, UTF-8, or WinAnsi/Latin-1) into a NUL-free Rust String.
pub fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return strip_nul(String::from_utf16_lossy(&units));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return strip_nul(s.to_string());
    }
    strip_nul(bytes.iter().map(|&b| winansi_to_char(b)).collect())
}

/// Map a Windows-1252 / WinAnsi byte to Unicode char.
pub fn winansi_to_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        other => other as char,
    }
}

/// Encode a Rust string into WinAnsi bytes for Standard 14 Type1 PDF fonts.
pub fn encode_winansi(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{0020}'..='\u{007E}' => out.push(ch as u8),
            '\u{00A0}'..='\u{00FF}' => out.push(ch as u8),
            '\u{20AC}' => out.push(0x80),
            '\u{2026}' => out.push(0x85),
            '\u{2018}' => out.push(0x91),
            '\u{2019}' => out.push(0x92),
            '\u{201C}' => out.push(0x93),
            '\u{201D}' => out.push(0x94),
            '\u{2022}' => out.push(0x95),
            '\u{2013}' => out.push(0x96),
            '\u{2014}' => out.push(0x97),
            '\u{2122}' => out.push(0x99),
            '\t' => out.extend_from_slice(b"    "),
            '\r' | '\n' => {}
            _ => out.push(b'?'),
        }
    }
    out
}

/// Format WinAnsi bytes as a PDF literal string (...) with proper escaping.
pub fn pdf_literal_string(s: &str) -> String {
    let bytes = encode_winansi(s);
    let mut out = String::with_capacity(bytes.len() + 2);
    out.push('(');
    for b in bytes {
        match b {
            b'(' => out.push_str("\\("),
            b')' => out.push_str("\\)"),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7E => out.push(b as char),
            _ => out.push_str(&format!("\\{:03o}", b)),
        }
    }
    out.push(')');
    out
}

/// Get the /Info metadata dictionary of a document, if present.
pub fn get_info_dict(doc: &Document) -> Option<&Dictionary> {
    doc.trailer
        .get(b"Info")
        .ok()
        .and_then(|o| deref_dict(doc, o))
}

/// Extract a NUL-free string entry from a Dictionary.
pub fn dict_get_string(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<String> {
    let obj = dict.get(key).ok().and_then(|o| deref_obj(doc, o))?;
    match obj {
        Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
        Object::Name(bytes) => Some(strip_nul(String::from_utf8_lossy(bytes).to_string())),
        _ => None,
    }
}

/// Return a map of ExtGState resource name -> (ca, CA) alpha values for a page.
pub fn page_ext_gstates(doc: &Document, page_id: ObjectId) -> BTreeMap<String, (f64, f64)> {
    let mut map = BTreeMap::new();
    let Some(res) = page_resources(doc, page_id) else {
        return map;
    };
    let Some(gs_dict) = res.get(b"ExtGState").ok().and_then(|o| deref_dict(doc, o)) else {
        return map;
    };
    for (name, val) in gs_dict.iter() {
        if let Some(d) = deref_dict(doc, val) {
            let ca = d.get(b"ca").ok().and_then(obj_as_f64).unwrap_or(1.0);
            let cap_ca = d.get(b"CA").ok().and_then(obj_as_f64).unwrap_or(1.0);
            map.insert(
                strip_nul(String::from_utf8_lossy(name).to_string()),
                (ca, cap_ca),
            );
        }
    }
    map
}

/// Collect OCG (Optional Content Group) names from Catalog /OCProperties.
pub fn catalog_ocg_names(doc: &Document) -> BTreeMap<ObjectId, String> {
    let mut map = BTreeMap::new();
    let Ok(catalog) = doc.catalog() else {
        return map;
    };
    let Some(oc_props) = catalog
        .get(b"OCProperties")
        .ok()
        .and_then(|o| deref_dict(doc, o))
    else {
        return map;
    };
    let Some(Object::Array(ocgs)) = oc_props.get(b"OCGs").ok().and_then(|o| deref_obj(doc, o))
    else {
        return map;
    };
    for entry in ocgs {
        if let Object::Reference(id) = entry {
            if let Ok(d) = doc.get_dictionary(*id) {
                let name = dict_get_string(doc, d, b"Name").unwrap_or_default();
                map.insert(*id, name);
            }
        }
    }
    map
}

/// Build a compressed FlateDecode PDF Stream object.
pub fn make_compressed_stream(mut dict: Dictionary, raw: &[u8]) -> Result<Stream> {
    let compressed = flate_compress(raw)?;
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    dict.set("Length", Object::Integer(compressed.len() as i64));
    Ok(Stream::new(dict, compressed))
}

/// Returns true only when a PDF `Tm` matrix is genuinely oblique/diagonal
/// (neither 0°/180° horizontal nor 90°/270° axis-aligned landscape text).
pub fn is_diagonal_text_matrix(operands: &[Object]) -> bool {
    if operands.len() < 4 {
        return false;
    }
    let a = obj_as_f64(&operands[0]).unwrap_or(1.0);
    let b = obj_as_f64(&operands[1]).unwrap_or(0.0);
    let c = obj_as_f64(&operands[2]).unwrap_or(0.0);
    let d = obj_as_f64(&operands[3]).unwrap_or(1.0);
    let scale_x = (a * a + b * b).sqrt().max(1e-9);
    let scale_y = (c * c + d * d).sqrt().max(1e-9);
    ((a.abs() / scale_x) > 0.05 && (b.abs() / scale_x) > 0.05)
        || ((c.abs() / scale_y) > 0.05 && (d.abs() / scale_y) > 0.05)
}
