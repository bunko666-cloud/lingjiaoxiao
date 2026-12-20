# 領角鴞（lingjiaoxiao）深度技術架構與設計文件

本文件完整拆解 **`lingjiaoxiao v0.2.0`** 的純 Rust PDF 與 Excel／CSV 處理核心架構、關鍵演算法、真實世界檔案規格陷阱與平行批次處理引擎設計。撰寫目標是讓工程師或本地大型語言模型（例如 Qwen／千問）能夠依循這套設計模式，理解、學習並完整複刻出一套「零 C 依賴、高決定性、同時驅動 PostgreSQL 擴充與獨立 CLI」的實務級文件工具組。

---

## 1. 系統架構與設計哲學

### 1.1 三層 Workspace 分離設計

`lingjiaoxiao` 採用 3 個 Cargo crate 組成的單一 Workspace：

```text
                    +------------------------------------------+
                    |            lingjiaoxiao-core             |
                    |  純 Rust 核心函式庫（24 支 PDF/Excel API）|
                    |  零 pgrx、零 C/FFI、位元級決定性輸出      |
                    +--------------------+---------------------+
                                         |
                 +-----------------------+-----------------------+
                 |                                               |
                 v                                               v
+----------------------------------+   +--------------------------------------+
|         lingjiaoxiao-pg          |   |           lingjiaoxiao-cli           |
|  PostgreSQL 19 pgrx 0.19.5 薄層  |   |  獨立單檔 CLI（23 子命令 + batch）    |
|  25 個 IMMUTABLE PARALLEL SAFE   |   |  clap 4、-p 旗標、stdin/stdout 管線  |
+----------------------------------+   +--------------------------------------+
```

這種分層帶來 4 個核心工程收益：

1. **零跨環境依賴污染**：`lingjiaoxiao-core` 僅依賴純 Rust 套件（`lopdf`、`png`、`flate2`、`serde_json`、`sha2`、`hex`、`calamine`、`rust_xlsxwriter`、`encoding_rs`），完全不引入 `pgrx` 或 PostgreSQL 標頭檔。因此 `lingjiaoxiao-cli` 可以在沒有安裝資料庫的 macOS（Apple Silicon／Intel）與 Linux 機器上直接編譯與交叉編譯。
2. **PostgreSQL 最佳化器友善（Pure Function Contract）**：`lingjiaoxiao-pg` 的 24 支核心 SQL 函式（加上 `lingjiaoxiao_version()` 共 25 個 `#[pg_extern]`）全數宣告為 `IMMUTABLE STRICT PARALLEL SAFE`，讓 PostgreSQL 19 查詢規劃器能自動啟動 Parallel Seq Scan 與多 Worker 平行執行：
   - 實測 1,000 份 PDF 執行 `pdf_inspect`：4 Parallel Workers 僅需 **33.183 ms**（對比單 Worker 114.994 ms，加速 3.47 倍）。
   - 實測 1,000 列資料執行 `xlsx_from_json`：4 Parallel Workers 僅需 **117.820 ms**（對比單 Worker 451.595 ms，加速 3.83 倍）。
3. **錯誤模型解耦與嚴格參數防呆**：核心層只回傳 `Result<T, LingjiaoxiaoError>`（別名 `ParamError`），不直接 `panic` 也不綁定資料庫錯誤 API，並透過 `validate_opts_keys` 拒絕所有未知 JSON 選項鍵。`lingjiaoxiao-pg` 統一將其映射為 PostgreSQL `ERRCODE_INVALID_PARAMETER_VALUE`（SQLSTATE `22023`）；`lingjiaoxiao-cli` 則將其格式化為 stderr 訊息與非 0 結束碼。
4. **100% 位元一致（Bit-Identical Determinism）**：因為 PG 擴充與 CLI 呼叫完全相同的核心函式，且核心在輸出 PDF 時強制清除 trailer `/ID` 與系統時間戳、在輸出 `.xlsx` 時固定 `DocProperties` 建檔日期並全程使用 `BTreeMap`，兩端針對同一份輸入產出的 PDF 與 `.xlsx` 位元組流，其 SHA-256 雜湊值完全一致。

---

## 2. 檔案與模組分層對照表（`v0.2.0`，總計 ~8,408 行）

