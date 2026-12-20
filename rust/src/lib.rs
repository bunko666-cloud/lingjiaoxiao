//! 領角鴞 (lingjiaoxiao) 0.1.0 — Pure-Rust In-Database PDF Processing for PostgreSQL (pgrx 0.19.5).
//!
//! 16 IMMUTABLE + PARALLEL SAFE + STRICT pure functions:
//!   - Group A: pdf_inspect, pdf_fonts, pdf_scan_pages, pdf_detect_watermarks
//!   - Group B: pdf_extract_text, pdf_extract_pages, pdf_clean_text, pdf_extract_kv
//!   - Group C: pdf_strip_watermarks, pdf_sanitize, pdf_slice, pdf_merge
//!   - Group D: pdf_from_text, pdf_from_table, pdf_compose, pdf_stamp

use pgrx::prelude::*;
use pgrx::JsonB;

mod compose;
mod error;
mod extract;
mod inspect;
mod modify;
mod pdf_util;

use error::ParamError;

::pgrx::pg_module_magic!(name, version);

fn fail(msg: String) -> ! {
    ereport!(
        ERROR,
        PgSqlErrorCode::ERRCODE_INVALID_PARAMETER_VALUE,
        format!("lingjiaoxiao: {msg}")
    );
}

fn ok<T>(r: error::Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(ParamError(m)) => fail(m),
    }
}

