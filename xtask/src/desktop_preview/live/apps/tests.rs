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
    apps.terminal_key(Event::Text("echo hello\necho unexpected"));
    assert_eq!(apps.terminal.input.text(), "");
    assert!(
        apps.terminal
            .screen
            .row(2)
            .unwrap()
            .iter()
            .all(|cell| cell.scalar.is_none())
    );
    apps.terminal_key(Event::Text("echo hello"));
    apps.terminal_key(Event::Enter);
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
    apps.terminal_key(Event::UpKey);
    assert_eq!(apps.terminal.input.text(), "echo hello");
    apps.terminal_key(Event::DownKey);
    assert_eq!(apps.terminal.input.text(), "draft");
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
    apps.store
        .browse(|rows| {
            let row = find_store_item(&rows, StoreItem::Editor).unwrap();
            assert_eq!(row.manifest.id, apps.store.installed.id);
            assert!(row.manifest.version > apps.store.installed.version);
        })
        .unwrap();
}

#[test]
fn store_fixture_browse_applies_stable_selection_and_preserves_incompatible_status() {
    let mut store = Store::new().unwrap();
    assert_eq!(store.releases[2].version, Version(3, 0, 0));
    assert_eq!(STORE_FIXTURE_CHANNELS[2], Channel::Beta);
    store.releases[0].min_os = Version(3, 0, 0);

    store
        .browse(|rows| {
            let editor = find_store_item(&rows, StoreItem::Editor).unwrap();
            assert_eq!(editor.manifest.version, Version(2, 0, 0));
            assert_eq!(editor.installed_version, Some(Version(1, 0, 0)));
            assert_eq!(
                editor.candidate.unwrap().availability,
                Availability::Offline
            );

            let calculator = find_store_item(&rows, StoreItem::Calculator).unwrap();
            assert_eq!(calculator.installed_version, None);
            assert_eq!(
                calculator.candidate.unwrap().availability,
                Availability::Incompatible
            );
            assert_eq!(
                install_status(calculator),
                "Installation unavailable: incompatible package"
            );
        })
        .unwrap();
}

#[test]
fn store_detail_is_limited_to_visible_fixtures_and_back_preserves_list() {
    let mut apps = Apps::new().unwrap();
    apps.activate(App::Store, 3);
    apps.text(App::Store, "Editor");
    apps.activate(App::Store, STORE_CALCULATOR);
    assert_eq!(apps.store.detail, None);
    apps.activate(App::Store, STORE_EDITOR);
    assert_eq!(apps.store.detail, Some(StoreItem::Editor));
    apps.store
        .browse(|rows| {
            let row = find_store_item(&rows, StoreItem::Editor).unwrap();
            assert_eq!(row.manifest.id, "org.bnix.editor");
            assert_eq!(row.manifest.version, Version(2, 0, 0));
            assert_eq!(row.manifest.category, "utilities");
            assert_eq!(row.manifest.license, "Preview fixture");
            assert_eq!(row.installed_version, Some(Version(1, 0, 0)));
            assert_eq!(
                install_status(row),
                "Installation unavailable: offline fixture"
            );
        })
        .unwrap();
    apps.text(App::Store, "ignored");
    apps.activate(App::Store, STORE_BACK);
    assert_eq!(apps.store.detail, None);
    assert_eq!(apps.store.query, "Editor");
    assert_eq!(apps.store.section, Section::Updates);
}

#[test]
fn external_appearance_sync_preserves_pending_drafts_and_focus() {
    let mut apps = Apps::new().unwrap();
    apps.sync_appearance(Mode::Light, true, true, WindowControls::Left);
    let applied = apps.applied_preferences();
    assert_eq!(applied.theme, PreferenceTheme::Light);
    assert_eq!(applied.locale, Locale::Ukrainian);
    assert!(applied.reduced_motion);
    assert!(apps.mode().is_none());
    apps.activate(App::Settings, Row::Scale as u8);
    let draft = apps.settings.panel.draft();
    apps.sync_appearance(Mode::Dark, false, false, WindowControls::Right);
    assert_eq!(apps.applied_preferences(), Preferences::default());
    let expected = Preferences {
        scale: draft.scale,
        ..Preferences::default()
    };
    assert_eq!(apps.settings.panel.draft(), expected);
    assert_eq!(apps.settings.panel.focused(), Row::Scale);
    apps.activate(App::Settings, Row::Apply as u8);
    assert_eq!(apps.applied_preferences(), expected);
    assert_eq!(apps.settings.panel.focused(), Row::Apply);
    assert!(matches!(apps.mode(), Some(Mode::Dark)));
}
