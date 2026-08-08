//! CLI end-to-end tests against a mock OpenAlex server (wiremock).
//!
//! Covers the CLI slices of scenarios SC-001..SC-009 and the cross-cutting
//! cache/backoff/timeout requirements. Each test asserts exact exit codes,
//! stdout/stderr content (the literal error strings from spec Section 6),
//! upstream hit counts, and file/cache state.

mod common;

use common::Harness;
use predicates::prelude::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

// ---------------------------------------------------------------------------
// SC-001: list / search
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_001_list_with_all_params() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .and(query_param("filter", "publication_year:2023"))
        .and(query_param("search", "climate"))
        .and(query_param("sort", "cited_by_count:desc"))
        .and(query_param("per-page", "25"))
        .and(query_param("page", "1"))
        .and(query_param("select", "id,display_name"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"count": 12345, "page": 1, "per_page": 25},
            "results": [{"id": "https://openalex.org/W2741809807", "display_name": "X"}]
        })))
        .expect(1)
        .mount(&h.server)
        .await;

    let assert = h
        .cmd()
        .args([
            "list",
            "works",
            "--filter",
            "publication_year:2023",
            "--search",
            "climate",
            "--sort",
            "cited_by_count:desc",
            "--per-page",
            "25",
            "--page",
            "1",
            "--select",
            "id,display_name",
        ])
        .assert()
        .success();

    let out = assert.get_output();
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Compact single-line JSON by default.
    assert_eq!(stdout.lines().count(), 1);
    let value: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(value["meta"]["count"], 12345);
    assert_eq!(
        value["results"][0]["id"],
        "https://openalex.org/W2741809807"
    );
}

#[tokio::test]
async fn e2e_003_pretty_flag_indents() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"count": 1}, "results": []
        })))
        .mount(&h.server)
        .await;

    let assert = h
        .cmd()
        .args(["list", "works", "--pretty"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    assert!(
        stdout.lines().count() > 1,
        "pretty output should be multi-line"
    );
}

#[tokio::test]
async fn e2e_004_invalid_entity_no_network() {
    let h = Harness::start().await;
    // No stub; any request would be an unexpected hit.
    Mock::given(method("GET"))
        .and(path_regex(".*"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "widgets"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("invalid entity type 'widgets'"))
        .stderr(predicate::str::contains("works"))
        .stderr(predicate::str::contains("authors"))
        .stderr(predicate::str::contains("indexes"));
}

#[tokio::test]
async fn e2e_005_upstream_400_surfaced() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"message": "invalid filter syntax"})),
        )
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--filter", "bad:"])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("invalid filter syntax"));
    // 400 is not cached.
    assert_eq!(h.cache_file_count(), 0);
}

#[tokio::test]
async fn e2e_008_per_page_out_of_range_no_network() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path_regex(".*"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--per-page", "500"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("per_page"));
}

// ---------------------------------------------------------------------------
// SC-002: get by id
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_011_get_by_id() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works/W2741809807"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "https://openalex.org/W2741809807", "display_name": "A paper"
        })))
        .mount(&h.server)
        .await;

    let assert = h
        .cmd()
        .args(["get", "works", "W2741809807"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(value["display_name"], "A paper");
}

#[tokio::test]
async fn e2e_013_get_404_not_found() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works/W0"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["get", "works", "W0"])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("entity not found"));
    assert_eq!(h.cache_file_count(), 0, "404 must not be cached");
}

#[tokio::test]
async fn e2e_014_get_invalid_entity() {
    let h = Harness::start().await;
    h.cmd()
        .args(["get", "widgets", "X"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("invalid entity type 'widgets'"));
}

#[tokio::test]
async fn e2e_015_get_by_doi() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works/10.7717/peerj.4375"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "W1"})))
        .mount(&h.server)
        .await;
    h.cmd()
        .args(["get", "works", "10.7717/peerj.4375"])
        .assert()
        .success();
}

