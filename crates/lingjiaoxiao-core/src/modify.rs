//! Group C: Watermark Stripping, Sanitization, Slicing, and Merging.

use std::collections::{BTreeMap, BTreeSet};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde_json::Value;

use crate::error::{validate_opts_keys, ParamError, Result};
use crate::cmap::{build_page_font_map, build_resources_font_map, extract_text_with_font, PageFontMap};
use crate::pdf_util::{
    deref_dict, dict_get_string, encode_operations_safe, get_page_content_safe,
    is_diagonal_text_matrix, load_pdf, make_compressed_stream, page_ext_gstates, page_resources,
    resolve_inherited, save_deterministic,
};

struct StripOpts {
    strip_marked_content: bool,
    strip_ocg: bool,
    strip_low_alpha: bool,
    strip_diagonal_text: bool,
    strip_repeated_xobjects: bool,
    watermark_patterns: Vec<String>,
}

impl StripOpts {
    fn from_json(val: &Value) -> Result<Self> {
        let obj = match val {
            Value::Object(m) => m,
            Value::Null => {
                return Ok(Self {
                    strip_marked_content: true,
                    strip_ocg: true,
                    strip_low_alpha: true,
                    strip_diagonal_text: true,
                    strip_repeated_xobjects: true,
                    watermark_patterns: Vec::new(),
                });
            }
            _ => return Err(ParamError::new("opts must be a JSON object")),
        };

        validate_opts_keys(
            obj,
            &[
                "strip_marked_content",
                "strip_ocg",
                "strip_low_alpha",
                "strip_diagonal_text",
                "strip_repeated_xobjects",
                "watermark_patterns",
            ],
            &[
                ("patterns", "watermark_patterns"),
                ("pattern", "watermark_patterns"),
                ("text_patterns", "watermark_patterns"),
            ],
        )?;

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
                    watermark_patterns.push(s.to_lowercase());
                }
            }
        }

        Ok(Self {
            strip_marked_content: obj
                .get("strip_marked_content")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            strip_ocg: obj
                .get("strip_ocg")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            strip_low_alpha: obj
                .get("strip_low_alpha")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            strip_diagonal_text: obj
                .get("strip_diagonal_text")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            strip_repeated_xobjects: obj
                .get("strip_repeated_xobjects")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            watermark_patterns,
        })
    }
}

