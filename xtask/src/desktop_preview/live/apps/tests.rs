use super::*;
use crate::desktop_preview::live::{Command, Overlay, Session, paint::Renderer};

fn files_button_point(session: &mut Session, action: u8) -> (u32, u32) {
    let id = session.windows[App::Files.offset()].unwrap().id;
    let window = session
        .scene
        .windows()
        .windows()
        .iter()
        .find(|window| window.id == id)
        .expect("Files window")
        .bounds;
    let button = session.action_maps[App::Files.offset()]
        .iter()
        .find(|target| target.action == action)
        .expect("painted Files action")
        .bounds;
    if window.width < super::super::APP_WIDTH {
        use crate::desktop_preview::live::{TITLEBAR_HEIGHT, arrangement::app_input};
        let x = (1..window.width - 1)
            .find(|&x| {
                app_input(window.width, x, TITLEBAR_HEIGHT)
                    .is_some_and(|(x, _)| x >= button.x as u32 + 8)
            })
            .expect("scaled Files control x");
        let y = (TITLEBAR_HEIGHT..window.height)
            .find(|&y| app_input(window.width, x, y).is_some_and(|(_, y)| y >= button.y as u32 + 8))
            .expect("scaled Files control y");
        return (window.x as u32 + x, window.y as u32 + y);
    }
    (
        (window.x + button.x + 8) as u32,
        (window.y + button.y + 8) as u32,
    )
}

#[test]
fn fixture_files_restores_history_filters_and_only_visible_selections() {
    let mut apps = Apps::new().unwrap();
    assert_eq!(apps.files.items().unwrap().len(), 3);
    apps.text(App::Files, "doc");
    apps.activate(App::Files, FILE_OPEN + 2);
    assert_eq!(apps.files.view().id, 2);
    assert!(apps.files.view().query.is_empty());
    apps.text(App::Files, "Note");
    apps.activate(App::Files, FILE_OPEN + 4);
    assert_eq!(
        apps.files
            .view()
            .selected
            .map(|identity| identity.entry.get()),
        Some(4)
    );
    apps.activate(App::Files, FILE_OPEN + 5);
    assert_eq!(
        apps.files
            .view()
            .selected
            .map(|identity| identity.entry.get()),
        Some(4)
    );

    apps.activate(App::Files, FILE_BACK);
    assert_eq!(apps.files.history().current().as_str(), "/");
    assert_eq!(apps.files.view().query, "doc");
    assert!(apps.files.view().selected.is_none());
    apps.activate(App::Files, FILE_FORWARD);
    assert_eq!(apps.files.history().current().as_str(), "/Documents");
    assert_eq!(apps.files.view().query, "Note");
    assert_eq!(
        apps.files
            .view()
            .selected
            .map(|identity| identity.entry.get()),
        Some(4)
    );

    apps.text(App::Files, "x");
    assert!(apps.files.view().selected.is_none());
    apps.activate(App::Files, FILE_OPEN + 4);
    assert!(apps.files.view().selected.is_none());
    apps.activate(App::Files, FILE_PARENT);
    assert_eq!(apps.files.history().current().as_str(), "/");
    assert!(apps.files.view().query.is_empty());
    apps.activate(App::Files, FILE_BACK);
    assert_eq!(apps.files.view().query, "Notex");
    apps.activate(App::Files, FILE_BACK);
    assert_eq!(apps.files.view().query, "doc");
    apps.activate(App::Files, FILE_OPEN + 2);
    assert!(
        apps.files
            .history()
            .target(FileDirection::Forward)
            .is_none()
    );
    assert!(apps.files.view().selected.is_none());
    assert!(apps.files.view().query.is_empty());
}

#[test]
fn rendered_files_history_controls_restore_the_confirmed_fixture_directory() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.event(Event::Text("Doc"))?;
    renderer.frame(&mut session)?;
    assert!(
        !session.action_maps[App::Files.offset()]
            .iter()
            .any(|target| target.action == FILE_BACK)
    );
    let (x, y) = files_button_point(&mut session, FILE_OPEN + 2);
    session.event(Event::Down(x, y))?;
    session.event(Event::Text("Note"))?;
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_BACK);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.view().query, "Doc");
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_FORWARD);
    session.event(Event::Down(x, y))?;
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    assert_eq!(session.apps.files.view().query, "Note");
    Ok(())
}