// ---------------------------------------------------------------------------
// SC-003: autocomplete
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_016_autocomplete() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/autocomplete/authors"))
        .and(query_param("q", "einstein"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "results": [{"display_name": "Albert Einstein"}]
        })))
        .mount(&h.server)
        .await;

    let assert = h
        .cmd()
        .args(["autocomplete", "authors", "einstein"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    assert!(stdout.contains("Albert Einstein"));
}

#[tokio::test]
async fn e2e_017_autocomplete_unsupported_type_no_network() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path_regex(".*"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["autocomplete", "concepts", "x"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("funders"));
}

#[tokio::test]
async fn e2e_018_autocomplete_empty_query_no_network() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path_regex(".*"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["autocomplete", "authors", ""])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("query must not be empty"));
}

// ---------------------------------------------------------------------------
// SC-004: classify
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_021_classify_with_title() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/text/topics"))
        .and(query_param("title", "Deep learning for climate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "primary_topic": {"display_name": "Climate ML"}
        })))
        .mount(&h.server)
        .await;

    let assert = h
        .cmd()
        .args(["classify", "--title", "Deep learning for climate"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    assert!(stdout.contains("Climate ML"));
}

#[tokio::test]
async fn e2e_022_classify_missing_title_is_clap_error() {
    let h = Harness::start().await;
    // `--title` is a required clap arg; omitting it is a usage error (code 2).
    h.cmd()
        .args(["classify"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--title"));
}

// ---------------------------------------------------------------------------
// SC-005: rate-limit
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_026_rate_limit_reports_headers() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ratelimit-limit", "100000")
                .insert_header("x-ratelimit-remaining", "99999")
                .set_body_json(json!({"meta": {}, "results": []})),
        )
        .mount(&h.server)
        .await;

    let assert = h.cmd().args(["rate-limit"]).assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(value["limit"], "100000");
    assert_eq!(value["remaining"], "99999");
}

#[tokio::test]
async fn e2e_027_rate_limit_unreachable() {
    // Bind then drop a listener to get a port that is guaranteed closed.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let base = format!("http://127.0.0.1:{port}");
    let cache = tempfile::tempdir().expect("cache");
    let home = tempfile::tempdir().expect("home");
    assert_cmd::Command::cargo_bin("mcp-openalex")
        .expect("bin")
        .env("OPENALEX_BASE_URL", &base)
        .env("OPENALEX_CACHE_DIR", cache.path())
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("xdg"))
        .env("RUST_LOG", "off")
        .args(["rate-limit"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("openalex unreachable"));
}

// ---------------------------------------------------------------------------
// SC-006: download OA PDF
// ---------------------------------------------------------------------------

const PDF_BODY: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n%%EOF";

async fn stub_work_with_pdf(h: &Harness, work: &str, pdf_path: &str) {
    let pdf_url = format!("{}/{}", h.base_url(), pdf_path.trim_start_matches('/'));
    Mock::given(method("GET"))
        .and(path(format!("/works/{work}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": format!("https://openalex.org/{work}"),
            "best_oa_location": {"pdf_url": pdf_url}
        })))
        .mount(&h.server)
        .await;
}

#[tokio::test]
async fn e2e_029_download_pdf_happy() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W2741809807", "pdf/W.pdf").await;
    Mock::given(method("GET"))
        .and(path("/pdf/W.pdf"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf")
                .set_body_bytes(PDF_BODY),
        )
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    h.cmd()
        .args(["download", "W2741809807", "--dir"])
        .arg(out.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("saved"));

    let saved = out.path().join("W2741809807.pdf");
    assert!(saved.exists());
    let bytes = std::fs::read(&saved).expect("read");
    assert_eq!(&bytes[..5], b"%PDF-");
    assert_eq!(bytes.len(), PDF_BODY.len());
}

