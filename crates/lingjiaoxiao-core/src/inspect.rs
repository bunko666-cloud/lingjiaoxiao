//! Group A: PDF Inspection, Fonts, Scan-Page Detection, and Watermark Diagnostics.

use std::collections::{BTreeMap, BTreeSet};

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};
use serde_json::{json, Value};

use crate::error::Result;
use crate::cmap::{build_page_font_map, extract_text_with_font};
use crate::pdf_util::{
    catalog_ocg_names, deref_dict, deref_obj, dict_get_string, get_info_dict,
    get_page_content_safe, load_pdf, load_pdf_with_meta, obj_as_f64, page_ext_gstates,
    page_media_box, page_resources, strip_nul,
};

const DEFAULT_WATERMARK_KEYWORDS: &[&str] = &[
    "confidential",
    "draft",
    "sample",
    "watermark",
    "do not copy",
    "internal use",
    "機密",
    "草稿",
    "樣本",
    "僅供參考",
];

/// Analyze fonts across all pages of a Document.
pub fn collect_fonts(doc: &Document) -> Vec<Value> {
    struct FontInfo {
        name: String,
        subtype: String,
        base_font: String,
        embedded: bool,
        has_tounicode: bool,
        pages: BTreeSet<u32>,
    }

    let mut fonts: BTreeMap<(String, String), FontInfo> = BTreeMap::new();
    let pages = doc.get_pages();

    for (&page_num, &page_id) in &pages {
        let Some(res) = page_resources(doc, page_id) else {
            continue;
        };
        let Some(font_dict) = res.get(b"Font").ok().and_then(|o| deref_dict(doc, o)) else {
            continue;
        };
        for (fname, fobj) in font_dict.iter() {
            let Some(fdict) = deref_dict(doc, fobj) else {
                continue;
            };
            let name = String::from_utf8_lossy(fname).to_string();
            let subtype =
                dict_get_string(doc, fdict, b"Subtype").unwrap_or_else(|| "Unknown".into());
            let base_font =
                dict_get_string(doc, fdict, b"BaseFont").unwrap_or_else(|| "Unknown".into());
            let has_tounicode = fdict.has(b"ToUnicode");
            let embedded = font_is_embedded(doc, fdict);

            let key = (name.clone(), base_font.clone());
            let entry = fonts.entry(key).or_insert_with(|| FontInfo {
                name,
                subtype,
                base_font,
                embedded,
                has_tounicode,
                pages: BTreeSet::new(),
            });
            entry.embedded |= embedded;
            entry.has_tounicode |= has_tounicode;
            entry.pages.insert(page_num);
        }
    }

    fonts
        .into_values()
        .map(|f| {
            json!({
                "name": f.name,
                "subtype": f.subtype,
                "base_font": f.base_font,
                "embedded": f.embedded,
                "has_tounicode": f.has_tounicode,
                "pages": f.pages.into_iter().collect::<Vec<u32>>(),
            })
        })
        .collect()
}

fn font_is_embedded(doc: &Document, fdict: &Dictionary) -> bool {
    if let Some(fd) = fdict
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| deref_dict(doc, o))
    {
        if fd.has(b"FontFile") || fd.has(b"FontFile2") || fd.has(b"FontFile3") {
            return true;
        }
    }
    if let Some(Object::Array(desc)) = fdict
        .get(b"DescendantFonts")
        .ok()
        .and_then(|o| deref_obj(doc, o))
    {
        for item in desc {
            if let Some(d) = deref_dict(doc, item) {
                if font_is_embedded(doc, d) {
                    return true;
                }
            }
        }
    }
    false
}