#[test]
fn files_tabs_keep_independent_filter_selection_and_navigation() -> crate::Result {
    let mut files = Files::new();
    files.key(Event::Text("doc"))?;
    files.key(Event::DownKey)?;
    let root_selected = files.view().selected;
    files.key(Event::Enter)?;
    files.key(Event::Text("Note"))?;
    files.key(Event::DownKey)?;
    files.key(Event::Enter)?;
    let note_selected = files.view().selected;
    assert_eq!(files.view().opened, note_selected);

    files.activate(FILE_TAB_NEW);
    assert_eq!(files.active_tab, 1);
    assert_eq!(files.history().current().as_str(), "/Documents");
    assert!(files.history().target(FileDirection::Back).is_none());
    assert!(files.view().query.is_empty());
    assert_eq!(files.view().selected, None);
    files.activate(FILE_PARENT);
    files.key(Event::Text("README"))?;

    files.activate(FILE_TAB_SELECT);
    assert_eq!(files.view().query, "Note");
    assert_eq!(files.view().selected, note_selected);
    assert_eq!(files.view().opened, note_selected);
    files.activate(FILE_BACK);
    assert_eq!(files.view().query, "doc");
    assert_eq!(files.view().selected, root_selected);
    assert!(files.history().target(FileDirection::Forward).is_some());

    files.activate(FILE_TAB_SELECT + 1);
    assert_eq!(files.view().query, "README");
    assert!(files.history().target(FileDirection::Forward).is_none());
    files.activate(FILE_BACK);
    assert_eq!(files.history().current().as_str(), "/Documents");
    assert!(files.view().query.is_empty());
    files.activate(FILE_FORWARD);
    assert_eq!(files.view().query, "README");

    files.activate(FILE_TAB_SELECT);
    files.activate(FILE_FORWARD);
    assert_eq!(files.view().query, "Note");
    assert_eq!(files.view().opened, note_selected);
    Ok(())
}

#[test]
fn files_tabs_enforce_capacity_and_restore_neighbor_focus_on_close() {
    let mut files = Files::new();
    files.activate(FILE_TAB_CLOSE);
    assert_eq!(files.active_tab, 0);
    assert_eq!(files.tabs.iter().flatten().count(), 1);
    for _ in 1..FILE_TAB_CAPACITY {
        files.activate(FILE_TAB_NEW);
    }
    assert_eq!(files.active_tab, 3);
    files.activate(FILE_TAB_NEW);
    assert_eq!(files.active_tab, 3);
    assert_eq!(files.tabs.iter().flatten().count(), FILE_TAB_CAPACITY);

    files.activate(FILE_TAB_SELECT);
    files.activate(FILE_TAB_CLOSE);
    assert_eq!(files.active_tab, 1);
    files.activate(FILE_TAB_SELECT);
    assert_eq!(files.active_tab, 1);
    files.activate(FILE_TAB_SELECT + 2);
    files.activate(FILE_TAB_CLOSE);
    assert_eq!(files.active_tab, 1);

    files.activate(FILE_TAB_NEW);
    assert_eq!(files.active_tab, 0);
    assert!(files.view().query.is_empty());
    assert!(files.history().target(FileDirection::Back).is_none());
}

#[test]
fn rendered_files_tabs_route_clicks_only_to_visible_app_controls() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);
    assert!(
        session.action_maps[App::Files.offset()]
            .iter()
            .all(|target| target.action != FILE_TAB_CLOSE)
    );

    session.command(Command::Overlay(Overlay::Controls))?;
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 1);
    session.command(Command::Overlay(Overlay::Lock))?;
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 1);
    session.command(Command::Dismiss)?;

    session.uk = true;
    renderer.frame(&mut session)?;
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 1);
    session.event(Event::Text("new filter"))?;
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT);
    session.event(Event::Down(x, y))?;
    assert!(session.apps.files.view().query.is_empty());
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT + 1);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.view().query, "new filter");
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_CLOSE);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 0);
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 1);
    Ok(())
}

#[test]
fn files_rejects_stale_close_and_tab_switch_before_repainting() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    for _ in 0..2 {
        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);
        session.event(Event::Down(x, y))?;
    }
    assert_eq!(session.apps.files.active_tab, 2);

    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_CLOSE);
    session.event(Event::Down(x, y))?;
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 1);
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 2);

    renderer.frame(&mut session)?;
    let (previous_x, previous_y) = files_button_point(&mut session, FILE_TAB_SELECT + 1);
    let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 2);
    session.event(Event::Down(previous_x, previous_y))?;
    assert_eq!(session.apps.files.active_tab, 2);

    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT + 2);
    session.event(Event::Down(previous_x, previous_y))?;
    assert_eq!(session.apps.files.active_tab, 1);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 1);

    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT + 2);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_tab, 2);
    Ok(())
}

#[test]
fn files_keyboard_transitions_retire_the_previous_pointer_targets() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.event(Event::DownKey)?;
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);

    session.event(Event::Enter)?;
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 1);

    renderer.frame(&mut session)?;
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.tabs.iter().flatten().count(), 2);
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    Ok(())
}

