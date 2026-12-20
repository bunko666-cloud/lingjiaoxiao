# 領角鴞 lingjiaoxiao (v0.1.0)

<p align="center">
  <img src="assets/logo.jpg" alt="領角鴞 lingjiaoxiao logo" width="240" />
</p>

**領角鴞（`lingjiaoxiao`，*Otus lettia*）** 是台灣野生動物 PostgreSQL 擴充家族的第 15 號成員：一款專為 PostgreSQL 19 打造的**純 Rust 記憶體內 PDF 解析、文字清洗、浮水印偵測與移除、淨化與原生成頁（含內嵌 PNG 圖表）擴充套件**（`pgrx 0.19.5` + `lopdf` + `png` + `flate2`，零外部 C 函式庫依賴）。

**lingjiaoxiao (Collared Scops Owl)** is member #15 of the Taiwan Wildlife PostgreSQL Extension family: a **pure-Rust in-database PDF inspection, text extraction & cleaning, watermark detection & object-tree stripping, metadata sanitization, and native PDF composition extension** for PostgreSQL 19.

---

## Why Rust-Only (No Portable PL/pgSQL Twin)

Just like member #14 **八色鳥 (`baseniao`)**, `lingjiaoxiao 0.1.0` is intentionally a **Rust-only native extension** with no PL/pgSQL portable twin:

- **Binary PDF object trees & FlateDecode streams**: Parsing cross-reference tables, indirect object graphs, content-stream operators, and zlib-compressed image XObjects belongs in memory-safe native Rust (`lopdf` + `flate2` + `png`), not procedural SQL.
- **Keep computation next to the data**: Instead of serializing thousands of `bytea` PDF blobs out of PostgreSQL into Python/Node microservices and writing them back, every `lingjiaoxiao` function runs directly inside PostgreSQL memory as a deterministic pure function (`IMMUTABLE STRICT PARALLEL SAFE`).
- **Seamless pipeline with `baseniao`**: Combine `baseniao` (in-database SVG/PNG charting) and `lingjiaoxiao` (in-database PDF composition) in a single SQL query to produce print-ready, chart-embedded PDF reports directly from relational tables.

---

## 16 Public Functions (`IMMUTABLE STRICT PARALLEL SAFE`)

All 16 functions are verified in `pg_proc` as `provolatile = 'i'`, `proparallel = 's'`, and `proisstrict = true`, supporting `GENERATED ALWAYS AS (...) STORED`, Expression Indexes, and Parallel Query workers.

### Group A: Inspection & Diagnostics (4 functions)

| Function | Returns | Description |
| :--- | :--- | :--- |
| `lingjiaoxiao_pdf_inspect(pdf bytea)` | `jsonb` | Inspect PDF version, page count, text/scan page counts, encryption flag, metadata, and watermark suspicion. |
| `lingjiaoxiao_pdf_fonts(pdf bytea)` | `jsonb` | List embedded/referenced PDF fonts per document (name, subtype, encoding). |
| `lingjiaoxiao_pdf_scan_pages(pdf bytea)` | `jsonb` | Classify each page as text vs scan-only (image-heavy, zero/minimal text) with per-page image & character counts. |
| `lingjiaoxiao_pdf_detect_watermarks(pdf bytea)` | `jsonb` | Detect probable watermarks via opacity/ExtGState, rotated diagonal text, Form XObjects, and cross-page repeated strings. |

### Group B: Text Extraction & Cleaning (4 functions)

| Function | Returns | Description |
| :--- | :--- | :--- |
| `lingjiaoxiao_pdf_extract_text(pdf bytea, opts jsonb DEFAULT '{}')` | `text` | Extract cleaned document text with optional watermark/header/footer suppression. |
| `lingjiaoxiao_pdf_extract_pages(pdf bytea, opts jsonb DEFAULT '{}')` | `jsonb` | Extract per-page structured text arrays with page number and character counts. |
| `lingjiaoxiao_pdf_clean_text(raw text, opts jsonb DEFAULT '{}')` | `text` | Pure text normalizer: removes zero-width chars, normalizes full-width spaces/newlines, rejoins line-break hyphens, strips watermark patterns. |
| `lingjiaoxiao_pdf_extract_kv(pdf bytea, keys text[])` | `jsonb` | Extract structured `Key: Value` pairs from PDF text for specified keys (returns JSON `null` when absent). |

### Group C: Watermark Removal, Sanitization & Page Ops (4 functions)

| Function | Returns | Description |
| :--- | :--- | :--- |
| `lingjiaoxiao_pdf_strip_watermarks(pdf bytea, opts jsonb DEFAULT '{}')` | `bytea` | Rewrite the PDF object tree and content streams to strip matching watermark text/overlays while preserving body content. |
| `lingjiaoxiao_pdf_sanitize(pdf bytea, opts jsonb DEFAULT '{}')` | `bytea` | Strip Info dictionary metadata (Title, Author, Creator, Producer, timestamps), XMP streams, and annotations before external sharing. |
| `lingjiaoxiao_pdf_slice(pdf bytea, pages int[])` | `bytea` | Extract and reorder specific 1-based pages into a valid new PDF. |
| `lingjiaoxiao_pdf_merge(pdfs bytea[])` | `bytea` | Concatenate multiple PDFs into a single deterministic PDF document. |

### Group D: Native PDF Composition & Stamping (4 functions)

