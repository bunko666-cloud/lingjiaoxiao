# 領角鴞 (`lingjiaoxiao`) v0.2.0 — Pure-Rust In-Database PDF & Excel/CSV Suite for PostgreSQL 19 + Standalone CLI

<p align="center">
  <img src="assets/logo.jpg" alt="lingjiaoxiao (領角鴞) logo" width="220" />
</p>

**領角鴞 (`lingjiaoxiao`)** is the 15th member of the Taiwan Wildlife PostgreSQL Extension family: a **pure-Rust, zero-C-dependency** workspace (`lingjiaoxiao-core` + `lingjiaoxiao-pg` via `pgrx 0.19.5` + standalone `lingjiaoxiao` CLI) that brings **PDF inspection, text extraction, watermark removal, sanitization, composition** and **Excel (`.xlsx`) / CSV repair, styled generation, merging & diffing** directly inside PostgreSQL 19 memory — close to the data, with zero external Python/Java/LibreOffice microservices.

---

## What Is New in `v0.2.0`

- **Group E — Pure-Rust Excel (`.xlsx`) & CSV Suite (8 new functions, 24 total)**: powered by `calamine` + `rust_xlsxwriter` + `encoding_rs`, adding workbook inspection, sheet reading, RFC 4180 CSV export, Big5 / UTF-8 BOM / UTF-16 / Windows-1252 auto-detection & repair, styled CJK-aware `.xlsx` generation, multi-sheet workbook composition with embedded `baseniao v0.2.0` PNG charts & TWQR codes, workbook merging, and A1-coordinate cell-level diffing.
- **90° / 270° Landscape Exhibit & Table Protection**: normalized `Tm` text-matrix rotation checks in `modify`, `inspect`, and `extract` so axis-aligned 90°/270° landscape tables are preserved 100% while true diagonal watermarks (30°/45°/60°) and low-alpha layers are stripped.
- **Form XObject Pattern Scanning**: `watermark_patterns` now scans both page content streams and nested Form XObjects (`/Subtype /Form`), removing matching `BT ... ET` blocks while preserving non-matching Form XObjects untouched.
- **Strict `--opts` Key Validation & Repeatable `-p` / `--pattern` CLI Flag**: unknown JSON option keys immediately raise SQLSTATE `22023` with a helpful suggestion (for example `unknown option 'patterns' (did you mean 'watermark_patterns'?)`), and CLI users can pass `-p` / `--pattern` directly on `strip-watermarks` and `batch strip-watermarks`.
- **Extended Standalone CLI & Parallel `batch`**: adds `xlsx-inspect`, `xlsx-read`, `xlsx-to-csv`, `csv-clean`, `xlsx-from-json`, `xlsx-diff`, and `batch` actions for `xlsx-inspect`, `xlsx-to-csv`, and `csv-clean`.

---

## Complete Function Matrix (24 `IMMUTABLE` + `PARALLEL SAFE` Functions)

### Group A — PDF Inspection & Watermark Diagnostics (4)
1. `lingjiaoxiao_pdf_inspect(pdf bytea) -> jsonb`
2. `lingjiaoxiao_pdf_fonts(pdf bytea) -> jsonb`
3. `lingjiaoxiao_pdf_scan_pages(pdf bytea) -> jsonb`
4. `lingjiaoxiao_pdf_detect_watermarks(pdf bytea) -> jsonb`

### Group B — PDF Text Extraction & Cleaning (4)
5. `lingjiaoxiao_pdf_extract_text(pdf bytea, opts jsonb DEFAULT '{}') -> text`
6. `lingjiaoxiao_pdf_extract_pages(pdf bytea, opts jsonb DEFAULT '{}') -> jsonb`
7. `lingjiaoxiao_pdf_clean_text(raw text, opts jsonb DEFAULT '{}') -> text`
8. `lingjiaoxiao_pdf_extract_kv(pdf bytea, keys text[]) -> jsonb`

### Group C — PDF Watermark Stripping, Sanitization, Slicing & Merging (4)
9. `lingjiaoxiao_pdf_strip_watermarks(pdf bytea, opts jsonb DEFAULT '{}') -> bytea`
10. `lingjiaoxiao_pdf_sanitize(pdf bytea, opts jsonb DEFAULT '{}') -> bytea`
11. `lingjiaoxiao_pdf_slice(pdf bytea, pages integer[]) -> bytea`
12. `lingjiaoxiao_pdf_merge(pdfs bytea[]) -> bytea`