#[test]
fn files_sort_controls_keep_per_tab_sort_and_preserve_filtered_selection() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.event(Event::Text(".txt"))?;
    session.event(Event::DownKey)?;
    session.event(Event::Enter)?;
    let selected = session.apps.files.view().selected.unwrap();
    assert_eq!(selected.entry.get(), 6);
    let ordered_rows = |session: &Session| {
        session.action_maps[App::Files.offset()]
            .iter()
            .filter_map(|target| {
                (FILE_OPEN..=31)
                    .contains(&target.action)
                    .then_some(target.action)
            })
            .collect::<Vec<_>>()
    };
    renderer.frame(&mut session)?;
    assert_eq!(ordered_rows(&session), [FILE_OPEN + 6, FILE_OPEN + 3]);

    let (x, y) = files_button_point(&mut session, FILE_SORT_SIZE);
    let (old_row_x, old_row_y) = files_button_point(&mut session, FILE_OPEN + 3);
    session.event(Event::Down(x, y))?;
    // The old second row has moved. The old click must not select either entry.
    session.event(Event::Down(old_row_x, old_row_y))?;
    assert_eq!(session.apps.files.view().opened, Some(selected));
    assert_eq!(session.apps.files.view().selected, Some(selected));
    assert_eq!(session.apps.files.active_pane().sort, FileSort::Size);
    renderer.frame(&mut session)?;
    assert_eq!(ordered_rows(&session), [FILE_OPEN + 3, FILE_OPEN + 6]);

    let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_pane().sort, FileSort::Name);
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT);
    session.event(Event::Down(x, y))?;
    assert_eq!(session.apps.files.active_pane().sort, FileSort::Size);
    assert_eq!(session.apps.files.view().opened, Some(selected));
    assert_eq!(session.apps.files.view().query, ".txt");

    session.apps.files.change_directory(2);
    assert_eq!(session.apps.files.active_pane().sort, FileSort::Size);
    session.apps.files.activate(FILE_BACK);
    assert_eq!(session.apps.files.active_pane().sort, FileSort::Size);
    assert_eq!(session.apps.files.view().selected, Some(selected));
    Ok(())
}

#[test]
fn files_sort_labels_fit_inter_at_supported_preview_scales() {
    use bnix_text_layout::{Align, Face, Options, Overflow};

    let face = Face::from_bytes(include_bytes!(
        "../../../../../assets/fonts/Inter-Regular.ttf"
    ))
    .unwrap();
    for scale in [2, 3] {
        for (_, width, _, _, english, ukrainian) in FILE_SORT_CONTROLS {
            let options = Options {
                pixels: (tokens::BUTTON.size * scale).div_ceil(2) as u16,
                width: ((width - 20) * scale / 2) as u16,
                line_height: (tokens::BUTTON.line_height * scale).div_ceil(2) as u16,
                max_lines: 1,
                align: Align::Start,
                overflow: Overflow::Clip,
            };
            for label in [english, ukrainian] {
                let layout = face.layout(label, options).unwrap();
                assert!(!layout.clipped, "{label} clipped at scale {scale}/2");
                assert_eq!(
                    layout.glyphs.len(),
                    label.chars().filter(|&ch| ch != ' ').count()
                );
            }
        }
    }
}

#[test]
fn files_chrome_labels_fit_both_locales_at_supported_preview_scales() {
    use bnix_text_layout::{Align, Face, Options, Overflow};

    let face = Face::from_bytes(include_bytes!(
        "../../../../../assets/fonts/Inter-Regular.ttf"
    ))
    .unwrap();
    for (chrome, uk) in [(&FILE_CHROME_EN, false), (&FILE_CHROME_UK, true)] {
        let location = format!("{} \u{b7} /Documents", chrome.location);
        let file = format!("Welcome.txt   68 {}", chrome.bytes);
        let left = format!("{} \u{b7} /Documents", chrome.left);
        let right = format!("{} \u{b7} /Documents", chrome.right);
        let view_labels = FILE_VIEW_CONTROLS.map(|(_, _, en, uk_label)| {
            (
                if uk { uk_label } else { en },
                FILE_VIEW_WIDTH - 20,
                tokens::BUTTON,
            )
        });
        for (label, width, style) in [
            (location.as_str(), 310, tokens::BUTTON),
            (chrome.location_go, 76, tokens::BUTTON),
            (chrome.location_cancel, 76, tokens::BUTTON),
            (chrome.location_hint, 346, tokens::CAPTION),
            (chrome.location_invalid, 346, tokens::CAPTION),
            (chrome.location_long, 346, tokens::CAPTION),
            (chrome.location_missing, 346, tokens::CAPTION),
            (chrome.back, 76, tokens::BUTTON),
            (chrome.forward, 76, tokens::BUTTON),
            (chrome.parent, 76, tokens::BUTTON),
            (chrome.filter, 388, tokens::BODY),
            (chrome.clear, 62, tokens::BUTTON),
            (chrome.empty, 340, tokens::BODY),
            (chrome.keyboard, 346, tokens::CAPTION),
            (chrome.pane_keyboard, 346, tokens::CAPTION),
            (file.as_str(), 326, tokens::BUTTON),
            (chrome.split, 112, tokens::BUTTON),
            (chrome.single, 112, tokens::BUTTON),
            (left.as_str(), 326, tokens::BUTTON),
            (right.as_str(), 326, tokens::BUTTON),
        ]
        .into_iter()
        .chain(view_labels)
        {
            for scale in [2, 3] {
                let layout = face
                    .layout(
                        label,
                        Options {
                            pixels: (style.size * scale).div_ceil(2) as u16,
                            width: (width * scale / 2) as u16,
                            line_height: (style.line_height * scale).div_ceil(2) as u16,
                            max_lines: 1,
                            align: Align::Start,
                            overflow: Overflow::Clip,
                        },
                    )
                    .unwrap();
                assert!(!layout.clipped, "{label} clipped at scale {scale}/2");
                assert_eq!(
                    layout.glyphs.len(),
                    label.chars().filter(|&ch| ch != ' ').count()
                );
            }
        }
    }
}