// =========================================================================
// Group A: Inspection, Fonts, Scan Pages & Watermark Diagnostics (4)
// =========================================================================

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_inspect(pdf: Vec<u8>) -> JsonB {
    JsonB(ok(inspect::pdf_inspect(&pdf)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_fonts(pdf: Vec<u8>) -> JsonB {
    JsonB(ok(inspect::pdf_fonts(&pdf)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_scan_pages(pdf: Vec<u8>) -> JsonB {
    JsonB(ok(inspect::pdf_scan_pages(&pdf)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_detect_watermarks(pdf: Vec<u8>) -> JsonB {
    JsonB(ok(inspect::pdf_detect_watermarks(&pdf)))
}

// =========================================================================
// Group B: Text Extraction, Cleaning & Structured KV Extraction (4)
// =========================================================================

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_extract_text(
    pdf: Vec<u8>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> String {
    ok(extract::pdf_extract_text(&pdf, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_extract_pages(
    pdf: Vec<u8>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> JsonB {
    JsonB(ok(extract::pdf_extract_pages(&pdf, &opts.0)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_clean_text(
    raw: &str,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> String {
    ok(extract::pdf_clean_text(raw, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_extract_kv(
    pdf: Vec<u8>,
    keys: Vec<Option<String>>,
) -> JsonB {
    JsonB(ok(extract::pdf_extract_kv(&pdf, &keys)))
}

// =========================================================================
// Group C: Watermark Stripping, Sanitization, Slicing & Merging (4)
// =========================================================================

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_strip_watermarks(
    pdf: Vec<u8>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(modify::pdf_strip_watermarks(&pdf, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_sanitize(
    pdf: Vec<u8>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(modify::pdf_sanitize(&pdf, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_slice(
    pdf: Vec<u8>,
    pages: Vec<Option<i32>>,
) -> Vec<u8> {
    ok(modify::pdf_slice(&pdf, &pages))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_merge(pdfs: pgrx::Array<'_, &[u8]>) -> Vec<u8> {
    let items: Vec<Option<Vec<u8>>> = pdfs.iter().map(|o| o.map(|b| b.to_vec())).collect();
    ok(modify::pdf_merge(&items))
}

// =========================================================================
// Group D: High-Quality PDF Generation, Baseniao Composition & Stamping (4)
// =========================================================================

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_from_text(
    title: &str,
    body: &str,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(compose::pdf_from_text(title, body, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_from_table(
    title: &str,
    headers: Vec<Option<String>>,
    rows: JsonB,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(compose::pdf_from_table(title, &headers, &rows.0, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_compose(
    doc: JsonB,
    images: default!(pgrx::Array<'_, &[u8]>, "'{}'::bytea[]"),
) -> Vec<u8> {
    let items: Vec<Option<Vec<u8>>> = images.iter().map(|o| o.map(|b| b.to_vec())).collect();
    ok(compose::pdf_compose(&doc.0, &items))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_pdf_stamp(
    pdf: Vec<u8>,
    label: &str,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(compose::pdf_stamp(&pdf, label, &opts.0))
}

// =========================================================================
// Rust Unit Tests (cargo test --lib)
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn make_sample_png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            let mut pixels = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    pixels.push(((x * 255) / w.max(1)) as u8);
                    pixels.push(((y * 255) / h.max(1)) as u8);
                    pixels.push(140);
                    pixels.push(255);
                }
            }
            writer.write_image_data(&pixels).expect("png data");
        }
        out
    }

    #[test]
    fn test_from_text_inspect_fonts_and_determinism() {
        let pdf1 = compose::pdf_from_text(
            "Quarterly Report",
            "Invoice ID: INV-2026-0042\nVendor: Taiwan Owl Labs\nAmount: $12,450.00\n\nAll systems operated normally.",
            &json!({"subtitle": "Q4 FY2026", "footer": "Internal Finance"}),
        )
        .expect("pdf_from_text");

        let pdf2 = compose::pdf_from_text(
            "Quarterly Report",
            "Invoice ID: INV-2026-0042\nVendor: Taiwan Owl Labs\nAmount: $12,450.00\n\nAll systems operated normally.",
            &json!({"subtitle": "Q4 FY2026", "footer": "Internal Finance"}),
        )
        .expect("pdf_from_text repeat");

        assert_eq!(pdf1, pdf2, "PDF generation must be 100% deterministic");

        let info = inspect::pdf_inspect(&pdf1).expect("inspect");
        assert_eq!(info["page_count"], 1);
        assert_eq!(info["text_pages"], 1);
        assert_eq!(info["scan_pages"], 0);
        assert_eq!(info["encrypted"], false);
        assert_eq!(info["metadata"]["title"], "Quarterly Report");
        assert_eq!(info["watermark_suspected"], false);

        let fonts = inspect::pdf_fonts(&pdf1).expect("fonts");
        assert!(fonts.as_array().unwrap().len() >= 2);

        let kv = extract::pdf_extract_kv(
            &pdf1,
            &[
                Some("Invoice ID".into()),
                Some("Vendor".into()),
                Some("Amount".into()),
                Some("Missing".into()),
            ],
        )
        .expect("extract_kv");
        assert_eq!(kv["Invoice ID"], "INV-2026-0042");
        assert_eq!(kv["Vendor"], "Taiwan Owl Labs");
        assert_eq!(kv["Amount"], "$12,450.00");
        assert!(kv["Missing"].is_null());
    }

    #[test]
    fn test_watermark_stamp_detect_and_strip_roundtrip() {
        let base = compose::pdf_from_text(
            "Board Briefing",
            "Section 1: Core revenue grew 28% YoY.\nSection 2: Operating margin reached 31.4%.",
            &json!({}),
        )
        .expect("base pdf");

        let stamped = compose::pdf_stamp(
            &base,
            "CONFIDENTIAL DRAFT",
            &json!({"position": "diagonal", "opacity": 0.20}),
        )
        .expect("stamp");

        let detected = inspect::pdf_detect_watermarks(&stamped).expect("detect");
        assert_eq!(detected["suspected"], true);
        assert!(detected["signal_count"].as_u64().unwrap() >= 2);

        let raw_text = extract::pdf_extract_text(&stamped, &json!({"strip_watermarks": false}))
            .expect("raw extract");
        assert!(raw_text.contains("CONFIDENTIAL DRAFT"));

        let clean_text =
            extract::pdf_extract_text(&stamped, &json!({})).expect("clean extract");
        assert!(!clean_text.contains("CONFIDENTIAL DRAFT"));
        assert!(clean_text.contains("Core revenue grew 28% YoY"));

        let stripped = modify::pdf_strip_watermarks(
            &stamped,
            &json!({"watermark_patterns": ["CONFIDENTIAL DRAFT"]}),
        )
        .expect("strip");

        let after_detect = inspect::pdf_detect_watermarks(&stripped).expect("detect after");
        assert_eq!(after_detect["suspected"], false);

        let after_text = extract::pdf_extract_text(&stripped, &json!({"strip_watermarks": false}))
            .expect("text after strip");
        assert!(!after_text.contains("CONFIDENTIAL DRAFT"));
        assert!(after_text.contains("Core revenue grew 28% YoY"));
        assert!(after_text.contains("Operating margin reached 31.4%"));
    }

    #[test]
    fn test_clean_text_noise_and_hyphens() {
        let noisy = "Hello\u{200B}  \u{3000}world!\r\nThis is a docu-\nment with\u{00AD} soft\u{FEFF} noise.\nCONFIDENTIAL\nKeep this line.";
        let cleaned = extract::pdf_clean_text(
            noisy,
            &json!({"watermark_patterns": ["CONFIDENTIAL"]}),
        )
        .expect("clean_text");
        assert_eq!(
            cleaned,
            "Hello world!\nThis is a document with soft noise.\nKeep this line."
        );
    }

    #[test]
    fn test_table_slice_merge_and_sanitize() {
        let rows: Vec<Value> = (1..=35)
            .map(|i| json!([format!("Item-{i:02}"), format!("Region {}", i % 4), format!("{:.1}%", i as f64 * 2.1)]))
            .collect();
        let table_pdf = compose::pdf_from_table(
            "Regional KPI Table",
            &[Some("Code".into()), Some("Region".into()), Some("Score".into())],
            &Value::Array(rows),
            &json!({"subtitle": "35 rows auto-paginated"}),
        )
        .expect("from_table");

        let info = inspect::pdf_inspect(&table_pdf).expect("inspect table");
        let pc = info["page_count"].as_u64().unwrap();
        assert!(pc >= 2, "35 rows should paginate across >=2 pages, got {pc}");

        let sliced = modify::pdf_slice(&table_pdf, &[Some(2), Some(1)]).expect("slice");
        let sinfo = inspect::pdf_inspect(&sliced).expect("inspect sliced");
        assert_eq!(sinfo["page_count"], 2);

        let merged = modify::pdf_merge(&[Some(table_pdf.clone()), Some(sliced)]).expect("merge");
        let minfo = inspect::pdf_inspect(&merged).expect("inspect merged");
        assert_eq!(minfo["page_count"].as_u64().unwrap(), pc + 2);

        let sanitized = modify::pdf_sanitize(&table_pdf, &json!({})).expect("sanitize");
        let san_info = inspect::pdf_inspect(&sanitized).expect("inspect sanitized");
        assert!(san_info["metadata"]["title"].is_null());
        assert!(san_info["metadata"]["producer"].is_null());

        let san_keep =
            modify::pdf_sanitize(&table_pdf, &json!({"keep_title": true})).expect("san keep");
        let sk_info = inspect::pdf_inspect(&san_keep).expect("inspect san keep");
        assert_eq!(sk_info["metadata"]["title"], "Regional KPI Table");
        assert!(sk_info["metadata"]["producer"].is_null());
    }

    #[test]
    fn test_compose_with_png_and_scan_pages() {
        let png = make_sample_png(160, 90);
        let doc_spec = json!({
            "title": "Baseniao x Lingjiaoxiao Integration",
            "subtitle": "Pure-Rust In-Database Charts + PDF Report",
            "footer": "Generated in PostgreSQL 19.0",
            "sections": [
                {"type": "callout", "title": "Executive Summary", "text": "Charts rendered by baseniao are embedded natively as FlateDecode RGB XObjects."},
                {"type": "heading", "text": "1. Visual Telemetry", "level": 1},
                {"type": "paragraph", "text": "Below is a real PNG chart embedded directly inside the PDF document."},
                {"type": "image", "image_index": 0, "width_pct": 85, "caption": "Figure 1: Embedded 160x90 PNG test chart"},
                {"type": "table", "headers": ["Metric", "Value"], "rows": [["Latency p95", "4.2 ms"], ["Throughput", "12,400/s"]]}
            ]
        });

        let composed = compose::pdf_compose(&doc_spec, &[Some(png)]).expect("compose");
        let info = inspect::pdf_inspect(&composed).expect("inspect composed");
        assert_eq!(info["page_count"], 1);
        assert_eq!(info["text_pages"], 1);

        let scan = inspect::pdf_scan_pages(&composed).expect("scan_pages");
        assert_eq!(scan["pages"][0]["image_count"], 1);
        assert_eq!(scan["pages"][0]["is_scan_only"], false);

        let stamped = compose::pdf_stamp(
            &composed,
            "VERIFIED ARCHIVE",
            &json!({"position": "footer", "include_sha256": true}),
        )
        .expect("stamp footer");
        let txt = extract::pdf_extract_text(&stamped, &json!({})).expect("extract stamped");
        assert!(txt.contains("VERIFIED ARCHIVE"));
        assert!(txt.contains("SHA256:"));
    }

    #[test]
    fn test_extract_pages_and_error_cases() {
        assert!(inspect::pdf_inspect(b"not a pdf").is_err());
        assert!(inspect::pdf_inspect(b"").is_err());
        assert!(modify::pdf_slice(b"not a pdf", &[Some(1)]).is_err());

        let p = compose::pdf_from_text("T", "Line 1\nLine 2", &json!({})).unwrap();
        assert!(modify::pdf_slice(&p, &[]).is_err());
        assert!(modify::pdf_slice(&p, &[Some(0)]).is_err());
        assert!(modify::pdf_slice(&p, &[Some(99)]).is_err());
        assert!(modify::pdf_merge(&[]).is_err());
        assert!(compose::pdf_stamp(&p, "  ", &json!({})).is_err());

        let pages = extract::pdf_extract_pages(&p, &json!({})).expect("extract_pages");
        assert_eq!(pages.as_array().unwrap().len(), 1);
        assert!(pages[0]["char_count"].as_u64().unwrap() > 10);
    }

    #[test]
    fn test_multipage_watermark_strip_and_header_footer() {
        let body = (1..=60)
            .map(|i| format!("Paragraph {i}: Quarterly telemetry line for regional audit verification."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let base = compose::pdf_from_text(
            "Multi-Page Audit Log",
            &body,
            &json!({"footer": "CONFIDENTIAL INTERNAL AUDIT"}),
        )
        .expect("multi-page base");

        let b_info = inspect::pdf_inspect(&base).expect("inspect base");
        assert!(b_info["page_count"].as_u64().unwrap() >= 2);

        let wm = compose::pdf_stamp(
            &base,
            "SAMPLE DO NOT DISTRIBUTE",
            &json!({"position": "diagonal", "opacity": 0.22}),
        )
        .expect("stamp multipage");

        let det = inspect::pdf_detect_watermarks(&wm).expect("detect multipage");
        assert_eq!(det["suspected"], true);
        assert!(det["pages_affected"].as_array().unwrap().len() >= 2);

        let stripped = modify::pdf_strip_watermarks(&wm, &json!({})).expect("strip multipage");
        let det_after = inspect::pdf_detect_watermarks(&stripped).expect("detect after");
        assert_eq!(det_after["suspected"], false);

        // Determinism check on strip_watermarks
        let stripped2 = modify::pdf_strip_watermarks(&wm, &json!({})).expect("strip repeat");
        assert_eq!(stripped, stripped2);

        // Header/footer stripping on extract_pages
        let pages_hf = extract::pdf_extract_pages(
            &stripped,
            &json!({"strip_headers_footers": true}),
        )
        .expect("extract_pages hf");
        let p0_text = pages_hf[0]["text"].as_str().unwrap();
        assert!(p0_text.contains("Paragraph 1:"));
    }

    #[test]
    fn test_rgba_transparent_png_and_scan_only_detection() {
        // Build a 16x16 RGBA PNG with partial transparency so SMask path is exercised
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 16, 16);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let mut px = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16 {
                for x in 0..16 {
                    px.push((x * 16) as u8);
                    px.push((y * 16) as u8);
                    px.push(200);
                    px.push(if x < 8 { 128 } else { 255 });
                }
            }
            writer.write_image_data(&px).unwrap();
        }

        let doc_spec = json!({
            "title": "Alpha PNG Test",
            "page_numbers": false,
            "sections": [
                {"type": "image", "image_index": 0, "width_pct": 50, "caption": "Semi-transparent overlay"}
            ]
        });
        let pdf = compose::pdf_compose(&doc_spec, &[Some(png_bytes.clone())]).expect("compose rgba");
        let info = inspect::pdf_inspect(&pdf).expect("inspect rgba");
        assert_eq!(info["page_count"], 1);

        // Also build a pure scan-only PDF (1 image XObject, 0 text operators)
        let mut scan_doc = lopdf::Document::with_version("1.4");
        let pages_id = scan_doc.new_object_id();
        let mut im_dict = lopdf::Dictionary::new();
        im_dict.set("Type", lopdf::Object::Name(b"XObject".to_vec()));
        im_dict.set("Subtype", lopdf::Object::Name(b"Image".to_vec()));
        im_dict.set("Width", lopdf::Object::Integer(2));
        im_dict.set("Height", lopdf::Object::Integer(2));
        im_dict.set("ColorSpace", lopdf::Object::Name(b"DeviceRGB".to_vec()));
        im_dict.set("BitsPerComponent", lopdf::Object::Integer(8));
        let im_id = scan_doc.add_object(lopdf::Object::Stream(lopdf::Stream::new(
            im_dict,
            vec![255; 12],
        )));
        let mut xobjs = lopdf::Dictionary::new();
        xobjs.set("Im0", lopdf::Object::Reference(im_id));
        let mut res = lopdf::Dictionary::new();
        res.set("XObject", lopdf::Object::Dictionary(xobjs));
        let content_id = scan_doc.add_object(lopdf::Object::Stream(lopdf::Stream::new(
            lopdf::Dictionary::new(),
            b"q 500 0 0 700 40 60 cm /Im0 Do Q".to_vec(),
        )));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set("Resources", lopdf::Object::Dictionary(res));
        page.set("Contents", lopdf::Object::Reference(content_id));
        let pid = scan_doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Kids", lopdf::Object::Array(vec![lopdf::Object::Reference(pid)]));
        pages.set("Count", lopdf::Object::Integer(1));
        scan_doc.objects.insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut cat = lopdf::Dictionary::new();
        cat.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", lopdf::Object::Reference(pages_id));
        let cid = scan_doc.add_object(lopdf::Object::Dictionary(cat));
        scan_doc.trailer.set("Root", lopdf::Object::Reference(cid));
        let mut scan_bytes = Vec::new();
        scan_doc.save_to(&mut scan_bytes).unwrap();

        let scan_res = inspect::pdf_scan_pages(&scan_bytes).expect("scan_pages");
        assert_eq!(scan_res["scan_only_count"], 1);
        assert_eq!(scan_res["pages"][0]["is_scan_only"], true);
        assert_eq!(scan_res["pages"][0]["recommend_ocr"], true);
        assert_eq!(scan_res["recommend_ocr_pages"][0], 1);
    }

}