| 層級與檔案路徑 | 行數規模 | 職責定位 | 關鍵公開介面與資料流 |
| :--- | :---: | :--- | :--- |
| `crates/lingjiaoxiao-core/src/lib.rs` | ~771 | 核心 crate 匯出與單元測試 | 統一 re-export 24 支核心函式與完整單元測試套件 |
| `crates/lingjiaoxiao-core/src/error.rs` | ~62 | 統一錯誤型別與選項白名單防呆 | `LingjiaoxiaoError`（`ParamError`）、`Result<T>`、`validate_opts_keys` |
| `crates/lingjiaoxiao-core/src/pdf_util.rs` | ~364 | 載入、解密、安全串流讀寫、決定性序列化、矩陣角度判斷 | `load_pdf_with_meta`、`save_deterministic`、`get_page_content_safe`、`encode_operations_safe`、`strip_nul`、`resolve_inherited`、`page_ext_gstates`、`catalog_ocg_names`、`is_diagonal_text_matrix` |
| `crates/lingjiaoxiao-core/src/cmap.rs` | ~730 | 字型解碼引擎（`/ToUnicode` CMap 狀態機、`/Encoding`、AGL 字形對照） | `ToUnicodeCMap::parse`、`FontDecoder::decode`、`build_resources_font_map`、`build_page_font_map`、`extract_text_with_font`、`sanitize_extracted_text` |
| `crates/lingjiaoxiao-core/src/inspect.rs` | ~479 | 結構體檢、字型盤點、掃描頁分類、多訊號浮水印偵測 | `pdf_inspect`、`pdf_fonts`、`pdf_scan_pages`、`pdf_detect_watermarks`、`detect_watermarks_doc` |
| `crates/lingjiaoxiao-core/src/extract.rs` | ~551 | 繪圖狀態追蹤文字抽取、行重組、文字清洗、鍵值對解析 | `pdf_extract_text`、`pdf_extract_pages`、`pdf_clean_text`、`pdf_extract_kv` |
| `crates/lingjiaoxiao-core/src/modify.rs` | ~808 | 物件樹與內容串流重寫、Form XObject 掃描（去浮水印、淨化、切頁、合併） | `pdf_strip_watermarks`、`strip_form_xobjects_by_pattern`、`pdf_sanitize`、`pdf_slice`、`pdf_merge` |
| `crates/lingjiaoxiao-core/src/compose.rs` | ~1,351 | 原生排版引擎、PNG RGB/Alpha 拆解嵌入、決定性建構器與蓋章 | `pdf_from_text`、`pdf_from_table`、`pdf_compose`、`pdf_stamp`、`decode_png_bytes`、`PdfBuilder` |
| `crates/lingjiaoxiao-core/src/excel.rs` | ~1,509 | Group E 純 Rust Excel（`.xlsx`）與多編碼 CSV 核心引擎 | `to_a1`、`xlsx_inspect`、`xlsx_read_sheet`、`xlsx_to_csv`、`csv_clean`、`xlsx_from_json`、`xlsx_compose`、`xlsx_merge`、`xlsx_diff` |
| `crates/lingjiaoxiao-pg/src/lib.rs` | ~253 | PostgreSQL 19 `pgrx` 薄層封裝 | 25 個 `#[pg_extern(immutable, parallel_safe)]` 函式，將錯誤轉為 SQLSTATE `22023` |
| `crates/lingjiaoxiao-cli/src/main.rs` | ~1,530 | 獨立單檔 CLI 與多格式平行 `batch` 目錄引擎 | 23 支子命令、可重複 `-p`／`--pattern` 旗標、`-` stdin/stdout 管線、`run_batch` |

---

## 3. 加密 PDF 載入與空密碼自動解密設計

### 3.1 真實世界痛點：為何未解密直接重寫會毀掉整份 PDF

商業期刊、銀行對帳單與出版商發行的 PDF，經常使用 **RC4-128 或 AES 加密**並設定「空字串使用者密碼（Empty User Password）」搭配「權限密碼（Owner Password）」來限制複製或列印。閱讀器打開這類檔案時不會要求輸入密碼，但檔案內部的每一個文字串流與字串物件其實都是**密文**。

依照 PDF 規格（ISO 32000-1 Section 7.6），每個物件的解密金鑰是由 **檔案金鑰（File Encryption Key）**、**trailer `/ID[0]`** 與 **該物件的物件編號（Object Number）及世代號（Generation Number）** 共同雜湊算出來的。如果程式在未解密的情況下就執行以下任一操作：

1. 直接對內容串流做 `Content::decode`：解出來的全是隨機密文字節，文字抽取全部失效。
2. 為了決定性輸出而刪除 trailer `/ID`，或執行 `doc.renumber_objects()`：物件編號與 `/ID` 改變，導致既有密文永遠無法再被任何閱讀器解密，直接產出損毀 PDF。

### 3.2 `load_pdf_with_meta` 與 `save_deterministic` 的防呆機制

`pdf_util.rs` 中的標準載入流程如下：

1. **簽章預檢**：確認輸入非空，且前 1,024 bytes 內包含 `%PDF-` 標頭，快速拒絕非 PDF 雜訊資料。
2. **保留原始加密旗標**：先以 `let was_encrypted = doc.is_encrypted();` 記錄檔案原始加密狀態，供 `pdf_inspect` 如實回報 `"encrypted": true`，不因自動解密而掩蓋事實。
3. **嘗試空密碼解密**：若 `was_encrypted` 為真，立即呼叫 `doc.decrypt("")`：
   - 成功：所有串流與字串物件於記憶體中還原為明文，接著立即執行 `doc.trailer.remove(b"Encrypt")`，避免後續序列化仍掛著舊加密字典。
   - 失敗（代表檔案設有真實的使用者開啟密碼）：立即回傳 `ParamError("PDF is encrypted and requires a user password (...)")`（PG 端映射為 SQLSTATE `22023`），絕不把密文當明文往下處理。