#[test]
fn files_tiles_share_order_selection_and_activation_with_list_at_both_sizes() -> crate::Result {
    for compact in [false, true] {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Files)?;
        if compact {
            session.event(Event::SnapRight)?;
        }
        session.event(Event::Text(".txt"))?;
        session.event(Event::DownKey)?;
        let first = session.apps.files.view().selected.unwrap();
        assert_eq!(first.entry.get(), 6);
        renderer.frame(&mut session)?;
        let (old_x, old_y) = files_button_point(&mut session, FILE_OPEN + 3);
        let (x, y) = files_button_point(&mut session, FILE_VIEW_TILES);
        session.event(Event::Down(x, y))?;
        session.event(Event::Down(old_x, old_y))?;
        assert_eq!(session.apps.files.active_pane().view, FileView::Tiles);
        assert_eq!(session.apps.files.view().selected, Some(first));

        renderer.frame(&mut session)?;
        let (first_x, first_y) = files_button_point(&mut session, FILE_OPEN + 6);
        let (second_x, second_y) = files_button_point(&mut session, FILE_OPEN + 3);
        assert!(first_x < second_x);
        assert_eq!(first_y, second_y);
        session.event(Event::DownKey)?;
        session.event(Event::Enter)?;
        let second = session.apps.files.view().opened.unwrap();
        assert_eq!(second.entry.get(), 3);

        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_VIEW_LIST);
        session.event(Event::Down(x, y))?;
        assert_eq!(session.apps.files.view().opened, Some(second));
        assert_eq!(session.apps.files.active_pane().view, FileView::List);

        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_VIEW_TILES);
        session.event(Event::Down(x, y))?;
        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_TAB_NEW);
        session.event(Event::Down(x, y))?;
        assert_eq!(session.apps.files.active_pane().view, FileView::List);
        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_TAB_SELECT);
        session.event(Event::Down(x, y))?;
        assert_eq!(session.apps.files.active_pane().view, FileView::Tiles);
        assert_eq!(session.apps.files.view().opened, Some(second));
        renderer.frame(&mut session)?;
        let (x, y) = files_button_point(&mut session, FILE_OPEN + 6);
        session.event(Event::Down(x, y))?;
        assert_eq!(session.apps.files.view().opened, Some(first));
    }
    Ok(())
}

