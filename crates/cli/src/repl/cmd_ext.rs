//! Extensions: plugins, MCP, skills, agents, hooks, memory, setup.

use super::*;

impl Repl {
    #[allow(unused_variables, unused_mut)]
    pub(super) async fn cmd_ext(
        &mut self,
        input: &str,
        command: &str,
        rest: &str,
        mut parts: std::str::SplitWhitespace<'_>,
        out: ReplOutput<'_>,
    ) -> anyhow::Result<bool> {
        match command {
            "/reload" => {
                if let Some(tx) = &self.self_cmd_tx {
                    let _ = tx.send(TuiCmd::ReloadExtensions);
                } else {
                    match self.runtime.reload_extensions().await {
                        Ok(m) => out.println(&format!("[reload] {m}")),
                        Err(e) => out.eprintln(&format!("[reload] {e}")),
                    }
                }
            }
            "/add-dir" => {
                let arg = rest.trim();
                if arg.is_empty() {
                    let dirs = dcode_ai_common::workspace_scope::dirs();
                    if dirs.is_empty() {
                        out.println("[add-dir] no extra folders. Usage: /add-dir <path>");
                    } else {
                        out.println("[add-dir] extra working folders:");
                        for d in dirs {
                            out.println(&format!("  {}", d.display()));
                        }
                    }
                    return Ok(true);
                }
                let path = match arg.strip_prefix("~/") {
                    Some(r) => dcode_ai_common::config::home_dir()
                        .map(|h| h.join(r))
                        .unwrap_or_else(|| std::path::PathBuf::from(arg)),
                    None => {
                        let p = std::path::PathBuf::from(arg);
                        if p.is_absolute() {
                            p
                        } else {
                            self.runtime.workspace_root().join(p)
                        }
                    }
                };
                match dcode_ai_common::workspace_scope::add_dir(&path) {
                    Ok(dir) => {
                        self.runtime.refresh_system_prompt();
                        self.runtime
                            .fire_hook("directory_added", serde_json::json!({ "path": dir }))
                            .await;
                        out.println(&format!(
                            "[add-dir] dcode-ai can now read and edit {} (this session; add it to [permissions] additional_directories to keep it)",
                            dir.display()
                        ));
                    }
                    Err(e) => out.eprintln(&format!("[add-dir] {e}")),
                }
            }
            "/skills" => {
                let skills = SkillCatalog::discover(
                    self.runtime.workspace_root(),
                    &self.runtime.config().harness.skill_directories,
                )
                .map_err(anyhow::Error::msg)?;
                if skills.is_empty() {
                    let lines = vec!["No skills discovered.".into()];
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("skills", lines);
                        }
                    } else {
                        out.println("no skills discovered");
                    }
                } else {
                    let lines: Vec<String> = skills.iter().map(|s| s.summary_line()).collect();
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("skills", lines);
                        }
                    } else {
                        for l in &lines {
                            out.println(l);
                        }
                    }
                }
            }
            "/app" => {
                use dcode_ai_core::apps;
                let words: Vec<&str> = rest.split_whitespace().collect();
                let sub = words.first().copied().unwrap_or("");
                let new = words.contains(&"--new");
                let args: Vec<&str> = words
                    .iter()
                    .skip(1)
                    .copied()
                    .filter(|w| *w != "--new")
                    .collect();
                let arg = args.join(" ");
                let msg = match sub {
                    "open" if !arg.is_empty() => apps::open(&arg, new).await,
                    "connect" => match (args.first(), args.get(1).and_then(|p| p.parse::<u16>().ok())) {
                        (Some(name), Some(port)) => apps::connect(name, port).await,
                        _ => Err("usage: /app connect <name> <port> — for an app you started with --remote-debugging-port=<port>".into()),
                    },
                    "close" if !arg.is_empty() => apps::close(&arg).await,
                    "" | "list" => {
                        let l = apps::list().await;
                        Ok(if l.is_empty() {
                            format!(
                                "no apps connected — /app open <{}|path to .exe> [--new] (Electron or WebView2 apps), or /app connect <name> <port>",
                                apps::KNOWN.iter().map(|k| k.name).collect::<Vec<_>>().join("|")
                            )
                        } else {
                            l.join("\n")
                        })
                    }
                    _ => Err("usage: /app open <name|path> [--new] · /app connect <name> <port> · /app list · /app close <name>".into()),
                };
                match msg {
                    Ok(m) => {
                        // Tell the agent it can drive it now, and load the
                        // browser tool so it doesn't have to search for it.
                        if matches!(sub, "open" | "connect") && m.contains("target") {
                            let name = m.split('"').nth(1).unwrap_or("").to_string();
                            self.runtime.activate_tool("browser");
                            self.runtime.add_turn_note(format!(
                                "(Note from dcode-ai: the user connected the desktop app `{name}`. You can see and control it with the browser tool — pass target: \"{name}\" with snapshot, find, click, type, press, scroll, screenshot.)"
                            ));
                        }
                        out.println(&format!("[app] {m}"));
                    }
                    Err(e) => out.eprintln(&format!("[app] {e}")),
                }
            }
            "/move" => {
                let ws = self.runtime.workspace_root().to_path_buf();
                let mut words = rest.split_whitespace();
                match words.next() {
                    Some("import") => match words.next() {
                        Some(f) => {
                            match dcode_ai_cli::handoff::import(&ws, std::path::Path::new(f)) {
                                Ok(id) => out.println(&format!(
                                    "[move] {id} is in this project now — /resume {id} continues it"
                                )),
                                Err(e) => out.eprintln(&format!("[move] {e}")),
                            }
                        }
                        None => out.println("usage: /move import <file>"),
                    },
                    file => {
                        let id = self.runtime.session_id().to_string();
                        let path = file
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|| ws.join(format!("{id}.dcode-session")));
                        match dcode_ai_cli::handoff::export(&ws, &id, &path) {
                            Ok(n) => {
                                out.println(&format!(
                                    "[move] {} ({n} events, secrets masked)",
                                    path.display()
                                ));
                                out.println("[move] on the other computer, in the same project: /move import <file>, then /resume");
                            }
                            Err(e) => out.eprintln(&format!("[move] {e}")),
                        }
                    }
                }
            }
            "/checkpoint" => {
                use dcode_ai_cli::checkpoints;
                let ws = self.runtime.workspace_root().to_path_buf();
                let mut words = rest.split_whitespace();
                let first = words.next();
                let r: Result<Vec<String>, String> = match first {
                    Some("list") | Some("ls") => checkpoints::list(&ws).map(|v| {
                        if v.is_empty() {
                            vec!["no checkpoints yet — /checkpoint [name] takes one".into()]
                        } else {
                            v.iter()
                                .map(|c| format!("{:>3}. {}  ({})", c.n, c.name, c.when))
                                .collect()
                        }
                    }),
                    Some("restore") => match words.next().and_then(|n| n.parse().ok()) {
                        Some(n) => checkpoints::restore(&ws, n).map(|(changed, removed, before)| {
                            vec![format!(
                                "restored checkpoint {n}: {changed} file(s) put back, {removed} removed — the state before is checkpoint {} (/checkpoint restore {} undoes this)",
                                before.n, before.n
                            )]
                        }),
                        None => Err("usage: /checkpoint restore <n> (/checkpoint list)".into()),
                    },
                    Some("drop") => match words.next().and_then(|n| n.parse().ok()) {
                        Some(n) => checkpoints::drop(&ws, n).map(|()| vec![format!("dropped checkpoint {n}")]),
                        None => Err("usage: /checkpoint drop <n>".into()),
                    },
                    _ => checkpoints::take(&ws, rest.trim()).map(|c| {
                        vec![format!(
                            "checkpoint {}: {} — your files and branch are untouched; /checkpoint restore {} brings this back",
                            c.n, c.name, c.n
                        )]
                    }),
                };
                match r {
                    Ok(lines) => {
                        for l in lines {
                            out.println(&format!("[checkpoint] {l}"));
                        }
                    }
                    Err(e) => out.eprintln(&format!("[checkpoint] {e}")),
                }
            }
            "/browser" => {
                use dcode_ai_core::browser;
                let mut words = rest.split_whitespace();
                let msg = match words.next() {
                    None | Some("status") => Ok(browser::status().await),
                    Some("doctor") => Ok(browser::doctor().await),
                    Some("open") => browser::open(words.next()).await,
                    Some("connect") => match words.next().and_then(|p| p.parse::<u16>().ok()) {
                        Some(port) => browser::connect(port).await,
                        None => Err("usage: /browser connect <port> — start your browser with --remote-debugging-port=<port>".into()),
                    },
                    Some("dsurf") => browser::connect_dsurf(words.next() == Some("tab")).await,
                    Some("use") => match words.next() {
                        Some(name) => browser::use_backend(name).await,
                        None => Err(format!(
                            "usage: /browser use <auto|chrome|dsurf> — now: {} (saved as [web] browser)",
                            browser::backend().as_str()
                        )),
                    },
                    Some("close") => browser::close().await,
                    Some("remember") => browser::remember_site(words.next()).await,
                    Some("test") => {
                        let ws = self.runtime.workspace_root().to_path_buf();
                        match (words.next(), words.next()) {
                            (Some("save"), Some(name)) => browser::smoke_test(&ws, name, true).await,
                            (Some("run"), Some("all")) | (Some("run"), None) => {
                                let dir = ws.join(".dcode-ai/browser-tests");
                                let mut names: Vec<String> = std::fs::read_dir(&dir)
                                    .into_iter()
                                    .flatten()
                                    .flatten()
                                    .filter(|e| e.path().join("steps.json").is_file())
                                    .filter_map(|e| e.file_name().to_str().map(str::to_string))
                                    .collect();
                                names.sort();
                                if names.is_empty() {
                                    Err("no browser tests yet — /browser test save <name>".into())
                                } else {
                                    let mut all = Vec::new();
                                    for n in names {
                                        match browser::smoke_test(&ws, &n, false).await {
                                            Ok(r) => all.push(format!("── {n}: {r}")),
                                            Err(e) => all.push(format!("── {n}: {e}")),
                                        }
                                    }
                                    Ok(all.join("\n"))
                                }
                            }
                            (Some("run"), Some(name)) => browser::smoke_test(&ws, name, false).await,
                            _ => Err("usage: /browser test save <name> (baseline from the saved steps) · /browser test run [name|all]".into()),
                        }
                    }
                    Some("forget") => match words.next() {
                        Some(site) => browser::forget_site(site),
                        None => {
                            let sites = browser::remembered_sites();
                            Err(if sites.is_empty() {
                                "usage: /browser forget <site> (nothing remembered yet)".into()
                            } else {
                                format!("usage: /browser forget <site> — remembered: {}", sites.join(", "))
                            })
                        }
                    },
                    Some("save") => {
                        let steps = browser::recorded_steps();
                        let name = words
                            .next()
                            .map(|n| n.trim_end_matches(".json").to_string())
                            .unwrap_or_else(|| jiff::ZonedDateTime::now().strftime("steps-%Y%m%d-%H%M%S").to_string());
                        let rel = format!(".dcode-ai/browser-steps/{name}.json");
                        let path = self.runtime.workspace_root().join(&rel);
                        if steps.is_empty() {
                            Err("no browser steps recorded yet".into())
                        } else {
                            std::fs::create_dir_all(path.parent().expect("has parent"))
                                .and_then(|()| {
                                    std::fs::write(
                                        &path,
                                        serde_json::to_string_pretty(&steps).unwrap_or_default(),
                                    )
                                })
                                .map(|()| {
                                    format!(
                                        "saved {} step(s) to {rel} — ask the agent to replay it (browser action `replay`)",
                                        steps.len()
                                    )
                                })
                                .map_err(|e| e.to_string())
                        }
                    }
                    Some(other) => Err(format!(
                        "unknown `/browser {other}` — /browser [status|open [url]|connect <port>|save [name]|remember [site]|forget <site>|test …|close]"
                    )),
                };
                match msg {
                    Ok(m) => out.println(&format!("[browser] {m}")),
                    Err(e) => out.eprintln(&format!("[browser] {e}")),
                }
            }
            "/memory" => {
                let user_path = dcode_ai_runtime::memory_tool::user_memory_path();
                let project_path = self.runtime.memory_store_path();
                let arg = rest.trim();
                if arg.is_empty() {
                    let mut lines = vec![format!(
                        "Auto memory: {}  (/memory auto on|off)",
                        if self.runtime.config().memory.auto {
                            "on"
                        } else {
                            "off"
                        }
                    )];
                    for (title, path) in [
                        ("About you (every project)", user_path.clone()),
                        ("This project", Some(project_path.clone())),
                    ] {
                        lines.push(String::new());
                        let notes = match path {
                            Some(p) => MemoryStore::new(&p)
                                .load()
                                .await
                                .map(|m| m.notes)
                                .unwrap_or_default(),
                            None => Vec::new(),
                        };
                        lines.push(format!("{title} — {} note(s)", notes.len()));
                        for note in notes.iter().rev().take(20) {
                            let text = note
                                .content
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            lines.push(format!(
                                "  {}  [{}] {}",
                                note.id,
                                note.kind,
                                crate::tui::render_helpers::truncate_chars(&text, 140)
                            ));
                        }
                    }
                    lines.push(String::new());
                    lines.push(
                        "/memory <text> saves a note · /memory forget <id> removes one · /memory tidy drops duplicates".into(),
                    );
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("Memory", lines);
                        }
                    } else {
                        for l in &lines {
                            out.println(l);
                        }
                    }
                } else if arg == "tidy" || arg == "tidy apply" {
                    self.memory_tidy(&out, arg == "tidy apply").await;
                } else if let Some(v) = arg.strip_prefix("auto") {
                    let on = match v.trim() {
                        "on" => true,
                        "off" => false,
                        _ => !self.runtime.config().memory.auto,
                    };
                    self.runtime.config_mut().memory.auto = on;
                    let saved = dcode_ai_common::config::DcodeAiConfig::load_global_file()
                        .and_then(|mut c| {
                            c.memory.auto = on;
                            c.save_global()
                        });
                    if let Err(e) = saved {
                        out.eprintln(&format!("warn: failed to save: {e}"));
                    }
                    out.println(&format!(
                        "[memory] auto memory {} — applies from the next session (/new)",
                        if on { "on" } else { "off" }
                    ));
                } else if let Some(id) = arg.strip_prefix("forget ").map(str::trim) {
                    let mut removed = false;
                    for path in [user_path, Some(project_path)].into_iter().flatten() {
                        let store = MemoryStore::new(&path);
                        if let Ok(mut m) = store.load().await {
                            let before = m.notes.len();
                            m.notes.retain(|n| n.id != id);
                            if m.notes.len() != before {
                                removed = true;
                                store.save(&m).await.map_err(anyhow::Error::msg)?;
                            }
                        }
                    }
                    out.println(&if removed {
                        format!("[memory] forgot {id}")
                    } else {
                        format!("[memory] no note with id {id}")
                    });
                } else {
                    self.runtime
                        .append_memory_note("note", Some(arg.to_string()))
                        .await
                        .map_err(anyhow::Error::msg)?;
                    out.println("memory note saved");
                }
            }
            // In the TUI, bare `/setup` opens the checkbox picker.
            "/setup" if rest.trim().is_empty() && matches!(out, ReplOutput::Tui(_)) => {
                let _ = crate::setup_cli::refresh_remote(false).await;
                if let ReplOutput::Tui(st) = &out {
                    let picker =
                        crate::tui::setup_picker::SetupPicker::load(self.runtime.workspace_root());
                    if let Ok(mut g) = st.lock() {
                        g.setup_picker = Some(Box::new(picker));
                    }
                }
            }
            "/setup" => {
                self.runtime
                    .fire_hook(
                        "setup",
                        serde_json::json!({ "what": "setup", "args": rest.trim() }),
                    )
                    .await;
                let _ = crate::setup_cli::refresh_remote(false).await;
                let ws = self.runtime.workspace_root().to_path_buf();
                let args = rest.trim().to_string();
                let installs = !args.is_empty();
                if installs {
                    out.println("[setup] installing packs…");
                }
                let lines =
                    tokio::task::spawn_blocking(move || crate::setup_cli::slash(&ws, &args))
                        .await
                        .unwrap_or_else(|e| vec![format!("[setup] {e}")]);
                if installs {
                    if let Some(tx) = &self.self_cmd_tx {
                        let _ = tx.send(TuiCmd::ReloadExtensions);
                    } else if let Err(e) = self.runtime.reload_extensions().await {
                        out.eprintln(&format!("[reload] {e}"));
                    }
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.reload_slash_entries = true;
                        g.open_info_modal("Starter packs", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/plugins" | "/plugin"
                if rest.trim().is_empty() && matches!(out, ReplOutput::Tui(_)) =>
            {
                // The interactive browser (Discover · Installed · Marketplaces · Errors).
                if let ReplOutput::Tui(st) = &out {
                    let browser = crate::tui::plugin_browser::PluginBrowser::load();
                    if let Ok(mut g) = st.lock() {
                        g.plugin_browser = Some(Box::new(browser));
                    }
                    // Like Claude Code, start with Anthropic's marketplaces
                    // (each added once; a removed one stays removed).
                    let missing = dcode_ai_core::plugin_installer::marketplaces_dir()
                        .map(|d| dcode_ai_core::plugin_installer::missing_default_markets(&d))
                        .unwrap_or_default();
                    if !missing.is_empty() {
                        spawn_plugin_action(
                            Arc::clone(st),
                            crate::tui::plugin_browser::BrowserAction::AddDefaultMarkets(missing),
                            self.self_cmd_tx.clone(),
                        );
                    }
                }
            }
            "/plugins" | "/plugin" => {
                let mut parts = rest.split_whitespace();
                let action = parts.next().unwrap_or("");
                let name = parts.next().unwrap_or("");
                // `/plugin install <folder | owner/repo | git URL | name@market> [plugin]`
                if action == "install" && !name.is_empty() {
                    let source = name.to_string();
                    let pick = parts.next().map(str::to_string);
                    self.install_plugin_in_background(source, pick, &out);
                    return Ok(true);
                }
                let lines = match (action, name) {
                    ("enable" | "disable", n) if !n.is_empty() => {
                        let enable = action == "enable";
                        match dcode_ai_common::plugins::plugins_dir()
                            .ok_or_else(|| "no home directory".to_string())
                            .and_then(|dir| {
                                dcode_ai_core::plugin_installer::set_enabled(&dir, n, enable)
                            }) {
                            Ok(()) => vec![format!(
                                "Plugin `{n}` {}. Start a new session (/new) to apply.",
                                if enable { "enabled" } else { "disabled" }
                            )],
                            Err(e) => vec![format!("[plugins] {e}")],
                        }
                    }
                    ("", _) => crate::plugin_cli::overview_lines(),
                    _ => vec![
                        "usage: /plugins [enable|disable <name>] · /plugin install <folder | owner/repo | git URL | name@market> [plugin]"
                            .into(),
                    ],
                };
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("Plugins", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/mcp" if rest.trim_start().starts_with("reconnect") => {
                let name = rest.trim_start()["reconnect".len()..].trim();
                if name.is_empty() {
                    out.println("usage: /mcp reconnect <server>");
                    return Ok(true);
                }
                if !self
                    .runtime
                    .config()
                    .mcp
                    .servers
                    .iter()
                    .any(|s| s.name == name)
                {
                    out.eprintln(&format!("[mcp] Server '{name}' not found"));
                    return Ok(true);
                }
                out.println(&format!("[mcp] Reconnecting {name}…"));
                match self.runtime.reconnect_mcp_server(name).await {
                    Ok(n) => out.println(&format!(
                        "[mcp] ✓ {name} connected · {n} tool{}",
                        if n == 1 { "" } else { "s" }
                    )),
                    Err(e) => out.eprintln(&format!("[mcp] ✗ {name} failed: {e}")),
                }
            }
            "/mcp" => {
                let subcommand = rest.trim();
                let servers = &self.runtime.config().mcp.servers;
                if subcommand == "test" || subcommand.starts_with("test ") {
                    // /mcp test [name] — verify a server connection.
                    let name = subcommand.strip_prefix("test").unwrap_or("").trim();
                    let target = if name.is_empty() {
                        servers.first()
                    } else {
                        servers.iter().find(|s| s.name == name)
                    };
                    match target {
                        Some(server) => {
                            out.println(&format!("[mcp] Testing {} (30s timeout)…", server.name));
                            let manager = Arc::clone(self.runtime.mcp_manager());
                            let srv = server.clone();
                            let test_result = tokio::time::timeout(
                                std::time::Duration::from_secs(30),
                                async move {
                                    dcode_ai_core::tools::mcp::load_mcp_tools(&manager, &[srv])
                                        .await
                                },
                            )
                            .await;
                            match test_result {
                                Ok(Ok(tools)) => {
                                    out.println(&format!(
                                        "[mcp] ✓ {} connected — {} tool(s) discovered",
                                        server.name,
                                        tools.len()
                                    ));
                                    for t in &tools {
                                        out.println(&format!("  • {}", t.definition().name));
                                    }
                                }
                                Ok(Err(e)) => {
                                    out.eprintln(&format!("[mcp] ✗ {} failed: {e}", server.name))
                                }
                                Err(_) => out.eprintln(&format!(
                                    "[mcp] ✗ {} timed out after 30s — try: npm install -g @modelcontextprotocol/server-filesystem",
                                    server.name
                                )),
                            }
                        }
                        None => {
                            if name.is_empty() {
                                out.eprintln("[mcp] No servers configured");
                            } else {
                                out.eprintln(&format!("[mcp] Server '{name}' not found"));
                            }
                        }
                    }
                } else if let ReplOutput::Tui(st) = &out
                    && subcommand.is_empty()
                {
                    // The interactive panel: status, sign-in, reconnect.
                    let panel = crate::tui::mcp_panel::McpPanel::new(self.mcp_rows());
                    if let Ok(mut g) = st.lock() {
                        g.mcp_panel = Some(Box::new(panel));
                    }
                } else {
                    // /mcp — show server status overview.
                    let mut lines: Vec<String> =
                        vec![format!("MCP Servers ({} configured)", servers.len())];
                    lines.push(String::new());
                    if servers.is_empty() {
                        lines.push("No servers configured.".into());
                        lines.push(String::new());
                        lines.push("Add one from a shell:".into());
                        lines.push(
                            "  dcode-ai mcp add files -- npx -y @modelcontextprotocol/server-filesystem ."
                                .into(),
                        );
                        lines.push(
                            "  dcode-ai mcp add docs --transport http https://example.com/mcp"
                                .into(),
                        );
                        lines.push(
                            "or put an `mcpServers` map in .mcp.json (Claude Code format).".into(),
                        );
                    } else {
                        for server in servers {
                            let status = if server.enabled { "●" } else { "○" };
                            let transport = if server.url.is_some() {
                                "http"
                            } else {
                                "stdio"
                            };
                            let origin = if server.origin.is_empty() {
                                "config.toml"
                            } else {
                                server.origin.as_str()
                            };
                            lines.push(format!(
                                "{status} {:<20} [{transport}] {} · {origin}",
                                server.name,
                                if server.enabled {
                                    "enabled"
                                } else {
                                    "disabled"
                                }
                            ));
                            if !server.command.is_empty() {
                                lines.push(format!(
                                    "  cmd: {} {}",
                                    server.command,
                                    server.args.join(" ")
                                ));
                            }
                            if let Some(url) = &server.url {
                                lines.push(format!("  url: {url}"));
                            }
                        }
                        lines.push(String::new());
                        lines.push("Use /mcp test [name] to verify connection".into());
                    }
                    if let ReplOutput::Tui(st) = &out {
                        if let Ok(mut g) = st.lock() {
                            g.open_info_modal("MCP Servers", lines);
                        }
                    } else {
                        for l in &lines {
                            out.println(l);
                        }
                    }
                }
            }
            "/agents" if rest.trim_start().starts_with("new") => {
                // Claude Code's "Generate with Claude": describe the agent,
                // the model writes `agents/<name>.md`.
                let mut desc = rest
                    .trim_start()
                    .trim_start_matches("new")
                    .trim()
                    .to_string();
                let user_scope = desc.starts_with("--user");
                if user_scope {
                    desc = desc.trim_start_matches("--user").trim().to_string();
                }
                if desc.is_empty() {
                    out.println("usage: /agents new [--user] <what the agent should do>");
                    return Ok(true);
                }
                let dir = if user_scope {
                    match dcode_ai_common::config::dcode_ai_home_dir() {
                        Some(h) => h.join("agents"),
                        None => {
                            out.eprintln("[agents] no home directory");
                            return Ok(true);
                        }
                    }
                } else {
                    self.runtime.workspace_root().join(".dcode-ai/agents")
                };
                out.println("[agents] writing the agent definition…");
                let reply = match self
                    .runtime
                    .complete_text(&agent_generation_prompt(&desc))
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        out.eprintln(&format!("[agents] {e}"));
                        return Ok(true);
                    }
                };
                match save_generated_agent(&dir, &reply) {
                    Ok((path, def)) => out.println(&format!(
                        "[agents] created `{}` — {}\n  {}\n  tools: {} · model: {}\nEdit the file to adjust it; the agent is available to spawn_subagent now.",
                        def.name,
                        def.description,
                        path.display(),
                        def.tools
                            .as_ref()
                            .map(|t| t.join(", "))
                            .unwrap_or_else(|| "all".into()),
                        def.model.as_deref().unwrap_or("inherit"),
                    )),
                    Err(e) => out.eprintln(&format!("[agents] {e}")),
                }
            }
            "/agents" if !rest.trim().is_empty() => {
                let name = rest.trim();
                let defs = dcode_ai_core::agent_defs::discover(
                    self.runtime.workspace_root(),
                    &dcode_ai_common::plugins::enabled_plugins(),
                );
                let Some(d) = dcode_ai_core::agent_defs::find(&defs, name) else {
                    let names: Vec<_> = defs.iter().map(|d| d.name.as_str()).collect();
                    out.eprintln(&format!(
                        "no agent `{name}`; defined: {}",
                        if names.is_empty() {
                            "none".to_string()
                        } else {
                            names.join(", ")
                        }
                    ));
                    return Ok(true);
                };
                let lines = agent_detail_lines(d);
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal(format!("@{}", d.name), lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/agents" => {
                let snapshot = self.runtime.snapshot();
                let defs = dcode_ai_core::agent_defs::discover(
                    self.runtime.workspace_root(),
                    &dcode_ai_common::plugins::enabled_plugins(),
                );
                let mut lines: Vec<String> = vec!["Agents dcode-ai can delegate to:".into()];
                if defs.is_empty() {
                    lines.push("  none defined — add .dcode-ai/agents/<name>.md".into());
                    lines.push(
                        "  (frontmatter: name, description, tools, model; body = instructions)"
                            .into(),
                    );
                } else {
                    for d in &defs {
                        let tools = d
                            .tools
                            .as_ref()
                            .map(|t| format!(" · tools: {}", t.join(", ")))
                            .unwrap_or_default();
                        let model = d
                            .model
                            .as_deref()
                            .map(|m| format!(" · model: {m}"))
                            .unwrap_or_default();
                        lines.push(format!("  {}{model}{tools}", d.name));
                        if !d.description.is_empty() {
                            lines.push(format!("    {}", d.description));
                        }
                    }
                }
                lines.push(String::new());
                lines.push("Sub-agent sessions:".into());
                if snapshot.child_session_ids.is_empty() {
                    lines.push("  none yet".into());
                } else {
                    lines.extend(
                        snapshot
                            .child_session_ids
                            .iter()
                            .map(|id| format!("  {id}")),
                    );
                }
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.open_info_modal("agents", lines);
                    }
                } else {
                    for l in &lines {
                        out.println(l);
                    }
                }
            }
            "/hooks" => {
                use dcode_ai_common::config::{HOOK_EVENTS, HookCommand};
                let ws = self.runtime.workspace_root().to_path_buf();
                let arg = rest.trim();
                let mut words = arg.split_whitespace();
                let sub = words.next().unwrap_or("");
                // Read from disk so hooks added from here (or in an editor) show.
                let fresh = dcode_ai_common::config::DcodeAiConfig::load_for_workspace(&ws)
                    .map(|c| c.hooks)
                    .unwrap_or_else(|_| self.runtime.config().hooks.clone());
                match sub {
                    "" => {
                        let mut lines = vec!["Hooks (run on lifecycle events):".to_string()];
                        let mut any = false;
                        for event in HOOK_EVENTS {
                            let hooks = fresh.for_event(event);
                            if hooks.is_empty() {
                                continue;
                            }
                            any = true;
                            lines.push(String::new());
                            lines.push(event.to_string());
                            for (n, c) in hooks.iter().enumerate() {
                                let m = c
                                    .matcher
                                    .as_deref()
                                    .map(|m| format!(" [{m}]"))
                                    .unwrap_or_default();
                                let block = if c.blocking { " (blocking)" } else { "" };
                                let origin = if c.origin.is_empty() {
                                    String::new()
                                } else {
                                    format!("  · {}", c.origin)
                                };
                                lines.push(format!("  {}. {}{m}{block}{origin}", n + 1, c.command));
                            }
                        }
                        if !any {
                            lines.push("  (none)".into());
                        }
                        lines.push(String::new());
                        lines.push(
                            "/hooks add <event> [--matcher <tool>] [--blocking] [--user] <command>"
                                .into(),
                        );
                        lines.push("/hooks remove <event> <n> [--user]".into());
                        lines.push(format!("Events: {}", HOOK_EVENTS.join(", ")));
                        if let ReplOutput::Tui(st) = &out {
                            if let Ok(mut g) = st.lock() {
                                g.open_info_modal("Hooks", lines);
                            }
                        } else {
                            for l in &lines {
                                out.println(l);
                            }
                        }
                    }
                    "add" | "remove" => {
                        let event = words.next().unwrap_or("").to_string();
                        let mut matcher = None;
                        let mut blocking = false;
                        let mut user = false;
                        let mut rest_words = Vec::new();
                        while let Some(w) = words.next() {
                            match w {
                                "--matcher" => matcher = words.next().map(String::from),
                                "--blocking" => blocking = true,
                                "--user" => user = true,
                                _ => rest_words.push(w),
                            }
                        }
                        let path = if user {
                            dcode_ai_common::config::global_config_file()
                        } else {
                            Some(dcode_ai_common::config::workspace_config_path(&ws))
                        };
                        let Some(path) = path else {
                            out.eprintln("no home directory");
                            return Ok(true);
                        };
                        let command_text = if sub == "add" {
                            rest_words.join(" ")
                        } else {
                            // `remove <event> <n>`: the n-th hook listed for the event.
                            let n: usize =
                                rest_words.first().and_then(|w| w.parse().ok()).unwrap_or(0);
                            fresh
                                .for_event(&event)
                                .get(n.wrapping_sub(1))
                                .map(|h| h.command.clone())
                                .unwrap_or_default()
                        };
                        if event.is_empty() || command_text.is_empty() {
                            out.eprintln(
                                "usage: /hooks add <event> [--matcher <tool>] [--blocking] [--user] <command> · /hooks remove <event> <n> [--user]",
                            );
                            return Ok(true);
                        }
                        let hook = HookCommand {
                            command: command_text.clone(),
                            matcher,
                            blocking,
                            timeout: None,
                            origin: String::new(),
                        };
                        match dcode_ai_common::config::edit_hook(&path, &event, &hook, sub == "add") {
                            Ok(true) => {
                                out.println(&format!(
                                    "[hooks] {} {event}: {command_text} ({})",
                                    if sub == "add" { "added" } else { "removed" },
                                    path.display()
                                ));
                                if let Some(tx) = &self.self_cmd_tx {
                                    let _ = tx.send(TuiCmd::ReloadExtensions);
                                } else if let Err(e) = self.runtime.reload_extensions().await {
                                    out.eprintln(&format!("[reload] {e}"));
                                }
                            }
                            Ok(false) => out.println(&format!(
                                "[hooks] `{command_text}` is not in {} (plugin hooks are removed with the plugin)",
                                path.display()
                            )),
                            Err(e) => out.eprintln(&format!("[hooks] {e}")),
                        }
                    }
                    other => out.eprintln(&format!(
                        "[hooks] unknown `{other}`; use /hooks, /hooks add …, /hooks remove …"
                    )),
                }
            }
            "/init" => {
                self.runtime
                    .fire_hook("setup", serde_json::json!({ "what": "init" }))
                    .await;
                // Like Claude Code's `/init`: one instructions file, written
                // from what the repository actually holds. (It used to also
                // drop a commented `.dcode.toml` and an empty
                // `.dcode-ai/instructions.md`, whose placeholder text then
                // went out with every request.)
                let workspace = self.runtime.workspace_root();
                // Generate AGENTS.md by scanning the repo (Codex/Claude Code
                // `/init` parity). Skipped when one already exists.
                let agents_md = workspace.join("AGENTS.md");
                let workspace = workspace.to_path_buf();
                if agents_md.exists() {
                    out.println("[init] AGENTS.md already exists — skipped");
                } else {
                    out.println("[init] Generating AGENTS.md from the repository…");
                    let prompt = "Explore this repository (key configs, build files, source \
                        layout, tests, CI) and write an AGENTS.md file in the workspace root \
                        for AI coding agents working here. Keep it under ~80 lines and only \
                        include what you can verify from the repo:\n\
                        - one-paragraph project overview\n\
                        - build / test / lint commands (exact invocations)\n\
                        - source layout: what lives where\n\
                        - code conventions actually used in this codebase\n\
                        - anything surprising an agent must know before editing\n\
                        Write the file with write_file, then reply with a one-line summary.";
                    match self.runtime.run_turn(prompt).await {
                        Ok(output) => {
                            if matches!(out, ReplOutput::Stdio) {
                                out.println(&output);
                            }
                            if workspace.join("AGENTS.md").exists() {
                                out.println("[init] Created AGENTS.md");
                            } else {
                                out.println(
                                    "[init] Agent finished without writing AGENTS.md — \
                                     re-run /init or create it manually",
                                );
                            }
                        }
                        Err(e) => out.eprintln(&format!("[init] AGENTS.md generation failed: {e}")),
                    }
                }
            }
            // ── /ide ──────────────────────────────────────────────────────────
            // Pull editor context (selection / open files / active file) into
            // the conversation. dcode reads `.dcode/ide-context.json`, which an
            // editor keybinding writes; if it's absent, fall back to the git
            // working set so /ide is still useful without any editor setup.
            "/ide" => {
                let ws = self.runtime.workspace_root().to_path_buf();
                let ctx_path = ws.join(".dcode").join("ide-context.json");
                let block = match std::fs::read_to_string(&ctx_path)
                    .ok()
                    .and_then(|j| format_ide_context(&j))
                {
                    Some(b) => {
                        out.println("[ide] staged live editor context (.dcode/ide-context.json)");
                        b
                    }
                    None => {
                        let changed = git_changed_files(&ws);
                        if changed.is_empty() {
                            out.println("[ide] no editor bridge and no local changes to attach.");
                            out.println(
                                "  To enable live context, have your editor write .dcode/ide-context.json",
                            );
                            out.println(
                                "  (fields: active_file, selection, open_files, cursor.line).",
                            );
                            return Ok(true);
                        }
                        out.println(&format!(
                            "[ide] no editor bridge — staged your git working set ({} file(s)).",
                            changed.len()
                        ));
                        out.println(
                            "  (For live selection/open files, write .dcode/ide-context.json from your editor.)",
                        );
                        format!(
                            "Files you are currently working on (git working set):\n{}",
                            changed
                                .iter()
                                .map(|f| format!("- {f}"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        )
                    }
                };
                if let ReplOutput::Tui(st) = &out {
                    if let Ok(mut g) = st.lock() {
                        g.pending_context.push(block);
                        g.touch_transcript();
                    }
                    out.println("[ide] staged — send a message to use this context");
                } else {
                    let prompt = format!("{block}\n\nAcknowledge the current IDE context briefly.");
                    let _ = self.runtime.run_turn(&prompt).await;
                }
            }
            _ => {}
        }
        Ok(true)
    }

    /// `/plugin install <source> [plugin]`: clone/copy it off the UI thread,
    /// then say what it adds, what it will run here and the commit it was
    /// installed at, and load it into this session.
    fn install_plugin_in_background(
        &self,
        source: String,
        pick: Option<String>,
        out: &ReplOutput<'_>,
    ) {
        let work = move || -> Result<Vec<String>, String> {
            let dir = dcode_ai_common::plugins::plugins_dir().ok_or("no home directory")?;
            let entry = dcode_ai_core::plugin_installer::install(&dir, &source, pick.as_deref())?;
            Ok(plugin_install_report(&dir, &entry))
        };
        match out {
            ReplOutput::Tui(st) => {
                let state = Arc::clone(st);
                let reload_tx = self.self_cmd_tx.clone();
                if let Ok(mut g) = state.lock() {
                    g.show_toast("Installing plugin…", crate::tui::state::ToastKind::Info);
                }
                tokio::spawn(async move {
                    let result = tokio::task::spawn_blocking(work)
                        .await
                        .unwrap_or_else(|e| Err(format!("plugin task failed: {e}")));
                    if result.is_ok()
                        && let Some(tx) = &reload_tx
                    {
                        let _ = tx.send(TuiCmd::ReloadExtensions);
                    }
                    if let Ok(mut g) = state.lock() {
                        g.reload_slash_entries = true;
                        match result {
                            Ok(lines) => g.push_block(DisplayBlock::System(lines.join("\n"))),
                            Err(e) => g.push_error(format!("[plugin] {e}")),
                        }
                        g.touch_transcript();
                    }
                });
            }
            _ => match work() {
                Ok(lines) => {
                    for l in lines {
                        out.println(&l);
                    }
                    out.println("Start a new session (/new) or /reload to use it.");
                }
                Err(e) => out.eprintln(&format!("[plugin] {e}")),
            },
        }
    }
}

