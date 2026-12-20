# 領角鴞（lingjiaoxiao）CLI 安裝與操作指南

**領角鴞（`lingjiaoxiao`）** 是一套純 Rust 撰寫的跨平台單檔 PDF 處理工具，無須安裝 Python、Poppler、Ghostscript 或 PostgreSQL，下載單一執行檔即可在 macOS 與 Linux 終端機中完成 PDF 體檢、字型與掃描頁偵測、文字擷取清洗、浮水印辨識與移除、隱私中繼資料淨化、頁面裁切合併、報表合成、稽核蓋章，以及多核平行資料夾批次處理。

- 版本：`v0.1.1`
- 儲存庫：<https://github.com/bunko666-cloud/lingjiaoxiao>
- 技術架構文件（含純 Rust 核心設計與實作細節）：[TECHNICAL_DESIGN.md](TECHNICAL_DESIGN.md)

---

## 一、安裝方式

### 方式 1：macOS／Linux 直接下載免裝環境（推薦）

不需要安裝 Rust 或任何編譯工具，直接從 GitHub Release 下載對應架構的預編譯執行檔即可使用。

#### 1. 下載壓縮檔與校驗清單

**Apple Silicon Mac（M1 / M2 / M3 / M4，`arm64`）：**

```bash
mkdir -p ~/lingjiaoxiao-bin && cd ~/lingjiaoxiao-bin
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/lingjiaoxiao-v0.1.1-macos-arm64.tar.gz
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/SHA256SUMS.txt
```

**Intel Mac（`x86_64`）：**

```bash
mkdir -p ~/lingjiaoxiao-bin && cd ~/lingjiaoxiao-bin
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/lingjiaoxiao-v0.1.1-macos-x86_64.tar.gz
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/SHA256SUMS.txt
```

**Linux（`x86_64`）：**

```bash
mkdir -p ~/lingjiaoxiao-bin && cd ~/lingjiaoxiao-bin
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/lingjiaoxiao-v0.1.1-linux-x86_64.tar.gz
curl -LO https://github.com/bunko666-cloud/lingjiaoxiao/releases/download/v0.1.1/SHA256SUMS.txt
```

#### 2. 驗證 SHA-256 雜湊值並解壓

macOS 請使用 `shasum -a 256`，Linux 請使用 `sha256sum`：

```bash
# macOS（以 Apple Silicon 為例，Intel Mac 請替換為 macos-x86_64）
grep macos-arm64 SHA256SUMS.txt | shasum -a 256 -c -
tar -xzf lingjiaoxiao-v0.1.1-macos-arm64.tar.gz

# Linux
grep linux-x86_64 SHA256SUMS.txt | sha256sum -c -
tar -xzf lingjiaoxiao-v0.1.1-linux-x86_64.tar.gz
```

解壓後會看到 `lingjiaoxiao` 執行檔、`README.md`、`LICENSE` 與 `docs/CLI_GUIDE.md`。

#### 3. macOS 解除 Gatekeeper 隔離屬性

首次在 macOS 執行從網路下載的未公證命令列執行檔時，系統可能會跳出安全阻擋。請先移除隔離屬性：

```bash
xattr -d com.apple.quarantine ./lingjiaoxiao
```

#### 4. 移至系統 PATH 並驗證版本（選用）

若想在任何目錄直接輸入 `lingjiaoxiao`，可將執行檔搬到 `/usr/local/bin/`（或 Apple Silicon Homebrew 慣用的 `/opt/homebrew/bin/`）：

```bash
sudo mv ./lingjiaoxiao /usr/local/bin/lingjiaoxiao
lingjiaoxiao --version
lingjiaoxiao --help
```

---

### 方式 2：使用 Cargo 從原始碼安裝

如果本機已安裝 Rust（`rustup`），可直接透過 `cargo install` 編譯安裝，完全不會拉入 PostgreSQL 標頭檔或任何 C 函式庫。

**一行直接從 GitHub 安裝（免 clone）：**

```bash
cargo install --git https://github.com/bunko666-cloud/lingjiaoxiao.git --tag v0.1.1 --locked lingjiaoxiao-cli
```

**或先下載儲存庫再本機安裝：**

