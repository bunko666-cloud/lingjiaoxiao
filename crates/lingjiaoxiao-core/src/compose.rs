//! Group D: High-Quality PDF Generation, Baseniao PNG Chart Composition, and Stamping.

use std::fmt::Write as _;
use std::io::Cursor;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde_json::{json, Value};

use crate::error::{validate_opts_keys, ParamError, Result};
use crate::pdf_util::{
    deref_dict, flate_compress, load_pdf, make_compressed_stream, page_media_box,
    pdf_literal_string, resolve_inherited, save_deterministic, sha256_hex,
};

/// Standard page dimensions in points (72 pt = 1 inch).
fn page_dimensions(size_name: &str, landscape: bool) -> Result<(f64, f64)> {
    let (w, h) = match size_name.to_lowercase().as_str() {
        "" | "a4" => (595.28, 841.89),
        "letter" => (612.0, 792.0),
        "legal" => (612.0, 1008.0),
        other => {
            return Err(ParamError::new(format!(
                "unsupported page_size '{other}' (supported: a4, letter, legal)"
            )));
        }
    };
    if landscape {
        Ok((h, w))
    } else {
        Ok((w, h))
    }
}

/// Parse hex color "#RRGGBB" into normalized PDF RGB (0.0..=1.0).
fn parse_hex_rgb(hex_str: &str, default: (f64, f64, f64)) -> Result<(f64, f64, f64)> {
    let s = hex_str.trim();
    if s.is_empty() {
        return Ok(default);
    }
    let raw = s.strip_prefix('#').unwrap_or(s);
    if raw.len() != 6 || !raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ParamError::new(format!(
            "invalid hex color '{hex_str}' (expected #RRGGBB)"
        )));
    }
    let r = u8::from_str_radix(&raw[0..2], 16).unwrap_or(0) as f64 / 255.0;
    let g = u8::from_str_radix(&raw[2..4], 16).unwrap_or(0) as f64 / 255.0;
    let b = u8::from_str_radix(&raw[4..6], 16).unwrap_or(0) as f64 / 255.0;
    Ok((r, g, b))
}

/// Approximate Helvetica glyph width in ems (1/1000 of font size) for accurate wrapping.
fn helvetica_char_width_em(ch: char, bold: bool) -> f64 {
    let base = match ch {
        ' ' => 0.278,
        '!' | 'i' | 'l' | '|' | '.' | ',' | ':' | ';' | '\'' | '\u{0060}' => 0.278,
        'I' | 'j' | 't' | 'f' | '(' | ')' | '[' | ']' | '{' | '}' | '/' | '\\' => 0.333,
        'r' | '-' | '"' => 0.350,
        's' | 'c' | 'z' | 'k' | 'v' | 'x' | 'y' | 'J' | '?' => 0.500,
        'a' | 'b' | 'd' | 'e' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' | '0'..='9' | '$' | '+'
        | '=' => 0.556,
        'A' | 'B' | 'E' | 'F' | 'K' | 'L' | 'P' | 'S' | 'T' | 'V' | 'X' | 'Y' | 'Z' => 0.667,
        'C' | 'D' | 'G' | 'H' | 'N' | 'O' | 'Q' | 'R' | 'U' | 'w' => 0.722,
        'M' | 'm' | 'W' | '%' | '@' => 0.833,
        _ => 0.556,
    };
    if bold {
        base * 1.06
    } else {
        base
    }
}

fn measure_text_pt(s: &str, font_size: f64, bold: bool) -> f64 {
    s.chars()
        .map(|c| helvetica_char_width_em(c, bold) * font_size)
        .sum()
}

