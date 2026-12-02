//! dsurf's launch token must not reach commands the agent runs.
//!
//! Its own test binary: the token is read once per process.

#[test]
fn launch_token_is_taken_out_of_the_environment() {
    // SAFETY: the only test in this binary; no other thread reads env yet.
    unsafe {
        std::env::set_var("DSURF_TOKEN", "secret-panel-token");
        std::env::set_var("DSURF_FOLLOW_USER", "1");
    }
    dcode_ai_core::dsurf_link::capture_launch_env();

    assert!(std::env::var_os("DSURF_TOKEN").is_none());
    assert!(std::env::var_os("DSURF_FOLLOW_USER").is_none());
    // What dsurf asked for is still known to dcode-ai itself.
    assert!(dcode_ai_core::dsurf_link::follow_user());

    // A command the agent runs does not inherit it.
    let out = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "set"])
            .output()
    } else {
        std::process::Command::new("env").output()
    }
    .expect("run a child");
    let env = String::from_utf8_lossy(&out.stdout);
    assert!(!env.contains("secret-panel-token"), "child saw the token");
    assert!(!env.contains("DSURF_TOKEN"));
}
