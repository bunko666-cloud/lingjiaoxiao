# 領角鴞（lingjiaoxiao）深度技術架構與設計文件

本文件完整拆解 **`lingjiaoxiao v0.1.1`** 的純 Rust PDF 處理核心架構、關鍵演算法、真實世界 PDF 規格陷阱與平行批次處理引擎設計。撰寫目標是讓工程師或本地大型語言模型（例如 Qwen／千問）能夠依循這套設計模式，理解、學習並完整複刻出一套「零 C 依賴、高決定性、同時驅動 PostgreSQL 擴充與獨立 CLI」的實務級 PDF 工具組。

---

## 1. 系統架構與設計哲學

### 1.1 三層 Workspace 分離設計

`lingjiaoxiao` 採用 3 個 Cargo crate 組成的單一 Workspace：

```text
                    +----------------------------------+
                    |       lingjiaoxiao-core          |
                    |  純 Rust 核心函式庫（16 支 API）  |
                    |  零 pgrx、零 C/FFI、決定性輸出    |
                    +----------------+-----------------+
                                     |
                 +-------------------+-------------------+
                 |                                       |
                 v                                       v
+----------------------------------+   +----------------------------------+
|         lingjiaoxiao-pg          |   |         lingjiaoxiao-cli         |
|  PostgreSQL 19 pgrx 0.19.5 薄層  |   |  獨立單檔 CLI + 多核 batch 引擎  |
|  IMMUTABLE STRICT PARALLEL SAFE  |   |  clap 4、stdin/stdout 管線串接   |
+----------------------------------+   +----------------------------------+
```

這種分層帶來 4 個核心工程收益：

1. **零跨環境依賴污染**：`lingjiaoxiao-core` 僅依賴純 Rust 套件（`lopdf`、`png`、`flate2`、`serde_json`、`sha2`、`hex`），完全不引入 `pgrx` 或 PostgreSQL 標頭檔。因此 `lingjiaoxiao-cli` 可以在沒有安裝資料庫的 macOS（Apple Silicon／Intel）與 Linux 機器上直接編譯與交叉編譯。
2. **PostgreSQL 最佳化器友善（Pure Function Contract）**：`lingjiaoxiao-pg` 的 16 支 SQL 函式全數宣告為 `IMMUTABLE STRICT PARALLEL SAFE`，讓 PostgreSQL 19 查詢規劃器能自動啟動 Parallel Seq Scan 與多 Worker 平行執行（實測 1,000 份 PDF 在 4 個 Parallel Workers 下僅需 33.183 ms，相較單 Worker 加速 3.47 倍）。
3. **錯誤模型解耦**：核心層只回傳 `Result<T, LingjiaoxiaoError>`（別名 `ParamError`），不直接 `panic` 也不綁定資料庫錯誤 API。`lingjiaoxiao-pg` 統一將其映射為 PostgreSQL `ERRCODE_INVALID_PARAMETER_VALUE`（SQLSTATE `22023`）；`lingjiaoxiao-cli` 則將其格式化為 stderr 訊息與非 0 結束碼。
4. **100% 位元一致（Bit-Identical Determinism）**：因為 PG 擴充與 CLI 呼叫完全相同的核心函式，且核心在輸出時強制清除隨機中繼資料（例如 trailer `/ID` 與系統時間戳），兩端針對同一份輸入 PDF 執行 `strip-watermarks`、`sanitize`、`slice`、`merge`、`compose`、`stamp` 所產出的位元組流，其 SHA-256 雜湊值完全一致。

---

## 2. 檔案與模組分層對照表