/// Word-wrap text into lines that fit within max_width_pt.
fn wrap_text(text: &str, font_size: f64, bold: bool, max_width_pt: f64) -> Vec<String> {
    let mut lines = Vec::new();
    let max_w = max_width_pt.max(font_size * 2.0);

    for raw_para in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        if raw_para.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_w = 0.0;
        let space_w = helvetica_char_width_em(' ', bold) * font_size;

        for word in raw_para.split_whitespace() {
            let word_w = measure_text_pt(word, font_size, bold);
            if current.is_empty() {
                if word_w <= max_w {
                    current.push_str(word);
                    current_w = word_w;
                } else {
                    for ch in word.chars() {
                        let cw = helvetica_char_width_em(ch, bold) * font_size;
                        if current_w + cw > max_w && !current.is_empty() {
                            lines.push(std::mem::take(&mut current));
                            current_w = 0.0;
                        }
                        current.push(ch);
                        current_w += cw;
                    }
                }
            } else if current_w + space_w + word_w <= max_w {
                current.push(' ');
                current.push_str(word);
                current_w += space_w + word_w;
            } else {
                lines.push(std::mem::take(&mut current));
                if word_w <= max_w {
                    current.push_str(word);
                    current_w = word_w;
                } else {
                    current_w = 0.0;
                    for ch in word.chars() {
                        let cw = helvetica_char_width_em(ch, bold) * font_size;
                        if current_w + cw > max_w && !current.is_empty() {
                            lines.push(std::mem::take(&mut current));
                            current_w = 0.0;
                        }
                        current.push(ch);
                        current_w += cw;
                    }
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Decoded PNG ready for PDF Image XObject embedding.
struct DecodedPng {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    alpha: Option<Vec<u8>>,
}

fn decode_png_bytes(bytes: &[u8]) -> Result<DecodedPng> {
    if bytes.len() < 8 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(ParamError::new("invalid PNG image: missing PNG signature"));
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| ParamError::new(format!("invalid PNG header: {e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| ParamError::new(format!("failed to decode PNG frame: {e}")))?;
    let data = &buf[..info.buffer_size()];
    let pixel_count = (info.width as usize) * (info.height as usize);

    match info.color_type {
        png::ColorType::Rgb => Ok(DecodedPng {
            width: info.width,
            height: info.height,
            rgb: data.to_vec(),
            alpha: None,
        }),
        png::ColorType::Rgba => {
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            let mut alpha = Vec::with_capacity(pixel_count);
            let mut has_transparency = false;
            for px in data.chunks_exact(4) {
                rgb.push(px[0]);
                rgb.push(px[1]);
                rgb.push(px[2]);
                alpha.push(px[3]);
                if px[3] < 255 {
                    has_transparency = true;
                }
            }
            Ok(DecodedPng {
                width: info.width,
                height: info.height,
                rgb,
                alpha: if has_transparency { Some(alpha) } else { None },
            })
        }
        png::ColorType::Grayscale => {
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            for &g in data {
                rgb.push(g);
                rgb.push(g);
                rgb.push(g);
            }
            Ok(DecodedPng {
                width: info.width,
                height: info.height,
                rgb,
                alpha: None,
            })
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            let mut alpha = Vec::with_capacity(pixel_count);
            let mut has_transparency = false;
            for px in data.chunks_exact(2) {
                rgb.push(px[0]);
                rgb.push(px[0]);
                rgb.push(px[0]);
                alpha.push(px[1]);
                if px[1] < 255 {
                    has_transparency = true;
                }
            }
            Ok(DecodedPng {
                width: info.width,
                height: info.height,
                rgb,
                alpha: if has_transparency { Some(alpha) } else { None },
            })
        }
        other => Err(ParamError::new(format!(
            "unsupported PNG color type: {other:?}"
        ))),
    }
}

struct PdfBuilder {
    page_w: f64,
    page_h: f64,
    margin_x: f64,
    margin_top: f64,
    margin_bottom: f64,
    accent: (f64, f64, f64),
    footer_text: Option<String>,
    show_page_numbers: bool,
    title_meta: Option<String>,
    pages: Vec<String>,
    cursor_y: f64,
    images: Vec<(String, DecodedPng)>,
}

impl PdfBuilder {
    fn new(
        page_w: f64,
        page_h: f64,
        accent: (f64, f64, f64),
        footer_text: Option<String>,
        show_page_numbers: bool,
        title_meta: Option<String>,
    ) -> Self {
        let margin_top = 52.0;
        let mut b = Self {
            page_w,
            page_h,
            margin_x: 48.0,
            margin_top,
            margin_bottom: 52.0,
            accent,
            footer_text,
            show_page_numbers,
            title_meta,
            pages: Vec::new(),
            cursor_y: page_h - margin_top,
            images: Vec::new(),
        };
        b.new_page();
        b
    }

    fn content_width(&self) -> f64 {
        self.page_w - 2.0 * self.margin_x
    }

    fn cur(&mut self) -> &mut String {
        self.pages.last_mut().expect("at least one page")
    }

    fn new_page(&mut self) {
        self.pages.push(String::with_capacity(2048));
        self.cursor_y = self.page_h - self.margin_top;
    }

    fn ensure_space(&mut self, needed_pt: f64) {
        if self.cursor_y - needed_pt < self.margin_bottom {
            self.new_page();
        }
    }

    fn draw_title_banner(&mut self, title: &str, subtitle: Option<&str>) {
        let (ar, ag, ab) = self.accent;
        let x0 = self.margin_x;
        let cw = self.content_width();

        let stripe_y = self.cursor_y + 8.0;
        let _ = writeln!(
            self.cur(),
            "q {ar:.3} {ag:.3} {ab:.3} rg {x0:.2} {stripe_y:.2} {cw:.2} 3.5 re f Q"
        );
        self.cursor_y -= 14.0;

        let title_lines = wrap_text(title, 18.0, true, cw);
        for line in title_lines {
            self.ensure_space(24.0);
            let y = self.cursor_y;
            let lit = pdf_literal_string(&line);
            let _ = writeln!(
                self.cur(),
                "BT 0.118 0.161 0.231 rg /F2 18 Tf 1 0 0 1 {x0:.2} {y:.2} Tm {lit} Tj ET"
            );
            self.cursor_y -= 23.0;
        }

        if let Some(sub) = subtitle {
            if !sub.trim().is_empty() {
                self.cursor_y -= 2.0;
                let sub_lines = wrap_text(sub, 10.5, false, cw);
                for line in sub_lines {
                    self.ensure_space(15.0);
                    let y = self.cursor_y;
                    let lit = pdf_literal_string(&line);
                    let _ = writeln!(
                        self.cur(),
                        "BT 0.392 0.455 0.545 rg /F1 10.5 Tf 1 0 0 1 {x0:.2} {y:.2} Tm {lit} Tj ET"
                    );
                    self.cursor_y -= 14.5;
                }
            }
        }

        self.cursor_y -= 4.0;
        let rule_y = self.cursor_y;
        let x1 = x0 + cw;
        let _ = writeln!(
            self.cur(),
            "q 0.796 0.835 0.882 RG 0.75 w {x0:.2} {rule_y:.2} m {x1:.2} {rule_y:.2} l S Q"
        );
        self.cursor_y -= 18.0;
    }

    fn draw_heading(&mut self, text: &str, level: u32) {
        let (size, leading, space_before) = if level <= 1 {
            (13.5, 18.0, 10.0)
        } else {
            (11.5, 15.5, 8.0)
        };
        let cw = self.content_width();
        let x0 = self.margin_x;
        let (ar, ag, ab) = self.accent;

        self.cursor_y -= space_before;
        let lines = wrap_text(text, size, true, cw - 8.0);
        self.ensure_space(lines.len() as f64 * leading + 8.0);

        if level <= 1 {
            let bar_h = lines.len() as f64 * leading - 3.0;
            let bar_y = self.cursor_y - bar_h + size * 0.82;
            let _ = writeln!(
                self.cur(),
                "q {ar:.3} {ag:.3} {ab:.3} rg {x0:.2} {bar_y:.2} 3.0 {bar_h:.2} re f Q"
            );
        }

        let tx = if level <= 1 { x0 + 9.0 } else { x0 };
        for line in lines {
            let y = self.cursor_y;
            let lit = pdf_literal_string(&line);
            let _ = writeln!(
                self.cur(),
                "BT 0.118 0.161 0.231 rg /F2 {size:.1} Tf 1 0 0 1 {tx:.2} {y:.2} Tm {lit} Tj ET"
            );
            self.cursor_y -= leading;
        }
        self.cursor_y -= 4.0;
    }

    fn draw_paragraph(&mut self, text: &str, font_size: f64) {
        let leading = font_size * 1.48;
        let cw = self.content_width();
        let x0 = self.margin_x;
        let lines = wrap_text(text, font_size, false, cw);

        for line in lines {
            if line.is_empty() {
                self.cursor_y -= leading * 0.55;
                continue;
            }
            self.ensure_space(leading);
            let y = self.cursor_y;
            let lit = pdf_literal_string(&line);
            let _ = writeln!(
                self.cur(),
                "BT 0.200 0.255 0.333 rg /F1 {font_size:.1} Tf 1 0 0 1 {x0:.2} {y:.2} Tm {lit} Tj ET"
            );
            self.cursor_y -= leading;
        }
        self.cursor_y -= 7.0;
    }

    fn draw_callout(&mut self, title: Option<&str>, text: &str) {
        let cw = self.content_width();
        let x0 = self.margin_x;
        let pad_x = 12.0;
        let pad_y = 9.0;
        let body_lines = wrap_text(text, 9.5, false, cw - pad_x * 2.0 - 4.0);
        let title_h = if title.is_some_and(|t| !t.trim().is_empty()) {
            15.0
        } else {
            0.0
        };
        let box_h = pad_y * 2.0 + title_h + body_lines.len() as f64 * 13.5;

        self.ensure_space(box_h + 10.0);
        let box_bottom = self.cursor_y - box_h + 10.0;
        let (ar, ag, ab) = self.accent;

        let _ = writeln!(
            self.cur(),
            "q 0.945 0.961 0.976 rg {x0:.2} {box_bottom:.2} {cw:.2} {box_h:.2} re f \
             {ar:.3} {ag:.3} {ab:.3} rg {x0:.2} {box_bottom:.2} 3.5 {box_h:.2} re f Q"
        );

        let mut ty = box_bottom + box_h - pad_y - 9.5;
        let tx = x0 + pad_x + 3.0;
        if let Some(t) = title {
            if !t.trim().is_empty() {
                let lit = pdf_literal_string(t);
                let _ = writeln!(
                    self.cur(),
                    "BT 0.118 0.161 0.231 rg /F2 10.0 Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET"
                );
                ty -= 15.0;
            }
        }
        for line in body_lines {
            let lit = pdf_literal_string(&line);
            let _ = writeln!(
                self.cur(),
                "BT 0.200 0.255 0.333 rg /F1 9.5 Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET"
            );
            ty -= 13.5;
        }

        self.cursor_y = box_bottom - 12.0;
    }

    fn draw_table(
        &mut self,
        headers: &[String],
        rows: &[Vec<String>],
        caption: Option<&str>,
    ) -> Result<()> {
        if headers.is_empty() {
            return Err(ParamError::new("table headers must not be empty"));
        }
        let ncols = headers.len();
        let cw = self.content_width();
        let x0 = self.margin_x;
        let font_size = 9.0;
        let line_h = 12.5;
        let cell_pad_x = 6.0;
        let cell_pad_y = 5.0;

        let mut weights = vec![1.0f64; ncols];
        for (c, h) in headers.iter().enumerate() {
            weights[c] = weights[c].max(h.chars().count() as f64 + 2.0);
        }
        for row in rows.iter().take(40) {
            for (c, cell) in row.iter().take(ncols).enumerate() {
                let w = (cell.chars().count().min(36) as f64) + 2.0;
                weights[c] = weights[c].max(w);
            }
        }
        let total_w: f64 = weights.iter().sum();
        let col_widths: Vec<f64> = weights
            .iter()
            .map(|w| (cw * w / total_w).max(42.0))
            .collect();
        let sum_cw: f64 = col_widths.iter().sum();
        let col_widths: Vec<f64> = col_widths.iter().map(|w| w * cw / sum_cw).collect();

        let mut numeric_col = vec![false; ncols];
        if !rows.is_empty() {
            for c in 0..ncols {
                let mut non_empty = 0usize;
                let mut num_like = 0usize;
                for row in rows {
                    if let Some(cell) = row.get(c) {
                        let t = cell.trim();
                        if !t.is_empty() {
                            non_empty += 1;
                            if is_numeric_cell(t) {
                                num_like += 1;
                            }
                        }
                    }
                }
                if non_empty > 0 && num_like * 10 >= non_empty * 8 {
                    numeric_col[c] = true;
                }
            }
        }

        let draw_header = |b: &mut PdfBuilder| {
            let mut max_lines = 1usize;
            let wrapped_headers: Vec<Vec<String>> = headers
                .iter()
                .enumerate()
                .map(|(c, h)| {
                    let wl = wrap_text(h, font_size, true, col_widths[c] - cell_pad_x * 2.0);
                    max_lines = max_lines.max(wl.len());
                    wl
                })
                .collect();
            let row_h = max_lines as f64 * line_h + cell_pad_y * 2.0;
            b.ensure_space(row_h + 18.0);
            let y_top = b.cursor_y + 8.0;
            let y_bot = y_top - row_h;

            let _ = writeln!(
                b.cur(),
                "q 0.118 0.161 0.231 rg {x0:.2} {y_bot:.2} {cw:.2} {row_h:.2} re f Q"
            );

            let mut cx = x0;
            for (c, wlines) in wrapped_headers.iter().enumerate() {
                for (li, line) in wlines.iter().enumerate() {
                    let ty = y_top - cell_pad_y - (li as f64 + 0.78) * line_h;
                    let text_w = measure_text_pt(line, font_size, true);
                    let tx = if numeric_col[c] {
                        (cx + col_widths[c] - cell_pad_x - text_w).max(cx + cell_pad_x)
                    } else {
                        cx + cell_pad_x
                    };
                    let lit = pdf_literal_string(line);
                    let _ = writeln!(
                        b.cur(),
                        "BT 1.0 1.0 1.0 rg /F2 {font_size:.1} Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET"
                    );
                }
                cx += col_widths[c];
            }
            b.cursor_y = y_bot - 8.0;
        };

        draw_header(self);

        for (r_idx, row) in rows.iter().enumerate() {
            let mut max_lines = 1usize;
            let wrapped_cells: Vec<Vec<String>> = (0..ncols)
                .map(|c| {
                    let cell_str = row.get(c).map(String::as_str).unwrap_or("");
                    let wl = wrap_text(cell_str, font_size, false, col_widths[c] - cell_pad_x * 2.0);
                    max_lines = max_lines.max(wl.len());
                    wl
                })
                .collect();

            let row_h = max_lines as f64 * line_h + cell_pad_y * 2.0;
            if self.cursor_y + 8.0 - row_h < self.margin_bottom {
                self.new_page();
                draw_header(self);
            }

            let y_top = self.cursor_y + 8.0;
            let y_bot = y_top - row_h;

            if r_idx % 2 == 1 {
                let _ = writeln!(
                    self.cur(),
                    "q 0.973 0.980 0.988 rg {x0:.2} {y_bot:.2} {cw:.2} {row_h:.2} re f Q"
                );
            }
            let x1 = x0 + cw;
            let _ = writeln!(
                self.cur(),
                "q 0.886 0.910 0.941 RG 0.5 w {x0:.2} {y_bot:.2} m {x1:.2} {y_bot:.2} l S Q"
            );

            let mut cx = x0;
            for (c, wlines) in wrapped_cells.iter().enumerate() {
                for (li, line) in wlines.iter().enumerate() {
                    let ty = y_top - cell_pad_y - (li as f64 + 0.78) * line_h;
                    let text_w = measure_text_pt(line, font_size, false);
                    let tx = if numeric_col[c] {
                        (cx + col_widths[c] - cell_pad_x - text_w).max(cx + cell_pad_x)
                    } else {
                        cx + cell_pad_x
                    };
                    let lit = pdf_literal_string(line);
                    let _ = writeln!(
                        self.cur(),
                        "BT 0.200 0.255 0.333 rg /F1 {font_size:.1} Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET"
                    );
                }
                cx += col_widths[c];
            }
            self.cursor_y = y_bot - 8.0;
        }

        if let Some(cap) = caption {
            if !cap.trim().is_empty() {
                self.ensure_space(16.0);
                let y = self.cursor_y - 2.0;
                let lit = pdf_literal_string(cap);
                let _ = writeln!(
                    self.cur(),
                    "BT 0.392 0.455 0.545 rg /F1 8.5 Tf 1 0 0 1 {x0:.2} {y:.2} Tm {lit} Tj ET"
                );
                self.cursor_y -= 14.0;
            }
        }
        self.cursor_y -= 10.0;
        Ok(())
    }

    fn draw_png_image(
        &mut self,
        png_bytes: &[u8],
        width_pct: f64,
        caption: Option<&str>,
    ) -> Result<()> {
        let decoded = decode_png_bytes(png_bytes)?;
        let pct = width_pct.clamp(15.0, 100.0) / 100.0;
        let cw = self.content_width();
        let max_avail_h = self.page_h - self.margin_top - self.margin_bottom - 32.0;

        let mut draw_w = cw * pct;
        let mut draw_h = draw_w * (decoded.height as f64) / (decoded.width as f64);
        if draw_h > max_avail_h {
            let scale = max_avail_h / draw_h;
            draw_w *= scale;
            draw_h *= scale;
        }

        let caption_h = if caption.is_some_and(|c| !c.trim().is_empty()) {
            16.0
        } else {
            0.0
        };
        let total_needed = draw_h + caption_h + 14.0;
        self.ensure_space(total_needed);

        let img_idx = self.images.len();
        let img_name = format!("Im{img_idx}");
        self.images.push((img_name.clone(), decoded));

        let x_img = self.margin_x + (cw - draw_w) / 2.0;
        let y_img = self.cursor_y - draw_h + 6.0;

        let _ = writeln!(
            self.cur(),
            "q {draw_w:.2} 0 0 {draw_h:.2} {x_img:.2} {y_img:.2} cm /{img_name} Do Q"
        );
        let _ = writeln!(
            self.cur(),
            "q 0.847 0.875 0.910 RG 0.6 w {x_img:.2} {y_img:.2} {draw_w:.2} {draw_h:.2} re S Q"
        );

        self.cursor_y = y_img - 13.0;

        if let Some(cap) = caption {
            if !cap.trim().is_empty() {
                let cap_w = measure_text_pt(cap, 8.5, false);
                let cx = self.margin_x + ((cw - cap_w) / 2.0).max(0.0);
                let cy = self.cursor_y;
                let lit = pdf_literal_string(cap);
                let _ = writeln!(
                    self.cur(),
                    "BT 0.392 0.455 0.545 rg /F1 8.5 Tf 1 0 0 1 {cx:.2} {cy:.2} Tm {lit} Tj ET"
                );
                self.cursor_y -= 14.0;
            }
        }
        self.cursor_y -= 8.0;
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        let total_pages = self.pages.len();
        let x0 = self.margin_x;
        let x1 = self.page_w - self.margin_x;

        for (i, content) in self.pages.iter_mut().enumerate() {
            let rule_y = self.margin_bottom - 16.0;
            let text_y = self.margin_bottom - 28.0;
            let _ = writeln!(
                content,
                "q 0.847 0.875 0.910 RG 0.5 w {x0:.2} {rule_y:.2} m {x1:.2} {rule_y:.2} l S Q"
            );
            if let Some(ref ft) = self.footer_text {
                if !ft.trim().is_empty() {
                    let lit = pdf_literal_string(ft);
                    let _ = writeln!(
                        content,
                        "BT 0.455 0.510 0.588 rg /F1 8.0 Tf 1 0 0 1 {x0:.2} {text_y:.2} Tm {lit} Tj ET"
                    );
                }
            }
            if self.show_page_numbers {
                let pstr = format!("Page {} / {}", i + 1, total_pages);
                let pw = measure_text_pt(&pstr, 8.0, false);
                let px = x1 - pw;
                let lit = pdf_literal_string(&pstr);
                let _ = writeln!(
                    content,
                    "BT 0.455 0.510 0.588 rg /F1 8.0 Tf 1 0 0 1 {px:.2} {text_y:.2} Tm {lit} Tj ET"
                );
            }
        }

        let mut doc = Document::with_version("1.4");
        let pages_root_id = doc.new_object_id();

        let f1_id = add_type1_font(&mut doc, "Helvetica");
        let f2_id = add_type1_font(&mut doc, "Helvetica-Bold");
        let f3_id = add_type1_font(&mut doc, "Courier");

        let mut font_res = Dictionary::new();
        font_res.set("F1", Object::Reference(f1_id));
        font_res.set("F2", Object::Reference(f2_id));
        font_res.set("F3", Object::Reference(f3_id));

        let mut xobj_res = Dictionary::new();
        for (name, img) in self.images {
            let smask_id = if let Some(alpha_bytes) = img.alpha {
                let comp = flate_compress(&alpha_bytes)?;
                let mut sm_dict = Dictionary::new();
                sm_dict.set("Type", Object::Name(b"XObject".to_vec()));
                sm_dict.set("Subtype", Object::Name(b"Image".to_vec()));
                sm_dict.set("Width", Object::Integer(img.width as i64));
                sm_dict.set("Height", Object::Integer(img.height as i64));
                sm_dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
                sm_dict.set("BitsPerComponent", Object::Integer(8));
                sm_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
                sm_dict.set("Length", Object::Integer(comp.len() as i64));
                Some(doc.add_object(Object::Stream(Stream::new(sm_dict, comp))))
            } else {
                None
            };

            let comp_rgb = flate_compress(&img.rgb)?;
            let mut im_dict = Dictionary::new();
            im_dict.set("Type", Object::Name(b"XObject".to_vec()));
            im_dict.set("Subtype", Object::Name(b"Image".to_vec()));
            im_dict.set("Width", Object::Integer(img.width as i64));
            im_dict.set("Height", Object::Integer(img.height as i64));
            im_dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
            im_dict.set("BitsPerComponent", Object::Integer(8));
            im_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            im_dict.set("Length", Object::Integer(comp_rgb.len() as i64));
            if let Some(sid) = smask_id {
                im_dict.set("SMask", Object::Reference(sid));
            }
            let im_id = doc.add_object(Object::Stream(Stream::new(im_dict, comp_rgb)));
            xobj_res.set(name, Object::Reference(im_id));
        }

        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(font_res));
        if !xobj_res.is_empty() {
            resources.set("XObject", Object::Dictionary(xobj_res));
        }
        let resources_id = doc.add_object(Object::Dictionary(resources));

        let mut page_ids: Vec<ObjectId> = Vec::with_capacity(self.pages.len());
        for content_str in self.pages {
            let stream = make_compressed_stream(Dictionary::new(), content_str.as_bytes())?;
            let content_id = doc.add_object(Object::Stream(stream));

            let mut page_dict = Dictionary::new();
            page_dict.set("Type", Object::Name(b"Page".to_vec()));
            page_dict.set("Parent", Object::Reference(pages_root_id));
            page_dict.set(
                "MediaBox",
                Object::Array(vec![
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(self.page_w as f32),
                    Object::Real(self.page_h as f32),
                ]),
            );
            page_dict.set("Resources", Object::Reference(resources_id));
            page_dict.set("Contents", Object::Reference(content_id));
            page_ids.push(doc.add_object(Object::Dictionary(page_dict)));
        }

        let mut pages_dict = Dictionary::new();
        pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
        pages_dict.set(
            "Kids",
            Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
        );
        pages_dict.set("Count", Object::Integer(page_ids.len() as i64));
        doc.objects
            .insert(pages_root_id, Object::Dictionary(pages_dict));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_root_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut info = Dictionary::new();
        if let Some(ref title) = self.title_meta {
            if !title.is_empty() {
                info.set("Title", Object::string_literal(title.as_str()));
            }
        }
        info.set("Producer", Object::string_literal("lingjiaoxiao 0.1.0"));
        let info_id = doc.add_object(Object::Dictionary(info));
        doc.trailer.set("Info", Object::Reference(info_id));

        save_deterministic(&mut doc)
    }
}

fn add_type1_font(doc: &mut Document, base_font: &str) -> ObjectId {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"Font".to_vec()));
    dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    dict.set("BaseFont", Object::Name(base_font.as_bytes().to_vec()));
    dict.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    doc.add_object(Object::Dictionary(dict))
}

fn is_numeric_cell(s: &str) -> bool {
    let cleaned = s
        .trim()
        .trim_start_matches(|c| matches!(c, '$' | '+' | '-'))
        .trim_end_matches(|c| matches!(c, '%' | 'x' | 'X'));
    if cleaned.is_empty() {
        return false;
    }
    let no_commas = cleaned.replace(',', "");
    no_commas.parse::<f64>().is_ok()
}

fn json_cell_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// 13. lingjiaoxiao_pdf_from_text(title, body, opts) -> bytea
pub fn pdf_from_text(title: &str, body: &str, opts_json: &Value) -> Result<Vec<u8>> {
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &[
                    "page_size",
                    "landscape",
                    "font_size",
                    "subtitle",
                    "footer",
                    "page_numbers",
                    "accent_color",
                ],
                &[("color", "accent_color")],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let page_size = obj
        .and_then(|m| m.get("page_size"))
        .and_then(Value::as_str)
        .unwrap_or("a4");
    let landscape = obj
        .and_then(|m| m.get("landscape"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let font_size = obj
        .and_then(|m| m.get("font_size"))
        .and_then(Value::as_f64)
        .unwrap_or(10.5)
        .clamp(7.0, 24.0);
    let subtitle = obj.and_then(|m| m.get("subtitle")).and_then(Value::as_str);
    let footer = obj
        .and_then(|m| m.get("footer"))
        .and_then(Value::as_str)
        .map(String::from);
    let show_page_numbers = obj
        .and_then(|m| m.get("page_numbers"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let accent_hex = obj
        .and_then(|m| m.get("accent_color"))
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");

    let (pw, ph) = page_dimensions(page_size, landscape)?;
    let accent = parse_hex_rgb(accent_hex, (0.059, 0.463, 0.431))?;

    let mut builder = PdfBuilder::new(
        pw,
        ph,
        accent,
        footer,
        show_page_numbers,
        Some(title.to_string()),
    );
    builder.draw_title_banner(title, subtitle);
    builder.draw_paragraph(body, font_size);
    builder.finish()
}

/// 14. lingjiaoxiao_pdf_from_table(title, headers, rows, opts) -> bytea
pub fn pdf_from_table(
    title: &str,
    headers: &[Option<String>],
    rows_json: &Value,
    opts_json: &Value,
) -> Result<Vec<u8>> {
    if headers.is_empty() {
        return Err(ParamError::new("headers must not be empty"));
    }
    let clean_headers: Vec<String> = headers
        .iter()
        .map(|h| h.clone().unwrap_or_default())
        .collect();

    let rows_arr = rows_json
        .as_array()
        .ok_or_else(|| ParamError::new("rows must be a JSON array of arrays"))?;
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(rows_arr.len());
    for (idx, r) in rows_arr.iter().enumerate() {
        let cells = r
            .as_array()
            .ok_or_else(|| ParamError::new(format!("rows[{idx}] must be a JSON array")))?;
        rows.push(cells.iter().map(json_cell_to_string).collect());
    }

    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &[
                    "page_size",
                    "landscape",
                    "subtitle",
                    "footer",
                    "caption",
                    "accent_color",
                ],
                &[("color", "accent_color")],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let page_size = obj
        .and_then(|m| m.get("page_size"))
        .and_then(Value::as_str)
        .unwrap_or("a4");
    let landscape = obj
        .and_then(|m| m.get("landscape"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let subtitle = obj.and_then(|m| m.get("subtitle")).and_then(Value::as_str);
    let footer = obj
        .and_then(|m| m.get("footer"))
        .and_then(Value::as_str)
        .map(String::from);
    let caption = obj.and_then(|m| m.get("caption")).and_then(Value::as_str);
    let accent_hex = obj
        .and_then(|m| m.get("accent_color"))
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");

    let (pw, ph) = page_dimensions(page_size, landscape)?;
    let accent = parse_hex_rgb(accent_hex, (0.059, 0.463, 0.431))?;

    let mut builder = PdfBuilder::new(pw, ph, accent, footer, true, Some(title.to_string()));
    builder.draw_title_banner(title, subtitle);
    builder.draw_table(&clean_headers, &rows, caption)?;
    builder.finish()
}

/// 15. lingjiaoxiao_pdf_compose(doc, images) -> bytea
pub fn pdf_compose(doc_json: &Value, images: &[Option<Vec<u8>>]) -> Result<Vec<u8>> {
    let obj = doc_json
        .as_object()
        .ok_or_else(|| ParamError::new("doc must be a JSON object"))?;

    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Document");
    let subtitle = obj.get("subtitle").and_then(Value::as_str);
    let footer = obj
        .get("footer")
        .and_then(Value::as_str)
        .map(String::from);
    let page_size = obj
        .get("page_size")
        .and_then(Value::as_str)
        .unwrap_or("a4");
    let landscape = obj
        .get("landscape")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let show_page_numbers = obj
        .get("page_numbers")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let accent_hex = obj
        .get("accent_color")
        .and_then(Value::as_str)
        .unwrap_or("#0F766E");

    let (pw, ph) = page_dimensions(page_size, landscape)?;
    let accent = parse_hex_rgb(accent_hex, (0.059, 0.463, 0.431))?;

    let mut builder = PdfBuilder::new(
        pw,
        ph,
        accent,
        footer,
        show_page_numbers,
        Some(title.to_string()),
    );
    builder.draw_title_banner(title, subtitle);

    let sections = obj
        .get("sections")
        .and_then(Value::as_array)
        .ok_or_else(|| ParamError::new("doc.sections must be a JSON array"))?;

    for (idx, sec) in sections.iter().enumerate() {
        let sobj = sec
            .as_object()
            .ok_or_else(|| ParamError::new(format!("doc.sections[{idx}] must be a JSON object")))?;
        let stype = sobj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| ParamError::new(format!("doc.sections[{idx}].type is required")))?;

        match stype {
            "heading" => {
                let text = sobj.get("text").and_then(Value::as_str).unwrap_or("");
                let level = sobj.get("level").and_then(Value::as_u64).unwrap_or(1) as u32;
                builder.draw_heading(text, level);
            }
            "paragraph" => {
                let text = sobj.get("text").and_then(Value::as_str).unwrap_or("");
                let fsize = sobj
                    .get("font_size")
                    .and_then(Value::as_f64)
                    .unwrap_or(10.0)
                    .clamp(7.0, 20.0);
                builder.draw_paragraph(text, fsize);
            }
            "callout" => {
                let ctitle = sobj.get("title").and_then(Value::as_str);
                let text = sobj.get("text").and_then(Value::as_str).unwrap_or("");
                builder.draw_callout(ctitle, text);
            }
            "table" => {
                let headers_arr = sobj
                    .get("headers")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ParamError::new(format!("doc.sections[{idx}].headers must be an array"))
                    })?;
                let headers: Vec<String> =
                    headers_arr.iter().map(json_cell_to_string).collect();
                let rows_arr = sobj
                    .get("rows")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ParamError::new(format!("doc.sections[{idx}].rows must be an array"))
                    })?;
                let mut rows: Vec<Vec<String>> = Vec::with_capacity(rows_arr.len());
                for (ri, r) in rows_arr.iter().enumerate() {
                    let cells = r.as_array().ok_or_else(|| {
                        ParamError::new(format!(
                            "doc.sections[{idx}].rows[{ri}] must be an array"
                        ))
                    })?;
                    rows.push(cells.iter().map(json_cell_to_string).collect());
                }
                let caption = sobj.get("caption").and_then(Value::as_str);
                builder.draw_table(&headers, &rows, caption)?;
            }
            "image" => {
                let img_idx = sobj
                    .get("image_index")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        ParamError::new(format!(
                            "doc.sections[{idx}].image_index must be a non-negative integer"
                        ))
                    })? as usize;
                let png_bytes = images
                    .get(img_idx)
                    .and_then(Option::as_deref)
                    .ok_or_else(|| {
                        ParamError::new(format!(
                            "doc.sections[{idx}].image_index {img_idx} out of bounds or NULL"
                        ))
                    })?;
                let width_pct = sobj
                    .get("width_pct")
                    .and_then(Value::as_f64)
                    .unwrap_or(92.0);
                let caption = sobj.get("caption").and_then(Value::as_str);
                builder.draw_png_image(png_bytes, width_pct, caption)?;
            }
            "page_break" => {
                builder.new_page();
            }
            other => {
                return Err(ParamError::new(format!(
                    "doc.sections[{idx}]: unknown section type '{other}'"
                )));
            }
        }
    }

    builder.finish()
}

/// 16. lingjiaoxiao_pdf_stamp(pdf, label, opts) -> bytea
pub fn pdf_stamp(pdf: &[u8], label: &str, opts_json: &Value) -> Result<Vec<u8>> {
    if label.trim().is_empty() {
        return Err(ParamError::new("stamp label must not be empty"));
    }
    let mut doc = load_pdf(pdf)?;
    let obj = match opts_json {
        Value::Object(m) => {
            validate_opts_keys(
                m,
                &[
                    "position",
                    "opacity",
                    "font_size",
                    "color",
                    "include_sha256",
                    "include_page_numbers",
                ],
                &[
                    ("sha256", "include_sha256"),
                    ("page_numbers", "include_page_numbers"),
                ],
            )?;
            Some(m)
        }
        Value::Null => None,
        _ => return Err(ParamError::new("opts must be a JSON object")),
    };

    let position = obj
        .and_then(|m| m.get("position"))
        .and_then(Value::as_str)
        .unwrap_or("diagonal")
        .to_lowercase();
    if !matches!(position.as_str(), "diagonal" | "footer" | "header") {
        return Err(ParamError::new(format!(
            "unsupported stamp position '{position}' (supported: diagonal, footer, header)"
        )));
    }

    let default_opacity = if position == "diagonal" { 0.18 } else { 0.80 };
    let opacity = obj
        .and_then(|m| m.get("opacity"))
        .and_then(Value::as_f64)
        .unwrap_or(default_opacity)
        .clamp(0.05, 1.0);

    let default_fsize = if position == "diagonal" { 44.0 } else { 8.5 };
    let font_size = obj
        .and_then(|m| m.get("font_size"))
        .and_then(Value::as_f64)
        .unwrap_or(default_fsize)
        .clamp(6.0, 96.0);

    let default_color = if position == "diagonal" {
        "#B91C1C"
    } else {
        "#475569"
    };
    let color_hex = obj
        .and_then(|m| m.get("color"))
        .and_then(Value::as_str)
        .unwrap_or(default_color);
    let (cr, cg, cb) = parse_hex_rgb(color_hex, (0.725, 0.110, 0.110))?;

    let include_sha256 = obj
        .and_then(|m| m.get("include_sha256"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_page_numbers = obj
        .and_then(|m| m.get("include_page_numbers"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let digest_short = if include_sha256 {
        let full = sha256_hex(pdf);
        Some(full[..16].to_string())
    } else {
        None
    };

    let stamp_font_id = add_type1_font(&mut doc, "Helvetica-Bold");
    let mut gs_dict = Dictionary::new();
    gs_dict.set("Type", Object::Name(b"ExtGState".to_vec()));
    gs_dict.set("ca", Object::Real(opacity as f32));
    gs_dict.set("CA", Object::Real(opacity as f32));
    let gs_id = doc.add_object(Object::Dictionary(gs_dict));

    let pages = doc.get_pages();
    let total_pages = pages.len();

    for (&page_num, &page_id) in &pages {
        let mb = page_media_box(&doc, page_id);
        let pw = (mb[2] - mb[0]).abs();
        let ph = (mb[3] - mb[1]).abs();

        ensure_stamp_resources(&mut doc, page_id, stamp_font_id, gs_id)?;

        let mut text = label.trim().to_string();
        if let Some(ref h) = digest_short {
            text.push_str(&format!("  |  SHA256:{h}"));
        }
        if include_page_numbers {
            text.push_str(&format!("  |  Page {page_num} / {total_pages}"));
        }

        let lit = pdf_literal_string(&text);
        let overlay = match position.as_str() {
            "diagonal" => {
                let angle = 38.0_f64.to_radians();
                let cos_a = angle.cos();
                let sin_a = angle.sin();
                let tw = measure_text_pt(&text, font_size, true);
                let cx = mb[0] + pw / 2.0;
                let cy = mb[1] + ph / 2.0;
                let tx = cx - (tw / 2.0) * cos_a;
                let ty = cy - (tw / 2.0) * sin_a;
                format!(
                    "/Artifact <</Subtype /Watermark>> BDC\nq /GS_LJS gs {cr:.3} {cg:.3} {cb:.3} rg \
                     BT /F_LJS {font_size:.1} Tf {cos_a:.4} {sin_a:.4} {neg_sin:.4} {cos_a:.4} {tx:.2} {ty:.2} Tm {lit} Tj ET Q\nEMC\n",
                    neg_sin = -sin_a
                )
            }
            "header" => {
                let tw = measure_text_pt(&text, font_size, true);
                let tx = mb[0] + ((pw - tw) / 2.0).max(24.0);
                let ty = mb[1] + ph - 24.0;
                format!(
                    "q /GS_LJS gs {cr:.3} {cg:.3} {cb:.3} rg BT /F_LJS {font_size:.1} Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET Q\n"
                )
            }
            _ => {
                let tw = measure_text_pt(&text, font_size, true);
                let tx = mb[0] + ((pw - tw) / 2.0).max(24.0);
                let ty = mb[1] + 14.0;
                format!(
                    "q /GS_LJS gs {cr:.3} {cg:.3} {cb:.3} rg BT /F_LJS {font_size:.1} Tf 1 0 0 1 {tx:.2} {ty:.2} Tm {lit} Tj ET Q\n"
                )
            }
        };

        let overlay_stream = make_compressed_stream(Dictionary::new(), overlay.as_bytes())?;
        let overlay_id = doc.add_object(Object::Stream(overlay_stream));

        let existing_contents = doc
            .get_dictionary(page_id)
            .ok()
            .and_then(|d| d.get(b"Contents").ok().cloned());

        let new_contents = match existing_contents {
            Some(Object::Array(mut arr)) => {
                arr.push(Object::Reference(overlay_id));
                Object::Array(arr)
            }
            Some(Object::Reference(cid)) => {
                Object::Array(vec![Object::Reference(cid), Object::Reference(overlay_id)])
            }
            _ => Object::Reference(overlay_id),
        };

        if let Ok(pdict) = doc.get_dictionary_mut(page_id) {
            pdict.set("Contents", new_contents);
        }
    }

    save_deterministic(&mut doc)
}

fn ensure_stamp_resources(
    doc: &mut Document,
    page_id: ObjectId,
    font_id: ObjectId,
    gs_id: ObjectId,
) -> Result<()> {
    let mut res_dict = resolve_inherited(doc, page_id, b"Resources")
        .and_then(|o| o.as_dict().ok())
        .cloned()
        .unwrap_or_default();

    let mut font_dict = res_dict
        .get(b"Font")
        .ok()
        .and_then(|o| deref_dict(doc, o))
        .cloned()
        .unwrap_or_default();
    font_dict.set("F_LJS", Object::Reference(font_id));
    res_dict.set("Font", Object::Dictionary(font_dict));

    let mut gs_dict = res_dict
        .get(b"ExtGState")
        .ok()
        .and_then(|o| deref_dict(doc, o))
        .cloned()
        .unwrap_or_default();
    gs_dict.set("GS_LJS", Object::Reference(gs_id));
    res_dict.set("ExtGState", Object::Dictionary(gs_dict));

    let res_id = doc.add_object(Object::Dictionary(res_dict));
    if let Ok(pdict) = doc.get_dictionary_mut(page_id) {
        pdict.set("Resources", Object::Reference(res_id));
    }
    Ok(())
}

#[allow(dead_code)]
pub fn sample_compose_doc() -> Value {
    json!({
        "title": "Sample",
        "sections": []
    })
}