/// What an install says: name, version, commit, what it adds and runs.
fn plugin_install_report(
    dir: &std::path::Path,
    entry: &dcode_ai_common::plugins::InstalledPlugin,
) -> Vec<String> {
    let mut lines = vec![format!(
        "Installed plugin `{}`{}{} from {}",
        entry.name,
        entry
            .version
            .as_deref()
            .map(|v| format!(" v{v}"))
            .unwrap_or_default(),
        entry
            .commit
            .as_deref()
            .map(|c| format!(" at commit {}", &c[..c.len().min(12)]))
            .unwrap_or_default(),
        entry.source
    )];
    let installed = dcode_ai_common::plugins::installed_in(dir);
    if let Some(p) = installed.iter().find(|p| p.name() == entry.name) {
        lines.push(format!(
            "  adds: {}",
            crate::tui::plugin_summary::contributions(p)
        ));
        let runs = crate::tui::plugin_summary::what_it_runs(p);
        if runs.is_empty() {
            lines.push("  runs: nothing on its own".into());
        } else {
            lines.push("  runs on this machine:".into());
            lines.extend(runs.into_iter().map(|r| format!("    {r}")));
            lines.push(
                "  (/plugins disable <name> turns it off · `dcode-ai plugin update` shows old → new commit)"
                    .into(),
            );
        }
    }
    lines
}