```bash
git clone https://github.com/bunko666-cloud/lingjiaoxiao.git
cd lingjiaoxiao
cargo install --path crates/lingjiaoxiao-cli --locked
```

安裝完成後執行檔會位於 `~/.cargo/bin/lingjiaoxiao`，確認 `~/.cargo/bin` 已加入 `PATH` 即可直接執行 `lingjiaoxiao --version`。

---

## 二、常用實戰操作範例

`lingjiaoxiao` 提供 16 支對應核心函式的單檔子命令，外加 1 支多核平行 `batch` 目錄子命令。所有單檔子命令預設將結果輸出到標準輸出（stdout），加上 `-o <路徑>` 可直接寫入檔案。

### 1. 體檢、字型清單、掃描頁偵測與浮水印診斷

```bash
# 檢視 PDF 基本資訊（頁數、PDF 版本、是否加密、中繼資料、是否疑似含浮水印）
lingjiaoxiao inspect report.pdf --pretty

# 列出所有內嵌與參照的字型（名稱、子型別、編碼、是否內嵌）
lingjiaoxiao fonts report.pdf --pretty

# 判斷哪些頁面是純文字頁、哪些頁面是純掃描影像頁
lingjiaoxiao scan-pages report.pdf --pretty

# 診斷浮水印訊號（OCG 圖層、低透明度 ExtGState、對角旋轉文字、跨頁重複 XObject、浮水印註解）
lingjiaoxiao detect-watermarks report.pdf --pretty
```

### 2. 擷取乾淨文字、逐頁 JSON 與鍵值對

```bash
# 擷取整份 PDF 的清洗後純文字（自動解密空密碼 DRM 檔並解碼 /ToUnicode CMap）
lingjiaoxiao extract-text report.pdf -o report.txt

# 擷取文字時同時過濾浮水印文字與頁首頁尾雜訊
lingjiaoxiao extract-text report.pdf --opts '{"strip_watermarks":true,"strip_headers_footers":true}' -o report_clean.txt

# 擷取逐頁結構化 JSON（含頁碼、字數與每頁純文字）
lingjiaoxiao extract-pages report.pdf --pretty -o pages.json

# 從 PDF 文字中抽取指定欄位（例如發票或表單的 Key: Value）
lingjiaoxiao extract-kv invoice.pdf --keys "Invoice ID,Vendor,Amount,Date" --pretty

# 純文字清洗（移除零寬字元、修復行尾連字號斷詞、消除浮水印字樣）
lingjiaoxiao clean-text raw_notes.txt --opts '{"dehyphenate":true}' -o cleaned_notes.txt
```

### 3. 移除浮水印、隱私淨化、裁切頁面與合併檔案

```bash
# 移除偵測到的浮水印圖層、註解、低透明度或對角旋轉文字，產出乾淨 PDF
lingjiaoxiao strip-watermarks report.pdf -o report_nowm.pdf

# 指定額外要移除的浮水印關鍵字
lingjiaoxiao strip-watermarks report.pdf --opts '{"patterns":["INTERNAL USE ONLY","DRAFT"]}' -o report_nowm.pdf

# 淨化 PDF（清除 Author/Creator/Producer/XMP 中繼資料、JavaScript、OpenAction 與內嵌附件）
lingjiaoxiao sanitize report_nowm.pdf -o report_safe.pdf

# 擷取指定頁碼（1-based，可自由調整順序，例如只取第 1、2、5 頁）
lingjiaoxiao slice report.pdf --pages 1,2,5 -o excerpt.pdf

# 合併多份 PDF 成單一決定性檔案
lingjiaoxiao merge cover.pdf body.pdf appendix.pdf -o full_report.pdf
```

### 4. 標準輸入／輸出管線串接（`-`）

所有單檔子命令都支援用 `-` 代表 stdin 或 stdout，方便組合成單行管線，不留任何暫存檔：

```bash
# 一條龍：先去浮水印 -> 再做隱私淨化 -> 最後蓋上含 SHA-256 的頁尾稽核章
lingjiaoxiao strip-watermarks raw.pdf -o -   | lingjiaoxiao sanitize - -o -   | lingjiaoxiao stamp - --label "ARCHIVED" --position footer --include-sha256 --include-page-numbers -o final.pdf

# 直接從 stdin 檢查檔案
cat report.pdf | lingjiaoxiao inspect - --pretty
```