#[test]
fn files_split_panes_hold_independent_paths_and_retire_stale_targets() -> crate::Result {
    for compact in [false, true] {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Files)?;
        if compact {
            session.uk = true;
            session.event(Event::SnapRight)?;
        }
        let click = |session: &mut Session, action| {
            let (x, y) = files_button_point(session, action);
            session.event(Event::Down(x, y))
        };

        session.event(Event::Text("Doc"))?;
        session.event(Event::DownKey)?;
        session.event(Event::Enter)?;
        session.event(Event::Text("Note"))?;
        session.event(Event::DownKey)?;
        session.event(Event::Enter)?;
        renderer.frame(&mut session)?;
        click(&mut session, FILE_VIEW_TILES)?;
        renderer.frame(&mut session)?;
        click(&mut session, FILE_SPLIT)?;
        assert!(session.apps.files.active_tab().split);
        assert_eq!(session.apps.files.active_pane().view, FileView::Tiles);
        assert!(!session.apps.files.active_tab().right_has_focus);
        assert!(session.action_maps[App::Files.offset()].is_empty());

        renderer.frame(&mut session)?;
        let (old_left_x, old_left_y) = files_button_point(&mut session, FILE_OPEN + 4);
        click(&mut session, FILE_FOCUS_RIGHT)?;
        session.event(Event::Down(old_left_x, old_left_y))?;
        assert!(session.apps.files.active_tab().right_has_focus);
        assert_eq!(session.apps.files.active_pane().view, FileView::List);
        assert_eq!(
            session.apps.files.history().current().as_str(),
            "/Documents"
        );
        assert!(session.apps.files.view().query.is_empty());
        assert_eq!(session.apps.files.view().selected, None);
        assert!(
            session
                .apps
                .files
                .history()
                .target(FileDirection::Back)
                .is_none()
        );

        renderer.frame(&mut session)?;
        click(&mut session, FILE_PARENT)?;
        session.event(Event::Text("Wel"))?;
        session.event(Event::DownKey)?;
        session.event(Event::Enter)?;
        assert_eq!(session.apps.files.view().opened.unwrap().entry.get(), 3);
        renderer.frame(&mut session)?;
        click(&mut session, FILE_SORT_SIZE)?;
        renderer.frame(&mut session)?;
        let (old_right_x, old_right_y) = files_button_point(&mut session, FILE_OPEN + 3);
        assert!(
            session.action_maps[App::Files.offset()]
                .iter()
                .all(|target| target.action != FILE_OPEN + 4)
        );
        click(&mut session, FILE_FOCUS_LEFT)?;
        session.event(Event::Down(old_right_x, old_right_y))?;
        assert_eq!(session.apps.files.view().query, "Note");
        assert_eq!(session.apps.files.active_pane().view, FileView::Tiles);
        assert_eq!(session.apps.files.active_pane().sort, FileSort::Name);
        assert_eq!(session.apps.files.view().opened.unwrap().entry.get(), 4);
        assert!(
            session
                .apps
                .files
                .history()
                .target(FileDirection::Back)
                .is_some()
        );

        renderer.frame(&mut session)?;
        click(&mut session, FILE_FOCUS_RIGHT)?;
        renderer.frame(&mut session)?;
        let (focus_x, focus_y) = files_button_point(&mut session, FILE_FOCUS_RIGHT);
        click(&mut session, FILE_SPLIT)?;
        session.event(Event::Down(focus_x, focus_y))?;
        assert!(!session.apps.files.active_tab().split);
        assert_eq!(session.apps.files.view().query, "Note");
        renderer.frame(&mut session)?;
        click(&mut session, FILE_SPLIT)?;
        renderer.frame(&mut session)?;
        click(&mut session, FILE_FOCUS_RIGHT)?;
        assert_eq!(session.apps.files.view().query, "Wel");
        assert_eq!(session.apps.files.active_pane().view, FileView::List);
        assert_eq!(session.apps.files.active_pane().sort, FileSort::Size);
        assert_eq!(session.apps.files.view().opened.unwrap().entry.get(), 3);
        assert!(
            session
                .apps
                .files
                .history()
                .target(FileDirection::Back)
                .is_some()
        );

        renderer.frame(&mut session)?;
        let (focus_x, focus_y) = files_button_point(&mut session, FILE_FOCUS_LEFT);
        click(&mut session, FILE_TAB_NEW)?;
        session.event(Event::Down(focus_x, focus_y))?;
        assert!(!session.apps.files.active_tab().split);
        assert!(session.apps.files.view().query.is_empty());
        renderer.frame(&mut session)?;
        click(&mut session, FILE_TAB_SELECT)?;
        assert!(session.apps.files.active_tab().right_has_focus);
        assert_eq!(session.apps.files.view().query, "Wel");
    }
    Ok(())
}

#[test]
fn files_split_claims_tab_only_while_active_and_retires_stale_pane_targets() -> crate::Result {
    use crate::desktop_preview::live::KeyboardOwner;
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.event(Event::Text("Welcome"))?;
    let tab = |backward| Event::FocusTab { backward };
    assert!(matches!(session.keyboard_owner(), KeyboardOwner::Unclaimed));
    session.event(tab(false))?;
    assert!(!session.apps.files.active_tab().right_has_focus);
    assert_eq!(session.apps.files.view().query, "Welcome");

    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_SPLIT);
    session.event(Event::Down(x, y))?;
    assert!(matches!(
        session.keyboard_owner(),
        KeyboardOwner::FilesPaneTab
    ));
    renderer.frame(&mut session)?;
    let (old_x, old_y) = files_button_point(&mut session, FILE_OPEN + 3);
    session.event(tab(false))?;
    assert!(session.action_maps[App::Files.offset()].is_empty());
    session.event(Event::Down(old_x, old_y))?;
    assert!(session.apps.files.active_tab().right_has_focus);
    assert_eq!(session.apps.files.view().opened, None);

    session.event(Event::Text("Doc"))?;
    session.event(Event::DownKey)?;
    session.event(Event::Enter)?;
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    session.event(tab(true))?;
    assert!(!session.apps.files.active_tab().right_has_focus);
    assert_eq!(session.apps.files.view().query, "Welcome");
    session.event(tab(true))?;
    assert!(session.apps.files.active_tab().right_has_focus);
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );

    for overlay in [Overlay::Controls, Overlay::Lock] {
        session.command(Command::Overlay(overlay))?;
        assert!(matches!(session.keyboard_owner(), KeyboardOwner::Unclaimed));
        session.event(tab(false))?;
        assert!(session.apps.files.active_tab().right_has_focus);
    }
    session.command(Command::Dismiss)?;
    session.launch(App::Editor)?;
    session.apps.begin_editor_find();
    assert!(matches!(session.keyboard_owner(), KeyboardOwner::FindTab));
    session.event(tab(false))?;
    assert!(session.apps.files.active_tab().right_has_focus);
    session.launch(App::Terminal)?;
    assert!(matches!(
        session.keyboard_owner(),
        KeyboardOwner::TerminalPaging
    ));
    session.event(tab(false))?;
    assert!(session.apps.files.active_tab().right_has_focus);

    session.launch(App::Files)?;
    renderer.frame(&mut session)?;
    let (x, y) = files_button_point(&mut session, FILE_SPLIT);
    session.event(Event::Down(x, y))?;
    assert!(matches!(session.keyboard_owner(), KeyboardOwner::Unclaimed));
    session.event(tab(true))?;
    assert!(!session.apps.files.active_tab().right_has_focus);
    assert_eq!(session.apps.files.view().query, "Welcome");
    Ok(())
}

