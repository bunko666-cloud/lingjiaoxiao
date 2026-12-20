//! 領角鴞 (lingjiaoxiao) 0.2.0 — Standalone Pure-Rust PDF & Excel/CSV CLI.
//!
//! Shares 100% identical core logic (`lingjiaoxiao-core`) with the PostgreSQL 19
//! `lingjiaoxiao` pgrx extension, with zero C/FFI or PostgreSQL runtime dependencies.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use lingjiaoxiao_core::{
    csv_clean, pdf_clean_text, pdf_compose, pdf_detect_watermarks, pdf_extract_kv,
    pdf_extract_pages, pdf_extract_text, pdf_fonts, pdf_from_table, pdf_from_text, pdf_inspect,
    pdf_merge, pdf_sanitize, pdf_scan_pages, pdf_slice, pdf_stamp, pdf_strip_watermarks,
    xlsx_diff, xlsx_from_json, xlsx_inspect, xlsx_read_sheet, xlsx_to_csv, LingjiaoxiaoError,
};
use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Parser, Debug)]
#[command(
    name = "lingjiaoxiao",
    version,
    about = "領角鴞 (lingjiaoxiao) — Pure-Rust PDF & Excel/CSV inspection, cleaning, watermark stripping, composition & batch CLI",
    propagate_version = true
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Inspect PDF structure, metadata, encryption status, page counts & watermark suspicion
    Inspect {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// List embedded/referenced fonts across all pages
    Fonts {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Detect text pages vs image-only scan pages
    ScanPages {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Diagnose diagonal/transparent/OCG/annotation/repeated-stamp watermarks
    DetectWatermarks {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Extract cleaned text across all pages
    ExtractText {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// JSON options object (e.g. '{"strip_watermarks":true}')
        #[arg(long, default_value = "{}")]
        opts: String,
    },

    /// Extract per-page structured text JSON
    ExtractPages {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Clean raw text (de-hyphenate, strip zero-width/control chars & watermark patterns)
    CleanText {
        /// Input text file path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
    },

    /// Extract key-value fields from a PDF document
    ExtractKv {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Comma-separated keys (e.g. "Invoice ID,Vendor,Amount")
        #[arg(long, value_delimiter = ',')]
        keys: Vec<String>,
        /// Repeated single key (can be passed multiple times)
        #[arg(long = "key")]
        key: Vec<String>,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Strip detected watermark layers, annotations, rotated/transparent text & patterns
    StripWatermarks {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Case-insensitive text pattern to strip (repeatable, merges with --opts.watermark_patterns)
        #[arg(short = 'p', long = "pattern")]
        patterns: Vec<String>,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
    },

    /// Sanitize PDF (remove metadata, JavaScript, OpenAction, launch actions, embedded files)
    Sanitize {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
    },

    /// Slice specific 1-based page numbers into a new PDF
    Slice {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Comma-separated 1-based page numbers (e.g. "1,2,5")
        #[arg(long, value_delimiter = ',', required = true)]
        pages: Vec<i32>,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Merge two or more PDFs into a single PDF
    Merge {
        /// Input PDF paths (at least 2; '-' reads one from stdin)
        #[arg(required = true)]
        inputs: Vec<String>,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Generate a formatted PDF from title and body text
    FromText {
        /// Document title
        #[arg(long)]
        title: String,
        /// Inline body text
        #[arg(long, conflicts_with = "body_file")]
        body: Option<String>,
        /// File containing body text (or '-' for stdin)
        #[arg(long)]
        body_file: Option<String>,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Generate a paginated table PDF from headers and JSON rows
    FromTable {
        /// Document title
        #[arg(long)]
        title: String,
        /// Comma-separated column headers
        #[arg(long, value_delimiter = ',', required = true)]
        headers: Vec<String>,
        /// Inline JSON array of rows
        #[arg(long, conflicts_with = "rows_file")]
        rows_json: Option<String>,
        /// File containing JSON array of rows (or '-' for stdin)
        #[arg(long)]
        rows_file: Option<String>,
        /// JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Compose a multi-section PDF report with optional embedded PNG charts (e.g. from baseniao)
    Compose {
        /// Inline document spec JSON
        #[arg(long, conflicts_with = "doc_file")]
        doc_json: Option<String>,
        /// File containing document spec JSON (or '-' for stdin)
        #[arg(long)]
        doc_file: Option<String>,
        /// PNG image files referenced by image_index (can be passed multiple times)
        #[arg(long = "image")]
        images: Vec<PathBuf>,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Stamp a diagonal/header/footer label (and optional SHA-256 / page numbers) onto a PDF
    Stamp {
        /// Input PDF path (or '-' for stdin)
        input: String,
        /// Stamp text label
        #[arg(long)]
        label: String,
        /// Stamp position: diagonal, footer, or header
        #[arg(long)]
        position: Option<String>,
        /// Append short SHA-256 of the input PDF
        #[arg(long)]
        include_sha256: bool,
        /// Append "Page N / Total"
        #[arg(long)]
        include_page_numbers: bool,
        /// Additional JSON options object
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output PDF path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Inspect an Excel (.xlsx) workbook's sheets, dimensions, cell counts & SHA-256
    XlsxInspect {
        /// Input .xlsx path (or '-' for stdin)
        input: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Read a worksheet from an Excel (.xlsx) workbook as structured JSON
    XlsxRead {
        /// Input .xlsx path (or '-' for stdin)
        input: String,
        /// Target sheet name (defaults to first sheet)
        #[arg(long)]
        sheet: Option<String>,
        /// JSON options object (has_header, max_rows, trim)
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Export an Excel (.xlsx) worksheet to RFC 4180 UTF-8 CSV
    XlsxToCsv {
        /// Input .xlsx path (or '-' for stdin)
        input: String,
        /// Target sheet name (defaults to first sheet)
        #[arg(long)]
        sheet: Option<String>,
        /// JSON options object (delimiter, include_bom)
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output CSV path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Auto-detect encoding (Big5/UTF-8 BOM/UTF-16/Latin-1) & clean a CSV into UTF-8 JSON/CSV
    CsvClean {
        /// Input CSV path (or '-' for stdin)
        input: String,
        /// JSON options object (encoding, delimiter, has_header, trim, max_rows)
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Generate a styled Excel (.xlsx) workbook from a JSON array of rows
    XlsxFromJson {
        /// Input JSON file path (or '-' for stdin)
        input: String,
        /// JSON options object (sheet_name, title, header_color, freeze_header, auto_filter, columns)
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Output .xlsx path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
    },

    /// Diff two Excel (.xlsx) workbooks at cell level with A1 coordinates
    XlsxDiff {
        /// First .xlsx file path
        file_a: String,
        /// Second .xlsx file path
        file_b: String,
        /// Optional sheet name to compare (defaults to all sheets)
        #[arg(long)]
        sheet: Option<String>,
        /// Output path (default '-' for stdout)
        #[arg(short, long, default_value = "-")]
        output: String,
        /// Pretty-print JSON output
        #[arg(long)]
        pretty: bool,
    },

    /// Process a directory of PDF, Excel (.xlsx), or CSV files in parallel with JSON reporting
    Batch {
        /// Action to execute on each file
        #[arg(value_enum)]
        action: BatchAction,
        /// Input directory containing files
        input_dir: PathBuf,
        /// Recursively scan subdirectories for *.pdf (case-insensitive)
        #[arg(short, long)]
        recursive: bool,
        /// Output directory (preserves relative subfolder hierarchy)
        #[arg(short, long)]
        output_dir: Option<PathBuf>,
        /// Parallel worker threads (defaults to available CPU parallelism)
        #[arg(short, long)]
        jobs: Option<usize>,
        /// Continue processing remaining files when a file fails (default: true)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        continue_on_error: bool,
        /// Abort immediately on the first file error
        #[arg(long, conflicts_with = "continue_on_error")]
        fail_fast: bool,
        /// Write structured JSON summary report to this file
        #[arg(long)]
        report_json: Option<PathBuf>,
        /// Case-insensitive text pattern to strip for strip-watermarks (repeatable)
        #[arg(short = 'p', long = "pattern")]
        patterns: Vec<String>,
        /// JSON options object passed to the action
        #[arg(long, default_value = "{}")]
        opts: String,
        /// Stamp label (required when action is 'stamp')
        #[arg(long)]
        label: Option<String>,
        /// Stamp position: diagonal, footer, or header (for 'stamp')
        #[arg(long)]
        position: Option<String>,
        /// Include short SHA-256 (for 'stamp')
        #[arg(long)]
        include_sha256: bool,
        /// Include page numbers (for 'stamp')
        #[arg(long)]
        include_page_numbers: bool,
        /// Pretty-print JSON summary to stdout
        #[arg(long)]
        pretty: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum BatchAction {
    Inspect,
    DetectWatermarks,
    ExtractText,
    StripWatermarks,
    Sanitize,
    Stamp,
    XlsxInspect,
    XlsxToCsv,
    CsvClean,
}

impl BatchAction {
    fn input_extension(self) -> &'static str {
        match self {
            BatchAction::XlsxInspect | BatchAction::XlsxToCsv => "xlsx",
            BatchAction::CsvClean => "csv",
            _ => "pdf",
        }
    }

    fn output_extension(self) -> &'static str {
        match self {
            BatchAction::Inspect
            | BatchAction::DetectWatermarks
            | BatchAction::XlsxInspect => "json",
            BatchAction::ExtractText => "txt",
            BatchAction::XlsxToCsv | BatchAction::CsvClean => "csv",
            BatchAction::StripWatermarks | BatchAction::Sanitize | BatchAction::Stamp => "pdf",
        }
    }

    fn requires_output_dir(self) -> bool {
        matches!(
            self,
            BatchAction::StripWatermarks
                | BatchAction::Sanitize
                | BatchAction::Stamp
                | BatchAction::XlsxToCsv
                | BatchAction::CsvClean
        )
    }
}

#[derive(Debug, Serialize)]
struct BatchFileResult {
    input: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes_in: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes_out: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
}

#[derive(Debug, Serialize)]
struct BatchReport {
    action: BatchAction,
    input_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_dir: Option<String>,
    recursive: bool,
    jobs: usize,
    total: usize,
    succeeded: usize,
    failed: usize,
    elapsed_ms: u64,
    files: Vec<BatchFileResult>,
}

type CliResult<T> = Result<T, String>;

fn read_input_bytes(path: &str) -> CliResult<Vec<u8>> {
    if path == "-" {
        let mut buf = Vec::new();
        io::stdin()
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        Ok(buf)
    } else {
        fs::read(path).map_err(|e| format!("failed to read '{path}': {e}"))
    }
}

fn read_input_string(path: &str) -> CliResult<String> {
    let bytes = read_input_bytes(path)?;
    String::from_utf8(bytes).map_err(|e| format!("input '{path}' is not valid UTF-8: {e}"))
}

fn write_output_bytes(path: &str, bytes: &[u8]) -> CliResult<()> {
    if path == "-" {
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(bytes)
            .map_err(|e| format!("failed to write stdout: {e}"))?;
        stdout
            .flush()
            .map_err(|e| format!("failed to flush stdout: {e}"))?;
        Ok(())
    } else {
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create directory '{}': {e}", parent.display())
                })?;
            }
        }
        fs::write(path, bytes).map_err(|e| format!("failed to write '{path}': {e}"))
    }
}

fn write_json_output(path: &str, val: &Value, pretty: bool) -> CliResult<()> {
    let mut s = if pretty {
        serde_json::to_string_pretty(val)
    } else {
        serde_json::to_string(val)
    }
    .map_err(|e| format!("JSON serialization failed: {e}"))?;
    s.push('\n');
    write_output_bytes(path, s.as_bytes())
}

fn parse_opts(opts_str: &str) -> CliResult<Value> {
    let v: Value =
        serde_json::from_str(opts_str).map_err(|e| format!("invalid --opts JSON: {e}"))?;
    if !v.is_object() {
        return Err("--opts must be a JSON object".to_string());
    }
    Ok(v)
}

fn merge_stamp_opts(
    base: Value,
    position: Option<&str>,
    include_sha256: bool,
    include_page_numbers: bool,
) -> Value {
    let mut map: Map<String, Value> = match base {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(pos) = position {
        map.insert("position".to_string(), json!(pos));
    }
    if include_sha256 {
        map.insert("include_sha256".to_string(), json!(true));
    }
    if include_page_numbers {
        map.insert("include_page_numbers".to_string(), json!(true));
    }
    Value::Object(map)
}

fn map_core_err(e: LingjiaoxiaoError) -> String {
    format!("lingjiaoxiao: {e}")
}

fn merge_patterns_into_opts(opts: Value, patterns: &[String]) -> CliResult<Value> {
    if patterns.is_empty() {
        return Ok(opts);
    }
    let mut map = match opts {
        Value::Object(m) => m,
        Value::Null => Map::new(),
        _ => return Err("--opts must be a JSON object".to_string()),
    };
    let mut merged: Vec<Value> = match map.remove("watermark_patterns") {
        Some(Value::Array(arr)) => arr,
        Some(_) => return Err("watermark_patterns in --opts must be a JSON array".to_string()),
        None => Vec::new(),
    };
    for p in patterns {
        if !p.is_empty() {
            merged.push(Value::String(p.clone()));
        }
    }
    map.insert("watermark_patterns".to_string(), Value::Array(merged));
    Ok(Value::Object(map))
}

fn collect_files_by_ext(dir: &Path, recursive: bool, target_ext: &str) -> CliResult<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Err(format!("input directory '{}' does not exist or is not a directory", dir.display()));
    }
    let mut out = Vec::new();
    collect_files_by_ext_inner(dir, recursive, target_ext, &mut out)?;
    out.sort();
    Ok(out)
}

fn collect_files_by_ext_inner(
    dir: &Path,
    recursive: bool,
    target_ext: &str,
    out: &mut Vec<PathBuf>,
) -> CliResult<()> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("failed to read directory '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed to read directory entry: {e}"))?;
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                collect_files_by_ext_inner(&path, recursive, target_ext, out)?;
            }
        } else if path.is_file() {
            if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                if ext.eq_ignore_ascii_case(target_ext) {
                    out.push(path);
                }
            }
        }
    }
    Ok(())
}

fn run_batch(
    action: BatchAction,
    input_dir: &Path,
    recursive: bool,
    output_dir: Option<&Path>,
    jobs: Option<usize>,
    fail_fast: bool,
    report_json: Option<&Path>,
    opts: &Value,
    label: Option<&str>,
    pretty: bool,
) -> CliResult<bool> {
    if action.requires_output_dir() && output_dir.is_none() {
        return Err(format!(
            "--output-dir is required for batch action '{:?}'",
            action
        ));
    }
    if action == BatchAction::Stamp {
        match label {
            Some(l) if !l.trim().is_empty() => {}
            _ => return Err("--label is required when batch action is 'stamp'".to_string()),
        }
    }
    if let Some(od) = output_dir {
        fs::create_dir_all(od)
            .map_err(|e| format!("failed to create output directory '{}': {e}", od.display()))?;
    }

    let files = collect_files_by_ext(input_dir, recursive, action.input_extension())?;
    let total = files.len();
    let default_jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let worker_count = jobs.unwrap_or(default_jobs).max(1).min(total.max(1));

    let started = Instant::now();
    let next_idx = AtomicUsize::new(0);
    let aborted = AtomicBool::new(false);
    let results: Mutex<Vec<BatchFileResult>> = Mutex::new(Vec::with_capacity(total));

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| loop {
                if fail_fast && aborted.load(Ordering::Relaxed) {
                    break;
                }
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= total {
                    break;
                }
                let file_path = &files[idx];
                let rel = file_path.strip_prefix(input_dir).unwrap_or(file_path);
                let rel_str = rel.to_string_lossy().to_string();
                let file_start = Instant::now();

                let out_path = output_dir.map(|od| {
                    let mut p = od.join(rel);
                    p.set_extension(action.output_extension());
                    p
                });

                let outcome = process_batch_item(
                    action,
                    file_path,
                    out_path.as_deref(),
                    opts,
                    label,
                );

                let elapsed_ms = file_start.elapsed().as_millis() as u64;
                let item = match outcome {
                    Ok((bytes_in, bytes_out, result_val)) => BatchFileResult {
                        input: rel_str,
                        output: out_path.map(|p| p.to_string_lossy().to_string()),
                        status: "ok",
                        error: None,
                        elapsed_ms,
                        bytes_in: Some(bytes_in),
                        bytes_out,
                        result: result_val,
                    },
                    Err(err_msg) => {
                        if fail_fast {
                            aborted.store(true, Ordering::Relaxed);
                        }
                        BatchFileResult {
                            input: rel_str,
                            output: out_path.map(|p| p.to_string_lossy().to_string()),
                            status: "error",
                            error: Some(err_msg),
                            elapsed_ms,
                            bytes_in: None,
                            bytes_out: None,
                            result: None,
                        }
                    }
                };
                results.lock().unwrap().push(item);
            });
        }
    });

    let mut file_results = results.into_inner().unwrap();
    file_results.sort_by(|a, b| a.input.cmp(&b.input));

    let succeeded = file_results.iter().filter(|r| r.status == "ok").count();
    let failed = file_results.iter().filter(|r| r.status != "ok").count();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    let report = BatchReport {
        action,
        input_dir: input_dir.to_string_lossy().to_string(),
        output_dir: output_dir.map(|p| p.to_string_lossy().to_string()),
        recursive,
        jobs: worker_count,
        total,
        succeeded,
        failed,
        elapsed_ms,
        files: file_results,
    };

    let report_val = serde_json::to_value(&report)
        .map_err(|e| format!("failed to serialize batch report: {e}"))?;

    if let Some(rp) = report_json {
        write_json_output(&rp.to_string_lossy(), &report_val, true)?;
    }

    write_json_output("-", &report_val, pretty)?;
    Ok(!(fail_fast && failed > 0))
}

