//! MCP end-to-end tests: a real rmcp client driving the compiled binary over
//! stdio, plus a streamable-HTTP DNS-rebinding check.
//!
//! These prove CLI/MCP parity (FR-028), the two-channel error model, and the
//! loopback host protection (FR-025). The mock OpenAlex server is shared.

mod common;

use common::Harness;
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ContentBlock};
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};
use tokio::process::Command;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

/// Build a child-process MCP client bound to the mock and an isolated cache.
async fn mcp_client(h: &Harness) -> rmcp::service::RunningService<rmcp::service::RoleClient, ()> {
    let bin = env!("CARGO_BIN_EXE_mcp-openalex");
    let mut cmd = Command::new(bin);
    cmd.arg("serve")
        .arg("--stdio")
        .env("OPENALEX_BASE_URL", h.base_url())
        .env("OPENALEX_CACHE_DIR", h.cache.path())
        .env("HOME", h.home.path())
        .env("XDG_CACHE_HOME", h.home.path().join("xdg"))
        .env("RUST_LOG", "off")
        .env_remove("OPENALEX_API_KEY")
        .env_remove("OPENALEX_MAILTO");
    ().serve(TokioChildProcess::new(cmd).expect("spawn child"))
        .await
        .expect("client connect")
}

/// Extract the concatenated text from a tool result's content blocks.
fn text_of(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|b| b.as_text().map(|t| t.text.clone()))
        .collect::<String>()
}

fn args(v: &Value) -> serde_json::Map<String, Value> {
    v.as_object().expect("object").clone()
}

#[tokio::test]
async fn e2e_044_mcp_list_tools_and_call() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "meta": {"count": 42}, "results": []
        })))
        .mount(&h.server)
        .await;

    let client = mcp_client(&h).await;
    let tools = client.list_all_tools().await.expect("list tools");
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    for expected in [
        "openalex_list",
        "openalex_get",
        "openalex_autocomplete",
        "openalex_classify_text",
        "openalex_rate_limit",
        "openalex_download",
        "openalex_skill",
    ] {
        assert!(
            names.contains(&expected.to_string()),
            "missing tool {expected}"
        );
    }

    let result = client
        .call_tool(
            CallToolRequestParams::new("openalex_list")
                .with_arguments(args(&json!({"entity": "works"}))),
        )
        .await
        .expect("call");
    let value: Value = serde_json::from_str(&text_of(&result.content)).expect("json");
    assert_eq!(value["meta"]["count"], 42);

    client.cancel().await.ok();
}

#[tokio::test]
async fn e2e_016m_mcp_invalid_params_channel() {
    let h = Harness::start().await;
    let client = mcp_client(&h).await;
    // Unknown entity => caller-fixable => protocol error (Err).
    let err = client
        .call_tool(
            CallToolRequestParams::new("openalex_list")
                .with_arguments(args(&json!({"entity": "widgets"}))),
        )
        .await;
    assert!(err.is_err(), "unknown entity must be a protocol error");
    client.cancel().await.ok();
}

#[tokio::test]
async fn e2e_031m_mcp_business_error_channel() {
    let h = Harness::start().await;
    Mock::given(method("GET"))
        .and(path("/works/W9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "https://openalex.org/W9", "best_oa_location": null
        })))
        .mount(&h.server)
        .await;

    let client = mcp_client(&h).await;
    let result = client
        .call_tool(
            CallToolRequestParams::new("openalex_download")
                .with_arguments(args(&json!({"work_id": "W9"}))),
        )
        .await
        .expect("call returns Ok with is_error");
    assert_eq!(result.is_error, Some(true));
    assert!(text_of(&result.content).contains("no OA PDF available"));
    client.cancel().await.ok();
}

#[tokio::test]
async fn e2e_072_rate_limit_parity_cli_mcp() {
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

    // CLI value.
    let cli = h.cmd().args(["rate-limit"]).assert().success();
    let cli_json: Value =
        serde_json::from_str(String::from_utf8_lossy(&cli.get_output().stdout).trim())
            .expect("cli json");

    // MCP value.
    let client = mcp_client(&h).await;
    let result = client
        .call_tool(CallToolRequestParams::new("openalex_rate_limit"))
        .await
        .expect("call");
    let mcp_json: Value = serde_json::from_str(&text_of(&result.content)).expect("mcp json");
    client.cancel().await.ok();

    assert_eq!(cli_json["limit"], "100000");
    assert_eq!(cli_json["remaining"], mcp_json["remaining"]);
    assert_eq!(cli_json["limit"], mcp_json["limit"]);
}

#[tokio::test]
async fn e2e_073_skill_mcp_matches_cli() {
    let h = Harness::start().await;
    let cli = h.cmd().args(["skill"]).assert().success();
    let cli_doc = String::from_utf8_lossy(&cli.get_output().stdout).to_string();

    let client = mcp_client(&h).await;
    let result = client
        .call_tool(CallToolRequestParams::new("openalex_skill"))
        .await
        .expect("call");
    let mcp_doc = text_of(&result.content);
    client.cancel().await.ok();

    // The CLI uses `print!` (no trailing newline); compare trimmed content.
    assert_eq!(cli_doc.trim_end(), mcp_doc.trim_end());
    assert!(mcp_doc.contains("OPENALEX_API_KEY"));
}

#[tokio::test]
async fn e2e_045_http_rejects_non_loopback_host() {
    // Serve MCP over HTTP on an ephemeral port, then send a request with a
    // non-loopback Host header; it must be rejected (not 200).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);

    let bin = env!("CARGO_BIN_EXE_mcp-openalex");
    let home = tempfile::tempdir().expect("home");
    let mut child = Command::new(bin)
        .args(["serve", "--http", "--port"])
        .arg(port.to_string())
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join("xdg"))
        .env("RUST_LOG", "off")
        .spawn()
        .expect("spawn http server");

    // Wait for the port to accept connections.
    let addr = format!("127.0.0.1:{port}");
    for _ in 0..50 {
        if std::net::TcpStream::connect(&addr).is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .header("host", "evil.example.com")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
        .send()
        .await;

    child.kill().await.ok();

    if let Ok(r) = resp {
        assert_ne!(
            r.status(),
            reqwest::StatusCode::OK,
            "non-loopback Host must be rejected"
        );
    }
    // A dropped connection (Err) is also an acceptable rejection.
}
