//! 領角鴞 (lingjiaoxiao) 0.1.1 — PostgreSQL 19 pgrx Extension Wrapper.
//!
//! Thin `#[pg_extern(immutable, parallel_safe)]` wrapper delegating 100% of PDF logic
//! to `lingjiaoxiao-core` and mapping `LingjiaoxiaoError` to SQLSTATE 22023.

use lingjiaoxiao_core::{
    compose,
    error::{LingjiaoxiaoError, Result},
    extract, inspect, modify,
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
    }
}