### 5. 批次處理整個資料夾（`batch` 多核平行模式）

`batch` 支援 6 種動作：`inspect`、`detect-watermarks`、`extract-text`、`strip-watermarks`、`sanitize`、`stamp`。會自動保留原本的子資料夾層級，且預設單檔失敗不中斷（`--continue-on-error true`），最後輸出依相對路徑排序的決定性 JSON 彙總報表。

```bash
# 批次體檢整個資料夾（遞迴掃描，4 執行緒平行，儲存彙總報表）
lingjiaoxiao batch inspect ./inbox_pdfs --recursive --jobs 4 --report-json ./inspect_report.json --pretty

# 批次移除浮水印並輸出到新資料夾（完整保留原本子目錄結構）
lingjiaoxiao batch strip-watermarks ./inbox_pdfs --recursive --output-dir ./cleaned_pdfs --jobs 4 --report-json ./strip_report.json --pretty

# 批次擷取所有 PDF 的純文字為同名 .txt 檔
lingjiaoxiao batch extract-text ./inbox_pdfs --recursive --output-dir ./extracted_txt --jobs 4 --pretty

# 批次隱私淨化所有 PDF
lingjiaoxiao batch sanitize ./inbox_pdfs --recursive --output-dir ./safe_pdfs --jobs 4 --pretty

# 批次蓋章（含頁尾標籤、原始檔 SHA-256 摘要與頁碼）
lingjiaoxiao batch stamp ./safe_pdfs --recursive --output-dir ./stamped_pdfs   --label "INTERNAL ARCHIVE" --position footer --include-sha256 --include-page-numbers   --jobs 4 --report-json ./stamp_report.json --pretty
```

若希望任何單一檔案失敗就立刻中止並回傳非 0 結束碼（適合 CI 腳本），可改加 `--fail-fast`。

### 6. 原生 PDF 產出與蓋章

```bash
# 從純文字產生多頁排版 PDF
lingjiaoxiao from-text --title "週報摘要" --body-file notes.txt -o weekly.pdf

# 從 JSON 陣列產生自動分頁表格 PDF
lingjiaoxiao from-table   --title "Q4 營運指標"   --headers "Region,Orders,Revenue"   --rows-json '[["Taipei",1240,98500],["Taichung",860,64200],["Kaohsiung",790,59100]]'   -o metrics.pdf

# 合成多區段報表 PDF，並直接內嵌多張 PNG 圖表（支援 RGBA 透明通道）
lingjiaoxiao compose --doc-file report_spec.json --image chart1.png --image chart2.png -o report_draft.pdf

# 為現有 PDF 加上對角線浮水印或頁首／頁尾稽核章
lingjiaoxiao stamp report_draft.pdf   --label "OFFICIAL COPY"   --position footer   --include-sha256   --include-page-numbers   -o report_final.pdf
```

---

## 三、常見問題排解

### 1. macOS 跳出「無法打開，因為無法驗證開發者」或被 Gatekeeper 阻擋

這是因為預編譯的二進位檔未經過 Apple Developer 公證簽章。請在終端機執行：

```bash
xattr -d com.apple.quarantine /usr/local/bin/lingjiaoxiao
```

若執行檔仍在下載資料夾，請將路徑換成 `./lingjiaoxiao`。

### 2. 遇到「PDF is encrypted and requires a user password」錯誤

`lingjiaoxiao` 會自動處理「僅設權限密碼（Owner Password）、開啟密碼為空字串」的常見出版商 DRM 檔案；但如果 PDF 本身設有**真實的使用者開啟密碼（User Password）**，工具會明確回報錯誤並拒絕處理，不會把密文當成亂碼強行解析。請先以合法密碼解除開啟密碼後再輸入。

### 3. 擷取文字結果是空的，或 `scan-pages` 顯示都是掃描頁

部分 PDF 本質上是掃描器產出的整頁影像，檔案裡完全沒有文字層（Text Stream）。建議先執行：

```bash
lingjiaoxiao scan-pages document.pdf --pretty
```

若 `scan_only_pages` 數量等於總頁數，代表該檔案沒有內嵌文字層，需先透過 OCR 工具辨識文字層後，再交給 `lingjiaoxiao` 進行文字清洗與結構化擷取。
