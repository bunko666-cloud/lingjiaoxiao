-- lingjiaoxiao v0.2.0 comprehensive PG 19.0 + baseniao v0.2.0 verification suite
BEGIN;
SET LOCAL statement_timeout = '60s';
SET LOCAL temp_file_limit = '256MB';

-- 1. pg_proc audit: 24/24 functions IMMUTABLE + PARALLEL SAFE
DO $$
DECLARE
    total_cnt int;
    bad_cnt int;
BEGIN
    SELECT count(*),
           count(*) FILTER (WHERE provolatile <> 'i' OR proparallel <> 's')
      INTO total_cnt, bad_cnt
      FROM pg_proc
     WHERE proname LIKE 'lingjiaoxiao_%';
    IF total_cnt <> 24 THEN
        RAISE EXCEPTION 'Expected 24 lingjiaoxiao functions, got %', total_cnt;
    END IF;
    IF bad_cnt <> 0 THEN
        RAISE EXCEPTION 'Found % non-IMMUTABLE or non-PARALLEL-SAFE functions', bad_cnt;
    END IF;
    RAISE NOTICE 'AUDIT PASS: 24/24 lingjiaoxiao functions IMMUTABLE + PARALLEL SAFE';
END $$;

-- 2. Strict --opts validation (unknown key 'patterns' -> SQLSTATE 22023)
DO $$
DECLARE
    sample_pdf bytea := lingjiaoxiao_pdf_from_text('Opts Check', 'Synthetic body text');
    err_msg text;
    err_state text;
BEGIN
    BEGIN
        PERFORM lingjiaoxiao_pdf_strip_watermarks(sample_pdf, '{"patterns":["secret"]}'::jsonb);
        RAISE EXCEPTION 'Expected unknown option error';
    EXCEPTION WHEN invalid_parameter_value THEN
        GET STACKED DIAGNOSTICS err_msg = MESSAGE_TEXT, err_state = RETURNED_SQLSTATE;
        IF err_state <> '22023' OR position('watermark_patterns' in err_msg) = 0 THEN
            RAISE EXCEPTION 'Unexpected error: % (%)', err_msg, err_state;
        END IF;
        RAISE NOTICE 'STRICT OPTS PASS (SQLSTATE %): %', err_state, err_msg;
    END;
END $$;