#[test]
fn files_location_admits_only_canonical_fixture_directories_and_keeps_failed_view() -> crate::Result
{
    let mut files = Files::new();
    files.key(Event::Text("Welcome"))?;
    files.key(Event::DownKey)?;
    files.key(Event::Enter)?;
    let selected = files.view().selected.unwrap();

    for (text, error) in [
        ("Documents", LocationIssue::InvalidPath),
        ("/../Documents", LocationIssue::InvalidPath),
        ("/documents", LocationIssue::Unavailable),
        ("/Welcome.txt", LocationIssue::Unavailable),
        ("/Documents/\u{0}", LocationIssue::RejectedInput),
    ] {
        files.activate(FILE_LOCATION_EDIT);
        files.key(Event::Text(text))?;
        files.key(Event::Enter)?;
        assert_eq!(
            files.active_pane().location.as_ref().unwrap().issue(),
            Some(error)
        );
        assert_eq!(files.history().current().as_str(), "/");
        assert!(files.history().target(FileDirection::Back).is_none());
        assert_eq!(files.view().query, "Welcome");
        assert_eq!(files.view().opened, Some(selected));
    }

    files.activate(FILE_LOCATION_EDIT);
    let unicode = "\u{1f680}".repeat(bnix_files_path::MAX_PATH_BYTES / 4);
    files.key(Event::Text("/Documents"))?;
    files.key(Event::Text(&unicode))?;
    assert_eq!(
        files.active_pane().location.as_ref().unwrap().draft(),
        "/Documents"
    );
    files.key(Event::Enter)?;
    assert_eq!(
        files.active_pane().location.as_ref().unwrap().issue(),
        Some(LocationIssue::TooLong)
    );
    assert_eq!(files.history().current().as_str(), "/");

    files.activate(FILE_LOCATION_EDIT);
    files.key(Event::Text("//Documents/./"))?;
    files.key(Event::Enter)?;
    assert!(files.active_pane().location.is_none());
    assert_eq!(files.history().current().as_str(), "/Documents");
    assert!(files.view().query.is_empty());
    files.key(Event::Text("Note"))?;
    files.activate(FILE_LOCATION_EDIT);
    files.key(Event::Enter)?;
    assert_eq!(files.view().query, "Note");
    files.activate(FILE_BACK);
    assert_eq!(files.history().current().as_str(), "/");
    assert_eq!(files.view().query, "Welcome");
    assert_eq!(files.view().opened, Some(selected));
    assert!(files.history().target(FileDirection::Back).is_none());
    Ok(())
}

#[test]
fn rendered_files_location_routes_text_cancel_and_history_to_active_pane() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    renderer.frame(&mut session)?;
    let click = |session: &mut Session, action| {
        let (x, y) = files_button_point(session, action);
        session.event(Event::Down(x, y))
    };
    click(&mut session, FILE_LOCATION_EDIT)?;
    assert!(session.action_maps[App::Files.offset()].is_empty());
    session.event(Event::Text("/Documents"))?;
    renderer.frame(&mut session)?;
    let (stale_x, stale_y) = files_button_point(&mut session, FILE_LOCATION_GO);
    session.event(Event::Escape)?;
    assert!(session.apps.files.active_pane().location.is_none());
    session.event(Event::Down(stale_x, stale_y))?;
    assert_eq!(session.apps.files.history().current().as_str(), "/");

    renderer.frame(&mut session)?;
    click(&mut session, FILE_SPLIT)?;
    renderer.frame(&mut session)?;
    click(&mut session, FILE_LOCATION_EDIT)?;
    session.event(Event::Text("/Documents"))?;
    session.event(Event::FocusTab { backward: false })?;
    assert!(session.apps.files.active_tab().right_has_focus);
    assert!(session.apps.files.active_tab().left.location.is_none());
    assert_eq!(session.apps.files.history().current().as_str(), "/");

    renderer.frame(&mut session)?;
    click(&mut session, FILE_LOCATION_EDIT)?;
    session.event(Event::Text("/Documents"))?;
    renderer.frame(&mut session)?;
    click(&mut session, FILE_LOCATION_GO)?;
    assert!(session.apps.files.active_tab().right_has_focus);
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    assert!(session.apps.files.active_pane().location.is_none());
    session.event(Event::FocusTab { backward: true })?;
    assert_eq!(session.apps.files.history().current().as_str(), "/");
    assert!(
        session
            .apps
            .files
            .history()
            .target(FileDirection::Back)
            .is_none()
    );
    Ok(())
}