| 層級與檔案路徑 | 行數規模 | 職責定位 | 關鍵公開介面與資料流 |
| :--- | :---: | :--- | :--- |
| `crates/lingjiaoxiao-core/src/error.rs` | ~24 | 統一錯誤型別 | `LingjiaoxiaoError`（`ParamError`）、`Result<T>` |
| `crates/lingjiaoxiao-core/src/pdf_util.rs` | ~349 | 載入、解密、安全串流讀寫、決定性序列化、資源解析 | `load_pdf_with_meta`、`save_deterministic`、`get_page_content_safe`、`encode_operations_safe`、`strip_nul`、`resolve_inherited`、`page_ext_gstates`、`catalog_ocg_names` |
| `crates/lingjiaoxiao-core/src/cmap.rs` | ~725 | 字型解碼引擎（`/ToUnicode` CMap 狀態機、`/Encoding`、AGL 字形對照） | `ToUnicodeCMap::parse`、`FontDecoder::decode`、`build_page_font_map`、`extract_text_with_font`、`sanitize_extracted_text` |
| `crates/lingjiaoxiao-core/src/inspect.rs` | ~482 | 結構體檢、字型盤點、掃描頁分類、多訊號浮水印偵測 | `pdf_inspect`、`pdf_fonts`、`pdf_scan_pages`、`pdf_detect_watermarks`、`detect_watermarks_doc` |
| `crates/lingjiaoxiao-core/src/extract.rs` | ~537 | 繪圖狀態追蹤文字抽取、行重組、文字清洗、鍵值對解析 | `pdf_extract_text`、`pdf_extract_pages`、`pdf_clean_text`、`pdf_extract_kv` |
| `crates/lingjiaoxiao-core/src/modify.rs` | ~611 | 物件樹與內容串流重寫（去浮水印、隱私淨化、切頁、合併） | `pdf_strip_watermarks`、`pdf_sanitize`、`pdf_slice`、`pdf_merge` |
| `crates/lingjiaoxiao-core/src/compose.rs` | ~1306 | 原生排版引擎、PNG RGB/Alpha 拆解嵌入、決定性建構器與蓋章 | `pdf_from_text`、`pdf_from_table`、`pdf_compose`、`pdf_stamp`、`decode_png_bytes`、`PdfBuilder` |
| `crates/lingjiaoxiao-pg/src/lib.rs` | ~179 | PostgreSQL 19 `pgrx` 薄層封裝 | 16 支 `#[pg_extern(immutable, parallel_safe)]` 函式，將錯誤轉為 SQLSTATE `22023` |
| `crates/lingjiaoxiao-cli/src/main.rs` | ~850 | 獨立單檔 CLI 與多核平行 `batch` 目錄引擎 | 16 支單檔子命令、`-` stdin/stdout 管線、`run_batch`（`std::thread::scope`） |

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

`build_page_font_map` 會沿著頁面與父節點的 `/Resources -> /Font` 繼承鏈建立該頁所有字型的 `FontDecoder`，解碼優先順序嚴格遵循 PDF 規格：

1. **`/ToUnicode` CMap 串流**（最優先）：解析字型字典中的 `/ToUnicode` 壓縮串流。
2. **`/Encoding` 字典的 `/Differences` 陣列**：將覆寫的字元碼透過 Adobe Glyph List（AGL，`agl_name_to_str`）映射為 Unicode（包含連字如 `fi`、`fl`、`ffi`、`emdash`、`quotedblleft` 等）。
3. **基礎編碼表（`BaseEncoding`）**：依 `WinAnsiEncoding`、`MacRomanEncoding` 或 `StandardEncoding` 單字節查表；若全數缺失則退回安全的 WinAnsi 解碼。

### 4.2 `ToUnicodeCMap::parse` 狀態機設計

`cmap.rs` 以輕量詞法分析器（`tokenize_cmap`，切分 Hex 字串 `<...>`、陣列括號 `[` / `]` 與關鍵字 Token）驅動 3 類核心區段：

1. **`begincodespacerange ... endcodespacerange`**：記錄 1-byte 與 2-byte 的合法字元碼區間，用來決定解碼時應優先取 2 bytes（CID 雙位元組字型）或 1 byte（子集 Type1／TrueType）。
2. **`beginbfchar ... endbfchar`**：逐組讀取 `<srcCode> <dstUtf16Be>`，將 UTF-16BE（含 Surrogate Pairs 代理對）轉為 Rust `String`，同時過濾 `U+0000` 與不允許的控制字元。
3. **`beginbfrange ... endbfrange`**：處理兩種 PDF 規格語法：
   - **單一基底目標**：`<start> <end> <dstStart>`，對區間內每個碼點呼叫 `increment_target_bytes` 遞增目標 UTF-16BE 的最後位元組（最多防呆限制單段展開量，避免惡意畸形 CMap 造成記憶體膨脹）。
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

## 6. 多訊號浮水印偵測與物件樹移除演算法（`inspect.rs` + `modify.rs`）

單純靠「刪除包含某個字串的文字」無法應付真實世界的浮水印，因為浮水印可能藏在 OCG 圖層、半透明 `ExtGState`、Form XObject 印章、註解（`/Annots`）或旋轉對角文字矩陣中。

### 6.1 5 類偵測訊號（`detect_watermarks_doc`）