4. **NUL 位元組清理（`strip_nul`）**：PostgreSQL 的 `text` 與 `jsonb` 型別嚴格禁止 `U+0000`（`\u0000`），但真實 PDF 的 Info 字典或 CMap 映射常夾帶 `0x00`。所有字串在離開核心層前都經過 `strip_nul` 濾除 `\0`，確保資料庫永不因無效 Unicode 跳脫序列而報錯。
5. **決定性序列化（`save_deterministic`）**：序列化前移除易變的 trailer `/ID` 與任何殘留 `/Encrypt`，執行 `doc.compress()` 再以 `doc.save_to(&mut out)` 輸出，確保同一輸入永遠得到相同位元組流。

---

## 4. 字型 `/ToUnicode` CMap 與編碼解碼狀態機（`cmap.rs` + `extract.rs`）

許多由 InDesign、LaTeX、Chrome 或 macOS Quartz 產出的 PDF 會將字型子集化（Subset Embedded Font，例如 `ABCDEF+HelveticaNeue`），串流內的位元組碼（CID／Glyph ID）不再對應 ASCII，必須依字型字典還原成 Unicode。

### 4.1 解碼優先序（`FontDecoder::decode`）

`build_page_font_map` 會沿著頁面與父節點的 `/Resources -> /Font` 繼承鏈建立該頁所有字型的 `FontDecoder`（`v0.2.0` 亦拆出 `build_resources_font_map` 供 Form XObject 子圖層複用），解碼優先順序嚴格遵循 PDF 規格：

1. **`/ToUnicode` CMap 串流**（最優先）：解析字型字典中的 `/ToUnicode` 壓縮串流。
2. **`/Encoding` 字典的 `/Differences` 陣列**：將覆寫的字元碼透過 Adobe Glyph List（AGL，`agl_name_to_str`）映射為 Unicode（包含連字如 `fi`、`fl`、`ffi`、`emdash`、`quotedblleft` 等）。
3. **基礎編碼表（`BaseEncoding`）**：依 `WinAnsiEncoding`、`MacRomanEncoding` 或 `StandardEncoding` 單字節查表；若全數缺失則退回安全的 WinAnsi 解碼。

### 4.2 `ToUnicodeCMap::parse` 狀態機設計

`cmap.rs` 以輕量詞法分析器（`tokenize_cmap`，切分 Hex 字串 `<...>`、陣列括號 `[` / `]` 與關鍵字 Token）驅動 3 類核心區段：

1. **`begincodespacerange ... endcodespacerange`**：記錄 1-byte 與 2-byte 的合法字元碼區間，用來決定解碼時應優先取 2 bytes（CID 雙位元組字型）或 1 byte（子集 Type1／TrueType）。
2. **`beginbfchar ... endbfchar`**：逐組讀取 `<srcCode> <dstUtf16Be>`，將 UTF-16BE（含 Surrogate Pairs 代理對）轉為 Rust `String`，同時過濾 `U+0000` 與不允許的控制字元。
3. **`beginbfrange ... endbfrange`**：處理兩種 PDF 規格語法：
   - **單一基底目標**：`<start> <end> <dstStart>`，對區間內每個碼點呼叫 `increment_target_bytes` 遞增目標 UTF-16BE 的最後位元組（限制單段展開量，避免惡意畸形 CMap 造成記憶體膨脹）。
   - **陣列目標**：`<start> <end> [<dst0> <dst1> ...]`，依序對應區間內每個來源碼點。

### 4.3 繪圖狀態堆疊與 `TJ` 負字距補空白

在 `extract.rs` 中，頁面內容串流可能包含巢狀 `q`（儲存繪圖狀態）與 `Q`（還原繪圖狀態）。解碼迴圈維護一個與繪圖狀態同步的堆疊 `gs_stack`，每當遇到 `Tf` 運算子就更新堆疊頂端的目前字型名稱；遇到 `Tj`、`TJ`、`'`、`"` 則取出該字型的 `FontDecoder` 解碼。

針對 `TJ` 運算子（陣列混合字串與微調數值，例如 `[(H) -15 (e) -250 (W)] TJ`），PDF 常用負數位移表達字間空白（單位為千分之一 em）。`extract_text_with_font` 在偵測到位移數值 **`< -120.0`**（且目前字尾尚未有空白）時自動補上一個半形空白，讓緊密排版的雙欄或多欄英文文件不會黏成一整串無空白字元。

---

## 5. 多串流內容讀取與運算子安全序列化

### 5.1 真實踩坑案例：`Q` + `Q` 黏成未知運算子 `QQ`