/// `/agents <name>`: what one agent file says.
fn agent_detail_lines(d: &dcode_ai_core::agent_defs::AgentDef) -> Vec<String> {
    let mut lines = vec![d.name.clone()];
    if !d.description.is_empty() {
        lines.push(format!("  {}", d.description));
    }
    lines.push(String::new());
    let or = |v: Option<String>, dflt: &str| v.unwrap_or_else(|| dflt.to_string());
    lines.push(format!(
        "Model:       {}",
        or(d.model.clone(), "the session's")
    ));
    lines.push(format!(
        "Tools:       {}",
        or(d.tools.as_ref().map(|t| t.join(", ")), "all")
    ));
    if !d.disallowed_tools.is_empty() {
        lines.push(format!("Not:         {}", d.disallowed_tools.join(", ")));
    }
    if let Some(m) = d.permission_mode {
        lines.push(format!("Mode:        {m:?} (capped by yours)"));
    }
    if let Some(n) = d.max_turns {
        lines.push(format!("Max turns:   {n}"));
    }
    if let Some(e) = &d.effort {
        lines.push(format!("Effort:      {e}"));
    }
    if !d.skills.is_empty() {
        lines.push(format!("Skills:      {}", d.skills.join(", ")));
    }
    match d.worktree {
        Some(true) => lines.push("Isolation:   its own worktree".into()),
        Some(false) => lines.push("Isolation:   works in your checkout".into()),
        None => {}
    }
    if d.background {
        lines.push("Runs:        always in the background".into());
    }
    lines.push(format!("File:        {}", d.path.display()));
    lines.push(String::new());
    lines.push("Instructions:".into());
    let body: Vec<&str> = d.prompt.lines().collect();
    for l in body.iter().take(20) {
        lines.push(format!("  {l}"));
    }
    if body.len() > 20 {
        lines.push(format!("  … {} more lines", body.len() - 20));
    }
    lines
}

