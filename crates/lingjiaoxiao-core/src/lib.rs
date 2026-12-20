//! 領角鴞 (lingjiaoxiao-core) 0.1.1 — Pure-Rust PDF Inspection, Extraction, Watermark Stripping & Composition Core.
//!
//! Zero `pgrx` and zero C/FFI dependencies. Shared 100% identically by:
//!   - `lingjiaoxiao` (PostgreSQL 19 `pgrx` extension)
//!   - `lingjiaoxiao-cli` (standalone `lingjiaoxiao` CLI with `batch` directory mode)
//!
//! 16 deterministic pure functions:
//!   - Group A: pdf_inspect, pdf_fonts, pdf_scan_pages, pdf_detect_watermarks
//!   - Group B: pdf_extract_text, pdf_extract_pages, pdf_clean_text, pdf_extract_kv
//!   - Group C: pdf_strip_watermarks, pdf_sanitize, pdf_slice, pdf_merge
//!   - Group D: pdf_from_text, pdf_from_table, pdf_compose, pdf_stamp

pub mod cmap;
pub mod compose;
pub mod error;
pub mod excel;
pub mod extract;
pub mod inspect;
pub mod modify;
pub mod pdf_util;

pub use compose::{pdf_compose, pdf_from_table, pdf_from_text, pdf_stamp};
pub use error::{LingjiaoxiaoError, ParamError, Result};
pub use extract::{pdf_clean_text, pdf_extract_kv, pdf_extract_pages, pdf_extract_text};
pub use inspect::{pdf_detect_watermarks, pdf_fonts, pdf_inspect, pdf_scan_pages};
pub use excel::{
    csv_clean, xlsx_compose, xlsx_diff, xlsx_from_json, xlsx_inspect, xlsx_merge, xlsx_read_sheet,
    xlsx_to_csv,
};
pub use modify::{pdf_merge, pdf_sanitize, pdf_slice, pdf_strip_watermarks};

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


    #[test]
    fn test_tounicode_cmap_bfchar_bfrange_and_nul_strip() {
        let cmap_src = br#"
/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
1 begincodespacerange
<00> <FF>
<0000> <FFFF>
endcodespacerange
3 beginbfchar
<01> <0048>
<02> <00000069>
<0020> <D83DDE00>
endbfchar
2 beginbfrange
<03> <05> <0061>
<06> <08> [<0058> <0059> <005A>]
endbfrange
endcmap
"#;
        let cmap = cmap::ToUnicodeCMap::parse(cmap_src);
        assert_eq!(cmap.single_byte.get(&0x01).map(String::as_str), Some("H"));
        assert_eq!(cmap.single_byte.get(&0x02).map(String::as_str), Some("i"));
        assert_eq!(cmap.single_byte.get(&0x03).map(String::as_str), Some("a"));
        assert_eq!(cmap.single_byte.get(&0x04).map(String::as_str), Some("b"));
        assert_eq!(cmap.single_byte.get(&0x05).map(String::as_str), Some("c"));
        assert_eq!(cmap.single_byte.get(&0x06).map(String::as_str), Some("X"));
        assert_eq!(cmap.single_byte.get(&0x07).map(String::as_str), Some("Y"));
        assert_eq!(cmap.single_byte.get(&0x08).map(String::as_str), Some("Z"));
        assert_eq!(cmap.two_byte.get(&0x0020).map(String::as_str), Some("😀"));

        // Verify NUL bytes are never emitted
        let decoded = cmap.decode_with_fallback(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08], |_| None);
        assert_eq!(decoded, "HiabcXYZ");
        assert!(!decoded.contains('\0'));
    }

    #[test]
    fn test_content_stream_concat_and_operator_serialization() {
        // 1. Two separate /Contents streams ending in Q and starting with Q must not merge into QQ
        let mut doc = lopdf::Document::with_version("1.4");
        let s1 = doc.add_object(lopdf::Object::Stream(lopdf::Stream::new(
            lopdf::Dictionary::new(),
            b"q 1 0 0 1 0 0 cm q Q".to_vec(),
        )));
        let s2 = doc.add_object(lopdf::Object::Stream(lopdf::Stream::new(
            lopdf::Dictionary::new(),
            b"Q BT ET".to_vec(),
        )));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set(
            "Contents",
            lopdf::Object::Array(vec![
                lopdf::Object::Reference(s1),
                lopdf::Object::Reference(s2),
            ]),
        );
        let pid = doc.add_object(lopdf::Object::Dictionary(page));

        let raw = pdf_util::get_page_content_safe(&doc, pid);
        let decoded = lopdf::content::Content::decode(&raw).expect("decode multi-stream");
        let ops: Vec<&str> = decoded.operations.iter().map(|o| o.operator.as_str()).collect();
        assert_eq!(ops, vec!["q", "cm", "q", "Q", "Q", "BT", "ET"]);
        assert!(!ops.contains(&"QQ"));

        // 2. Serializing consecutive Q operators must separate them with newline (never QQ)
        let encoded = pdf_util::encode_operations_safe(&decoded.operations).expect("encode ops");
        let encoded_str = String::from_utf8_lossy(&encoded);
        assert!(!encoded_str.contains("QQ"), "encoded stream must never contain QQ: {encoded_str}");
        assert!(encoded_str.contains("Q\nQ"), "consecutive Q must be separated by newline: {encoded_str}");
    }

    #[test]
    fn test_nul_metadata_and_encrypted_pdf_rejection() {
        // 1. NUL bytes in PDF metadata strings must be stripped cleanly for PostgreSQL jsonb/text
        let mut doc = lopdf::Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        let pid = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Kids", lopdf::Object::Array(vec![lopdf::Object::Reference(pid)]));
        pages.set("Count", lopdf::Object::Integer(1));
        doc.objects.insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut cat = lopdf::Dictionary::new();
        cat.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", lopdf::Object::Reference(pages_id));
        let cid = doc.add_object(lopdf::Object::Dictionary(cat));
        doc.trailer.set("Root", lopdf::Object::Reference(cid));

        let mut info = lopdf::Dictionary::new();
        info.set(
            "Title",
            lopdf::Object::String(b"Safe\0Title\0Text".to_vec(), lopdf::StringFormat::Literal),
        );
        let info_id = doc.add_object(lopdf::Object::Dictionary(info));
        doc.trailer.set("Info", lopdf::Object::Reference(info_id));

        let mut pdf_bytes = Vec::new();
        doc.save_to(&mut pdf_bytes).unwrap();
        let inspected = inspect::pdf_inspect(&pdf_bytes).expect("inspect with NUL metadata");
        assert_eq!(inspected["metadata"]["title"], "SafeTitleText");
        assert_eq!(inspected["encrypted"], false);

        // 2. An encrypted PDF whose /Encrypt dictionary cannot be decrypted with "" must fail cleanly
        let mut enc_dict = lopdf::Dictionary::new();
        enc_dict.set("Filter", lopdf::Object::Name(b"Standard".to_vec()));
        enc_dict.set("V", lopdf::Object::Integer(2));
        enc_dict.set("R", lopdf::Object::Integer(3));
        enc_dict.set("Length", lopdf::Object::Integer(128));
        enc_dict.set("P", lopdf::Object::Integer(-4));
        enc_dict.set("O", lopdf::Object::String(vec![0xAA; 32], lopdf::StringFormat::Hexadecimal));
        enc_dict.set("U", lopdf::Object::String(vec![0xBB; 32], lopdf::StringFormat::Hexadecimal));
        let enc_id = doc.add_object(lopdf::Object::Dictionary(enc_dict));
        doc.trailer.set("Encrypt", lopdf::Object::Reference(enc_id));
        let mut enc_bytes = Vec::new();
        doc.save_to(&mut enc_bytes).unwrap();

        let err = inspect::pdf_inspect(&enc_bytes).expect_err("must reject password-locked PDF");
        assert!(
            err.0.contains("encrypted") && err.0.contains("password"),
            "unexpected error message: {}",
            err.0
        );
    }


    #[test]
    fn test_v020_strict_opts_validation_unknown_key() {
        let pdf = pdf_from_text("Opts Test", "Body text", &json!({})).expect("pdf");
        let err = pdf_strip_watermarks(&pdf, &json!({"patterns": ["secret"]}))
            .expect_err("unknown key 'patterns' must error");
        assert!(
            err.0.contains("unknown option 'patterns'")
                && err.0.contains("did you mean 'watermark_patterns'?"),
            "unexpected error: {}",
            err.0
        );
    }

    #[test]
    fn test_v020_landscape_90deg_text_preserved_while_45deg_and_low_alpha_stripped() {
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let gs_low_id = doc.add_object(dictionary! {
            "Type" => "ExtGState",
            "ca" => 0.15_f32,
            "CA" => 0.15_f32,
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "ExtGState" => dictionary! { "GSlow" => gs_low_id },
        });

        // Synthetic page with:
        // 1) 90-degree rotated landscape Exhibit table text: Tm [0 1 -1 0 120 100]
        // 2) 45-degree diagonal watermark: Tm [0.707 0.707 -0.707 0.707 200 300]
        // 3) low-alpha horizontal watermark using /GSlow
        let stream_src = concat!(
            "BT /F1 12 Tf 0 1 -1 0 120 100 Tm (EXHIBIT 1 REVENUE TABLE 2026) Tj ET
",
            "BT /F1 36 Tf 0.707 0.707 -0.707 0.707 200 300 Tm (CONFIDENTIAL DIAGONAL) Tj ET
",
            "q /GSlow gs BT /F1 24 Tf 1 0 0 1 100 500 Tm (LOW ALPHA WATERMARK) Tj ET Q
",
        );
        let content_id = doc.add_object(Stream::new(dictionary! {}, stream_src.as_bytes().to_vec()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut raw = Vec::new();
        doc.save_to(&mut raw).expect("save synthetic pdf");

        let stripped = pdf_strip_watermarks(&raw, &json!({})).expect("strip");
        let text = pdf_extract_text(&stripped, &json!({"strip_watermarks": false})).expect("extract");
        assert!(
            text.contains("EXHIBIT 1 REVENUE TABLE 2026"),
            "90-deg landscape table text must be preserved, got: {text:?}"
        );
        assert!(
            !text.contains("CONFIDENTIAL DIAGONAL"),
            "45-deg diagonal watermark must be stripped, got: {text:?}"
        );
        assert!(
            !text.contains("LOW ALPHA WATERMARK"),
            "low-alpha watermark must be stripped, got: {text:?}"
        );
    }

    #[test]
    fn test_v020_form_xobject_pattern_stripping() {
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });

        let wm_form_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 400.into(), 50.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            },
            b"BT /F1 9 Tf 1 0 0 1 10 10 Tm (DO NOT DISTRIBUTE FOOTER) Tj ET
