# lingjiaoxiao (領角鴞) v0.2.0 CLI 操作指南

`lingjiaoxiao` 是純 Rust 編譯的獨立命令列工具，與 PostgreSQL 19 `lingjiaoxiao` 擴充套件共用同一套 `lingjiaoxiao-core` 運算核心（零 C/FFI 相依、不需安裝 PostgreSQL），涵蓋 **PDF 檢視／擷取／去浮水印／清洗／組裝** 與 **Excel (`.xlsx`) / CSV 編碼修復與報表產出**，並支援多執行緒目錄批次處理（`batch`）。

---

## 1. 下載與安裝（macOS / Linux）

前往 [GitHub Releases v0.2.0](https://github.com/bunko666-cloud/lingjiaoxiao/releases/tag/v0.2.0) 下載對應平台的預編譯封裝：

- Apple Silicon Mac (M1/M2/M3/M4)：`lingjiaoxiao-v0.2.0-macos-arm64.tar.gz`
- Intel Mac：`lingjiaoxiao-v0.2.0-macos-x86_64.tar.gz`
- Linux x86_64：`lingjiaoxiao-v0.2.0-linux-x86_64.tar.gz`

解壓縮並解除 macOS Gatekeeper 隔離屬性後即可使用：

```bash
tar -xzf lingjiaoxiao-v0.2.0-macos-arm64.tar.gz
xattr -d com.apple.quarantine ./lingjiaoxiao
./lingjiaoxiao --version
```

若想在任何目錄直接執行，可將執行檔搬移至 `/usr/local/bin/lingjiaoxiao`：

```bash
sudo mv ./lingjiaoxiao /usr/local/bin/lingjiaoxiao
lingjiaoxiao --version
```

---

## 2. PDF 去浮水印與頁尾字樣移除（`-p` / `--pattern`）

預設的 `strip-watermarks` 會自動移除斜向旋轉浮水印（例如 30° / 45° / 60°）、半透明圖層、Watermark/OCG 標記與跨頁重複的 XObject，同時保留 **90° / 270° 橫向圖表頁（Landscape Exhibit / Table）** 的正文不被誤刪。

若需要額外清除水平黑字的頁尾或授權提示，直接重複加上 `-p` / `--pattern`（不分大小寫、同時掃描主內容串流與 Form XObject 內層文字區塊）：

```bash
lingjiaoxiao strip-watermarks input.pdf -o clean.pdf \
  -p "Internal Review Footer" \
  -p "DO NOT DISTRIBUTE"
```

也可以搭配 `--opts` 細部控制各類浮水印開關。自 `v0.2.0` 起，所有 `--opts` 皆採嚴格鍵名檢查；若誤打成 `"patterns"` 等無效欄位，工具會直接回報錯誤並提示正確欄位名稱（`watermark_patterns`），不再靜默忽略。

---

## 3. Excel (`.xlsx`) 與 CSV 子命令

| 子命令 | 用途 | 常用範例 |
| --- | --- | --- |
| `xlsx-inspect` | 檢視工作表名稱、行列數、非空儲存格與 SHA-256 | `lingjiaoxiao xlsx-inspect report.xlsx --pretty` |
| `xlsx-read` | 讀取指定或首張工作表為結構化 JSON | `lingjiaoxiao xlsx-read report.xlsx --sheet Stations --pretty` |
| `xlsx-to-csv` | 轉出 RFC 4180 UTF-8 CSV（可選 BOM 與分隔符號） | `lingjiaoxiao xlsx-to-csv report.xlsx -o out.csv` |
| `csv-clean` | 自動偵測並修復 Big5 / UTF-8 BOM / UTF-16 / Latin-1 CSV | `lingjiaoxiao csv-clean legacy_big5.csv --pretty` |
| `xlsx-from-json` | 由 JSON 陣列產出帶標題列、凍結窗格、自動篩選與 CJK 欄寬的 `.xlsx` | `lingjiaoxiao xlsx-from-json rows.json --opts '{"sheet_name":"Stations","title":"監測報表"}' -o out.xlsx` |
| `xlsx-diff` | 兩份 `.xlsx` 儲存格級差異比對（回傳 A1 座標與摘要） | `lingjiaoxiao xlsx-diff v1.xlsx v2.xlsx --pretty` |

---

## 4. 目錄平行批次處理（`batch`）

`batch` 會依動作自動篩選目標副檔名（`.pdf` / `.xlsx` / `.csv`，不分大小寫），預設用滿 CPU 核心數平行處理，並完整保留原目錄子資料夾結構且不覆蓋原始檔案。

### 批次去除 PDF 浮水印與指定字樣

```bash
lingjiaoxiao batch strip-watermarks ./raw_pdfs -r -o ./clean_pdfs \
  -p "Internal Review Footer" \
  -p "DO NOT DISTRIBUTE" \
  -j 4 --report-json ./batch_pdf_report.json
```

### 批次將整個資料夾的 `.xlsx` 轉成 UTF-8 CSV

```bash
lingjiaoxiao batch xlsx-to-csv ./raw_xlsx -r -o ./out_csv \
  --report-json ./batch_xlsx_report.json
```

### 批次修復整個資料夾的 Big5 / 亂碼 CSV

```bash
lingjiaoxiao batch csv-clean ./legacy_csv -r -o ./clean_utf8_csv \
  --report-json ./batch_csv_report.json
```

### 批次檢視 `.xlsx` 結構摘要

```bash
lingjiaoxiao batch xlsx-inspect ./raw_xlsx -r --report-json ./xlsx_audit.json
```

---

## 5. 實測數據（v0.2.0 Release CLI）

- 200 份合成 `.xlsx` 批次轉 CSV（8 執行緒）：**6 ms**（200/200 成功）
- 200 份合成 Big5 `.csv` 批次修復為 UTF-8（8 執行緒）：**5 ms**（200/200 成功）
- 200 份合成 `.pdf` 批次去浮水印與 `-p` 頁尾清除（8 執行緒）：**13 ms**（200/200 成功）
- CLI 與 PostgreSQL 19.0 擴充套件產出 100% SHA-256 位元一致（PDF 與 `.xlsx` 雙向驗證通過）。