PDF 頁面的 `/Contents` 可以是單一串流，也可以是由多個串流組成的陣列（例如頁面本文在串流 1，編輯工具附加的浮水印或頁尾在串流 2）。實測真實出版商 10 頁 PDF 時，發生了一個極具代表性的規格陷阱：

- 串流 1 結尾是繪圖狀態還原運算子 `Q`（且沒有尾隨換行）。
- 串流 2 開頭也是 `Q`。
- `lopdf::Document::get_page_content()` 直接將多個串流的位元組串接起來，未在串流邊界補上空白字元，導致兩個運算子黏成非法的 **`QQ`**。
- 結果：解析器略過未知運算子 `QQ`，少做了一次甚至兩次繪圖矩陣（CTM）還原，後續繪製的頁尾在錯誤的翻轉座標系下**整行倒立並飛到頁面頂端**。

### 5.2 根本解法（`get_page_content_safe` + `encode_operations_safe`）

`pdf_util.rs` 全面棄用未補分隔符的串接方式，改用兩道防線：

1. **讀取端（`get_page_content_safe`）**：逐一解壓頁面的每個 `/Contents` 串流；在串接下一個非空串流前，檢查目前緩衝區最後一個位元組是否為空白字元（`\n`、`\r`、` `、`\t`），若否即強制插入 `b'\n'`。
2. **寫出端（`encode_operations_safe`）**：當 `modify.rs` 過濾完運算子清單準備寫回頁面時，統一透過 `Content { operations }.encode()` 安全序列化，確保每個運算子之間都有明確的換行分隔，且只對真正需要改寫的頁面更新 `/Contents`，並經 Poppler（`pdftoppm`）實測確認渲染零跑版。

---

## 6. 多訊號浮水印偵測、90 度橫表保護與深層移除（`inspect.rs` + `modify.rs`）

單純靠「刪除包含某個字串的文字」無法應付真實世界的浮水印，因為浮水印可能藏在 OCG 圖層、半透明 `ExtGState`、Form XObject 印章、註解（`/Annots`）或旋轉對角文字矩陣中；反過來，過於粗糙的矩陣判斷又會誤刪正常的橫向表格。

### 6.1 5 類偵測訊號（`detect_watermarks_doc`）

1. **OCG 圖層（`ocg_layer`）**：檢查 Catalog 的 `/OCProperties`，比對圖層名稱是否含浮水印相關關鍵字（如 `watermark`、`draft`、`confidential`、`stamp`、`background`、`layer`）。
2. **低透明度 `ExtGState`（`low_alpha_extgstate`）**：解析頁面 `/Resources -> /ExtGState` 中的填色透明度 `/ca` 與描邊透明度 `/CA`，任一小於 **`0.6`** 即標記為低透明度狀態。
3. **標記內容與註解（`marked_content` / `watermark_annotation`）**：偵測 `/Watermark` 或 `/Artifact`（含 `/Subtype /Watermark`）的 `BDC ... EMC` 區塊，以及 `/Annots` 中 `/Subtype /Watermark` 或 `/Stamp` 的註解。
4. **真正斜向旋轉文字（`rotated_text`）**：在 `BT ... ET` 文字區塊內透過 `is_diagonal_text_matrix` 檢查 `Tm` 矩陣，排除 0°／90°／180°／270° 軸對齊文字，只標記真正的對角傾斜文字。
5. **跨頁重複 Form XObject（`repeated_xobject`）**：統計同一個 XObject `ObjectId` 出現在多個頁面的次數，識別跨頁套用的背景印章。

### 6.2 `v0.2.0` 關鍵修正：正規化 `Tm` 旋轉角判斷（`is_diagonal_text_matrix`）

`v0.1.1` 曾以 `|b| > 0.05 || |c| > 0.05` 判斷 `Tm` 矩陣 `[a, b, c, d, e, f]` 是否傾斜。實測商學院個案附錄的橫向 Exhibit 表格頁時暴露了一個致命陷阱：

- **90° 橫向排版文字**的 `Tm` 矩陣長得像 `[0, 10, -10, 0, x, y]`（`a ≈ 0, d ≈ 0`，但 `b = 10, c = -10`）。
- 舊版條件只看 `|b| > 0.05 || |c| > 0.05`，直接把整頁 90°／270° 橫向表格誤判為斜向浮水印並整頁清空。

`v0.2.0` 在 `pdf_util.rs` 抽出統一的 `is_diagonal_text_matrix`，改用向量長度正規化後同時檢查兩軸分量：

```rust
pub fn is_diagonal_text_matrix(operands: &[Object]) -> bool {
    if operands.len() < 4 {
        return false;
    }
    let a = obj_as_f64(&operands[0]).unwrap_or(1.0);
    let b = obj_as_f64(&operands[1]).unwrap_or(0.0);
    let c = obj_as_f64(&operands[2]).unwrap_or(0.0);
    let d = obj_as_f64(&operands[3]).unwrap_or(1.0);
    let scale_x = (a * a + b * b).sqrt().max(1e-9);
    let scale_y = (c * c + d * d).sqrt().max(1e-9);
    ((a.abs() / scale_x) > 0.05 && (b.abs() / scale_x) > 0.05)
        || ((c.abs() / scale_y) > 0.05 && (d.abs() / scale_y) > 0.05)
}
```

