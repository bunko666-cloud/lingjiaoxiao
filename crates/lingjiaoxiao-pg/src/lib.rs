//! 領角鴞 (lingjiaoxiao) 0.2.0 — PostgreSQL 19 pgrx Extension Wrapper.
//!
//! Thin \`#[pg_extern(immutable, parallel_safe)]\` wrapper delegating 100% of PDF & Excel/CSV
//! logic to \`lingjiaoxiao-core\` and mapping \`LingjiaoxiaoError\` to SQLSTATE 22023.

use lingjiaoxiao_core::{
    compose,
    error::{LingjiaoxiaoError, Result},
    excel, extract, inspect, modify,
};
use pgrx::prelude::*;
use pgrx::JsonB;

::pgrx::pg_module_magic!(name, version);

fn fail(msg: String) -> ! {
    ereport!(
        ERROR,
        PgSqlErrorCode::ERRCODE_INVALID_PARAMETER_VALUE,
        format!("lingjiaoxiao: {msg}")
    );
}

fn ok<T>(r: Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(LingjiaoxiaoError(m)) => fail(m),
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
// Group E: Pure-Rust Excel (.xlsx) & CSV Suite (8)
// =========================================================================

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_inspect(xlsx: Vec<u8>) -> JsonB {
    JsonB(ok(excel::xlsx_inspect(&xlsx)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_read_sheet(
    xlsx: Vec<u8>,
    sheet_name: default!(Option<&str>, "NULL"),
    opts: default!(JsonB, "'{}'::jsonb"),
) -> JsonB {
    JsonB(ok(excel::xlsx_read_sheet(&xlsx, sheet_name, &opts.0)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_to_csv(
    xlsx: Vec<u8>,
    sheet_name: default!(Option<&str>, "NULL"),
    opts: default!(JsonB, "'{}'::jsonb"),
) -> String {
    ok(excel::xlsx_to_csv(&xlsx, sheet_name, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_csv_clean(
    raw: Vec<u8>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> JsonB {
    JsonB(ok(excel::csv_clean(&raw, &opts.0)))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_from_json(
    rows: JsonB,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    ok(excel::xlsx_from_json(&rows.0, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_compose(
    spec: JsonB,
    images: default!(pgrx::Array<'_, &[u8]>, "'{}'::bytea[]"),
) -> Vec<u8> {
    let items: Vec<Option<Vec<u8>>> = images.iter().map(|o| o.map(|b| b.to_vec())).collect();
    ok(excel::xlsx_compose(&spec.0, &items))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_merge(
    workbooks: pgrx::Array<'_, &[u8]>,
    opts: default!(JsonB, "'{}'::jsonb"),
) -> Vec<u8> {
    let items: Vec<Option<Vec<u8>>> = workbooks.iter().map(|o| o.map(|b| b.to_vec())).collect();
    ok(excel::xlsx_merge(&items, &opts.0))
}

#[pg_extern(immutable, parallel_safe)]
fn lingjiaoxiao_xlsx_diff(
    xlsx_a: Vec<u8>,
    xlsx_b: Vec<u8>,
    sheet_name: default!(Option<&str>, "NULL"),
) -> JsonB {
    JsonB(ok(excel::xlsx_diff(&xlsx_a, &xlsx_b, sheet_name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_pg_wrapper_delegates_to_core() {
        let pdf = compose::pdf_from_text("PG Wrapper", "Hello from lingjiaoxiao-core", &json!({}))
            .expect("from_text");
        let info = inspect::pdf_inspect(&pdf).expect("inspect");
        assert_eq!(info["page_count"], 1);

        let xlsx = excel::xlsx_from_json(&json!([{"a": 1, "b": "ok"}]), &json!({}))
            .expect("xlsx_from_json");
        let xinfo = excel::xlsx_inspect(&xlsx).expect("xlsx_inspect");
        assert_eq!(xinfo["sheet_count"], 1);
    }
}