fn process_batch_item(
    action: BatchAction,
    input_path: &Path,
    output_path: Option<&Path>,
    opts: &Value,
    label: Option<&str>,
) -> CliResult<(usize, Option<usize>, Option<Value>)> {
    let bytes = fs::read(input_path)
        .map_err(|e| format!("failed to read '{}': {e}", input_path.display()))?;
    let bytes_in = bytes.len();

    let ensure_parent = |p: &Path| -> CliResult<()> {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create directory '{}': {e}", parent.display())
                })?;
            }
        }
        Ok(())
    };

    match action {
        BatchAction::Inspect => {
            let val = pdf_inspect(&bytes).map_err(map_core_err)?;
            let mut bytes_out = None;
            if let Some(op) = output_path {
                ensure_parent(op)?;
                let mut s = serde_json::to_string_pretty(&val)
                    .map_err(|e| format!("JSON serialization failed: {e}"))?;
                s.push('\n');
                bytes_out = Some(s.len());
                fs::write(op, s.as_bytes())
                    .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            }
            let summary = json!({
                "page_count": val.get("page_count"),
                "text_pages": val.get("text_pages"),
                "scan_pages": val.get("scan_pages"),
                "encrypted": val.get("encrypted"),
                "watermark_suspected": val.get("watermark_suspected"),
            });
            Ok((bytes_in, bytes_out, Some(summary)))
        }
        BatchAction::DetectWatermarks => {
            let val = pdf_detect_watermarks(&bytes).map_err(map_core_err)?;
            let mut bytes_out = None;
            if let Some(op) = output_path {
                ensure_parent(op)?;
                let mut s = serde_json::to_string_pretty(&val)
                    .map_err(|e| format!("JSON serialization failed: {e}"))?;
                s.push('\n');
                bytes_out = Some(s.len());
                fs::write(op, s.as_bytes())
                    .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            }
            let summary = json!({
                "suspected": val.get("suspected"),
                "signal_count": val.get("signal_count"),
            });
            Ok((bytes_in, bytes_out, Some(summary)))
        }
        BatchAction::ExtractText => {
            let text = pdf_extract_text(&bytes, opts).map_err(map_core_err)?;
            let mut bytes_out = None;
            if let Some(op) = output_path {
                ensure_parent(op)?;
                bytes_out = Some(text.len());
                fs::write(op, text.as_bytes())
                    .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            }
            Ok((
                bytes_in,
                bytes_out,
                Some(json!({ "chars": text.chars().count() })),
            ))
        }
        BatchAction::StripWatermarks => {
            let out_bytes = pdf_strip_watermarks(&bytes, opts).map_err(map_core_err)?;
            let op = output_path.ok_or_else(|| "--output-dir is required".to_string())?;
            ensure_parent(op)?;
            fs::write(op, &out_bytes)
                .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            Ok((bytes_in, Some(out_bytes.len()), None))
        }
        BatchAction::Sanitize => {
            let out_bytes = pdf_sanitize(&bytes, opts).map_err(map_core_err)?;
            let op = output_path.ok_or_else(|| "--output-dir is required".to_string())?;
            ensure_parent(op)?;
            fs::write(op, &out_bytes)
                .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            Ok((bytes_in, Some(out_bytes.len()), None))
        }
        BatchAction::Stamp => {
            let lbl = label.ok_or_else(|| "--label is required".to_string())?;
            let out_bytes = pdf_stamp(&bytes, lbl, opts).map_err(map_core_err)?;
            let op = output_path.ok_or_else(|| "--output-dir is required".to_string())?;
            ensure_parent(op)?;
            fs::write(op, &out_bytes)
                .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            Ok((bytes_in, Some(out_bytes.len()), None))
        }
        BatchAction::XlsxInspect => {
            let val = xlsx_inspect(&bytes).map_err(map_core_err)?;
            let mut bytes_out = None;
            if let Some(op) = output_path {
                ensure_parent(op)?;
                let mut s = serde_json::to_string_pretty(&val)
                    .map_err(|e| format!("JSON serialization failed: {e}"))?;
                s.push('\n');
                bytes_out = Some(s.len());
                fs::write(op, s.as_bytes())
                    .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            }
            let summary = json!({
                "sheet_count": val.get("sheet_count"),
                "total_cells": val.get("total_cells"),
            });
            Ok((bytes_in, bytes_out, Some(summary)))
        }
        BatchAction::XlsxToCsv => {
            let csv = xlsx_to_csv(&bytes, None, opts).map_err(map_core_err)?;
            let op = output_path.ok_or_else(|| "--output-dir is required".to_string())?;
            ensure_parent(op)?;
            fs::write(op, csv.as_bytes())
                .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            Ok((bytes_in, Some(csv.len()), None))
        }
        BatchAction::CsvClean => {
            let val = csv_clean(&bytes, opts).map_err(map_core_err)?;
            let clean_csv = val
                .get("clean_csv")
                .and_then(Value::as_str)
                .unwrap_or("");
            let op = output_path.ok_or_else(|| "--output-dir is required".to_string())?;
            ensure_parent(op)?;
            fs::write(op, clean_csv.as_bytes())
                .map_err(|e| format!("failed to write '{}': {e}", op.display()))?;
            let summary = json!({
                "detected_encoding": val.get("detected_encoding"),
                "had_bom": val.get("had_bom"),
                "row_count": val.get("row_count"),
            });
            Ok((bytes_in, Some(clean_csv.len()), Some(summary)))
        }
    }
}

