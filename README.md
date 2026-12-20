# 領角鴞 lingjiaoxiao (v0.1.1)

<p align="center">
  <img src="assets/logo.jpg" alt="領角鴞 lingjiaoxiao logo" width="240" />
</p>

**領角鴞（`lingjiaoxiao`，*Otus lettia*）** 是台灣野生動物 PostgreSQL 擴充家族的第 15 號成員：一款專為 PostgreSQL 19 與本機命令列打造的**純 Rust PDF 解析、文字清洗、浮水印偵測與移除、淨化與原生成頁（含內嵌 PNG 圖表）共用核心工具組**（`lingjiaoxiao-core` + `lingjiaoxiao` PG 19 `pgrx 0.19.5` 擴充 + 獨立單檔 `lingjiaoxiao` CLI 含多核 `batch` 批次目錄處理，零外部 C 函式庫依賴）。

**lingjiaoxiao (Collared Scops Owl)** is member #15 of the Taiwan Wildlife PostgreSQL Extension family: a **pure-Rust shared-core PDF toolkit** powering both a **PostgreSQL 19 `pgrx` extension** and a **standalone `lingjiaoxiao` CLI (with parallel `batch` directory mode)** with 100% bit-identical output.

---

## Documentation & Pre-Built Releases

- **安裝與操作指南（macOS／Linux 單檔 CLI 與批次目錄處理）**：[docs/CLI_GUIDE.md](docs/CLI_GUIDE.md)
- **深度技術架構文件（純 Rust 核心、CMap 解碼、浮水印演算法與本地模型學習指南）**：[docs/TECHNICAL_DESIGN.md](docs/TECHNICAL_DESIGN.md)
- **預編譯單檔下載（免裝 Rust 與 PostgreSQL）**：[GitHub Release v0.1.1](https://github.com/bunko666-cloud/lingjiaoxiao/releases/tag/v0.1.1)
  - macOS Apple Silicon (`arm64`): `lingjiaoxiao-v0.1.1-macos-arm64.tar.gz`
  - macOS Intel (`x86_64`): `lingjiaoxiao-v0.1.1-macos-x86_64.tar.gz`
  - Linux (`x86_64`): `lingjiaoxiao-v0.1.1-linux-x86_64.tar.gz`
  - Checksums: `SHA256SUMS.txt`

---

## Workspace Architecture (Shared Pure-Rust Core)

| Crate | Binary / Artifact | Dependencies | Role |
| :--- | :--- | :--- | :--- |
| `crates/lingjiaoxiao-core` | Rust library | `lopdf`, `png`, `flate2`, `serde_json`, `sha2` (zero `pgrx`, zero C/FFI) | All 16 deterministic pure PDF functions |
| `crates/lingjiaoxiao-pg` | `lingjiaoxiao.so` | `lingjiaoxiao-core`, `pgrx 0.19.5` | Thin `IMMUTABLE STRICT PARALLEL SAFE` PostgreSQL 19 wrapper (maps errors to SQLSTATE `22023`) |
| `crates/lingjiaoxiao-cli` | `lingjiaoxiao` CLI | `lingjiaoxiao-core`, `clap 4` | Standalone single-binary CLI with all 16 subcommands, stdin/stdout piping & parallel `batch` directory mode |

---

## What's New in v0.1.1

- **Automatic empty-password decryption**: Real-world publisher PDFs protected with RC4-128 / AES owner-password permissions (empty user password) are decrypted transparently on load; truly user-password-locked PDFs still fail cleanly with SQLSTATE `22023` / CLI error.
- **`/ToUnicode` CMap & custom `/Encoding` decoding**: Full `beginbfchar` / `beginbfrange` CMap and `/Differences` / MacRoman / WinAnsi glyph decoding for subset-embedded TrueType and Type1 fonts, plus NUL-byte sanitization for PostgreSQL UTF-8 `text` safety.
- **Multi-stream safe `Q\nQ` serialization**: Safe whitespace separation when concatenating multi-stream page contents and re-encoding filtered operator lists, preventing malformed PDF tokens across Poppler/MuPDF renderers.
- **Standalone `lingjiaoxiao` CLI + `batch` directory processing**: Run the exact same 16 functions from terminal scripts, CI pipelines, stdin/stdout pipes, or multi-threaded recursive directory batches.

---

## Standalone CLI Installation & Usage

Build and install the standalone binary (no PostgreSQL headers required):

```bash
cargo install --path crates/lingjiaoxiao-cli
lingjiaoxiao --version
```

### Single-File & Pipe Examples

```bash
# Inspect PDF metadata, encryption status, page counts & watermark suspicion
lingjiaoxiao inspect report.pdf --pretty

# Pipe via stdin / stdout
cat report.pdf | lingjiaoxiao inspect -

# Extract cleaned text (auto-decrypts empty-password PDFs & decodes /ToUnicode CMaps)
lingjiaoxiao extract-text report.pdf -o report.txt

# Strip detected watermarks or sanitize metadata/actions
lingjiaoxiao strip-watermarks report.pdf -o clean.pdf
lingjiaoxiao sanitize clean.pdf -o safe.pdf

# Slice pages & merge PDFs
lingjiaoxiao slice report.pdf --pages 1,2,5 -o excerpt.pdf
lingjiaoxiao merge part1.pdf part2.pdf -o combined.pdf

# Compose a multi-section report with PNG charts (e.g. from baseniao) and stamp SHA-256 footer
lingjiaoxiao compose --doc-file spec.json --image chart1.png --image chart2.png -o draft.pdf
lingjiaoxiao stamp draft.pdf --label "OFFICIAL ARCHIVE" --position footer --include-sha256 --include-page-numbers -o final.pdf
```

### Parallel `batch` Directory Mode

Supported actions: `inspect`, `detect-watermarks`, `extract-text`, `strip-watermarks`, `sanitize`, `stamp`.

```bash
# Recursively inspect all PDFs across 4 worker threads and write a structured JSON report
lingjiaoxiao batch inspect ./incoming --recursive --jobs 4 --report-json ./inspect_report.json

# Strip watermarks across a nested directory tree, preserving relative subfolder layout
# Corrupt PDFs are recorded under "failed" without aborting valid files (use --fail-fast to abort)
lingjiaoxiao batch strip-watermarks ./incoming \
  --recursive \
  --output-dir ./cleaned \
  --jobs 4 \
  --report-json ./strip_report.json

# Extract text to matching .txt files while preserving relative paths
lingjiaoxiao batch extract-text ./incoming --recursive --output-dir ./texts --jobs 4

# Stamp every PDF in a directory with a footer audit label + SHA-256 digest
lingjiaoxiao batch stamp ./cleaned --recursive --output-dir ./stamped \
  --label "ARCHIVED" --position footer --include-sha256 --jobs 4
```

---

## 16 PostgreSQL Functions (`IMMUTABLE STRICT PARALLEL SAFE`)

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

All 4 preview images below were produced directly inside PostgreSQL 19.0 using `baseniao 0.1.0` + `lingjiaoxiao` and rasterized with `pdftoppm`.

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
      "subtitle": "baseniao 0.1.0 (Charts) x lingjiaoxiao 0.1.1 (PDF)",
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

## Verification Summary (v0.1.1 — PostgreSQL 19.0 & CLI)

- **Workspace tests**: 15/15 passed (`RUSTFLAGS="-D warnings" cargo test --workspace`: 11 core + 1 PG wrapper + 3 CLI/batch).
- **CLI vs PG 19.0 bit-identity**: 100% SHA-256 identical across `strip-watermarks`, `sanitize`, `slice`, and exact text match on a 10-page RC4-128 encrypted PDF with diagonal watermarks and custom-encoded subset fonts.
- **Catalog contract**: 16/16 functions verified `IMMUTABLE`, `STRICT`, `PARALLEL SAFE` (`sql/lingjiaoxiao--0.1.1.sql` & `sql/lingjiaoxiao--0.1.0--0.1.1.sql`).
- **Parallel Query benchmark (1,000 PDFs — inspect + full text extraction)**:
  - **4/4 Parallel Workers**: **33.183 ms** (`Workers Planned: 4, Workers Launched: 4`, `shared hit=192`)
  - **Single-worker baseline**: **114.994 ms** (~3.47× speedup)

---

## License

Licensed under the [Apache License 2.0](LICENSE).