/// 9. lingjiaoxiao_pdf_strip_watermarks(pdf, opts) -> bytea
pub fn pdf_strip_watermarks(pdf: &[u8], opts_json: &Value) -> Result<Vec<u8>> {
    let mut doc = load_pdf(pdf)?;
    let opts = StripOpts::from_json(opts_json)?;

    let pages = doc.get_pages();
    let page_count = pages.len();

    let mut xobj_pages: BTreeMap<ObjectId, BTreeSet<u32>> = BTreeMap::new();
    for (&page_num, &page_id) in &pages {
        if let Some(res) = page_resources(&doc, page_id) {
            if let Some(xobjs) = res.get(b"XObject").ok().and_then(|o| deref_dict(&doc, o)) {
                for (_, xobj) in xobjs.iter() {
                    if let Object::Reference(id) = xobj {
                        xobj_pages.entry(*id).or_default().insert(page_num);
                    }
                }
            }
        }
    }
    let repeated_xobj_ids: BTreeSet<ObjectId> = if opts.strip_repeated_xobjects && page_count >= 2 {
        xobj_pages
            .into_iter()
            .filter(|(_, pset)| pset.len() >= 2)
            .map(|(id, _)| id)
            .collect()
    } else {
        BTreeSet::new()
    };

    for &page_id in pages.values() {
        let low_alpha_names: BTreeSet<String> = page_ext_gstates(&doc, page_id)
            .into_iter()
            .filter(|(_, (ca, cap_ca))| *ca < 0.6 || *cap_ca < 0.6)
            .map(|(k, _)| k)
            .collect();

        let mut repeated_xobj_names: BTreeSet<String> = BTreeSet::new();
        if let Some(res) = page_resources(&doc, page_id) {
            if let Some(xobjs) = res.get(b"XObject").ok().and_then(|o| deref_dict(&doc, o)) {
                for (xname, xobj) in xobjs.iter() {
                    if let Object::Reference(id) = xobj {
                        if repeated_xobj_ids.contains(id) {
                            repeated_xobj_names
                                .insert(String::from_utf8_lossy(xname).to_string());
                        }
                    }
                }
            }
        }

        let raw = get_page_content_safe(&doc, page_id);
        if raw.is_empty() {
            continue;
        }
        let Ok(content) = Content::decode(&raw) else {
            continue;
        };
        let font_map = build_page_font_map(&doc, page_id);

        let mut new_ops: Vec<Operation> = Vec::with_capacity(content.operations.len());
        let mut gs_stack: Vec<(bool, Option<String>)> = vec![(false, None)];
        let mut mc_skip_depth: usize = 0;

        let mut in_bt = false;
        let mut bt_ops: Vec<Operation> = Vec::new();
        let mut bt_rotated = false;
        let mut bt_low_alpha = false;
        let mut bt_text = String::new();

        for op in content.operations {
            if mc_skip_depth > 0 {
                match op.operator.as_str() {
                    "BMC" | "BDC" => mc_skip_depth += 1,
                    "EMC" => mc_skip_depth -= 1,
                    _ => {}
                }
                continue;
            }

            if op.operator == "BMC" || op.operator == "BDC" {
                let mut should_skip = false;
                if let Some(Object::Name(tag)) = op.operands.first() {
                    let tag_str = String::from_utf8_lossy(tag);
                    if opts.strip_marked_content && tag_str == "Watermark" {
                        should_skip = true;
                    } else if opts.strip_marked_content && tag_str == "Artifact" {
                        if let Some(Object::Dictionary(d)) = op.operands.get(1) {
                            if dict_get_string(&doc, d, b"Subtype").as_deref() == Some("Watermark")
                            {
                                should_skip = true;
                            }
                        }
                    } else if opts.strip_ocg && tag_str == "OC" {
                        should_skip = true;
                    }
                }
                if should_skip {
                    mc_skip_depth = 1;
                    continue;
                }
            }

            if in_bt {
                match op.operator.as_str() {
                    "Tm" if op.operands.len() >= 6 => {
                        if is_diagonal_text_matrix(&op.operands) {
                            bt_rotated = true;
                        }
                        bt_ops.push(op);
                    }
                    "Tf" => {
                        if let Some(Object::Name(name)) = op.operands.first() {
                            if let Some(top) = gs_stack.last_mut() {
                                top.1 = Some(String::from_utf8_lossy(name).to_string());
                            }
                        }
                        bt_ops.push(op);
                    }
                    "Tj" | "TJ" | "'" | "\"" => {
                        let dec = gs_stack
                            .last()
                            .and_then(|s| s.1.as_deref())
                            .and_then(|name| font_map.get(name));
                        bt_text.push_str(&extract_text_with_font(&op.operator, &op.operands, dec));
                        bt_ops.push(op);
                    }
                    "ET" => {
                        bt_ops.push(op);
                        let lower_text = bt_text.to_lowercase();
                        let matches_pattern = !opts.watermark_patterns.is_empty()
                            && opts
                                .watermark_patterns
                                .iter()
                                .any(|p| lower_text.contains(p));
                        let drop_block = (opts.strip_diagonal_text && bt_rotated)
                            || (opts.strip_low_alpha && bt_low_alpha)
                            || matches_pattern;
                        if !drop_block {
                            new_ops.extend(bt_ops.drain(..));
                        } else {
                            bt_ops.clear();
                        }
                        in_bt = false;
                        bt_rotated = false;
                        bt_low_alpha = false;
                        bt_text.clear();
                    }
                    _ => {
                        bt_ops.push(op);
                    }
                }
                continue;
            }

            match op.operator.as_str() {
                "q" => {
                    let top = gs_stack.last().cloned().unwrap_or((false, None));
                    gs_stack.push(top);
                    new_ops.push(op);
                }
                "Q" => {
                    if gs_stack.len() > 1 {
                        gs_stack.pop();
                    }
                    new_ops.push(op);
                }
                "Tf" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        if let Some(top) = gs_stack.last_mut() {
                            top.1 = Some(String::from_utf8_lossy(name).to_string());
                        }
                    }
                    new_ops.push(op);
                }
                "gs" => {
                    let mut is_low = false;
                    if let Some(Object::Name(name)) = op.operands.first() {
                        let s = String::from_utf8_lossy(name);
                        is_low = low_alpha_names.contains(s.as_ref());
                    }
                    if let Some(top) = gs_stack.last_mut() {
                        top.0 = is_low;
                    }
                    if !(opts.strip_low_alpha && is_low) {
                        new_ops.push(op);
                    }
                }
                "Do" => {
                    let is_repeated = op.operands.first().is_some_and(|o| match o {
                        Object::Name(n) => {
                            repeated_xobj_names.contains(String::from_utf8_lossy(n).as_ref())
                        }
                        _ => false,
                    });
                    let in_low_alpha = gs_stack.last().map(|s| s.0).unwrap_or(false);
                    if !is_repeated && !(opts.strip_low_alpha && in_low_alpha) {
                        new_ops.push(op);
                    }
                }
                "BT" => {
                    in_bt = true;
                    bt_rotated = false;
                    bt_low_alpha = gs_stack.last().map(|s| s.0).unwrap_or(false);
                    bt_text.clear();
                    bt_ops.clear();
                    bt_ops.push(op);
                }
                _ => {
                    new_ops.push(op);
                }
            }
        }

        let encoded = encode_operations_safe(&new_ops)?;
        let new_stream = make_compressed_stream(Dictionary::new(), &encoded)?;
        let stream_id = doc.add_object(Object::Stream(new_stream));
        if let Ok(page_dict) = doc.get_dictionary_mut(page_id) {
            page_dict.set("Contents", Object::Reference(stream_id));
        }

        strip_page_resources(&mut doc, page_id, &low_alpha_names, &repeated_xobj_names, &opts);
    }

    if !opts.watermark_patterns.is_empty() {
        strip_form_xobjects_by_pattern(&mut doc, &pages, &repeated_xobj_ids, &opts.watermark_patterns)?;
    }

    if opts.strip_ocg {
        if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(Object::as_reference) {
            if let Ok(cat) = doc.get_dictionary_mut(cat_id) {
                cat.remove(b"OCProperties");
            }
        }
    }

    doc.prune_objects();
    doc.renumber_objects();
    save_deterministic(&mut doc)
}