#[cfg(test)]
mod install_report_tests {
    /// The report names the version, what the plugin adds and every
    /// command it will run (hooks, MCP servers).
    #[test]
    fn an_install_says_what_the_plugin_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join(".claude-plugin")).unwrap();
        std::fs::write(
            src.join(".claude-plugin/plugin.json"),
            r#"{"name":"demo","version":"1.2.0"}"#,
        )
        .unwrap();
        std::fs::write(
            src.join(".mcp.json"),
            r#"{"mcpServers":{"srv":{"command":"node","args":["server.js"]}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(src.join("hooks")).unwrap();
        std::fs::write(
            src.join("hooks/hooks.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo bye"}]}]}}"#,
        )
        .unwrap();
        let dir = tmp.path().join("plugins");
        let entry =
            dcode_ai_core::plugin_installer::install(&dir, src.to_str().unwrap(), None).unwrap();
        let report = super::plugin_install_report(&dir, &entry).join("\n");
        assert!(
            report.starts_with("Installed plugin `demo` v1.2.0"),
            "{report}"
        );
        assert!(report.contains("adds: 1 MCP server · 1 hook"), "{report}");
        assert!(
            report.contains("hook (after each turn): echo bye"),
            "{report}"
        );
        assert!(
            report.contains("MCP server demo_srv: node server.js"),
            "{report}"
        );
    }
}