1. **OCG 圖層（`ocg_layer`）**：檢查 Catalog 的 `/OCProperties`，比對圖層名稱是否含浮水印相關關鍵字（如 `watermark`、`draft`、`confidential`、`stamp`、`background`、`layer`）。
2. **低透明度 `ExtGState`（`low_alpha_extgstate`）**：解析頁面 `/Resources -> /ExtGState` 中的填色透明度 `/ca` 與描邊透明度 `/CA`，任一小於 **`0.6`** 即標記為低透明度狀態。
3. **標記內容與註解（`marked_content` / `watermark_annotation`）**：偵測 `/Watermark` 或 `/Artifact`（含 `/Subtype /Watermark`）的 `BDC ... EMC` 區塊，以及 `/Annots` 中 `/Subtype /Watermark` 或 `/Stamp` 的註解。
4. **對角旋轉文字（`rotated_text`）**：在 `BT ... ET` 文字區塊內檢查 `Tm`（文字矩陣 `[a, b, c, d, e, f]`）或目前 CTM（`cm`），當離軸旋轉分量 `|b|` 或 `|c|` 大於閾值（代表非水平／非垂直的傾斜文字）且文字長度或關鍵字符合條件時標記為浮水印。
5. **跨頁重複 Form XObject（`repeated_xobject`）**：統計同一個 XObject `ObjectId` 出現在多個頁面的次數，識別跨頁套用的背景印章。

### 6.2 安全移除原則（`pdf_strip_watermarks`）

移除浮水印最大的風險是**破壞繪圖狀態堆疊（`q` / `Q` 不對稱）或誤刪正文**。`modify.rs` 採用以下保守且精準的改寫策略：

- **物件層移除**：移除頁面 `/Annots` 中的浮水印註解；依 OCG／XObject 名稱或標記清單從 `/Resources` 解除參照。
- **內容串流過濾**：解析運算子流時維護 `BDC / BMC ... EMC` 巢狀深度與 `BT ... ET` 區塊緩衝。
  - 若進入 `/Watermark` 標記內容區塊，跳過該區塊內所有繪圖與文字運算子，直到對應深度歸零的 `EMC`。
  - 若處於 `BT ... ET` 內，先暫存整個文字區塊的運算子，等到 `ET` 時綜合判斷該區塊是否命中「低透明度 `ExtGState`」、「對角旋轉矩陣」或「使用者自訂／預設浮水印文字樣式」；命中則整塊丟棄，未命中則原樣保留。
  - **永不單獨刪除成對的 `q` 或 `Q`**：確保頁面剩餘的繪圖狀態堆疊永遠平衡。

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

## 8. CLI 平行 `batch` 目錄引擎設計（`lingjiaoxiao-cli`）

`crates/lingjiaoxiao-cli/src/main.rs` 中的 `run_batch` 不需引入大型非同步框架（如 Tokio），僅以 Rust 標準函式庫就實現了高效能且決定性的多核批次處理引擎：

1. **遞迴掃描與決定性排序**：掃描目標資料夾內所有副檔名為 `.pdf`（不分大小寫）的檔案，統一計算相對於 `input_dir` 的路徑並先排序。
2. **保留原本子目錄層級**：若有指定 `--output-dir`，每個輸入檔案的輸出路徑會將其相對路徑映射到 `output_dir` 下，並依動作自動替換副檔名（`inspect`／`detect-watermarks` 轉 `.json`，`extract-text` 轉 `.txt`，`strip-watermarks`／`sanitize`／`stamp` 維持 `.pdf`），且在寫檔前自動建立所需父目錄。
3. **零外部依賴的多執行緒工作池**：使用 `std::thread::scope` 搭配 `AtomicUsize` 工作索引與 `AtomicBool` 中止旗標（`--fail-fast`），預設啟動數量等於 `std::thread::available_parallelism()`（可透過 `--jobs N` 覆寫），無須額外執行緒池 crate。
4. **單檔錯誤隔離與決定性彙總報表**：每個檔案的讀取、處理與寫出皆包裹在獨立的 `Result` 中，預設遇到損毀檔或真密碼加密檔僅記錄 `"status": "error"` 與錯誤原因而不中斷其餘檔案；所有執行緒收斂後，將結果陣列依 `input` 相對路徑重新排序，確保不同執行緒排程下輸出的 `BatchReport` JSON 依然具高度可讀性與一致性。

---

## 9. 給本地模型模仿與複刻的實作檢查清單與常見陷阱

