-- lingjiaoxiao (領角鴞) 0.1.0 — PostgreSQL 19.0 Verification Suite
\set ON_ERROR_STOP on

BEGIN;
SET LOCAL statement_timeout = '60s';
SET LOCAL temp_file_limit = '256MB';

CREATE EXTENSION IF NOT EXISTS baseniao;
CREATE EXTENSION IF NOT EXISTS lingjiaoxiao;

DO $$
DECLARE
    v_cnt int;
    v_bad int;
    v_pdf bytea;
    v_pdf2 bytea;
    v_wm bytea;
    v_stripped bytea;
    v_san bytea;
    v_sliced bytea;
    v_merged bytea;
    v_composed bytea;
    v_stamped bytea;
    v_png1 bytea;
    v_png2 bytea;
    v_json jsonb;
    v_txt text;
    v_err text;
    v_passed int := 0;
BEGIN
    -- =========================================================================
    -- 00. Catalog audit: exact 16 functions, all IMMUTABLE + PARALLEL SAFE + STRICT
    -- =========================================================================
    SELECT count(*),
           count(*) FILTER (WHERE provolatile <> 'i' OR proparallel <> 's' OR NOT proisstrict)
      INTO v_cnt, v_bad
      FROM pg_proc
     WHERE proname LIKE 'lingjiaoxiao_%';

    IF v_cnt <> 16 OR v_bad <> 0 THEN
        RAISE EXCEPTION '00 Catalog audit failed: count=%, bad=%', v_cnt, v_bad;
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 01. lingjiaoxiao_pdf_from_text + determinism + inspect + fonts
    -- =========================================================================
    v_pdf := lingjiaoxiao_pdf_from_text(
        'Taiwan Wildlife Telemetry Report',
        E'Case ID: TW-2026-0815\nRegion: Nantou Highland\nTax ID: 24581920\nAmount: $48,200.00\n\nAll acoustic sensors remained online throughout Q4 2026 with 99.8% uptime.',
        '{"subtitle":"Q4 FY2026 Field Verification","footer":"Lingjiaoxiao PDF Engine"}'::jsonb
    );
    v_pdf2 := lingjiaoxiao_pdf_from_text(
        'Taiwan Wildlife Telemetry Report',
        E'Case ID: TW-2026-0815\nRegion: Nantou Highland\nTax ID: 24581920\nAmount: $48,200.00\n\nAll acoustic sensors remained online throughout Q4 2026 with 99.8% uptime.',
        '{"subtitle":"Q4 FY2026 Field Verification","footer":"Lingjiaoxiao PDF Engine"}'::jsonb
    );
    IF v_pdf <> v_pdf2 THEN
        RAISE EXCEPTION '01 PDF generation is not deterministic!';
    END IF;

    v_json := lingjiaoxiao_pdf_inspect(v_pdf);
    IF (v_json->>'page_count')::int <> 1
       OR (v_json->>'text_pages')::int <> 1
       OR (v_json->>'scan_pages')::int <> 0
       OR (v_json->>'encrypted')::boolean <> false
       OR (v_json->'metadata'->>'title') <> 'Taiwan Wildlife Telemetry Report'
       OR (v_json->>'watermark_suspected')::boolean <> false THEN
        RAISE EXCEPTION '01 lingjiaoxiao_pdf_inspect unexpected: %', v_json;
    END IF;

    v_json := lingjiaoxiao_pdf_fonts(v_pdf);
    IF jsonb_array_length(v_json) < 2 THEN
        RAISE EXCEPTION '01 lingjiaoxiao_pdf_fonts expected >=2 fonts, got %', v_json;
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 02. lingjiaoxiao_pdf_extract_text, extract_pages, clean_text, extract_kv
    -- =========================================================================
    v_txt := lingjiaoxiao_pdf_extract_text(v_pdf);
    IF position('TW-2026-0815' IN v_txt) = 0 OR position('99.8% uptime' IN v_txt) = 0 THEN
        RAISE EXCEPTION '02 lingjiaoxiao_pdf_extract_text missing content: %', v_txt;
    END IF;

    v_json := lingjiaoxiao_pdf_extract_pages(v_pdf);
    IF jsonb_array_length(v_json) <> 1 OR (v_json->0->>'char_count')::int < 50 THEN
        RAISE EXCEPTION '02 lingjiaoxiao_pdf_extract_pages unexpected: %', v_json;
    END IF;

    v_txt := lingjiaoxiao_pdf_clean_text(
        E'Hello\u200B  \u3000world!\r\nAuto-\nmatic clean-\ning.\nDRAFT\nFinal line.',
        '{"watermark_patterns":["DRAFT"]}'::jsonb
    );
    IF v_txt <> E'Hello world!\nAutomatic cleaning.\nFinal line.' THEN
        RAISE EXCEPTION '02 lingjiaoxiao_pdf_clean_text unexpected: [%]', v_txt;
    END IF;

    v_json := lingjiaoxiao_pdf_extract_kv(v_pdf, ARRAY['Case ID', 'Region', 'Tax ID', 'Amount', 'Nonexistent']);
    IF v_json->>'Case ID' <> 'TW-2026-0815'
       OR v_json->>'Region' <> 'Nantou Highland'
       OR v_json->>'Tax ID' <> '24581920'
       OR v_json->>'Amount' <> '$48,200.00'
       OR (v_json->'Nonexistent') <> 'null'::jsonb THEN
        RAISE EXCEPTION '02 lingjiaoxiao_pdf_extract_kv unexpected: %', v_json;
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 03. Watermark stamping, detection, and object-tree stripping
    -- =========================================================================
    v_wm := lingjiaoxiao_pdf_stamp(
        v_pdf,
        'CONFIDENTIAL DRAFT',
        '{"position":"diagonal","opacity":0.22,"color":"#B91C1C"}'::jsonb
    );
    v_json := lingjiaoxiao_pdf_detect_watermarks(v_wm);
    IF (v_json->>'suspected')::boolean <> true OR (v_json->>'signal_count')::int < 2 THEN
        RAISE EXCEPTION '03 lingjiaoxiao_pdf_detect_watermarks failed: %', v_json;
    END IF;

    v_stripped := lingjiaoxiao_pdf_strip_watermarks(
        v_wm,
        '{"watermark_patterns":["CONFIDENTIAL DRAFT"]}'::jsonb
    );
    v_json := lingjiaoxiao_pdf_detect_watermarks(v_stripped);
    IF (v_json->>'suspected')::boolean <> false THEN
        RAISE EXCEPTION '03 watermark still detected after strip: %', v_json;
    END IF;

    v_txt := lingjiaoxiao_pdf_extract_text(v_stripped, '{"strip_watermarks":false}'::jsonb);
    IF position('CONFIDENTIAL DRAFT' IN v_txt) > 0 OR position('TW-2026-0815' IN v_txt) = 0 THEN
        RAISE EXCEPTION '03 stripped PDF text check failed: %', v_txt;
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 04. lingjiaoxiao_pdf_from_table, slice, merge, sanitize
    -- =========================================================================
    v_pdf := lingjiaoxiao_pdf_from_table(
        'Station Telemetry Summary',
        ARRAY['Station', 'Zone', 'Uptime', 'Events'],
        (
            SELECT jsonb_agg(jsonb_build_array(
                format('ST-%02s', g),
                CASE g % 3 WHEN 0 THEN 'North' WHEN 1 THEN 'Central' ELSE 'South' END,
                format('%s%%', 95 + (g % 5)),
                (g * 137)::text
            ))
            FROM generate_series(1, 36) AS g
        ),
        '{"subtitle":"36 monitoring stations","caption":"Source: PostgreSQL 19.0 telemetry"}'::jsonb
    );
    v_json := lingjiaoxiao_pdf_inspect(v_pdf);
    IF (v_json->>'page_count')::int < 2 THEN
        RAISE EXCEPTION '04 expected multi-page table PDF, got %', v_json;
    END IF;

    v_sliced := lingjiaoxiao_pdf_slice(v_pdf, ARRAY[2, 1]);
    IF (lingjiaoxiao_pdf_inspect(v_sliced)->>'page_count')::int <> 2 THEN
        RAISE EXCEPTION '04 lingjiaoxiao_pdf_slice expected 2 pages';
    END IF;

    v_merged := lingjiaoxiao_pdf_merge(ARRAY[v_pdf, v_sliced]);
    IF (lingjiaoxiao_pdf_inspect(v_merged)->>'page_count')::int <> (v_json->>'page_count')::int + 2 THEN
        RAISE EXCEPTION '04 lingjiaoxiao_pdf_merge page count mismatch';
    END IF;

    v_san := lingjiaoxiao_pdf_sanitize(v_pdf);
    IF (lingjiaoxiao_pdf_inspect(v_san)->'metadata'->>'title') IS NOT NULL
       OR (lingjiaoxiao_pdf_inspect(v_san)->'metadata'->>'producer') IS NOT NULL THEN
        RAISE EXCEPTION '04 lingjiaoxiao_pdf_sanitize did not strip metadata';
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 05. Live baseniao x lingjiaoxiao End-to-End Composition + Scan Check + Stamp
    -- =========================================================================
    v_png1 := baseniao_svg_to_png(
        baseniao_multi_line_svg(
            ARRAY['Jan','Feb','Mar','Apr','May','Jun'],
            '[{"name":"Taipei","values":[82,88,91,95,104,112]},{"name":"Taichung","values":[64,70,74,79,85,93]},{"name":"Kaohsiung","values":[58,61,67,72,78,84]}]'::jsonb,
            '{"title":"Regional Sensor Throughput (Okabe-Ito)","theme":"okabe_ito","smooth":true}'::jsonb
        ),
        2.0
    );
    v_png2 := baseniao_svg_to_png(
        baseniao_heatmap_svg(
            ARRAY['Mon','Tue','Wed','Thu','Fri'],
            ARRAY['00h','06h','12h','18h'],
            '[[12,18,24,15],[14,22,31,19],[16,25,35,22],[13,20,29,18],[15,24,33,21]]'::jsonb,
            '{"title":"Hourly Detection Density (Viridis)","theme":"viridis"}'::jsonb
        ),
        2.0
    );

    v_composed := lingjiaoxiao_pdf_compose(
        '{
            "title": "PostgreSQL Native Analytics & PDF Pipeline",
            "subtitle": "End-to-End baseniao 0.1.0 (Charts) x lingjiaoxiao 0.1.0 (PDF Composition)",
            "footer": "Generated directly inside PostgreSQL 19.0",
            "sections": [
                {"type":"callout","title":"Executive Summary","text":"Both charts below were rendered from SQL using baseniao with colorblind-safe Okabe-Ito and Viridis palettes, then embedded natively as FlateDecode RGB XObjects by lingjiaoxiao."},
                {"type":"heading","text":"1. Key Performance Indicators","level":1},
                {"type":"table","headers":["Metric","Q3 2026","Q4 2026","YoY Delta"],"rows":[["Active Stations","128","156","+21.9%"],["Median Latency","6.8 ms","4.2 ms","-38.2%"],["PDF Throughput","1,420/min","3,850/min","+171.1%"]]},
                {"type":"heading","text":"2. Regional Trend (Okabe-Ito Palette)","level":1},
                {"type":"image","image_index":0,"width_pct":92,"caption":"Figure 1: Multi-line trend rendered via baseniao_multi_line_svg (okabe_ito, 2x PNG)"},
                {"type":"page_break"},
                {"type":"heading","text":"3. Detection Heatmap (Viridis Palette)","level":1},
                {"type":"paragraph","text":"Perceptually uniform Viridis colormaps preserve monotonicity for both full-color and color-vision-deficient readers."},
                {"type":"image","image_index":1,"width_pct":90,"caption":"Figure 2: Matrix heatmap rendered via baseniao_heatmap_svg (viridis, 2x PNG)"}
            ]
        }'::jsonb,
        ARRAY[v_png1, v_png2]
    );

    v_stamped := lingjiaoxiao_pdf_stamp(
        v_composed,
        'OFFICIAL ARCHIVE COPY',
        '{"position":"footer","include_sha256":true,"color":"#0F766E"}'::jsonb
    );

    v_json := lingjiaoxiao_pdf_scan_pages(v_stamped);
    IF (v_json->>'page_count')::int <> 2
       OR (v_json->>'scan_only_count')::int <> 0
       OR (v_json->'pages'->0->>'image_count')::int < 1 THEN
        RAISE EXCEPTION '05 composed PDF scan_pages unexpected: %', v_json;
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 06. STRICT NULL propagation
    -- =========================================================================
    IF lingjiaoxiao_pdf_inspect(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_fonts(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_scan_pages(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_detect_watermarks(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_extract_text(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_extract_pages(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_clean_text(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_extract_kv(NULL, ARRAY['a']) IS NOT NULL
       OR lingjiaoxiao_pdf_strip_watermarks(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_sanitize(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_slice(NULL, ARRAY[1]) IS NOT NULL
       OR lingjiaoxiao_pdf_merge(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_from_text(NULL, 'body') IS NOT NULL
       OR lingjiaoxiao_pdf_from_table(NULL, ARRAY['a'], '[]'::jsonb) IS NOT NULL
       OR lingjiaoxiao_pdf_compose(NULL) IS NOT NULL
       OR lingjiaoxiao_pdf_stamp(NULL, 'DRAFT') IS NOT NULL THEN
        RAISE EXCEPTION '06 STRICT NULL propagation failed';
    END IF;
    v_passed := v_passed + 1;

    -- =========================================================================
    -- 07. SQLSTATE 22023 validation error cases
    -- =========================================================================
    BEGIN
        PERFORM lingjiaoxiao_pdf_inspect('not a pdf'::bytea);
        RAISE EXCEPTION '07 expected 22023 on invalid PDF';
    EXCEPTION WHEN SQLSTATE '22023' THEN
        NULL;
    END;

    BEGIN
        PERFORM lingjiaoxiao_pdf_slice(v_pdf, ARRAY[999]);
        RAISE EXCEPTION '07 expected 22023 on out-of-range slice';
    EXCEPTION WHEN SQLSTATE '22023' THEN
        NULL;
    END;

    BEGIN
        PERFORM lingjiaoxiao_pdf_merge(ARRAY[]::bytea[]);
        RAISE EXCEPTION '07 expected 22023 on empty merge';
    EXCEPTION WHEN SQLSTATE '22023' THEN
        NULL;
    END;

    BEGIN
        PERFORM lingjiaoxiao_pdf_stamp(v_pdf, '   ');
        RAISE EXCEPTION '07 expected 22023 on blank stamp';
    EXCEPTION WHEN SQLSTATE '22023' THEN
        NULL;
    END;

    BEGIN
        PERFORM lingjiaoxiao_pdf_compose('{"title":"X","sections":[{"type":"image","image_index":5}]}'::jsonb, ARRAY[]::bytea[]);
        RAISE EXCEPTION '07 expected 22023 on out-of-bounds image_index';
    EXCEPTION WHEN SQLSTATE '22023' THEN
        NULL;
    END;
    v_passed := v_passed + 1;

    RAISE NOTICE 'ALL % CORE VERIFICATION GROUPS PASSED', v_passed;
END $$;

-- =========================================================================
-- 08. GENERATED ALWAYS AS (...) STORED test
-- =========================================================================
CREATE TEMP TABLE pdf_archive (
    id int PRIMARY KEY,
    raw_pdf bytea NOT NULL,
    clean_text text GENERATED ALWAYS AS (lingjiaoxiao_pdf_extract_text(raw_pdf)) STORED,
    page_cnt int GENERATED ALWAYS AS ((lingjiaoxiao_pdf_inspect(raw_pdf)->>'page_count')::int) STORED
);

INSERT INTO pdf_archive (id, raw_pdf)
VALUES (1, lingjiaoxiao_pdf_from_text('Archive Entry', 'Stored generated columns work seamlessly with IMMUTABLE lingjiaoxiao functions.'));

DO $$
DECLARE
    v_txt text;
    v_pc int;
BEGIN
    SELECT clean_text, page_cnt INTO v_txt, v_pc FROM pdf_archive WHERE id = 1;
    IF v_pc <> 1 OR position('Stored generated columns work seamlessly' IN v_txt) = 0 THEN
        RAISE EXCEPTION '08 GENERATED ALWAYS AS STORED failed: pc=%, txt=%', v_pc, v_txt;
    END IF;
    RAISE NOTICE '08 GENERATED ALWAYS AS STORED PASSED (pages=%, chars=%)', v_pc, length(v_txt);
END $$;

-- =========================================================================
-- 09. Parallel Query verification (1,000 PDFs across 4 workers)
-- =========================================================================
DROP TABLE IF EXISTS pdf_batch;
CREATE UNLOGGED TABLE pdf_batch AS
WITH base AS (
    SELECT lingjiaoxiao_pdf_from_text(
        'Batch Document',
        'Invoice ID: INV-9901\nStatus: Verified\nPayload: Parallel worker benchmark.'
    ) AS sample_pdf
)
SELECT g AS id, base.sample_pdf AS doc
  FROM generate_series(1, 1000) AS g, base;

SET LOCAL max_parallel_workers_per_gather = 4;
SET LOCAL parallel_setup_cost = 0;
SET LOCAL parallel_tuple_cost = 0;
SET LOCAL min_parallel_table_scan_size = '0';

EXPLAIN (ANALYZE, COSTS OFF)
SELECT count(*) AS total_docs,
       sum((lingjiaoxiao_pdf_inspect(doc)->>'page_count')::int) AS total_pages,
       sum(length(lingjiaoxiao_pdf_extract_text(doc))) AS total_chars
  FROM pdf_batch;

DROP TABLE pdf_batch;
COMMIT;