fn strip_page_resources(
    doc: &mut Document,
    page_id: ObjectId,
    low_alpha_names: &BTreeSet<String>,
    repeated_xobj_names: &BTreeSet<String>,
    opts: &StripOpts,
) {
    let res_ref = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Resources").ok())
        .and_then(|o| match o {
            Object::Reference(id) => Some(*id),
            _ => None,
        });

    let clean_res_dict = |res: &mut Dictionary| {
        if opts.strip_low_alpha && !low_alpha_names.is_empty() {
            if let Ok(Object::Dictionary(gs)) = res.get_mut(b"ExtGState") {
                for name in low_alpha_names {
                    gs.remove(name.as_bytes());
                }
            }
        }
        if opts.strip_repeated_xobjects && !repeated_xobj_names.is_empty() {
            if let Ok(Object::Dictionary(xo)) = res.get_mut(b"XObject") {
                for name in repeated_xobj_names {
                    xo.remove(name.as_bytes());
                }
            }
        }
    };

    if let Some(rid) = res_ref {
        if let Ok(res_dict) = doc.get_dictionary_mut(rid) {
            clean_res_dict(res_dict);
        }
    } else if let Ok(page_dict) = doc.get_dictionary_mut(page_id) {
        if let Ok(Object::Dictionary(res_dict)) = page_dict.get_mut(b"Resources") {
            clean_res_dict(res_dict);
        }
    }
}