- 0°／180° 水平文字：`|b| / scale_x ≈ 0` -> 回傳 `false`（保留）。
- 90°／270° 橫向表格文字：`|a| / scale_x ≈ 0` 且 `|d| / scale_y ≈ 0` -> 回傳 `false`（完整保留）。
- 30°／45°／-45° 斜向浮水印：兩軸正規化分量皆大於 `0.05` -> 回傳 `true`（精準命中）。

### 6.3 安全移除與 Form XObject 遞迴掃描（`pdf_strip_watermarks`）

`modify.rs` 採用保守且完整的三層過濾策略：

1. **物件層移除**：移除頁面 `/Annots` 中的浮水印註解；依 OCG／重複 XObject 清單從 `/Resources` 解除參照。
2. **頁面內容串流過濾**：維護 `BDC / BMC ... EMC` 巢狀深度與 `BT ... ET` 緩衝，整塊判定低透明度、斜向矩陣與 `watermark_patterns` 關鍵字，**永不單獨刪除成對的 `q` 或 `Q`**。
3. **Form XObject 遞迴掃描（`strip_form_xobjects_by_pattern`）**：當使用者提供 `watermark_patterns`（或 CLI 的 `-p`）時，許多 PDF 的頁尾授權文字其實包在非重複的 `/Subtype /Form` XObject 內。`v0.2.0` 以 BFS 佇列走訪頁面與巢狀 Form XObject，先繼承所屬頁面的 `PageFontMap` 再疊加該 Form 自己的 `/Resources -> /Font`（`build_resources_font_map`），在子串流中同樣執行 `BT ... ET` 關鍵字比對並只重寫命中的 Form 串流，未命中者原樣不動。

### 6.4 嚴格 `--opts` 白名單驗證與拼字建議（`validate_opts_keys`）

實戰中使用者很容易把 JSON 選項鍵打錯（例如把 `"watermark_patterns"` 寫成 `"patterns"`）。若只用 `obj.get("watermark_patterns")` 讀取，程式會靜默略過錯字，讓使用者誤以為功能失效。

`v0.2.0` 在 `error.rs` 導入集中式 `validate_opts_keys(obj, allowed, aliases)`，所有接受 `opts_json` 的 PDF 與 Excel／CSV 函式在入口處第一時間驗證：

- 遇到不在 `allowed` 清單內的鍵，先查常見別名表（`aliases`，例如 `("patterns", "watermark_patterns")`、`("sep", "delimiter")`），其次做大小寫無關的子字串模糊比對。
- 直接回傳 `SQLSTATE 22023` 錯誤與清楚提示：`unknown option 'patterns' (did you mean 'watermark_patterns'?); valid options: ...`。

---

## 7. 決定性 PDF 合成與 PNG 透明通道嵌入（`compose.rs`）

### 7.1 滿足 PostgreSQL `IMMUTABLE` 的決定性建構器（`PdfBuilder`）

PostgreSQL 要求 `IMMUTABLE` 函式在相同輸入下必須永遠回傳完全一致的結果。`PdfBuilder` 透過 4 項紀律保證位元級決定性：

1. **零系統時間戳**：不寫入 `/CreationDate`、`/ModDate`，也不讀取系統時鐘。
2. **固定字典鍵序與物件編號**：使用 `BTreeMap`（禁止依賴 `HashMap` 隨機雜湊順序），所有頁面、字型、影像 XObject 均按固定順序建立。
3. **移除隨機 Trailer `/ID`**：交由 `save_deterministic` 統一壓縮與輸出。
4. **內建標準字型度量化排版**：內建 Helvetica（Regular／Bold）字寬估算表（`helvetica_char_width_em`）與自動斷行引擎（`wrap_text`），在純 Rust 內即可完成標題橫幅、Callout 摘要框、自動重複表頭的分頁表格與頁尾頁碼。

### 7.2 純 Rust PNG 解碼與 Alpha `/SMask` 嵌入（串接 `baseniao` 圖表）

`decode_png_bytes` 使用純 Rust `png` crate 支援 4 種常見色彩型別（`Rgb`、`Rgba`、`Grayscale`、`GrayscaleAlpha`），並透過以下步驟無損嵌入 PDF：

1. **拆離色彩與透明通道**：針對 `Rgba` 與 `GrayscaleAlpha`，在迴圈中將像素拆為純 RGB 緩衝區（每像素 3 bytes）與獨立 Alpha 緩衝區（每像素 1 byte）；若所有像素的 Alpha 皆為 255，則自動省略 `/SMask` 以節省檔案體積。
2. **建立雙 FlateDecode 影像 XObject**：
   - 若存在半透明像素，先將 Alpha 緩衝區以 `flate_compress`（zlib）壓縮，建立 `/Subtype /Image`、`/ColorSpace /DeviceGray`、`/BitsPerComponent 8` 的 Soft Mask 物件。
   - 再將 RGB 緩衝區以 `flate_compress` 壓縮，建立主影像 XObject（`/ColorSpace /DeviceRGB`、`/BitsPerComponent 8`），並以 `/SMask` 指向前述 Soft Mask 物件。