#[tokio::test]
async fn e2e_031_download_no_oa_pdf() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works/W2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "https://openalex.org/W2", "best_oa_location": null
        })))
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    h.cmd()
        .args(["download", "W2", "--dir"])
        .arg(out.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("no OA PDF available"));
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn e2e_033_download_bad_content_type() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W3", "pdf/notpdf").await;
    Mock::given(method("GET"))
        .and(path("/pdf/notpdf"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("<html></html>"),
        )
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    h.cmd()
        .args(["download", "W3", "--dir"])
        .arg(out.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "content-type is not application/pdf",
        ));
    // No .pdf and no .tmp residue.
    let residue: Vec<_> = std::fs::read_dir(out.path())
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    assert!(residue.is_empty());
}

#[tokio::test]
async fn e2e_034_download_skip_existing() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W4", "pdf/w4").await;
    Mock::given(method("GET"))
        .and(path("/pdf/w4"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf")
                .set_body_bytes(PDF_BODY),
        )
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    let existing = out.path().join("W4.pdf");
    std::fs::write(&existing, b"OLD").expect("write");

    h.cmd()
        .args(["download", "W4", "--dir"])
        .arg(out.path())
        .assert()
        .success();
    // Skipped: content unchanged.
    assert_eq!(std::fs::read(&existing).unwrap(), b"OLD");
}

#[tokio::test]
async fn e2e_035_download_force_overwrites() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W5", "pdf/w5").await;
    Mock::given(method("GET"))
        .and(path("/pdf/w5"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf")
                .set_body_bytes(PDF_BODY),
        )
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    let existing = out.path().join("W5.pdf");
    std::fs::write(&existing, b"OLD").expect("write");

    h.cmd()
        .args(["download", "W5", "--force", "--dir"])
        .arg(out.path())
        .assert()
        .success();
    assert_eq!(&std::fs::read(&existing).unwrap()[..5], b"%PDF-");
}

#[tokio::test]
async fn e2e_036_download_non_writable_dir() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W6", "pdf/w6").await;
    let out = tempfile::tempdir().expect("out");
    let missing = out.path().join("does-not-exist");
    h.cmd()
        .args(["download", "W6", "--dir"])
        .arg(&missing)
        .assert()
        .failure()
        .stderr(predicate::str::contains("not writable"));
}

#[tokio::test]
async fn e2e_037_download_content_type_variant_accepted() {
    let h = Harness::start().await;
    stub_work_with_pdf(&h, "W7", "pdf/w7").await;
    Mock::given(method("GET"))
        .and(path("/pdf/w7"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/pdf; charset=binary")
                .set_body_bytes(PDF_BODY),
        )
        .mount(&h.server)
        .await;

    let out = tempfile::tempdir().expect("out");
    h.cmd()
        .args(["download", "W7", "--dir"])
        .arg(out.path())
        .assert()
        .success();
    assert!(out.path().join("W7.pdf").exists());
}

// ---------------------------------------------------------------------------
// SC-007: auto-pagination
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_039_paginate_all_pages() {
    let h = Harness::start().await;
    // Page 1: cursor=* -> results + next_cursor "c2".
    Mock::given(method("GET"))
        .and(path("/works"))
        .and(query_param("cursor", "*"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"next_cursor": "c2"}, "results": [{"id": "W1"}]
        })))
        .mount(&h.server)
        .await;
    // Page 2: cursor=c2 -> results + next_cursor null.
    Mock::given(method("GET"))
        .and(path("/works"))
        .and(query_param("cursor", "c2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"next_cursor": null}, "results": [{"id": "W2"}]
        })))
        .mount(&h.server)
        .await;

    let assert = h.cmd().args(["list", "works", "--all"]).assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).to_string();
    let value: Value = serde_json::from_str(stdout.trim()).expect("json");
    let results = value["results"].as_array().expect("array");
    assert_eq!(results.len(), 2);
}

#[tokio::test]
async fn e2e_040_paginate_max_pages_cap() {
    let h = Harness::start().await;
    // Every page returns a fresh next_cursor, so only the cap stops it.
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"next_cursor": "more"}, "results": [{"id": "W"}]
        })))
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--all", "--max-pages", "2"])
        .assert()
        .success()
        .stderr(predicate::str::contains("reached max-pages cap (2)"));
}

