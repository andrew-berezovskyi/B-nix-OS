use super::*;

fn local(panel: &mut Panel, input: Input) -> Effect {
    panel
        .handle(input, |_| -> Result<(), ()> {
            panic!("unexpected backend write")
        })
        .unwrap()
}

#[test]
fn keyboard_focus_wraps_and_buttons_require_explicit_activation() {
    let mut panel = Panel::new(Preferences::default());
    assert_eq!(panel.focused(), Row::Theme);
    assert_eq!(local(&mut panel, Input::Previous), Effect::FocusChanged);
    assert_eq!(panel.focused(), Row::Discard);
    assert_eq!(local(&mut panel, Input::Activate), Effect::None);
    assert_eq!(local(&mut panel, Input::Next), Effect::FocusChanged);
    assert_eq!(panel.focused(), Row::Theme);
    for row in [
        Row::Locale,
        Row::Scale,
        Row::ReducedMotion,
        Row::WindowControls,
        Row::Apply,
    ] {
        assert_eq!(local(&mut panel, Input::Next), Effect::FocusChanged);
        assert_eq!(panel.focused(), row);
    }
    assert_eq!(local(&mut panel, Input::Increase), Effect::None);
    assert_eq!(local(&mut panel, Input::Activate), Effect::None);
    assert!(!panel.is_modified());
}

#[test]
fn cycles_theme_locale_and_reduced_motion_without_applying() {
    let original = Preferences::default();
    let mut panel = Panel::new(original);
    assert_eq!(local(&mut panel, Input::Increase), Effect::DraftChanged);
    assert_eq!(panel.draft().theme, Theme::HighContrast);
    local(&mut panel, Input::Activate);
    assert_eq!(panel.draft().theme, Theme::Light);
    local(&mut panel, Input::Decrease);
    assert_eq!(panel.draft().theme, Theme::HighContrast);
    panel.focus(Row::Locale);
    assert_eq!(local(&mut panel, Input::Decrease), Effect::DraftChanged);
    assert_eq!(panel.draft().locale, Locale::Ukrainian);
    panel.focus(Row::ReducedMotion);
    assert_eq!(local(&mut panel, Input::Activate), Effect::DraftChanged);
    assert!(panel.draft().reduced_motion);
    assert_eq!(panel.applied(), original);
    panel.focus(Row::Discard);
    assert_eq!(local(&mut panel, Input::Activate), Effect::Discarded);
    assert_eq!(panel.draft(), original);
}

#[test]
fn scale_moves_to_strictly_adjacent_presets_and_stops_at_endpoints() {
    let original = Preferences {
        scale: Scale::new(11, 8).unwrap(),
        ..Preferences::default()
    };
    let mut panel = Panel::new(original);
    panel.focus(Row::Scale);
    assert_eq!(local(&mut panel, Input::Decrease), Effect::DraftChanged);
    assert_eq!(panel.draft().scale.ratio(), (5, 4));
    local(&mut panel, Input::Decrease);
    assert_eq!(panel.draft().scale.ratio(), (1, 1));
    assert_eq!(local(&mut panel, Input::Decrease), Effect::None);

    let mut panel = Panel::new(original);
    panel.focus(Row::Scale);
    assert_eq!(local(&mut panel, Input::Increase), Effect::DraftChanged);
    assert_eq!(panel.draft().scale.ratio(), (3, 2));
    local(&mut panel, Input::Activate);
    assert_eq!(panel.draft().scale.ratio(), (7, 4));
    local(&mut panel, Input::Increase);
    assert_eq!(panel.draft().scale.ratio(), (2, 1));
    assert_eq!(local(&mut panel, Input::Increase), Effect::None);
}

#[test]
fn window_controls_survive_reload_only_after_acknowledged_apply() {
    let mut panel = Panel::new(Preferences::default());
    panel.focus(Row::WindowControls);
    assert_eq!(local(&mut panel, Input::Activate), Effect::DraftChanged);
    panel.focus(Row::Apply);
    assert_eq!(
        panel.handle(Input::Activate, |_| Err("storage unavailable")),
        Err("storage unavailable")
    );
    assert_eq!(panel.applied().window_controls, WindowControls::Right);
    assert_eq!(panel.draft().window_controls, WindowControls::Left);

    let mut saved = None;
    let applied = panel.handle(Input::Activate, |bytes| {
        saved = Some(*bytes);
        Ok::<_, core::convert::Infallible>(())
    });
    assert_eq!(applied, Ok(Effect::Applied));
    let reloaded = Preferences::decode(&saved.unwrap()).unwrap();
    assert_eq!(reloaded, panel.applied());
    assert_eq!(reloaded.window_controls, WindowControls::Left);
}

#[test]
fn apply_submits_canonical_bytes_and_failure_keeps_focus_and_retryable_draft() {
    let original = Preferences::default();
    let mut panel = Panel::new(original);
    local(&mut panel, Input::Decrease);
    panel.focus(Row::Apply);
    let expected = *b"BNXP\x02\x00\x10\x00\x00\x00\x00\x00\x01\x00\x01\x00";
    assert_eq!(
        panel.handle(Input::Activate, |record| {
            assert_eq!(record, &expected);
            Err("backend unavailable")
        }),
        Err("backend unavailable")
    );
    assert_eq!(panel.focused(), Row::Apply);
    assert_eq!(panel.applied(), original);
    assert_eq!(panel.draft().theme, Theme::Light);
    assert!(panel.is_modified());
    let result: Result<_, ()> = panel.handle(Input::Activate, |record| {
        assert_eq!(record, &expected);
        Ok(())
    });
    assert_eq!(result, Ok(Effect::Applied));
    assert_eq!(panel.applied(), panel.draft());
    assert!(!panel.is_modified());
}
