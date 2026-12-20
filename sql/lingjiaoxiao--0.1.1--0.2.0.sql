-- Upgrade script for lingjiaoxiao 0.1.1 -> 0.2.0
-- Adds Group E: 8 Pure-Rust Excel (.xlsx) & CSV functions (IMMUTABLE, PARALLEL SAFE).
-- All 16 v0.1.1 PDF functions remain 100% signature-compatible (with hardened 90-deg landscape
-- protection, strict opts key validation, and Form XObject pattern scanning in lingjiaoxiao.so).

-- crates/lingjiaoxiao-pg/src/lib.rs:193
-- lingjiaoxiao::lingjiaoxiao_csv_clean
CREATE  FUNCTION "lingjiaoxiao_csv_clean"(
	"raw" bytea, /* Vec < u8 > */
	"opts" jsonb DEFAULT '{}'::jsonb /* JsonB */
) RETURNS jsonb /* JsonB */
IMMUTABLE STRICT PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_csv_clean_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:209
-- lingjiaoxiao::lingjiaoxiao_xlsx_compose
CREATE  FUNCTION "lingjiaoxiao_xlsx_compose"(
	"spec" jsonb, /* JsonB */
	"images" bytea[] DEFAULT '{}'::bytea[] /* pgrx :: Array < '_, & [u8] > */
) RETURNS bytea /* Vec < u8 > */
IMMUTABLE STRICT PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_compose_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:227
-- lingjiaoxiao::lingjiaoxiao_xlsx_diff
CREATE  FUNCTION "lingjiaoxiao_xlsx_diff"(
	"xlsx_a" bytea, /* Vec < u8 > */
	"xlsx_b" bytea, /* Vec < u8 > */
	"sheet_name" TEXT DEFAULT NULL /* Option < & str > */
) RETURNS jsonb /* JsonB */
IMMUTABLE PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_diff_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:201
-- lingjiaoxiao::lingjiaoxiao_xlsx_from_json
CREATE  FUNCTION "lingjiaoxiao_xlsx_from_json"(
	"rows" jsonb, /* JsonB */
	"opts" jsonb DEFAULT '{}'::jsonb /* JsonB */
) RETURNS bytea /* Vec < u8 > */
IMMUTABLE STRICT PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_from_json_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:170
-- lingjiaoxiao::lingjiaoxiao_xlsx_inspect
CREATE  FUNCTION "lingjiaoxiao_xlsx_inspect"(
	"xlsx" bytea /* Vec < u8 > */
) RETURNS jsonb /* JsonB */
IMMUTABLE STRICT PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_inspect_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:218
-- lingjiaoxiao::lingjiaoxiao_xlsx_merge
CREATE  FUNCTION "lingjiaoxiao_xlsx_merge"(
	"workbooks" bytea[], /* pgrx :: Array < '_, & [u8] > */
	"opts" jsonb DEFAULT '{}'::jsonb /* JsonB */
) RETURNS bytea /* Vec < u8 > */
IMMUTABLE STRICT PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_merge_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:175
-- lingjiaoxiao::lingjiaoxiao_xlsx_read_sheet
CREATE  FUNCTION "lingjiaoxiao_xlsx_read_sheet"(
	"xlsx" bytea, /* Vec < u8 > */
	"sheet_name" TEXT DEFAULT NULL, /* Option < & str > */
	"opts" jsonb DEFAULT '{}'::jsonb /* JsonB */
) RETURNS jsonb /* JsonB */
IMMUTABLE PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_read_sheet_wrapper';
/* </end connected objects> */

/* <begin connected objects> */
-- crates/lingjiaoxiao-pg/src/lib.rs:184
-- lingjiaoxiao::lingjiaoxiao_xlsx_to_csv
CREATE  FUNCTION "lingjiaoxiao_xlsx_to_csv"(
	"xlsx" bytea, /* Vec < u8 > */
	"sheet_name" TEXT DEFAULT NULL, /* Option < & str > */
	"opts" jsonb DEFAULT '{}'::jsonb /* JsonB */
) RETURNS TEXT /* String */
IMMUTABLE PARALLEL SAFE
LANGUAGE c /* Rust */
AS 'MODULE_PATHNAME', 'lingjiaoxiao_xlsx_to_csv_wrapper';
/* </end connected objects> */


