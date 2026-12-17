use super::*;
use crate::actions::EntryName;

fn nz(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

fn item(id: u64, name: &str, kind: Kind, hidden: bool, size_bytes: Option<u64>) -> ListedEntry {
    ListedEntry {
        entry: Entry {
            identity: Identity {
                directory: nz(1),
                entry: nz(id),
                generation: nz(1),
            },
            name: EntryName::parse(name.as_bytes()).unwrap(),
        },
        kind,
        hidden,
        size_bytes,
    }
}

#[test]
fn filters_english_and_ukrainian_names_without_allocating_rows() {
    let entries = [
        item(1, "ReadMe.txt", Kind::File, false, Some(2)),
        item(
            2,
            "\u{0407}\u{0436}\u{0430}.txt",
            Kind::File,
            false,
            Some(4),
        ),
        item(
            3,
            "\u{0457}\u{0436}\u{0430}.hidden",
            Kind::File,
            true,
            Some(8),
        ),
        item(4, "Read Documents", Kind::Directory, false, None),
    ];
    let source = DirectorySnapshot::new(nz(1), &entries).unwrap();
    let read = source
        .browse::<2>(Filter {
            query: " rEAd ",
            ..Filter::default()
        })
        .unwrap();
    assert!(
        read.entries()
            .map(|row| row.entry.identity.entry.get())
            .eq([4, 1])
    );
    let uk = source
        .browse::<2>(Filter {
            query: "\u{0457}\u{0416}",
            ..Filter::default()
        })
        .unwrap();
    assert!(
        uk.entries()
            .map(|row| row.entry.identity.entry.get())
            .eq([2])
    );
    let visible = source
        .browse::<2>(Filter {
            query: "\u{0407}\u{0436}",
            show_hidden: true,
            kind: Some(Kind::File),
            ..Filter::default()
        })
        .unwrap();
    assert!(
        visible
            .entries()
            .map(|row| row.entry.identity.entry.get())
            .eq([3, 2])
    );
}

#[test]
fn uses_deterministic_sort_and_resolves_selection_by_full_identity() {
    let entries = [
        item(1, "z", Kind::Directory, false, None),
        item(2, "alpha", Kind::File, false, Some(0)),
        item(3, "Alpha", Kind::File, false, Some(9)),
        item(4, "Beta", Kind::Other, false, None),
    ];
    let source = DirectorySnapshot::new(nz(1), &entries).unwrap();
    let name = source.browse::<4>(Filter::default()).unwrap();
    assert!(
        name.entries()
            .map(|row| row.entry.identity.entry.get())
            .eq([1, 3, 2, 4])
    );
    let selected = entries[2].entry.identity;
    assert_eq!(name.index_of(selected), Some(1));
    let sized = source
        .browse::<4>(Filter {
            directories_first: false,
            sort: Sort::Size,
            ..Filter::default()
        })
        .unwrap();
    assert!(
        sized
            .entries()
            .map(|row| row.entry.identity.entry.get())
            .eq([3, 2, 4, 1])
    );
    assert_eq!(sized.index_of(selected), Some(0));
    assert_eq!(
        sized.index_of(Identity {
            generation: nz(2),
            ..selected
        }),
        None
    );
}

#[test]
fn rejects_invalid_snapshots_and_browse_limits_before_yielding_rows() {
    let first = item(1, "file", Kind::File, false, Some(1));
    let mut second = item(1, "other", Kind::File, false, Some(2));
    second.entry.identity.generation = nz(2);
    assert_eq!(
        DirectorySnapshot::new(nz(1), &[first, second]).err(),
        Some(Error::DuplicateEntry)
    );
    assert_eq!(
        DirectorySnapshot::new(nz(2), &[first]).err(),
        Some(Error::WrongDirectory)
    );
    assert_eq!(
        DirectorySnapshot::new(nz(1), &[first, item(2, "file", Kind::File, false, None)]).err(),
        Some(Error::DuplicateName)
    );
    assert_eq!(
        DirectorySnapshot::new(nz(1), &[first; MAX_ENTRIES + 1]).err(),
        Some(Error::EntryLimit)
    );

    let entries = [first];
    let source = DirectorySnapshot::new(nz(1), &entries).unwrap();
    assert_eq!(
        source.browse::<0>(Filter::default()).err(),
        Some(Error::ResultCapacity)
    );
    assert_eq!(
        source
            .browse::<0>(Filter {
                query: "missing",
                ..Filter::default()
            })
            .unwrap()
            .entries()
            .len(),
        0
    );
    assert_eq!(
        source
            .browse::<1>(Filter {
                query: "ok\n",
                ..Filter::default()
            })
            .err(),
        Some(Error::Query)
    );
    let overlong = [b'a'; MAX_QUERY_BYTES + 1];
    assert_eq!(
        source
            .browse::<1>(Filter {
                query: core::str::from_utf8(&overlong).unwrap(),
                ..Filter::default()
            })
            .err(),
        Some(Error::Query)
    );
}
