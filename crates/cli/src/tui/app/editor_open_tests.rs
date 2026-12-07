use super::editor_open_command;

#[test]
fn files_open_in_the_editor_the_terminal_is_in() {
    let p = std::path::Path::new("/w/src/a.rs");
    let none = |_: &str| false;
    let code = |n: &str| n == "code";
    assert_eq!(
        editor_open_command(p, Some(7), "vscode", "", &none),
        Some(("code".into(), vec!["-g".into(), "/w/src/a.rs:7".into()]))
    );
    assert_eq!(
        editor_open_command(p, None, "", "", &code).map(|c| c.1),
        Some(vec!["-g".into(), "/w/src/a.rs".into()])
    );
    let rr = |n: &str| n == "rustrover";
    assert_eq!(
        editor_open_command(p, Some(3), "", "JetBrains-JediTerm", &rr),
        Some((
            "rustrover".into(),
            vec!["--line".into(), "3".into(), "/w/src/a.rs".into()]
        ))
    );
    assert_eq!(editor_open_command(p, Some(3), "", "", &none), None);
}