3. **等比例置中繪製**：`draw_png_image` 依 `width_pct` 與頁寬計算目標寬高，自動檢查剩餘版面空間（不足則換頁），以 `q w 0 0 h x y cm /ImN Do Q` 精準繪入頁面。這讓 `baseniao` 產出的 2x 高解析度 PNG 圖表能直接以純記憶體方式合成專業報表 PDF。

---

## 8. 純 Rust Excel（`.xlsx`）與 CSV 核心引擎（`excel.rs`，Group E）

`v0.2.0` 新增 8 支純 Rust 試算表與 CSV 函式（`xlsx_inspect`、`xlsx_read_sheet`、`xlsx_to_csv`、`csv_clean`、`xlsx_from_json`、`xlsx_compose`、`xlsx_merge`、`xlsx_diff`），零 C 依賴且遵循與 PDF 模組相同的決定性與純函式契約。

### 8.1 決定性 `.xlsx` 活頁簿建構（`new_deterministic_workbook`）

`.xlsx` 本質上是包含 XML 檔與壓縮時間戳的 ZIP 封裝。若使用 `rust_xlsxwriter::Workbook::new()` 的預設行為，套件會把當下系統時間寫入 `docProps/core.xml` 與 ZIP entry header，導致同輸入兩次呼叫產生不同 SHA-256、違反 PostgreSQL `IMMUTABLE` 契約。

`excel.rs` 的解法是透過統一建構函式鎖定中繼資料時間：

```rust
fn new_deterministic_workbook(title: Option<&str>, author: Option<&str>) -> Result<Workbook> {
    let mut wb = Workbook::new();
    let fixed_dt = ExcelDateTime::from_ymd(2026, 1, 1)
        .map_err(|e| ParamError::new(format!("excel datetime init failed: {e}")))?;
    let mut props = DocProperties::new().set_creation_datetime(&fixed_dt);
    if let Some(t) = title { props = props.set_title(t); }
    if let Some(a) = author { props = props.set_author(a); }
    wb.set_properties(&props);
    Ok(wb)
}
```

同時所有欄位鍵序與工作表清單均以 `BTreeMap`／`BTreeSet` 處理，使 `xlsx_from_json`、`xlsx_compose`、`xlsx_merge` 在 PostgreSQL 與 CLI 兩端產出的 `.xlsx` 位元組流達到 100% SHA-256 一致。

### 8.2 多編碼 CSV 自動偵測與修復（`csv_clean`）

台灣實務現場從銀行、稅務或舊 ERP 匯出的 CSV 常混合 Big5、UTF-8 BOM、UTF-16 LE/BE 與隱藏零寬字元。`csv_clean` 的解碼管線如下：

1. **編碼自動偵測鏈（`encoding_rs`）**：依序檢查 UTF-8 BOM（`EF BB BF`）-> UTF-16 LE/BE BOM（`FF FE` / `FE FF`）-> 嚴格 UTF-8 驗證 -> 嚴格 Big5 驗證（無取代字元 `U+FFFD` 優先判定為 `big5`）-> 退回 `windows-1252`。亦可由使用者透過 `--opts '{"encoding":"big5"}'` 強制指定。
2. **隱藏字元淨化（`strip_invisible_chars`）**：濾除 `U+FEFF`（殘留 BOM）、`U+200B..U+200D`、`U+2060` 零寬字元與 `U+0000` NUL，統一換行符為 `\n`。
3. **RFC 4180 狀態機解析（`parse_rfc4180_csv`）**：正確處理含逗號、換行與雙引號跳脫（`""`）的欄位，移除尾端全空列，輸出含 `detected_encoding`、`had_bom`、`headers`、`row_count`、`rows` 與已正規化 UTF-8 `clean_csv` 的結構化 JSON。

### 8.3 `.xlsx` 讀寫、PNG 圖表嵌入與 A1 座標逐格比對

- **讀取與型別轉換（`calamine`）**：`data_to_json` 將整數型浮點（如 `42.0`）無損正規化為 JSON integer，避免數字編號出現多餘 `.0`；日期序列自動轉成 ISO-8601 字串。
- **美觀表格與中文欄寬估算（`xlsx_from_json` / `xlsx_compose`）**：自動依字元顯示寬度（CJK 全形字計 2 單位、ASCII 計 1 單位）設定欄寬，支援凍結標題列（`freeze_header`）、自動篩選（`auto_filter`）、表頭底色與千分位格式。`xlsx_compose` 更支援在多工作表報表中直接將 `baseniao v0.2.0` 產出的 PNG 圖表或 TWQR 二維碼寫入活頁簿 `xl/media/` 並錨定於指定儲存格座標。
- **活頁簿合併與逐格比對（`xlsx_merge` / `xlsx_diff`）**：`xlsx_merge` 支援重名工作表自動去重命名；`xlsx_diff` 透過 `to_a1(row, col)` 將 `(0, 0)` 轉為 `"A1"`、`(0, 26)` 轉為 `"AA1"`，按工作表與行列順序回報每一格的新增、刪除與修改前後值。