".to_vec(),
        ));
        let keep_form_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 400.into(), 50.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            },
            b"BT /F1 10 Tf 1 0 0 1 10 10 Tm (OFFICIAL LAB SEAL) Tj ET
".to_vec(),
        ));

        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! {
                "FmWm" => wm_form_id,
                "FmKeep" => keep_form_id,
            },
        });
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 12 Tf 1 0 0 1 50 700 Tm (MAIN BODY CONTENT) Tj ET
/FmWm Do
/FmKeep Do
".to_vec(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut raw = Vec::new();
        doc.save_to(&mut raw).expect("save");

        let stripped = pdf_strip_watermarks(
            &raw,
            &json!({"watermark_patterns": ["do not distribute"]}),
        )
        .expect("strip");

        let reloaded = Document::load_mem(&stripped).expect("reload");
        let mut saw_wm = false;
        let mut saw_keep = false;
        for obj in reloaded.objects.values() {
            if let Object::Stream(st) = obj {
                let bytes = st.decompressed_content().unwrap_or_else(|_| st.content.clone());
                let s = String::from_utf8_lossy(&bytes);
                if s.contains("DO NOT DISTRIBUTE FOOTER") {
                    saw_wm = true;
                }
                if s.contains("OFFICIAL LAB SEAL") {
                    saw_keep = true;
                }
            }
        }
        assert!(!saw_wm, "matching Form XObject BT block must be stripped");
        assert!(saw_keep, "non-matching Form XObject must be preserved");
    }

    #[test]
    fn test_v020_excel_and_csv_suite() {
        // 1. xlsx_from_json + inspect + read_sheet + to_csv
        let rows = json!([
            {"station": "台北站", "temp_c": 24.5, "ok": true},
            {"station": "台中站", "temp_c": 26.0, "ok": true},
            {"station": "高雄站", "temp_c": 28.5, "ok": false}
        ]);
        let xlsx1 = xlsx_from_json(&rows, &json!({"sheet_name": "Stations", "title": "監測報表"}))
            .expect("from_json");
        let xlsx1_dup = xlsx_from_json(&rows, &json!({"sheet_name": "Stations", "title": "監測報表"}))
            .expect("from_json dup");
        assert_eq!(xlsx1, xlsx1_dup, "xlsx_from_json must be deterministic");

        let info = xlsx_inspect(&xlsx1).expect("inspect");
        assert_eq!(info["sheet_count"], 1);
        assert_eq!(info["sheet_names"][0], "Stations");

        let csv = xlsx_to_csv(&xlsx1, None, &json!({})).expect("to_csv");
        assert!(csv.contains("台北站") && csv.contains("24.5"));

        // 2. csv_clean with Big5 bytes
        let (big5_bytes, _, _) = encoding_rs::BIG5.encode("站點,溫度,狀態
台北站,24.5,正常
台中站,26.0,正常
");
        let cleaned = csv_clean(&big5_bytes, &json!({})).expect("csv_clean big5");
        assert_eq!(cleaned["detected_encoding"], "big5");
        assert_eq!(cleaned["row_count"], 2);
        assert_eq!(cleaned["rows"][0]["站點"], "台北站");

        // 3. xlsx_compose with embedded PNG
        let png_1x1 = {
            let mut buf = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut buf, 2, 2);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().expect("png hdr");
                writer.write_image_data(&[15, 118, 110, 255].repeat(4)).expect("png data");
            }
            buf
        };
        let composed = xlsx_compose(
            &json!({
                "title": "Monthly Summary",
                "sheets": [{
                    "name": "KPI",
                    "title": "2026-12 Report",
                    "kpis": [{"label": "Pass Rate", "value": "99.4%", "delta": "+0.6%"}],
                    "headers": ["Station", "Score"],
                    "rows": [["Taipei", 98], ["Taichung", 99]],
                    "images": [{"image_index": 0, "row": 8, "col": 0}]
                }]
            }),
            &[Some(png_1x1)],
        )
        .expect("compose");
        assert!(composed.len() > 1000);

        // 4. xlsx_merge + xlsx_diff
        let rows_b = json!([
            {"station": "台北站", "temp_c": 25.0, "ok": true},
            {"station": "台中站", "temp_c": 26.0, "ok": true},
            {"station": "高雄站", "temp_c": 28.5, "ok": false}
        ]);
        let xlsx2 = xlsx_from_json(&rows_b, &json!({"sheet_name": "Stations", "title": "監測報表"}))
            .expect("from_json b");
        let diff = xlsx_diff(&xlsx1, &xlsx2, None).expect("diff");
        assert_eq!(diff["identical"], false);
        assert_eq!(diff["summary"]["changed"], 1);
        assert_eq!(diff["changes"][0]["cell"], "C3");

        let merged = xlsx_merge(&[Some(xlsx1), Some(xlsx2)], &json!({})).expect("merge");
        let minfo = xlsx_inspect(&merged).expect("merge inspect");
        assert_eq!(minfo["sheet_count"], 2);
        assert_eq!(minfo["sheet_names"], json!(["Stations", "Stations_2"]));
    }
}