fn run(cli: Cli) -> CliResult<bool> {
    match cli.command {
        Commands::Inspect {
            input,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let val = pdf_inspect(&bytes).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::Fonts {
            input,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let val = pdf_fonts(&bytes).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::ScanPages {
            input,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let val = pdf_scan_pages(&bytes).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::DetectWatermarks {
            input,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let val = pdf_detect_watermarks(&bytes).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::ExtractText {
            input,
            output,
            opts,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let text = pdf_extract_text(&bytes, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, text.as_bytes())?;
            Ok(true)
        }
        Commands::ExtractPages {
            input,
            output,
            opts,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let val = pdf_extract_pages(&bytes, &opts_val).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::CleanText {
            input,
            output,
            opts,
        } => {
            let raw = read_input_string(&input)?;
            let opts_val = parse_opts(&opts)?;
            let cleaned = pdf_clean_text(&raw, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, cleaned.as_bytes())?;
            Ok(true)
        }
        Commands::ExtractKv {
            input,
            keys,
            key,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let mut all_keys: Vec<Option<String>> = keys.into_iter().map(Some).collect();
            all_keys.extend(key.into_iter().map(Some));
            if all_keys.is_empty() {
                return Err("provide at least one key via --keys or --key".to_string());
            }
            let val = pdf_extract_kv(&bytes, &all_keys).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::StripWatermarks {
            input,
            output,
            patterns,
            opts,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = merge_patterns_into_opts(parse_opts(&opts)?, &patterns)?;
            let out_bytes = pdf_strip_watermarks(&bytes, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::Sanitize {
            input,
            output,
            opts,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let out_bytes = pdf_sanitize(&bytes, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::Slice {
            input,
            pages,
            output,
        } => {
            let bytes = read_input_bytes(&input)?;
            let page_opts: Vec<Option<i32>> = pages.into_iter().map(Some).collect();
            let out_bytes = pdf_slice(&bytes, &page_opts).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::Merge { inputs, output } => {
            if inputs.len() < 2 {
                return Err("merge requires at least 2 input PDFs".to_string());
            }
            let mut pdfs: Vec<Option<Vec<u8>>> = Vec::with_capacity(inputs.len());
            for p in &inputs {
                pdfs.push(Some(read_input_bytes(p)?));
            }
            let out_bytes = pdf_merge(&pdfs).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::FromText {
            title,
            body,
            body_file,
            opts,
            output,
        } => {
            let body_text = match (body, body_file) {
                (Some(b), _) => b,
                (None, Some(path)) => read_input_string(&path)?,
                (None, None) => read_input_string("-")?,
            };
            let opts_val = parse_opts(&opts)?;
            let out_bytes = pdf_from_text(&title, &body_text, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::FromTable {
            title,
            headers,
            rows_json,
            rows_file,
            opts,
            output,
        } => {
            let rows_raw = match (rows_json, rows_file) {
                (Some(r), _) => r,
                (None, Some(path)) => read_input_string(&path)?,
                (None, None) => read_input_string("-")?,
            };
            let rows_val: Value =
                serde_json::from_str(&rows_raw).map_err(|e| format!("invalid rows JSON: {e}"))?;
            let opts_val = parse_opts(&opts)?;
            let hdrs: Vec<Option<String>> = headers.into_iter().map(Some).collect();
            let out_bytes =
                pdf_from_table(&title, &hdrs, &rows_val, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::Compose {
            doc_json,
            doc_file,
            images,
            output,
        } => {
            let doc_raw = match (doc_json, doc_file) {
                (Some(d), _) => d,
                (None, Some(path)) => read_input_string(&path)?,
                (None, None) => read_input_string("-")?,
            };
            let doc_val: Value =
                serde_json::from_str(&doc_raw).map_err(|e| format!("invalid doc JSON: {e}"))?;
            let mut img_list: Vec<Option<Vec<u8>>> = Vec::with_capacity(images.len());
            for img_path in &images {
                let bytes = fs::read(img_path).map_err(|e| {
                    format!("failed to read image '{}': {e}", img_path.display())
                })?;
                img_list.push(Some(bytes));
            }
            let out_bytes = pdf_compose(&doc_val, &img_list).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::Stamp {
            input,
            label,
            position,
            include_sha256,
            include_page_numbers,
            opts,
            output,
        } => {
            let bytes = read_input_bytes(&input)?;
            let base_opts = parse_opts(&opts)?;
            let merged_opts = merge_stamp_opts(
                base_opts,
                position.as_deref(),
                include_sha256,
                include_page_numbers,
            );
            let out_bytes = pdf_stamp(&bytes, &label, &merged_opts).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::XlsxInspect {
            input,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let val = xlsx_inspect(&bytes).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::XlsxRead {
            input,
            sheet,
            opts,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let val = xlsx_read_sheet(&bytes, sheet.as_deref(), &opts_val).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::XlsxToCsv {
            input,
            sheet,
            opts,
            output,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let csv = xlsx_to_csv(&bytes, sheet.as_deref(), &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, csv.as_bytes())?;
            Ok(true)
        }
        Commands::CsvClean {
            input,
            opts,
            output,
            pretty,
        } => {
            let bytes = read_input_bytes(&input)?;
            let opts_val = parse_opts(&opts)?;
            let val = csv_clean(&bytes, &opts_val).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::XlsxFromJson {
            input,
            opts,
            output,
        } => {
            let raw = read_input_string(&input)?;
            let rows_val: Value = serde_json::from_str(&raw)
                .map_err(|e| format!("invalid JSON input: {e}"))?;
            let opts_val = parse_opts(&opts)?;
            let out_bytes = xlsx_from_json(&rows_val, &opts_val).map_err(map_core_err)?;
            write_output_bytes(&output, &out_bytes)?;
            Ok(true)
        }
        Commands::XlsxDiff {
            file_a,
            file_b,
            sheet,
            output,
            pretty,
        } => {
            let bytes_a = read_input_bytes(&file_a)?;
            let bytes_b = read_input_bytes(&file_b)?;
            let val = xlsx_diff(&bytes_a, &bytes_b, sheet.as_deref()).map_err(map_core_err)?;
            write_json_output(&output, &val, pretty)?;
            Ok(true)
        }
        Commands::Batch {
            action,
            input_dir,
            recursive,
            output_dir,
            jobs,
            continue_on_error: _,
            fail_fast,
            report_json,
            patterns,
            opts,
            label,
            position,
            include_sha256,
            include_page_numbers,
            pretty,
        } => {
            let base_opts = parse_opts(&opts)?;
            let base_opts = if action == BatchAction::StripWatermarks {
                merge_patterns_into_opts(base_opts, &patterns)?
            } else {
                base_opts
            };
            let final_opts = if action == BatchAction::Stamp {
                merge_stamp_opts(
                    base_opts,
                    position.as_deref(),
                    include_sha256,
                    include_page_numbers,
                )
            } else {
                base_opts
            };
            run_batch(
                action,
                &input_dir,
                recursive,
                output_dir.as_deref(),
                jobs,
                fail_fast,
                report_json.as_deref(),
                &final_opts,
                label.as_deref(),
                pretty,
            )
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "lingjiaoxiao_cli_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_cli_parse_all_subcommands() {
        let _ = Cli::try_parse_from(["lingjiaoxiao", "inspect", "a.pdf", "--pretty"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "fonts", "-"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "scan-pages", "a.pdf"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "detect-watermarks", "a.pdf"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "extract-text", "a.pdf", "-o", "out.txt"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "extract-pages", "a.pdf", "--pretty"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "clean-text", "-"]).unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "extract-kv",
            "a.pdf",
            "--keys",
            "Invoice,Amount",
            "--key",
            "Vendor",
        ])
        .unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "strip-watermarks", "a.pdf", "-o", "b.pdf"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "sanitize", "a.pdf", "-o", "b.pdf"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "slice", "a.pdf", "--pages", "1,3", "-o", "b.pdf"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "merge", "a.pdf", "b.pdf", "-o", "c.pdf"]).unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "from-text",
            "--title",
            "Hello",
            "--body",
            "World",
            "-o",
            "out.pdf",
        ])
        .unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "from-table",
            "--title",
            "T",
            "--headers",
            "A,B",
            "--rows-json",
            r#"[["1","2"]]"#,
        ])
        .unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "compose",
            "--doc-json",
            r#"{"title":"D","sections":[]}"#,
        ])
        .unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "stamp",
            "a.pdf",
            "--label",
            "CONFIDENTIAL",
            "--position",
            "diagonal",
            "--include-sha256",
            "--include-page-numbers",
        ])
        .unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "batch",
            "strip-watermarks",
            "/tmp/in",
            "--recursive",
            "--output-dir",
            "/tmp/out",
            "--jobs",
            "4",
            "--report-json",
            "/tmp/report.json",
        ])
        .unwrap();
    }

    #[test]
    fn test_batch_recursive_hierarchy_and_corrupt_resilience() {
        let root = temp_test_dir("batch_resilience");
        let in_dir = root.join("in");
        let out_dir = root.join("out");
        let report_path = root.join("report.json");
        fs::create_dir_all(in_dir.join("sub1")).unwrap();
        fs::create_dir_all(in_dir.join("sub2/deep")).unwrap();

        let base = pdf_from_text("Doc 1", "Revenue grew 25% YoY.", &json!({})).unwrap();
        let stamped = pdf_stamp(&base, "INTERNAL DRAFT", &json!({"position": "diagonal"})).unwrap();
        let doc2 = pdf_from_text("Doc 2", "Margin reached 30.5%.", &json!({})).unwrap();

        fs::write(in_dir.join("sub1/doc1.pdf"), &stamped).unwrap();
        fs::write(in_dir.join("sub2/deep/doc2.PDF"), &doc2).unwrap();
        fs::write(in_dir.join("sub2/corrupt.pdf"), b"%PDF-1.7 broken bytes").unwrap();

        let ok = run_batch(
            BatchAction::StripWatermarks,
            &in_dir,
            true,
            Some(&out_dir),
            Some(2),
            false,
            Some(&report_path),
            &json!({"watermark_patterns": ["INTERNAL DRAFT"]}),
            None,
            false,
        )
        .unwrap();
        assert!(ok);

        let report: Value =
            serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();
        assert_eq!(report["total"], 3);
        assert_eq!(report["succeeded"], 2);
        assert_eq!(report["failed"], 1);

        // Verify relative subfolder hierarchy preserved
        let out1 = out_dir.join("sub1/doc1.pdf");
        let out2 = out_dir.join("sub2/deep/doc2.pdf");
        assert!(out1.is_file());
        assert!(out2.is_file());
        assert!(!out_dir.join("sub2/corrupt.pdf").exists());

        // Verify watermark actually stripped from doc1
        let stripped_bytes = fs::read(&out1).unwrap();
        let det = pdf_detect_watermarks(&stripped_bytes).unwrap();
        assert_eq!(det["suspected"], false);

        // Verify deterministic sorted order in report.files
        let inputs: Vec<&str> = report["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["input"].as_str().unwrap())
            .collect();
        assert_eq!(
            inputs,
            vec!["sub1/doc1.pdf", "sub2/corrupt.pdf", "sub2/deep/doc2.PDF"]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_batch_extract_text_and_stamp() {
        let root = temp_test_dir("batch_extract_stamp");
        let in_dir = root.join("in");
        let txt_dir = root.join("txt");
        let stamp_dir = root.join("stamped");
        fs::create_dir_all(&in_dir).unwrap();

        let doc = pdf_from_text("Alpha", "Batch extraction works cleanly.", &json!({})).unwrap();
        fs::write(in_dir.join("alpha.pdf"), &doc).unwrap();

        run_batch(
            BatchAction::ExtractText,
            &in_dir,
            false,
            Some(&txt_dir),
            Some(1),
            true,
            None,
            &json!({}),
            None,
            false,
        )
        .unwrap();
        let extracted = fs::read_to_string(txt_dir.join("alpha.txt")).unwrap();
        assert!(extracted.contains("Batch extraction works cleanly."));

        let stamp_opts = merge_stamp_opts(json!({}), Some("footer"), true, true);
        run_batch(
            BatchAction::Stamp,
            &in_dir,
            false,
            Some(&stamp_dir),
            Some(1),
            true,
            None,
            &stamp_opts,
            Some("APPROVED"),
            false,
        )
        .unwrap();
        let stamped_bytes = fs::read(stamp_dir.join("alpha.pdf")).unwrap();
        let txt = pdf_extract_text(&stamped_bytes, &json!({"strip_watermarks": false})).unwrap();
        assert!(txt.contains("APPROVED"));
        assert!(txt.contains("SHA256:"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_cli_v020_patterns_and_excel_subcommands() {
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "strip-watermarks",
            "a.pdf",
            "-p",
            "footer one",
            "--pattern",
            "footer two",
            "-o",
            "clean.pdf",
        ])
        .unwrap();
        let _ = Cli::try_parse_from([
            "lingjiaoxiao",
            "batch",
            "strip-watermarks",
            "./in",
            "-r",
            "-o",
            "./out",
            "-p",
            "confidential",
        ])
        .unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "xlsx-inspect", "a.xlsx", "--pretty"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "xlsx-read", "a.xlsx", "--sheet", "S1"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "xlsx-to-csv", "a.xlsx", "-o", "a.csv"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "csv-clean", "raw.csv", "--pretty"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "xlsx-from-json", "rows.json", "-o", "out.xlsx"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "xlsx-diff", "a.xlsx", "b.xlsx", "--pretty"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "batch", "xlsx-inspect", "./in"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "batch", "xlsx-to-csv", "./in", "-o", "./out"]).unwrap();
        let _ = Cli::try_parse_from(["lingjiaoxiao", "batch", "csv-clean", "./in", "-o", "./out"]).unwrap();

        let merged = merge_patterns_into_opts(
            json!({"watermark_patterns": ["alpha"]}),
            &["beta".to_string(), "gamma".to_string()],
        )
        .unwrap();
        assert_eq!(merged["watermark_patterns"], json!(["alpha", "beta", "gamma"]));
    }
}