### Group D — PDF Generation, `baseniao` Composition & Stamping (4)
13. `lingjiaoxiao_pdf_from_text(title text, body text, opts jsonb DEFAULT '{}') -> bytea`
14. `lingjiaoxiao_pdf_from_table(title text, headers text[], rows jsonb, opts jsonb DEFAULT '{}') -> bytea`
15. `lingjiaoxiao_pdf_compose(doc jsonb, images bytea[] DEFAULT '{}') -> bytea`
16. `lingjiaoxiao_pdf_stamp(pdf bytea, label text, opts jsonb DEFAULT '{}') -> bytea`

### Group E — Pure-Rust Excel (`.xlsx`) & CSV Suite (8)
17. `lingjiaoxiao_xlsx_inspect(xlsx bytea) -> jsonb`
18. `lingjiaoxiao_xlsx_read_sheet(xlsx bytea, sheet_name text DEFAULT NULL, opts jsonb DEFAULT '{}') -> jsonb`
19. `lingjiaoxiao_xlsx_to_csv(xlsx bytea, sheet_name text DEFAULT NULL, opts jsonb DEFAULT '{}') -> text`
20. `lingjiaoxiao_csv_clean(raw bytea, opts jsonb DEFAULT '{}') -> jsonb`
21. `lingjiaoxiao_xlsx_from_json(rows jsonb, opts jsonb DEFAULT '{}') -> bytea`
22. `lingjiaoxiao_xlsx_compose(spec jsonb, images bytea[] DEFAULT '{}') -> bytea`
23. `lingjiaoxiao_xlsx_merge(workbooks bytea[], opts jsonb DEFAULT '{}') -> bytea`
24. `lingjiaoxiao_xlsx_diff(xlsx_a bytea, xlsx_b bytea, sheet_name text DEFAULT NULL) -> jsonb`

---

## Cross-Extension Example: `baseniao v0.2.0` × `lingjiaoxiao v0.2.0`

Compose a styled Excel executive report in a single SQL statement with KPI cards, auto-fitted CJK columns, a `baseniao` PNG bar chart, and a `baseniao` TWQR payment code:

```sql
SELECT lingjiaoxiao_xlsx_compose(
  '{
    "title": "2026-12 Executive Report",
    "accent_color": "#0F766E",
    "sheets": [{
      "name": "Executive",
      "title": "Monthly Monitoring & Billing",
      "kpis": [
        {"label": "Stations", "value": "3", "delta": "+1"},
        {"label": "Avg Temp", "value": "26.3 C", "delta": "+0.4 C"}
      ],
      "headers": ["Station", "Temp C", "Status"],
      "rows": [["Taipei", 24.5, "OK"], ["Taichung", 26.0, "OK"], ["Kaohsiung", 28.5, "WARN"]],
      "images": [
        {"image_index": 0, "row": 11, "col": 0, "scale": 0.65},
        {"image_index": 1, "row": 11, "col": 5, "scale": 0.65}
      ]
    }]
  }'::jsonb,
  ARRAY[
    baseniao_svg_to_png(baseniao_bar_svg(ARRAY['Taipei','Taichung','Kaohsiung'], ARRAY[24.5, 26.0, 28.5], '{"title":"Station Temp"}'::jsonb), 2.0),
    baseniao_twqr_png('004', '123456789012', 1680, 'LAB-2026-12', '{}'::jsonb)
  ]
);
```

---

## Verified PG 19.0 & CLI Benchmarks (`v0.2.0`)

- **`pg_proc` audit**: 24/24 functions `IMMUTABLE` + `PARALLEL SAFE`; `ALTER EXTENSION lingjiaoxiao UPDATE TO '0.2.0'` verified (16 → 24 functions).
- **PG 19.0 Parallel Query (1,000 rows `lingjiaoxiao_xlsx_from_json`)**: **117.820 ms** (4 workers) vs **451.595 ms** (single worker) — **3.83× speedup**.
- **Cross-extension zip media audit**: `lingjiaoxiao_xlsx_compose` with `baseniao v0.2.0` PNG chart + TWQR verified `xl/media/image1.png` and `xl/media/image2.png` inside the generated `.xlsx`.
- **CLI vs PG 19.0 bit-identity**: 100% identical SHA-256 on both `.xlsx` and `.pdf` outputs.
- **Standalone CLI `batch` (200 synthetic files, 8 threads)**: `xlsx-to-csv` **6 ms**, `csv-clean` (Big5 → UTF-8) **5 ms**, `strip-watermarks -p` **13 ms**.

---

## Standalone CLI & Releases

Pre-built binaries for macOS (`arm64`, `x86_64`) and Linux (`x86_64`) are published on [GitHub Releases](https://github.com/bunko666-cloud/lingjiaoxiao/releases). Full CLI recipes are in [`docs/CLI_GUIDE.md`](docs/CLI_GUIDE.md).

## License

Apache-2.0