---

## 9. CLI 平行 `batch` 目錄引擎與 `-p` 旗標設計（`lingjiaoxiao-cli`）

`crates/lingjiaoxiao-cli/src/main.rs` 不需引入 Tokio 等大型非同步框架，僅以 Rust 標準函式庫就實現了多格式平行處理引擎：

1. **可重複 `-p`／`--pattern` 旗標與 `--opts` 合併**：`strip-watermarks` 與 `batch strip-watermarks` 皆支援多次傳入 `-p "關鍵字"`。CLI 會先解析 `--opts`（若未傳則為 `{}`），再將所有 `-p` 字串去重合併進 `opts["watermark_patterns"]` 後才交給核心層，既大幅降低命令列跳脫引號的心智負擔，又與核心的 `validate_opts_keys` 完整相容。
2. **多副檔名掃描與決定性排序**：依 `batch <ACTION>` 自動篩選目標檔案（PDF 動作掃描 `.pdf`、`xlsx-inspect`／`xlsx-to-csv` 掃描 `.xlsx`、`csv-clean` 掃描 `.csv`，副檔名不分大小寫），計算相對路徑並排序。
3. **保留原本子目錄層級**：指定 `--output-dir` 時將相對路徑映射至輸出目錄並依動作轉換副檔名（`inspect`／`detect-watermarks`／`xlsx-inspect`／`csv-clean` 轉 `.json`，`extract-text` 轉 `.txt`，`xlsx-to-csv` 轉 `.csv`，其餘 PDF 改寫維持 `.pdf`），絕不覆蓋原檔。
4. **零依賴多執行緒工作池與實測效能**：以 `std::thread::scope` 搭配 `AtomicUsize` 與 `AtomicBool`（`--fail-fast`）驅動多核平行處理；單檔錯誤隔離不中斷全局，收斂後依相對路徑排序輸出 `BatchReport` JSON。實測 200 檔批次：`csv-clean` 僅 **5 ms**、`xlsx-to-csv` **6 ms**、`strip-watermarks -p` **13 ms**。

---

## 10. 給本地模型（Qwen／千問）模仿與複刻的實作檢查清單與常見陷阱

若要讓本地模型（如 Qwen／千問）從零開始模仿並實作類似架構，建議嚴格遵循以下 5 階段順序、10 項必寫單元測試與 9 大實戰陷阱防呆清單。

### 10.1 分階段實作順序

- **階段 1（核心基礎與載入層）**：先完成 `error.rs`（含 `validate_opts_keys`）與 `pdf_util.rs`（`%PDF-` 簽章檢查、`load_pdf_with_meta` 空密碼解密、`strip_nul`、`get_page_content_safe`、`is_diagonal_text_matrix`、`save_deterministic`）。
- **階段 2（PDF 解碼與讀取層）**：實作 `cmap.rs`（`ToUnicodeCMap`、`FontDecoder`、`build_resources_font_map`）與 `inspect.rs`、`extract.rs`，確保子集字型與多欄英文文字正確解碼。
- **階段 3（PDF 改寫與合成層）**：實作 `modify.rs`（浮水印移除、Form XObject 遞迴掃描、淨化、切頁、合併）與 `compose.rs`（決定性 `PdfBuilder`、PNG RGB/SMask 嵌入、蓋章）。
- **階段 4（Excel／CSV Group E 核心層）**：實作 `excel.rs`（`new_deterministic_workbook`、`to_a1`、`csv_clean` 多編碼偵測鏈、`xlsx_inspect`／`read`／`to_csv`／`from_json`／`compose`／`merge`／`diff`）。
- **階段 5（薄層封裝與雙端對照驗證）**：分別接上 `lingjiaoxiao-pg`（25 個 `#[pg_extern]`）與 `lingjiaoxiao-cli`（23 支子命令、`-p` 旗標與多格式 `batch`），最後用同一份合成 PDF 與 `.xlsx` 比對 PG 與 CLI 輸出的 SHA-256 是否 100% 相同。

### 10.2 必寫單元測試清單