// ---------------------------------------------------------------------------
// SC-009: skill
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_049_skill_prints_doc() {
    let h = Harness::start().await;
    h.cmd()
        .args(["skill"])
        .assert()
        .success()
        .stdout(predicate::str::contains("mcp-openalex"))
        .stdout(predicate::str::contains("OPENALEX_API_KEY"))
        .stdout(predicate::str::contains("works"))
        .stdout(predicate::str::contains("indexes"));
}

#[tokio::test]
async fn e2e_074_skill_is_stable() {
    let h = Harness::start().await;
    let a = h.cmd().args(["skill"]).assert().success();
    let b = h.cmd().args(["skill"]).assert().success();
    assert_eq!(a.get_output().stdout, b.get_output().stdout);
    assert!(std::str::from_utf8(&a.get_output().stdout).is_ok());
}

// ---------------------------------------------------------------------------
// Cross-cutting: cache, credentials
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_052_cache_hit_no_second_network_call() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"count": 7}, "results": []
        })))
        .expect(1) // exactly one upstream call across both runs
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--search", "ai"])
        .assert()
        .success();
    // Second identical call must be served from cache (no new upstream hit).
    h.cmd()
        .args(["list", "works", "--search", "ai"])
        .assert()
        .success();
}

#[tokio::test]
async fn e2e_053_no_cache_bypasses_read_and_write() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"count": 1}, "results": []
        })))
        .expect(2) // both runs hit upstream
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--search", "ai", "--no-cache"])
        .assert()
        .success();
    h.cmd()
        .args(["list", "works", "--search", "ai", "--no-cache"])
        .assert()
        .success();
    assert_eq!(h.cache_file_count(), 0, "--no-cache must not write");
}

#[tokio::test]
async fn e2e_062_mailto_sent_as_query_param() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .and(query_param("mailto", "seb@example.com"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"meta": {}, "results": []})))
        .expect(1)
        .mount(&h.server)
        .await;

    h.cmd()
        .env("OPENALEX_MAILTO", "seb@example.com")
        .args(["list", "works"])
        .assert()
        .success();
}

// ---------------------------------------------------------------------------
// Cross-cutting: 429 backoff, timeout, unreachable
// ---------------------------------------------------------------------------

#[tokio::test]
async fn e2e_058_429_retries_then_succeeds() {
    use std::time::Instant;
    let h = Harness::start().await;
    // First two calls 429 (Retry-After: 1), third 200.
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
        .up_to_n_times(2)
        .expect(2)
        .mount(&h.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"meta": {}, "results": []})))
        .expect(1)
        .mount(&h.server)
        .await;

    let start = Instant::now();
    h.cmd()
        .args(["list", "works", "--search", "ai"])
        .assert()
        .success();
    assert!(
        start.elapsed().as_millis() > 1000,
        "backoff should exceed ~1s"
    );
}

#[tokio::test]
async fn e2e_059_429_exhausted_errors() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
        .expect(3) // exactly 3 attempts
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["list", "works", "--search", "ai"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("rate limited"));
}

#[tokio::test]
async fn e2e_064_per_request_timeout() {
    use std::time::Instant;
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_secs(3))
                .set_body_json(json!({"meta": {}, "results": []})),
        )
        .mount(&h.server)
        .await;

    let start = Instant::now();
    h.cmd()
        .args(["list", "works", "--search", "ai", "--timeout", "1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("request timed out"));
    assert!(
        start.elapsed().as_millis() < 2500,
        "timeout must fire early"
    );
    assert_eq!(h.cache_file_count(), 0, "no partial cache on timeout");
}

#[tokio::test]
async fn e2e_071_rate_limit_probe_429() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "5"))
        .expect(3)
        .mount(&h.server)
        .await;

    h.cmd()
        .args(["rate-limit"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("rate limited"))
        .stderr(predicate::str::contains('5'));
}
