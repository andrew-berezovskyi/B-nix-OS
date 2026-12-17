use super::*;
use crate::panel::{Effect, Input, Panel};
use crate::{Preferences, Theme};

#[test]
fn localized_search_matches_ukrainian_and_preserves_authoritative_capability() {
    let translated = Labels {
        setting: "\u{041c}\u{0430}\u{0441}\u{0448}\u{0442}\u{0430}\u{0431}",
        category: "\u{0415}\u{043a}\u{0440}\u{0430}\u{043d}",
    };
    let results = search(
        " \u{041c}\u{0410}\u{0421}\u{0428} ",
        Some(Category::Display),
        Capabilities {
            scale: Availability::Available,
            ..Capabilities::default()
        },
        |setting| (setting == Setting::Scale).then_some(translated),
    )
    .unwrap();
    assert_eq!(results.rows().len(), 1);
    let row = results.rows().next().unwrap();
    assert_eq!(row.route.setting, Setting::Scale);
    assert_eq!(row.labels, translated);
    assert_eq!(row.availability, Availability::Available);
    assert_eq!(route_by_key(row.route.key), Some(row.route));
    let unavailable = search(
        "\u{0415}\u{041a}\u{0420}",
        None,
        Capabilities::default(),
        |setting| (setting == Setting::Scale).then_some(translated),
    )
    .unwrap();
    assert_eq!(
        unavailable.rows().next().unwrap().availability,
        Availability::MissingService
    );
}

#[test]
fn stable_route_focuses_the_existing_settings_panel() {
    let results = search("APPEARANCE.THEME", None, Capabilities::default(), |_| None).unwrap();
    let route = results.rows().next().unwrap().route;
    assert_eq!(route.row, Row::Theme);
    assert!(route_by_key("appearance.nonexistent").is_none());
    let mut panel = Panel::new(Preferences::default());
    panel.focus(Row::Discard);
    panel.focus(route.row);
    let effect = panel.handle(Input::Increase, |_| -> Result<(), ()> {
        panic!("draft must not submit")
    });
    assert_eq!(effect, Ok(Effect::DraftChanged));
    assert_eq!(panel.focused(), Row::Theme);
    assert_eq!(panel.draft().theme, Theme::HighContrast);
}

#[test]
fn validates_queries_and_falls_back_per_label_without_inventing_entries() {
    let long_label = [b'a'; MAX_LABEL_BYTES + 1];
    let translated = Labels {
        setting: core::str::from_utf8(&long_label).unwrap(),
        category: "Display area",
    };
    let results = search(
        "display",
        Some(Category::Display),
        Capabilities::default(),
        |_| Some(translated),
    )
    .unwrap();
    let row = results.rows().next().unwrap();
    assert_eq!(row.labels.setting, "Display scale");
    assert_eq!(row.labels.category, "Display area");
    let all = search("", None, Capabilities::default(), |_| {
        Some(Labels {
            setting: "",
            category: "bad\nlabel",
        })
    })
    .unwrap();
    assert!(
        all.rows()
            .map(|row| row.route.setting)
            .eq(ROUTES.map(|route| route.setting))
    );
    assert!(all.rows().all(|row| row.labels == row.route.english));
    assert!(
        search("format disk", None, Capabilities::default(), |_| None)
            .unwrap()
            .rows()
            .next()
            .is_none()
    );
    let excessive = [b'a'; MAX_QUERY_BYTES + 1];
    assert_eq!(
        search(
            core::str::from_utf8(&excessive).unwrap(),
            None,
            Capabilities::default(),
            |_| None
        )
        .err(),
        Some(InvalidQuery)
    );
    assert_eq!(
        search("theme\n", None, Capabilities::default(), |_| None).err(),
        Some(InvalidQuery)
    );
}
