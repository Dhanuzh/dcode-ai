//! End-to-end: the `browser` tool driving a real, running dsurf.
//!
//! Needs dsurf and a one-time token, so it is ignored by default. dsurf
//! runs it for you:
//!
//! ```text
//! dsurf --user-data-dir=/tmp/p --exec-agent=<this test binary> \
//!       --exec-args='--ignored|--exact|dsurf_drives_a_real_browser|--nocapture'
//! ```

use dcode_ai_core::browser;
use serde_json::json;

#[tokio::test]
#[ignore = "needs a running dsurf (see the module docs)"]
async fn dsurf_drives_a_real_browser() {
    assert!(
        std::env::var("DSURF_TOKEN").is_ok(),
        "run me through dsurf --exec-agent"
    );
    let ws = tempfile::tempdir().unwrap();
    let run = |input: serde_json::Value| {
        let root = ws.path().to_path_buf();
        async move { browser::run_action(&input, &root).await }
    };

    let status = browser::status().await;
    assert!(status.contains("dsurf"), "dsurf is found: {status}");

    let page = run(json!({"action": "navigate", "url": "https://example.com/"}))
        .await
        .expect("navigate");
    assert!(page.contains("Example Domain"), "{page}");
    assert!(browser::status().await.contains("connected to dsurf"));

    let found = run(json!({"action": "find", "query": "Example"}))
        .await
        .expect("find");
    assert!(found.contains("Example"), "{found}");

    let v = run(json!({"action": "eval", "expression": "document.title + '|' + (1 + 1)"}))
        .await
        .expect("eval");
    assert!(v.contains("Example Domain|2"), "{v}");

    let _ = run(json!({"action": "eval", "expression": "console.log('from-dcode'); 0"})).await;
    let console = run(json!({"action": "console"})).await.expect("console");
    assert!(
        console.contains("from-dcode"),
        "console events arrive: {console}"
    );

    let shot = run(json!({"action": "screenshot"}))
        .await
        .expect("screenshot");
    let png = std::fs::read_dir(ws.path().join(".dcode-ai/screenshots"))
        .expect("screenshots dir")
        .flatten()
        .next()
        .expect("a screenshot file");
    assert!(
        std::fs::metadata(png.path()).unwrap().len() > 1000,
        "{shot}"
    );

    let tabs = run(json!({"action": "tabs"})).await.expect("tabs");
    assert!(tabs.contains("example.com"), "{tabs}");

    let opened = run(json!({"action": "new_tab", "url": "https://example.org/"}))
        .await
        .expect("new_tab");
    assert!(opened.contains("Example Domain"), "{opened}");

    let closed = browser::close().await.expect("close");
    assert!(closed.contains("dsurf"), "{closed}");
    println!("dsurf e2e: OK");
}

/// Launched like dsurf's agent panel launches dcode-ai (`--exec-trusted`,
/// dsurf started with `--url=https://example.com/`): the browser tool works
/// in the user's own tab without asking.
#[tokio::test]
#[ignore = "needs a running dsurf (see the module docs)"]
async fn dsurf_panel_follows_the_users_tab() {
    assert_eq!(std::env::var("DSURF_FOLLOW_USER").as_deref(), Ok("1"));
    let ws = tempfile::tempdir().unwrap();
    let page = browser::run_action(&json!({"action": "snapshot"}), ws.path())
        .await
        .expect("snapshot");
    assert!(page.contains("Example Domain"), "the user's tab: {page}");
    let tabs = browser::run_action(&json!({"action": "tabs"}), ws.path())
        .await
        .expect("tabs");
    assert!(tabs.contains("example.com"), "{tabs}");
    println!("dsurf panel e2e: OK");
}