-- 3. All 16 v0.1.1 PDF functions smoke & round-trip
DO $$
DECLARE
    p1 bytea := lingjiaoxiao_pdf_from_text('Lab Report', 'Sample ID: TW-2026-01' || E'
' || 'Result: PASS' || E'
' || 'Internal Review Footer');
    p2 bytea := lingjiaoxiao_pdf_from_table('Metrics', ARRAY['Station','Value'], '[["Taipei",24.5],["Taichung",26.0]]'::jsonb);
    merged bytea := lingjiaoxiao_pdf_merge(ARRAY[p1, p2]);
    sliced bytea := lingjiaoxiao_pdf_slice(merged, ARRAY[1]);
    stamped bytea := lingjiaoxiao_pdf_stamp(lingjiaoxiao_pdf_stamp(sliced, 'CONFIDENTIAL', '{"position":"diagonal"}'::jsonb), 'Internal Review Footer', '{"position":"footer"}'::jsonb);
    stripped bytea := lingjiaoxiao_pdf_strip_watermarks(stamped, '{"watermark_patterns":["Internal Review Footer"]}'::jsonb);
    sanitized bytea := lingjiaoxiao_pdf_sanitize(stripped, '{"keep_title":true}'::jsonb);
    composed bytea := lingjiaoxiao_pdf_compose('{"title":"Composed","sections":[{"type":"paragraph","text":"Synthetic report"}]}'::jsonb);
    insp jsonb := lingjiaoxiao_pdf_inspect(sanitized);
    fnts jsonb := lingjiaoxiao_pdf_fonts(sanitized);
    scn jsonb := lingjiaoxiao_pdf_scan_pages(sanitized);
    det jsonb := lingjiaoxiao_pdf_detect_watermarks(stamped);
    txt text := lingjiaoxiao_pdf_extract_text(sanitized);
    pgs jsonb := lingjiaoxiao_pdf_extract_pages(sanitized);
    cln text := lingjiaoxiao_pdf_clean_text('Hello  world' || E'​');
    kv jsonb := lingjiaoxiao_pdf_extract_kv(p1, ARRAY['Sample ID','Result']);
BEGIN
    ASSERT (insp->>'page_count')::int = 1;
    ASSERT jsonb_array_length(fnts) >= 1;
    ASSERT (scn->>'page_count')::int = 1 AND (scn->>'scan_only_count')::int = 0;
    ASSERT (det->>'suspected')::bool = true;
    ASSERT position('Internal Review Footer' in txt) = 0;
    ASSERT position('Sample ID' in txt) > 0;
    ASSERT jsonb_array_length(pgs) = 1;
    ASSERT cln = 'Hello world';
    ASSERT kv->>'Result' = 'PASS';
    ASSERT octet_length(composed) > 500;
    RAISE NOTICE 'PDF 16/16 PASS: inspect, fonts, scan, detect, extract, clean, kv, strip, sanitize, slice, merge, from_text, from_table, compose, stamp';
END $$;

-- 4. Group E: All 8 pure-Rust Excel (.xlsx) & CSV functions + baseniao v0.2.0 cross-extension
DO $$
DECLARE
    rows_a jsonb := '[
        {"station":"台北站","temp_c":24.5,"ok":true},
        {"station":"台中站","temp_c":26.0,"ok":true},
        {"station":"高雄站","temp_c":28.5,"ok":false}
    ]'::jsonb;
    rows_b jsonb := '[
        {"station":"台北站","temp_c":25.0,"ok":true},
        {"station":"台中站","temp_c":26.0,"ok":true},
        {"station":"高雄站","temp_c":28.5,"ok":false}
    ]'::jsonb;
    xlsx_a bytea := lingjiaoxiao_xlsx_from_json(rows_a, '{"sheet_name":"Stations","title":"監測報表"}'::jsonb);
    xlsx_b bytea := lingjiaoxiao_xlsx_from_json(rows_b, '{"sheet_name":"Stations","title":"監測報表"}'::jsonb);
    insp jsonb := lingjiaoxiao_xlsx_inspect(xlsx_a);
    rd jsonb := lingjiaoxiao_xlsx_read_sheet(xlsx_a, 'Stations', '{"has_header":false}'::jsonb);
    csv_out text := lingjiaoxiao_xlsx_to_csv(xlsx_a, 'Stations');
    -- Big5 encoded CSV: 站點,溫度 / 台北,24.5 / 台中,26.0
    big5_raw bytea := decode('afb8c2492cb7c5abd70d0aa578a55f2c32342e350d0aa578a4a42c32362e300d0a', 'hex');
    csv_res jsonb := lingjiaoxiao_csv_clean(big5_raw);
    merged_wb bytea := lingjiaoxiao_xlsx_merge(ARRAY[xlsx_a, xlsx_b]);
    merged_insp jsonb := lingjiaoxiao_xlsx_inspect(merged_wb);
    diff_res jsonb := lingjiaoxiao_xlsx_diff(xlsx_a, xlsx_b, 'Stations');
    chart_png bytea := baseniao_svg_to_png(
        baseniao_bar_svg(ARRAY['Taipei','Taichung','Kaohsiung'], ARRAY[24.5, 26.0, 28.5], '{"title":"Station Temp (C)"}'::jsonb),
        2.0
    );
    twqr_png bytea := baseniao_twqr_png('004', '123456789012', 1680, 'LAB-2026-12', '{}'::jsonb);
    composed_wb bytea := lingjiaoxiao_xlsx_compose(
        '{
            "title":"Baseniao x Lingjiaoxiao Report",
            "accent_color":"#0F766E",
            "sheets":[{
                "name":"Executive",
                "title":"2026-12 Monitoring & Billing",
                "subtitle":"Generated in-database with PG 19.0",
                "kpis":[
                    {"label":"Stations","value":"3","delta":"+1"},
                    {"label":"Avg Temp","value":"26.3 C","delta":"+0.4 C"}
                ],
                "headers":["Station","Temp C","Status"],
                "rows":[["Taipei",24.5,"OK"],["Taichung",26.0,"OK"],["Kaohsiung",28.5,"WARN"]],
                "images":[
                    {"image_index":0,"row":11,"col":0,"scale":0.65,"alt_text":"Bar Chart"},
                    {"image_index":1,"row":11,"col":5,"scale":0.65,"alt_text":"TWQR"}
                ]
            }]
        }'::jsonb,
        ARRAY[chart_png, twqr_png]
    );
    comp_insp jsonb := lingjiaoxiao_xlsx_inspect(composed_wb);
BEGIN
    ASSERT (insp->>'sheet_count')::int = 1;
    ASSERT (rd->>'row_count')::int = 5;
    ASSERT position('台北站' in csv_out) > 0;
    ASSERT csv_res->>'detected_encoding' = 'big5';
    ASSERT (csv_res->>'row_count')::int = 2;
    ASSERT csv_res->'rows'->0->>'站點' = '台北';
    ASSERT (merged_insp->>'sheet_count')::int = 2;
    ASSERT (diff_res->>'identical')::bool = false;
    ASSERT (diff_res->'summary'->>'changed')::int = 1;
    ASSERT diff_res->'changes'->0->>'cell' = 'C3';
    ASSERT (comp_insp->>'sheet_count')::int = 1;
    ASSERT octet_length(composed_wb) > octet_length(chart_png);
    RAISE NOTICE 'EXCEL/CSV 8/8 PASS: inspect, read_sheet, to_csv, csv_clean(big5), from_json, compose(+2 baseniao PNGs, % bytes), merge(2 sheets), diff(C3)', octet_length(composed_wb);
END $$;

COMMIT;