/// Scan non-repeated Form XObjects (/Subtype /Form) referenced by pages (including nested Form XObjects)
/// and strip matching `BT ... ET` text blocks when `watermark_patterns` is non-empty.
/// Non-matching Form XObjects are left untouched.
fn strip_form_xobjects_by_pattern(
    doc: &mut Document,
    pages: &BTreeMap<u32, ObjectId>,
    repeated_xobj_ids: &BTreeSet<ObjectId>,
    patterns_lower: &[String],
) -> Result<()> {
    let mut visited: BTreeSet<ObjectId> = BTreeSet::new();
    let mut queue: Vec<(ObjectId, PageFontMap)> = Vec::new();

    for &page_id in pages.values() {
        let page_fonts = build_page_font_map(doc, page_id);
        if let Some(res) = page_resources(doc, page_id) {
            if let Some(xobjs) = res.get(b"XObject").ok().and_then(|o| deref_dict(doc, o)) {
                for (_, xobj) in xobjs.iter() {
                    if let Object::Reference(id) = xobj {
                        if !repeated_xobj_ids.contains(id) && visited.insert(*id) {
                            queue.push((*id, page_fonts.clone()));
                        }
                    }
                }
            }
        }
    }

    let mut updates: Vec<(ObjectId, Dictionary, Vec<u8>)> = Vec::new();
    let mut idx = 0;
    while idx < queue.len() {
        let (xobj_id, fallback_fonts) = queue[idx].clone();
        idx += 1;

        let Ok(Object::Stream(stream)) = doc.get_object(xobj_id) else {
            continue;
        };
        let is_form = stream
            .dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok())
            .is_some_and(|n| n == b"Form");
        if !is_form {
            continue;
        }

        let mut form_fonts = fallback_fonts;
        if let Some(res) = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|o| deref_dict(doc, o))
        {
            for (k, v) in build_resources_font_map(doc, res) {
                form_fonts.insert(k, v);
            }
            if let Some(nested) = res.get(b"XObject").ok().and_then(|o| deref_dict(doc, o)) {
                for (_, xobj) in nested.iter() {
                    if let Object::Reference(nid) = xobj {
                        if !repeated_xobj_ids.contains(nid) && visited.insert(*nid) {
                            queue.push((*nid, form_fonts.clone()));
                        }
                    }
                }
            }
        }

        let raw_bytes = stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone());
        let Ok(content) = Content::decode(&raw_bytes) else {
            continue;
        };

        let mut new_ops: Vec<Operation> = Vec::with_capacity(content.operations.len());
        let mut in_bt = false;
        let mut bt_ops: Vec<Operation> = Vec::new();
        let mut bt_text = String::new();
        let mut cur_font: Option<String> = None;
        let mut font_stack: Vec<Option<String>> = vec![None];
        let mut dropped_any = false;

        for op in content.operations {
            if in_bt {
                match op.operator.as_str() {
                    "Tf" => {
                        if let Some(Object::Name(name)) = op.operands.first() {
                            let fname = String::from_utf8_lossy(name).to_string();
                            cur_font = Some(fname.clone());
                            if let Some(top) = font_stack.last_mut() {
                                *top = Some(fname);
                            }
                        }
                        bt_ops.push(op);
                    }
                    "Tj" | "TJ" | "'" | "\"" => {
                        let dec = cur_font.as_deref().and_then(|n| form_fonts.get(n));
                        bt_text.push_str(&extract_text_with_font(&op.operator, &op.operands, dec));
                        bt_ops.push(op);
                    }
                    "ET" => {
                        bt_ops.push(op);
                        let lower_text = bt_text.to_lowercase();
                        let matches = patterns_lower.iter().any(|p| lower_text.contains(p));
                        if matches {
                            bt_ops.clear();
                            dropped_any = true;
                        } else {
                            new_ops.extend(bt_ops.drain(..));
                        }
                        in_bt = false;
                        bt_text.clear();
                    }
                    _ => bt_ops.push(op),
                }
                continue;
            }

            match op.operator.as_str() {
                "q" => {
                    let top = font_stack.last().cloned().unwrap_or(None);
                    font_stack.push(top);
                    new_ops.push(op);
                }
                "Q" => {
                    if font_stack.len() > 1 {
                        font_stack.pop();
                    }
                    cur_font = font_stack.last().cloned().unwrap_or(None);
                    new_ops.push(op);
                }
                "Tf" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        let fname = String::from_utf8_lossy(name).to_string();
                        cur_font = Some(fname.clone());
                        if let Some(top) = font_stack.last_mut() {
                            *top = Some(fname);
                        }
                    }
                    new_ops.push(op);
                }
                "BT" => {
                    in_bt = true;
                    bt_text.clear();
                    bt_ops.clear();
                    bt_ops.push(op);
                }
                _ => new_ops.push(op),
            }
        }

        if dropped_any {
            let encoded = encode_operations_safe(&new_ops)?;
            let mut new_dict = stream.dict.clone();
            new_dict.remove(b"Length");
            new_dict.remove(b"Filter");
            new_dict.remove(b"DecodeParms");
            updates.push((xobj_id, new_dict, encoded));
        }
    }

    for (xobj_id, new_dict, encoded) in updates {
        let new_stream = make_compressed_stream(new_dict, &encoded)?;
        doc.objects.insert(xobj_id, Object::Stream(new_stream));
    }

    Ok(())
}