| Function | Returns | Description |
| :--- | :--- | :--- |
| `lingjiaoxiao_pdf_from_text(title text, body text, opts jsonb DEFAULT '{}')` | `bytea` | Generate a clean, deterministic multi-page PDF directly from title and body text. |
| `lingjiaoxiao_pdf_from_table(title text, headers text[], rows jsonb, opts jsonb DEFAULT '{}')` | `bytea` | Render structured SQL query rows into a paginated tabular PDF with repeating headers and captions. |
| `lingjiaoxiao_pdf_compose(doc jsonb, images bytea[] DEFAULT '{}')` | `bytea` | Compose multi-section PDFs (callouts, headings, paragraphs, tables, page breaks, and embedded FlateDecode RGB PNG images). |
| `lingjiaoxiao_pdf_stamp(pdf bytea, label text, opts jsonb DEFAULT '{}')` | `bytea` | Apply diagonal watermark stamps or footer audit stamps (with optional SHA-256 digest) onto every page. |

---

## Live PostgreSQL 19.0 Visual Showcase

All 4 preview images below were produced directly inside PostgreSQL 19.0 using `baseniao 0.1.0` + `lingjiaoxiao 0.1.0` and rasterized with `pdftoppm`.

### 1. End-to-End `baseniao` × `lingjiaoxiao` Analytics Report (2 Pages)

| Page 1: KPI Table & Okabe-Ito Multi-Line Chart | Page 2: Viridis Detection Heatmap & SHA-256 Footer Stamp |
| :---: | :---: |
| ![Report Page 1](assets/preview_01_report-1.png) | ![Report Page 2](assets/preview_01_report-2.png) |

### 2. Diagonal Watermark Stripping (Before vs After)

| Before: Diagonal `CONFIDENTIAL DRAFT` Watermark | After: `lingjiaoxiao_pdf_strip_watermarks()` |
| :---: | :---: |
| ![Watermark Before](assets/preview_02_before-1.png) | ![Watermark After](assets/preview_03_after-1.png) |

---

## Quick SQL Example: `baseniao` × `lingjiaoxiao` in One Query

```sql
CREATE EXTENSION IF NOT EXISTS baseniao;
CREATE EXTENSION IF NOT EXISTS lingjiaoxiao;

WITH charts AS (
  SELECT
    baseniao_svg_to_png(
      baseniao_multi_line_svg(
        ARRAY['Jan','Feb','Mar','Apr','May','Jun'],
        '[{"name":"Taipei","values":[82,88,91,95,104,112]},
          {"name":"Taichung","values":[64,70,74,79,85,93]},
          {"name":"Kaohsiung","values":[58,61,67,72,78,84]}]'::jsonb,
        '{"title":"Regional Sensor Throughput (Okabe-Ito)","theme":"okabe_ito","smooth":true}'::jsonb
      ),
      2.0
    ) AS trend_png,
    baseniao_svg_to_png(
      baseniao_heatmap_svg(
        ARRAY['Mon','Tue','Wed','Thu','Fri'],
        ARRAY['00h','06h','12h','18h'],
        '[[12,18,24,15],[14,22,31,19],[16,25,35,22],[13,20,29,18],[15,24,33,21]]'::jsonb,
        '{"title":"Hourly Detection Density (Viridis)","theme":"viridis"}'::jsonb
      ),
      2.0
    ) AS heatmap_png
)
SELECT lingjiaoxiao_pdf_stamp(
  lingjiaoxiao_pdf_compose(
    '{
      "title": "PostgreSQL Native Analytics & PDF Pipeline",
      "subtitle": "baseniao 0.1.0 (Charts) x lingjiaoxiao 0.1.0 (PDF)",
      "footer": "Generated directly inside PostgreSQL 19.0",
      "sections": [
        {"type":"callout","title":"Executive Summary","text":"Charts rendered from SQL and embedded natively as FlateDecode RGB XObjects."},
        {"type":"heading","text":"1. Regional Trend","level":1},
        {"type":"image","image_index":0,"width_pct":92,"caption":"Figure 1: Multi-line trend (okabe_ito, 2x PNG)"},
        {"type":"page_break"},
        {"type":"heading","text":"2. Detection Heatmap","level":1},
        {"type":"image","image_index":1,"width_pct":90,"caption":"Figure 2: Matrix heatmap (viridis, 2x PNG)"}
      ]
    }'::jsonb,
    ARRAY[trend_png, heatmap_png]
  ),
  'OFFICIAL ARCHIVE COPY',
  '{"position":"footer","include_sha256":true,"color":"#0F766E"}'::jsonb
) AS report_pdf
FROM charts;
```

---

## Verification Summary (PostgreSQL 19.0)

- **Rust unit tests**: 8/8 passed (`cargo test --lib`, 0 warnings).
- **Catalog contract**: 16/16 functions verified `IMMUTABLE`, `STRICT`, `PARALLEL SAFE` (`results/catalog.txt`).
- **Functional suite**: 8/8 core verification groups passed (`tests/verify.sql`), including determinism, `STRICT` NULL propagation, SQLSTATE `22023` invalid input guards, and `GENERATED ALWAYS AS (...) STORED`.
- **Parallel Query benchmark (1,000 PDFs — inspect + full text extraction)**:
  - **4/4 Parallel Workers**: **33.183 ms** (`Workers Planned: 4, Workers Launched: 4`, `shared hit=192`)
  - **Single-worker baseline**: **114.994 ms** (~3.47× speedup)

---

## License

Licensed under the [Apache License 2.0](LICENSE).