若要讓本地模型（如 Qwen／千問）從零開始模仿並實作類似架構，建議嚴格遵循以下 4 階段順序與 6 大陷阱防呆清單。

### 9.1 分階段實作順序

- **階段 1（核心基礎與載入層）**：先完成 `error.rs` 與 `pdf_util.rs`（`%PDF-` 簽章檢查、`load_pdf_with_meta` 空密碼解密、`strip_nul`、`get_page_content_safe`、`save_deterministic`）。
- **階段 2（解碼與讀取層）**：實作 `cmap.rs`（`ToUnicodeCMap`、`FontDecoder`）與 `inspect.rs`、`extract.rs`，確保真實世界子集字型與多欄英文文字能正確解碼。
- **階段 3（改寫與合成層）**：實作 `modify.rs`（浮水印移除、淨化、切頁、合併）與 `compose.rs`（決定性 `PdfBuilder`、PNG RGB/SMask 嵌入、蓋章）。
- **階段 4（薄層封裝與雙端對照驗證）**：分別接上 `lingjiaoxiao-pg` 與 `lingjiaoxiao-cli`（含 `batch` 模式），最後用同一份真實 PDF 比對兩端輸出的 SHA-256 是否 100% 相同。

### 9.2 必寫單元測試清單

1. **決定性測試**：同一份輸入呼叫 `pdf_from_text`、`pdf_compose`、`pdf_strip_watermarks` 兩次，驗證輸出位元組完全相同。
2. **浮水印往返測試**：先用 `pdf_stamp` 蓋上對角線浮水印 -> `pdf_detect_watermarks` 必須偵測到訊號 -> `pdf_strip_watermarks` 移除後正文必須完整保留。
3. **CMap 解碼測試**：構造包含 `begincodespacerange`、`beginbfchar`、`beginbfrange`（含單值遞增與陣列兩種格式）及含 `U+0000` 目標的 CMap，驗證解碼正確且不含 NUL。
4. **多串流邊界測試**：建立包含兩個 `/Contents` 串流的頁面（串流 1 結尾 `Q`、串流 2 開頭 `Q`），驗證 `get_page_content_safe` 正確插入換行而非產生 `QQ`。
5. **加密與錯誤防呆測試**：空輸入、非 PDF 位元組、真實密碼加密檔、非法頁碼皆必須回傳 `Err`，且不得 panic。
6. **RGBA 透明 PNG 與掃描頁測試**：嵌入含半透明像素的 RGBA PNG，驗證生成的 PDF 含 `/SMask`；純影像頁必須被 `pdf_scan_pages` 判定為 `scan_only`。

### 9.3 容易踩雷的 6 個 PDF 規格陷阱

| 編號 | 常見陷阱 | 正確防呆做法 |
| :---: | :--- | :--- |
| 1 | **空密碼 DRM 檔未解密就直接改寫或重編號**，導致密文與金鑰脫鉤、檔案永久損毀 | 載入時一律檢查 `is_encrypted()`，先嘗試 `decrypt("")` 並移除 `/Encrypt`，失敗即明確報錯 |
| 2 | **多 `/Contents` 串流直接拼接沒補換行**，使 `Q` + `Q` 變成非法運算子 `QQ` 造成排版倒立 | 實作 `get_page_content_safe`，在每個非空串流邊界強制檢查並補上 `\n` |
| 3 | **忽略頁面屬性繼承鏈**，只讀 Page 字典本身而找不到 `/Resources` 或 `/MediaBox` | 實作 `resolve_inherited` 沿 `/Parent` 指標向上回溯至 Pages 樹根節點 |
| 4 | **字串殘留 `U+0000` NUL 位元組**，導致 PostgreSQL `text` / `jsonb` 寫入失敗 | 所有外部讀取的字串與 CMap 解碼輸出統一經過 `strip_nul` 濾除 `\0` |
| 5 | **只用預設 ASCII 解碼文字串流**，遇到子集字型全部變成亂碼 | 完整實作 `/ToUnicode` CMap -> `/Differences` AGL -> `BaseEncoding` 三層解碼鏈，並在 `TJ` 負位移 `< -120` 補空白 |
| 6 | **在核心層使用 `HashMap` 或寫入系統時間與隨機 `/ID`**，破壞 `IMMUTABLE` 與位元一致性 | 全面改用 `BTreeMap`，不寫時間戳，輸出前移除 trailer `/ID`，確保 PG 與 CLI 產出 SHA-256 完全一致 |