/// 10. lingjiaoxiao_pdf_sanitize(pdf, opts) -> bytea
pub fn pdf_sanitize(pdf: &[u8], opts_json: &Value) -> Result<Vec<u8>> {
    let mut doc = load_pdf(pdf)?;
    let (keep_title, remove_annotations, remove_metadata) = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &["keep_title", "remove_annotations", "remove_metadata"],
                &[
                    ("metadata", "remove_metadata"),
                    ("annotations", "remove_annotations"),
                ],
            )?;
            (
            m.get("keep_title").and_then(Value::as_bool).unwrap_or(false),
            m.get("remove_annotations")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            m.get("remove_metadata")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        )
        },
        Value::Null => (false, true, true),
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    if remove_metadata {
        let existing_title: Option<Object> = if keep_title {
            doc.trailer
                .get(b"Info")
                .ok()
                .and_then(|o| deref_dict(&doc, o))
                .and_then(|d| d.get(b"Title").ok().cloned())
        } else {
            None
        };

        doc.trailer.remove(b"Info");
        if let Some(title_obj) = existing_title {
            let mut info = Dictionary::new();
            info.set("Title", title_obj);
            let info_id = doc.add_object(Object::Dictionary(info));
            doc.trailer.set("Info", Object::Reference(info_id));
        }

        if let Ok(cat_id) = doc.trailer.get(b"Root").and_then(Object::as_reference) {
            if let Ok(cat) = doc.get_dictionary_mut(cat_id) {
                cat.remove(b"Metadata");
                cat.remove(b"AcroForm");
                cat.remove(b"OpenAction");
                cat.remove(b"AA");
                cat.remove(b"JavaScript");
            }
        }
    }

    if remove_annotations {
        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        for pid in page_ids {
            if let Ok(pdict) = doc.get_dictionary_mut(pid) {
                pdict.remove(b"Annots");
                pdict.remove(b"AA");
            }
        }
    }

    doc.prune_objects();
    doc.renumber_objects();
    save_deterministic(&mut doc)
}

/// Deep-copy an Object from src into dst, remapping all referenced ObjectIds via id_map.
fn copy_object_recursive(
    src: &Document,
    dst: &mut Document,
    obj: &Object,
    id_map: &mut BTreeMap<ObjectId, ObjectId>,
) -> Object {
    match obj {
        Object::Reference(old_id) => {
            if let Some(&new_id) = id_map.get(old_id) {
                return Object::Reference(new_id);
            }
            let new_id = dst.new_object_id();
            id_map.insert(*old_id, new_id);
            if let Ok(target) = src.get_object(*old_id) {
                let cloned = copy_object_recursive(src, dst, target, id_map);
                dst.objects.insert(new_id, cloned);
            } else {
                dst.objects.insert(new_id, Object::Null);
            }
            Object::Reference(new_id)
        }
        Object::Array(arr) => Object::Array(
            arr.iter()
                .map(|item| copy_object_recursive(src, dst, item, id_map))
                .collect(),
        ),
        Object::Dictionary(dict) => {
            let mut new_dict = Dictionary::new();
            for (k, v) in dict.iter() {
                if k == b"Parent" {
                    continue;
                }
                new_dict.set(k.clone(), copy_object_recursive(src, dst, v, id_map));
            }
            Object::Dictionary(new_dict)
        }
        Object::Stream(stream) => {
            let mut new_dict = Dictionary::new();
            for (k, v) in stream.dict.iter() {
                new_dict.set(k.clone(), copy_object_recursive(src, dst, v, id_map));
            }
            Object::Stream(Stream::new(new_dict, stream.content.clone()))
        }
        other => other.clone(),
    }
}