#[test]
fn files_keys_select_visible_identities_before_explicit_open_and_restore_history() -> crate::Result
{
    let mut apps = Apps::new()?;
    apps.files_key(Event::Enter)?;
    assert_eq!(apps.files.view().id, 1);
    apps.files_key(Event::Text("doc"))?;
    apps.files_key(Event::DownKey)?;
    let docs = apps.files.view().selected.unwrap();
    assert_eq!(docs.entry.get(), 2);
    assert_eq!(apps.files.view().id, 1);
    apps.files_key(Event::Enter)?;
    assert_eq!(apps.files.view().id, 2);
    assert!(apps.files.view().query.is_empty());

    apps.files_key(Event::DownKey)?;
    assert_eq!(apps.files.view().selected.unwrap().entry.get(), 4);
    assert_eq!(apps.files.view().opened, None);
    apps.files_key(Event::Enter)?;
    assert_eq!(apps.files.view().opened.unwrap().entry.get(), 4);
    apps.files_key(Event::DownKey)?;
    apps.files_key(Event::DownKey)?;
    assert_eq!(apps.files.view().selected.unwrap().entry.get(), 5);
    assert_eq!(apps.files.view().opened, None);
    apps.files_key(Event::UpKey)?;
    apps.files_key(Event::UpKey)?;
    assert_eq!(apps.files.view().selected.unwrap().entry.get(), 4);

    apps.files_key(Event::Text("Read"))?;
    assert_eq!(apps.files.view().selected, None);
    let state = apps.files.history_mut().current_state_mut();
    state.selected = Some(Identity {
        directory: nonzero(2),
        entry: nonzero(5),
        generation: nonzero(2),
    });
    apps.files_key(Event::Enter)?;
    assert_eq!(apps.files.view().opened, None);
    assert_eq!(apps.files.view().selected, None);
    apps.files_key(Event::UpKey)?;
    apps.files_key(Event::Enter)?;
    assert_eq!(apps.files.view().opened.unwrap().entry.get(), 5);
    apps.activate(App::Files, FILE_BACK);
    assert_eq!(apps.files.view().selected, Some(docs));
    assert_eq!(apps.files.view().query, "doc");
    apps.activate(App::Files, FILE_FORWARD);
    assert_eq!(apps.files.view().query, "Read");
    assert_eq!(apps.files.view().opened.unwrap().entry.get(), 5);
    Ok(())
}

#[test]
fn files_keyboard_commands_only_reach_the_focused_uncovered_app() -> crate::Result {
    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Files)?;
    session.event(Event::DownKey)?;
    renderer.frame(&mut session)?;
    let selected = session.apps.files.view().selected.unwrap();
    assert_eq!(selected.entry.get(), 2);
    assert_eq!(session.apps.files.view().id, 1);

    session.command(Command::Overlay(Overlay::Controls))?;
    session.event(Event::DownKey)?;
    session.event(Event::Enter)?;
    assert_eq!(session.apps.files.view().selected, Some(selected));
    assert_eq!(session.apps.files.view().id, 1);
    session.command(Command::Overlay(Overlay::Lock))?;
    session.event(Event::Text("invisible"))?;
    session.event(Event::Enter)?;
    assert_eq!(session.apps.files.view().selected, Some(selected));
    assert!(session.apps.files.view().query.is_empty());

    session.command(Command::Dismiss)?;
    session.launch(App::Terminal)?;
    session.event(Event::UpKey)?;
    session.event(Event::Enter)?;
    assert_eq!(session.apps.files.view().selected, Some(selected));
    assert_eq!(session.apps.files.view().id, 1);

    session.launch(App::Files)?;
    session.event(Event::Enter)?;
    assert_eq!(
        session.apps.files.history().current().as_str(),
        "/Documents"
    );
    assert_eq!(session.apps.files.view().selected, None);
    Ok(())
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