/// Analyze a single page for text characters and image XObject count.
fn analyze_page_scan(doc: &Document, page_id: ObjectId) -> (usize, usize) {
    let mut text_chars = 0usize;
    let mut image_count = 0usize;

    if let Some(res) = page_resources(doc, page_id) {
        if let Some(xobjs) = res.get(b"XObject").ok().and_then(|o| deref_dict(doc, o)) {
            for (_name, obj) in xobjs.iter() {
                if let Some(Object::Stream(st)) = deref_obj(doc, obj) {
                    if let Some(sub) = dict_get_string(doc, &st.dict, b"Subtype") {
                        if sub == "Image" {
                            image_count += 1;
                        }
                    }
                }
            }
        }
    }

    let raw = get_page_content_safe(doc, page_id);
    if !raw.is_empty() {
        if let Ok(content) = Content::decode(&raw) {
            let font_map = build_page_font_map(doc, page_id);
            let mut font_stack: Vec<Option<String>> = vec![None];
            for op in &content.operations {
                match op.operator.as_str() {
                    "q" => {
                        let top = font_stack.last().cloned().flatten();
                        font_stack.push(top);
                    }
                    "Q" => {
                        if font_stack.len() > 1 {
                            font_stack.pop();
                        }
                    }
                    "Tf" => {
                        if let Some(Object::Name(name)) = op.operands.first() {
                            if let Some(top) = font_stack.last_mut() {
                                *top = Some(String::from_utf8_lossy(name).to_string());
                            }
                        }
                    }
                    "Tj" | "TJ" | "'" | "\"" => {
                        let dec = font_stack
                            .last()
                            .and_then(|f| f.as_deref())
                            .and_then(|name| font_map.get(name));
                        let s = extract_text_with_font(&op.operator, &op.operands, dec);
                        text_chars += s.chars().filter(|c| !c.is_whitespace()).count();
                    }
                    _ => {}
                }
            }
        }
    }

    (text_chars, image_count)
}