/// Copy selected page IDs from src into dst under pages_root_id, returning new page ObjectIds.
fn copy_pages_into(
    src: &Document,
    dst: &mut Document,
    pages_root_id: ObjectId,
    selected_page_ids: &[ObjectId],
) -> Result<Vec<ObjectId>> {
    let mut id_map: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let mut new_page_ids = Vec::with_capacity(selected_page_ids.len());

    for &src_page_id in selected_page_ids {
        let src_dict = src
            .get_dictionary(src_page_id)
            .map_err(|e| ParamError::new(format!("invalid page object: {e}")))?;

        let mut new_page_dict = Dictionary::new();
        for (k, v) in src_dict.iter() {
            if k == b"Parent" {
                continue;
            }
            new_page_dict.set(k.clone(), copy_object_recursive(src, dst, v, &mut id_map));
        }

        if !new_page_dict.has(b"Resources") {
            if let Some(res) = resolve_inherited(src, src_page_id, b"Resources") {
                new_page_dict.set("Resources", copy_object_recursive(src, dst, res, &mut id_map));
            }
        }
        if !new_page_dict.has(b"MediaBox") {
            if let Some(mb) = resolve_inherited(src, src_page_id, b"MediaBox") {
                new_page_dict.set("MediaBox", copy_object_recursive(src, dst, mb, &mut id_map));
            }
        }

        new_page_dict.set("Type", Object::Name(b"Page".to_vec()));
        new_page_dict.set("Parent", Object::Reference(pages_root_id));

        let new_page_id = dst.add_object(Object::Dictionary(new_page_dict));
        new_page_ids.push(new_page_id);
    }

    Ok(new_page_ids)
}

/// 11. lingjiaoxiao_pdf_slice(pdf, pages) -> bytea
pub fn pdf_slice(pdf: &[u8], pages_arg: &[Option<i32>]) -> Result<Vec<u8>> {
    if pages_arg.is_empty() {
        return Err(ParamError::new("pages array must not be empty"));
    }
    let src = load_pdf(pdf)?;
    let src_pages = src.get_pages();
    let total = src_pages.len() as i32;

    let mut selected_ids = Vec::with_capacity(pages_arg.len());
    for p_opt in pages_arg {
        let p = p_opt.ok_or_else(|| ParamError::new("pages array must not contain NULL"))?;
        if p < 1 || p > total {
            return Err(ParamError::new(format!(
                "page {p} out of range (document has {total} pages)"
            )));
        }
        let pid = src_pages
            .get(&(p as u32))
            .copied()
            .ok_or_else(|| ParamError::new(format!("page {p} not found")))?;
        selected_ids.push(pid);
    }

    let mut dst = Document::with_version("1.4");
    let pages_root_id = dst.new_object_id();
    let new_page_ids = copy_pages_into(&src, &mut dst, pages_root_id, &selected_ids)?;

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(new_page_ids.iter().copied().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(new_page_ids.len() as i64));
    dst.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    let catalog_id = dst.add_object(Object::Dictionary(catalog));
    dst.trailer.set("Root", Object::Reference(catalog_id));

    dst.renumber_objects();
    save_deterministic(&mut dst)
}

/// 12. lingjiaoxiao_pdf_merge(pdfs) -> bytea
pub fn pdf_merge(pdfs: &[Option<Vec<u8>>]) -> Result<Vec<u8>> {
    if pdfs.is_empty() {
        return Err(ParamError::new("pdfs array must not be empty"));
    }

    let mut dst = Document::with_version("1.4");
    let pages_root_id = dst.new_object_id();
    let mut all_page_ids: Vec<ObjectId> = Vec::new();

    for (idx, item) in pdfs.iter().enumerate() {
        let bytes = item
            .as_deref()
            .ok_or_else(|| ParamError::new(format!("pdfs[{idx}] must not be NULL")))?;
        let src = load_pdf(bytes).map_err(|e| ParamError::new(format!("pdfs[{idx}]: {}", e.0)))?;
        let src_page_ids: Vec<ObjectId> = src.get_pages().into_values().collect();
        if src_page_ids.is_empty() {
            return Err(ParamError::new(format!("pdfs[{idx}] contains 0 pages")));
        }
        let copied = copy_pages_into(&src, &mut dst, pages_root_id, &src_page_ids)?;
        all_page_ids.extend(copied);
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(all_page_ids.iter().copied().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(all_page_ids.len() as i64));
    dst.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    let catalog_id = dst.add_object(Object::Dictionary(catalog));
    dst.trailer.set("Root", Object::Reference(catalog_id));

    dst.renumber_objects();
    save_deterministic(&mut dst)
}
