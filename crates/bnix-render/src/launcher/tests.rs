use super::*;

fn id(key: u64) -> AppId {
    AppId::new(key).unwrap()
}

fn category(key: u16) -> CategoryId {
    CategoryId::new(key).unwrap()
}

fn app<'a>(key: u64, name: &'a str, category: Option<CategoryId>) -> App<'a> {
    App {
        id: id(key),
        name,
        category,
    }
}

#[test]
fn searches_localized_names_with_case_insensitive_unicode_and_real_order() {
    let system = category(1);
    let catalog = [
        app(7, "Terminal", Some(system)),
        app(
            8,
            "\u{41d}\u{430}\u{43b}\u{430}\u{448}\u{442}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f} \u{43c}\u{435}\u{440}\u{435}\u{436}\u{456}",
            Some(system),
        ),
        app(9, "\u{414}\u{43e}\u{432}\u{456}\u{434}\u{43a}\u{430}", None),
        app(
            10,
            "\u{41c}\u{435}\u{440}\u{435}\u{436}\u{456} \u{439} \u{43f}\u{440}\u{438}\u{441}\u{442}\u{440}\u{43e}\u{457}",
            None,
        ),
    ];
    let mut launcher = Launcher::new(&catalog).unwrap();
    launcher
        .set_query("  \u{41c}\u{415}\u{420}\u{415}\u{416}\u{406} ")
        .unwrap();
    assert_eq!(
        launcher.query(),
        "  \u{41c}\u{415}\u{420}\u{415}\u{416}\u{406} "
    );
    assert!(launcher.results().map(|app| app.id).eq([id(8), id(10)]));
    assert_eq!(launcher.selected(), Some(id(8)));
    assert_eq!(launcher.step(Direction::Next), Some(id(10)));
    assert_eq!(launcher.step(Direction::Next), Some(id(8)));
    assert_eq!(launcher.step(Direction::Previous), Some(id(10)));
    launcher.set_category(Some(system));
    assert!(launcher.results().map(|app| app.id).eq([id(8)]));
    assert_eq!(launcher.selected(), Some(id(8)));
    launcher.set_query("unknown").unwrap();
    assert_eq!(launcher.results().len(), 0);
    assert_eq!(launcher.selected(), None);
    assert_eq!(launcher.step(Direction::Next), None);
    assert_eq!(launcher.select(id(7)), Err(Error::NotInResults));
}

#[test]
fn selection_follows_the_same_id_across_query_tightening_and_reordering() {
    let tools = category(1);
    let old = [
        app(3, "Edit logs", Some(tools)),
        app(1, "Edit text", Some(tools)),
        app(5, "Terminal", None),
    ];
    let changed = [
        app(6, "Edit tables", Some(tools)),
        app(5, "Terminal", None),
        app(1, "Edit Text Editor", Some(tools)),
    ];
    let removed = [app(6, "Edit tables", Some(tools)), app(5, "Terminal", None)];
    let mut launcher = Launcher::new(&old).unwrap();
    launcher.select(id(1)).unwrap();
    launcher.set_category(Some(tools));
    launcher.set_query("EDIT").unwrap();
    assert_eq!(launcher.selected(), Some(id(1)));
    launcher.reconcile(&changed).unwrap();
    assert!(launcher.results().map(|app| app.id).eq([id(6), id(1)]));
    assert_eq!(launcher.selected(), Some(id(1)));
    launcher.set_query("text").unwrap();
    assert_eq!(launcher.selected(), Some(id(1)));
    launcher.set_query("EDIT").unwrap();
    launcher.reconcile(&removed).unwrap();
    assert_eq!(launcher.selected(), Some(id(6)));
}

#[test]
fn validates_zero_duplicate_and_controls_without_replacing_the_current_catalog() {
    assert_eq!(AppId::new(0), Err(Error::InvalidId));
    assert_eq!(CategoryId::new(0), Err(Error::InvalidCategory));
    assert_eq!(id(u64::MAX).get(), u64::MAX);
    let valid = [app(5, "Settings", None)];
    let bad = [app(5, "Settings", None), app(5, "Duplicate", None)];
    let bad_name = [app(6, "\u{1b}unsafe", None)];
    let empty_name = [app(6, "  ", None)];
    let mut launcher = Launcher::new(&valid).unwrap();
    launcher.set_query("set").unwrap();
    assert_eq!(launcher.reconcile(&bad), Err(Error::DuplicateId(id(5))));
    assert_eq!(
        launcher.reconcile(&bad_name),
        Err(Error::InvalidName(id(6)))
    );
    assert_eq!(
        launcher.reconcile(&empty_name),
        Err(Error::InvalidName(id(6)))
    );
    assert_eq!(launcher.set_query("set\n"), Err(Error::InvalidQuery));
    assert_eq!(launcher.query(), "set");
    assert!(launcher.results().map(|app| app.id).eq([id(5)]));
    assert_eq!(launcher.selected(), Some(id(5)));
}

#[test]
fn full_catalog_and_query_are_bounded_without_a_filler_result() {
    let entries: [App<'_>; MAX_APPLICATIONS] =
        core::array::from_fn(|i| app(i as u64 + 1, "App", None));
    let too_many = [app(1, "App", None); MAX_APPLICATIONS + 1];
    let long_name_bytes = [b'x'; MAX_NAME_BYTES + 1];
    let long_name = [app(
        1,
        core::str::from_utf8(&long_name_bytes).unwrap(),
        None,
    )];
    let query_bytes = [b'x'; MAX_QUERY_BYTES + 1];
    let query = core::str::from_utf8(&query_bytes).unwrap();
    let mut launcher = Launcher::new(&entries).unwrap();
    assert_eq!(launcher.results().len(), MAX_APPLICATIONS);
    assert_eq!(
        launcher.step(Direction::Previous),
        Some(id(MAX_APPLICATIONS as u64))
    );
    assert_eq!(launcher.reconcile(&too_many), Err(Error::Capacity));
    assert_eq!(
        launcher.reconcile(&long_name),
        Err(Error::InvalidName(id(1)))
    );
    assert_eq!(launcher.set_query(query), Err(Error::InvalidQuery));
    launcher.set_query(&query[..MAX_QUERY_BYTES]).unwrap();
    assert_eq!(launcher.results().len(), 0);
    assert_eq!(launcher.selected(), None);
    launcher.reconcile(&[]).unwrap();
    launcher.set_query("").unwrap();
    assert_eq!(launcher.results().len(), 0);
    assert_eq!(launcher.selected(), None);
}