/// Internal watermark detection over a loaded Document.
pub fn detect_watermarks_doc(doc: &Document) -> Value {
    let pages = doc.get_pages();
    let page_count = pages.len();
    let mut signals: Vec<Value> = Vec::new();
    let mut pages_affected: BTreeSet<u32> = BTreeSet::new();

    let mut xobj_pages: BTreeMap<ObjectId, BTreeSet<u32>> = BTreeMap::new();
    let mut xobj_names: BTreeMap<ObjectId, String> = BTreeMap::new();

    let ocgs = catalog_ocg_names(doc);
    for (ocg_id, name) in &ocgs {
        let lower = name.to_lowercase();
        if DEFAULT_WATERMARK_KEYWORDS.iter().any(|kw| lower.contains(kw))
            || lower.contains("stamp")
            || lower.contains("background")
            || lower.contains("layer")
        {
            signals.push(json!({
                "kind": "ocg_layer",
                "object_id": format!("{} {}", ocg_id.0, ocg_id.1),
                "name": name,
            }));
            for &p in pages.keys() {
                pages_affected.insert(p);
            }
        }
    }

    for (&page_num, &page_id) in &pages {
        let gstates = page_ext_gstates(doc, page_id);
        for (gs_name, (ca, cap_ca)) in &gstates {
            if *ca < 0.6 || *cap_ca < 0.6 {
                signals.push(json!({
                    "kind": "low_alpha_extgstate",
                    "page": page_num,
                    "resource": gs_name,
                    "ca": ca,
                    "CA": cap_ca,
                }));
                pages_affected.insert(page_num);
            }
        }

        if let Some(res) = page_resources(doc, page_id) {
            if let Some(xobjs) = res.get(b"XObject").ok().and_then(|o| deref_dict(doc, o)) {
                for (xname, xobj) in xobjs.iter() {
                    if let Object::Reference(id) = xobj {
                        xobj_pages.entry(*id).or_default().insert(page_num);
                        xobj_names
                            .entry(*id)
                            .or_insert_with(|| String::from_utf8_lossy(xname).to_string());
                    }
                }
            }
        }

        let raw = get_page_content_safe(doc, page_id);
        if raw.is_empty() {
            continue;
        }
        let Ok(content) = Content::decode(&raw) else {
            continue;
        };
        let font_map = build_page_font_map(doc, page_id);
        let mut font_stack: Vec<Option<String>> = vec![None];

        let mut in_bt = false;
        let mut bt_rotated = false;
        let mut bt_text = String::new();

        for op in &content.operations {
            match op.operator.as_str() {
                "BMC" | "BDC" => {
                    if let Some(Object::Name(tag)) = op.operands.first() {
                        let tag_str = String::from_utf8_lossy(tag);
                        if tag_str == "Watermark" {
                            signals.push(json!({
                                "kind": "marked_content_watermark",
                                "page": page_num,
                                "tag": "Watermark",
                            }));
                            pages_affected.insert(page_num);
                        } else if tag_str == "Artifact" {
                            let is_wm_sub = op.operands.get(1).is_some_and(|p| match p {
                                Object::Dictionary(d) => {
                                    dict_get_string(doc, d, b"Subtype").as_deref()
                                        == Some("Watermark")
                                }
                                _ => false,
                            });
                            if is_wm_sub {
                                signals.push(json!({
                                    "kind": "marked_content_artifact_watermark",
                                    "page": page_num,
                                    "tag": "Artifact",
                                    "subtype": "Watermark",
                                }));
                                pages_affected.insert(page_num);
                            }
                        } else if tag_str == "OC" {
                            signals.push(json!({
                                "kind": "marked_content_ocg",
                                "page": page_num,
                                "tag": "OC",
                            }));
                            pages_affected.insert(page_num);
                        }
                    }
                }
                "q" => {
                    let top = font_stack.last().cloned().flatten();
                    font_stack.push(top);
                }
                "Q" => {
                    if font_stack.len() > 1 {
                        font_stack.pop();
                    }
                }
                "Tf" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        if let Some(top) = font_stack.last_mut() {
                            *top = Some(String::from_utf8_lossy(name).to_string());
                        }
                    }
                }
                "BT" => {
                    in_bt = true;
                    bt_rotated = false;
                    bt_text.clear();
                }
                "Tm" if in_bt && op.operands.len() >= 6 => {
                    let b = obj_as_f64(&op.operands[1]).unwrap_or(0.0);
                    let c = obj_as_f64(&op.operands[2]).unwrap_or(0.0);
                    if b.abs() > 0.05 || c.abs() > 0.05 {
                        bt_rotated = true;
                    }
                }
                "Tj" | "TJ" | "'" | "\"" if in_bt => {
                    let dec = font_stack
                        .last()
                        .and_then(|f| f.as_deref())
                        .and_then(|name| font_map.get(name));
                    bt_text.push_str(&extract_text_with_font(&op.operator, &op.operands, dec));
                }
                "ET" if in_bt => {
                    let trimmed = bt_text.trim();
                    if bt_rotated && !trimmed.is_empty() {
                        signals.push(json!({
                            "kind": "rotated_text",
                            "page": page_num,
                            "text": trimmed,
                        }));
                        pages_affected.insert(page_num);
                    }
                    in_bt = false;
                    bt_rotated = false;
                    bt_text.clear();
                }
                _ => {}
            }
        }
    }

    if page_count >= 2 {
        for (obj_id, pset) in xobj_pages {
            if pset.len() >= 2 {
                let name = xobj_names.get(&obj_id).cloned().unwrap_or_default();
                let pages_vec: Vec<u32> = pset.iter().copied().collect();
                for p in &pages_vec {
                    pages_affected.insert(*p);
                }
                signals.push(json!({
                    "kind": "repeated_xobject",
                    "object_id": format!("{} {}", obj_id.0, obj_id.1),
                    "resource": name,
                    "pages": pages_vec,
                }));
            }
        }
    }

    json!({
        "suspected": !signals.is_empty(),
        "signal_count": signals.len(),
        "signals": signals,
        "pages_affected": pages_affected.into_iter().collect::<Vec<u32>>(),
    })
}