#[test]
fn rendered_terminal_browses_retained_output_and_keeps_live_draft() -> crate::Result {
    use crate::desktop_preview::live::{Session, paint::Renderer};

    fn click(session: &mut Session, action: u8) -> crate::Result {
        let id = session.windows[App::Terminal.offset()].unwrap().id;
        let window = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == id)
            .expect("Terminal window")
            .bounds;
        let button = session.action_maps[App::Terminal.offset()]
            .iter()
            .find(|target| target.action == action)
            .expect("painted Terminal action")
            .bounds;
        session.event(Event::Down(
            (window.x + button.x + 8) as u32,
            (window.y + button.y + 8) as u32,
        ))
    }

    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Terminal)?;
    for command in [
        "echo first",
        "echo 2",
        "echo 3",
        "echo 4",
        "echo 5",
        "echo 6",
        "echo 7",
    ] {
        session.event(Event::Text(command))?;
        session.event(Event::Enter)?;
    }
    session.event(Event::Text("unsubmitted draft"))?;
    renderer.frame(&mut session)?;
    click(&mut session, TERM_SCROLL_EARLIER)?;
    let screen = &session.apps.terminal.screen;
    assert!(!screen.is_live());
    assert!(
        screen
            .row(0)
            .unwrap()
            .iter()
            .filter_map(|cell| cell.scalar)
            .collect::<String>()
            .starts_with("Host preview commands")
    );
    session.event(Event::Text("ignored"))?;
    session.event(Event::Backspace)?;
    session.event(Event::Enter)?;
    session.event(Event::UpKey)?;
    assert_eq!(session.apps.terminal.input.text(), "unsubmitted draft");
    renderer.frame(&mut session)?;
    assert!(
        !session.action_maps[App::Terminal.offset()]
            .iter()
            .any(|target| target.action == TERM_RUN)
    );
    click(&mut session, TERM_SCROLL_LIVE)?;
    assert!(session.apps.terminal.screen.is_live());
    assert_eq!(session.apps.terminal.input.text(), "unsubmitted draft");
    renderer.frame(&mut session)?;
    assert!(
        session.action_maps[App::Terminal.offset()]
            .iter()
            .any(|target| target.action == TERM_RUN)
    );
    Ok(())
}

#[test]
fn terminal_keyboard_pages_retained_output_without_changing_a_recalled_draft() -> crate::Result {
    use crate::desktop_preview::live::{Command, KeyboardOwner, Overlay, Session, paint::Renderer};

    let mut session = Session::new(Mode::Light, false)?;
    let mut renderer = Renderer::new()?;
    session.launch(App::Terminal)?;
    for index in 0..26 {
        session.event(Event::Text(&format!("echo row-{index:02}")))?;
        session.event(Event::Enter)?;
    }
    session.event(Event::Text("unsubmitted draft"))?;
    session.event(Event::UpKey)?;
    assert_eq!(session.apps.terminal.input.text(), "echo row-25");
    assert!(matches!(
        session.keyboard_owner(),
        KeyboardOwner::TerminalPaging
    ));

    renderer.frame(&mut session)?;
    assert!(!session.action_maps[App::Terminal.offset()].is_empty());
    let page = |earlier| Event::TerminalPage { earlier };
    let top_row = |session: &Session| {
        session
            .apps
            .terminal
            .screen
            .row(0)
            .unwrap()
            .iter()
            .filter_map(|cell| cell.scalar)
            .collect::<String>()
    };
    let live_top = top_row(&session);
    session.event(page(true))?;
    assert!(session.action_maps[App::Terminal.offset()].is_empty());
    assert_eq!(session.apps.terminal.screen.offset(), TERMINAL_ROWS);
    let older_row = top_row(&session);
    assert_ne!(live_top, older_row);
    session.apps.terminal.output("Concurrent output\r\n");
    assert_eq!(top_row(&session), older_row);

    let offset = session.apps.terminal.screen.offset();
    for overlay in [Overlay::Controls, Overlay::Lock] {
        session.command(Command::Overlay(overlay))?;
        assert!(matches!(session.keyboard_owner(), KeyboardOwner::Unclaimed));
        session.event(page(false))?;
        assert_eq!(session.apps.terminal.screen.offset(), offset);
    }
    session.command(Command::Dismiss)?;
    session.launch(App::Editor)?;
    session.apps.begin_editor_find();
    assert!(matches!(session.keyboard_owner(), KeyboardOwner::FindTab));
    session.event(page(false))?;
    assert_eq!(session.apps.terminal.screen.offset(), offset);
    session.launch(App::Terminal)?;

    while !session.apps.terminal.screen.is_live() {
        let offset = session.apps.terminal.screen.offset();
        session.event(page(false))?;
        assert!(session.apps.terminal.screen.offset() < offset);
    }
    assert_eq!(session.apps.terminal.input.text(), "echo row-25");
    let latest = (0..TERMINAL_ROWS).any(|row| {
        session
            .apps
            .terminal
            .screen
            .row(row)
            .unwrap()
            .iter()
            .filter_map(|cell| cell.scalar)
            .collect::<String>()
            == "Concurrent output"
    });
    assert!(latest);
    session.event(Event::DownKey)?;
    assert_eq!(session.apps.terminal.input.text(), "unsubmitted draft");
    Ok(())
}