1. **決定性測試**：同一輸入呼叫 `pdf_from_text`、`pdf_compose`、`pdf_strip_watermarks`、`xlsx_from_json`、`xlsx_compose` 各兩次，驗證輸出位元組完全相同。
2. **浮水印往返測試**：`pdf_stamp` 蓋對角浮水印 -> `pdf_detect_watermarks` 命中 -> `pdf_strip_watermarks` 移除後正文完整保留。
3. **90°／270° 橫向表格保護測試**：構造含 `0 10 -10 0 x y Tm` 橫向表格文字與 `45°` 斜向浮水印的測試頁，執行 `pdf_strip_watermarks` 後斜向浮水印必須消失、90° 橫表文字必須 100% 留存。
4. **Form XObject 關鍵字移除測試**：將頁尾授權字樣包在 `/Subtype /Form` XObject 內，驗證帶 `watermark_patterns` 時能精準移除該字樣而不傷同頁正文。
5. **`--opts` 嚴格防呆測試**：傳入 `{"patterns":["foo"]}` 必須回傳 `Err` 且錯誤訊息含 `did you mean 'watermark_patterns'?`。
6. **CMap 解碼測試**：構造包含 `begincodespacerange`、`beginbfchar`、`beginbfrange`（單值遞增與陣列格式）及 `U+0000` 目標的 CMap，驗證解碼正確且不含 NUL。
7. **多串流邊界測試**：建立包含兩個 `/Contents` 串流的頁面（串流 1 結尾 `Q`、串流 2 開頭 `Q`），驗證 `get_page_content_safe` 插入換行而非產生 `QQ`。
8. **加密與錯誤防呆測試**：空輸入、非 PDF／非 `.xlsx` 位元組、真實密碼加密 PDF、不存在的工作表名、非法頁碼皆必須回傳 `Err` 且不得 panic。
9. **RGBA 透明 PNG 與掃描頁測試**：嵌入含半透明像素的 RGBA PNG，驗證 PDF 含 `/SMask`、`.xlsx` 壓縮檔含 `xl/media/image1.png`；純影像頁必須被 `pdf_scan_pages` 判定為 `scan_only`。
10. **Big5 CSV 與 A1 逐格比對測試**：構造含繁體中文 Big5 位元組與零寬字元的 CSV，驗證 `csv_clean` 偵測為 `big5` 並無損轉 UTF-8；構造修改一格的兩份 `.xlsx`，驗證 `xlsx_diff` 精準回報對應 A1 座標。

### 10.3 容易踩雷的 9 個實戰規格陷阱

| 編號 | 常見陷阱 | 正確防呆做法 |
| :---: | :--- | :--- |
| 1 | **空密碼 DRM 檔未解密就直接改寫或重編號**，導致密文與金鑰脫鉤、檔案永久損毀 | 載入時一律檢查 `is_encrypted()`，先嘗試 `decrypt("")` 並移除 `/Encrypt`，失敗即明確報錯 |
| 2 | **多 `/Contents` 串流直接拼接沒補換行**，使 `Q` + `Q` 變成非法運算子 `QQ` 造成排版倒立 | 實作 `get_page_content_safe`，在每個非空串流邊界強制檢查並補上 `\n` |
| 3 | **用 `|b| > 0.05 || |c| > 0.05` 判斜向浮水印**，把 90°／270° 橫向表格頁整頁誤刪 | 實作 `is_diagonal_text_matrix`，先除以向量長度正規化，僅當兩軸分量皆大於 `0.05` 才視為斜向 |
| 4 | **只掃主頁面 `/Contents` 而漏看 `/Subtype /Form` XObject**，導致封裝在子圖層的頁尾刪不掉 | 實作 `strip_form_xobjects_by_pattern` 以 BFS 走訪巢狀 Form XObject，並合併頁面與 Form 自身字型表 |
| 5 | **JSON 選項只做 `.get()` 導致拼錯鍵名靜默略過**（如把 `watermark_patterns` 寫成 `patterns`） | 入口處統一呼叫 `validate_opts_keys`，未知鍵立刻回傳 `Err` 並附 `did you mean` 建議與合法清單 |
| 6 | **忽略頁面屬性繼承鏈**，只讀 Page 字典本身而找不到 `/Resources` 或 `/MediaBox` | 實作 `resolve_inherited` 沿 `/Parent` 指標向上回溯至 Pages 樹根節點 |
| 7 | **字串殘留 `U+0000` NUL 或零寬字元**，導致 PostgreSQL `text` / `jsonb` 寫入失敗 | PDF 與 CSV 所有外部文字輸出統一經過 `strip_nul`／`strip_invisible_chars` 濾除 `\0` 與隱藏控制碼 |
| 8 | **只用預設 ASCII 解碼文字串流或假設 CSV 都是 UTF-8**，導致子集字型與台灣 Big5 報表變亂碼 | PDF 走 `/ToUnicode` -> `/Differences` AGL -> `BaseEncoding` 三層鏈；CSV 走 BOM -> UTF-8 -> Big5 -> Windows-1252 偵測鏈 |
| 9 | **使用 `HashMap`、隨機 PDF `/ID` 或預設 `.xlsx` 系統時間戳**，破壞 `IMMUTABLE` 與雙端位元一致 | 全面改用 `BTreeMap`／`BTreeSet`，PDF 移除 `/ID`，`.xlsx` 固定 `DocProperties` 建檔日期，確保 PG 與 CLI 產出 SHA-256 100% 一致 |