/// 1. lingjiaoxiao_pdf_inspect(pdf) -> jsonb
pub fn pdf_inspect(pdf: &[u8]) -> Result<Value> {
    let (doc, was_encrypted) = load_pdf_with_meta(pdf)?;
    let pages = doc.get_pages();
    let page_count = pages.len();

    let mut page_sizes = Vec::with_capacity(page_count);
    let mut text_pages = 0usize;
    let mut scan_pages = 0usize;

    for (&page_num, &page_id) in &pages {
        let mb = page_media_box(&doc, page_id);
        let width = ((mb[2] - mb[0]).abs() * 100.0).round() / 100.0;
        let height = ((mb[3] - mb[1]).abs() * 100.0).round() / 100.0;
        page_sizes.push(json!({
            "page": page_num,
            "width_pt": width,
            "height_pt": height,
        }));

        let (text_chars, image_count) = analyze_page_scan(&doc, page_id);
        if text_chars == 0 && image_count > 0 {
            scan_pages += 1;
        } else if text_chars > 0 {
            text_pages += 1;
        }
    }

    let info = get_info_dict(&doc);
    let meta_field = |k: &[u8]| -> Value {
        info.and_then(|d| dict_get_string(&doc, d, k))
            .map(Value::String)
            .unwrap_or(Value::Null)
    };

    let fonts = collect_fonts(&doc);
    let font_count = fonts.len();
    let unembedded_font_count = fonts
        .iter()
        .filter(|f| !f.get("embedded").and_then(Value::as_bool).unwrap_or(false))
        .count();

    let wm = detect_watermarks_doc(&doc);
    let watermark_suspected = wm
        .get("suspected")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    Ok(json!({
        "version": strip_nul(doc.version.clone()),
        "page_count": page_count,
        "byte_length": pdf.len(),
        "encrypted": was_encrypted,
        "metadata": {
            "title": meta_field(b"Title"),
            "author": meta_field(b"Author"),
            "subject": meta_field(b"Subject"),
            "creator": meta_field(b"Creator"),
            "producer": meta_field(b"Producer"),
        },
        "page_sizes": page_sizes,
        "text_pages": text_pages,
        "scan_pages": scan_pages,
        "font_count": font_count,
        "unembedded_font_count": unembedded_font_count,
        "watermark_suspected": watermark_suspected,
    }))
}

/// 2. lingjiaoxiao_pdf_fonts(pdf) -> jsonb
pub fn pdf_fonts(pdf: &[u8]) -> Result<Value> {
    let doc = load_pdf(pdf)?;
    Ok(Value::Array(collect_fonts(&doc)))
}

/// 3. lingjiaoxiao_pdf_scan_pages(pdf) -> jsonb
pub fn pdf_scan_pages(pdf: &[u8]) -> Result<Value> {
    let doc = load_pdf(pdf)?;
    let pages = doc.get_pages();
    let mut page_entries = Vec::with_capacity(pages.len());
    let mut ocr_pages: Vec<u32> = Vec::new();

    for (&page_num, &page_id) in &pages {
        let (text_chars, image_count) = analyze_page_scan(&doc, page_id);
        let is_scan_only = text_chars == 0 && image_count > 0;
        let recommend_ocr = is_scan_only || (text_chars < 10 && image_count > 0);
        if recommend_ocr {
            ocr_pages.push(page_num);
        }
        page_entries.push(json!({
            "page": page_num,
            "text_chars": text_chars,
            "image_count": image_count,
            "is_scan_only": is_scan_only,
            "recommend_ocr": recommend_ocr,
        }));
    }

    Ok(json!({
        "page_count": pages.len(),
        "scan_only_count": page_entries
            .iter()
            .filter(|e| e["is_scan_only"].as_bool().unwrap_or(false))
            .count(),
        "recommend_ocr_pages": ocr_pages,
        "pages": page_entries,
    }))
}

/// 4. lingjiaoxiao_pdf_detect_watermarks(pdf) -> jsonb
pub fn pdf_detect_watermarks(pdf: &[u8]) -> Result<Value> {
    let doc = load_pdf(pdf)?;
    Ok(detect_watermarks_doc(&doc))
}
