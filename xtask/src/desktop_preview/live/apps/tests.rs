use super::*;

#[test]
fn exercises_preview_fixture_navigation_and_content_selection() {
    let mut apps = Apps::new().unwrap();
    assert_eq!(apps.files.items().unwrap().len(), 3);
    apps.activate(App::Files, FILE_OPEN + 2);
    assert_eq!(apps.files.directory, 2);
    apps.text(App::Files, "Note");
    assert_eq!(apps.files.query, "Note");
    apps.activate(App::Files, FILE_OPEN + 4);
    assert_eq!(apps.files.selected, Some(4));
    apps.activate(App::Files, FILE_BACK);
    assert_eq!(apps.files.directory, 1);
    assert!(apps.files.selected.is_none());
}

#[test]
fn terminal_retains_real_output_and_draft_recall_without_host_execution() {
    let mut apps = Apps::new().unwrap();
    apps.text(App::Terminal, "echo hello\n");
    let line: String = apps
        .terminal
        .screen
        .row(2)
        .unwrap()
        .iter()
        .map(|cell| cell.scalar.unwrap_or(' '))
        .collect();
    assert_eq!(line.trim_end(), "hello");
    apps.text(App::Terminal, "draft");
    apps.activate(App::Terminal, TERM_PREVIOUS);
    assert_eq!(apps.terminal.input, "echo hello");
    apps.activate(App::Terminal, TERM_NEXT);
    assert_eq!(apps.terminal.input, "draft");
}

#[test]
fn applied_settings_and_store_modes_are_explicit() {
    let mut apps = Apps::new().unwrap();
    assert!(apps.mode().is_none());
    apps.activate(App::Settings, Row::Theme as u8);
    assert!(apps.mode().is_none());
    apps.activate(App::Settings, Row::Apply as u8);
    assert!(matches!(apps.mode(), Some(Mode::HighContrast)));
    apps.activate(App::Store, 3);
    assert_eq!(apps.store.section, Section::Updates);
    apps.text(App::Store, "EditoX\u{8}r");
    assert_eq!(apps.store.query, "Editor");
    assert_eq!(apps.store.offers[0].id, apps.store.installed.id);
    assert!(apps.store.offers[0].version > apps.store.installed.version);
}
