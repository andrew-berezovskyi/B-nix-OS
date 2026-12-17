//! Interactive host preview app state, using bounded portable app models.

use std::{convert::Infallible, num::NonZeroU64};

use bnix_files_path::{
    AbsolutePath,
    actions::{Entry, EntryName, Identity},
    listing::{
        DirectorySnapshot, Filter as FileFilter, Kind, ListedEntry, Listing,
        MAX_QUERY_BYTES as FILE_QUERY_BYTES, Sort as FileSort,
    },
    navigation::{Direction as FileDirection, Navigation},
};
use bnix_package::{
    Architecture, Manifest, Scope, Version,
    catalog_snapshot::Snapshot,
    installed_graph::Target,
    store::{
        Availability, Catalog, Filter as StoreFilter, Language, Results as StoreResults,
        Row as StoreRow, Section, Sort,
    },
    update::{Channel, Coverage},
};
use bnix_preferences::{
    Locale, Preferences, Theme as PreferenceTheme, WindowControls,
    panel::{Effect, Input, Panel, ROWS, Row},
};
use bnix_terminal_model::{
    Decoder, Direction,
    history::CommandLine,
    scrollback::{Browse, Scrollback},
};
use bnix_ui_theme::{Mode, tokens};

use super::{App, Event, Ui};

mod calculator;
mod editor;
mod files_location;
mod monitor;

use self::{
    calculator::Calculator,
    editor::Editor,
    files_location::{Issue as LocationIssue, LocationEdit},
    monitor::Monitor,
};

const FILE_BACK: u8 = 1;
pub(super) const FILE_CLEAR: u8 = 2;
const FILE_FORWARD: u8 = 3;
const FILE_PARENT: u8 = 4;
const FILE_TAB_NEW: u8 = 5;
const FILE_TAB_CLOSE: u8 = 6;
const FILE_TAB_SELECT: u8 = 7;
const FILE_TAB_CAPACITY: usize = 4;
const FILE_TAB_LAST: u8 = FILE_TAB_SELECT + FILE_TAB_CAPACITY as u8 - 1;
const FILE_SORT_NAME: u8 = 11;
const FILE_SORT_SIZE: u8 = 12;
const FILE_SORT_CONTROLS: [(u32, u32, u8, FileSort, &str, &str); 2] = [
    (
        532,
        106,
        FILE_SORT_NAME,
        FileSort::Name,
        "By name",
        "\u{417}\u{430} \u{43d}\u{430}\u{437}\u{432}\u{43e}\u{44e}",
    ),
    (
        644,
        116,
        FILE_SORT_SIZE,
        FileSort::Size,
        "By size",
        "\u{417}\u{430} \u{440}\u{43e}\u{437}\u{43c}\u{456}\u{440}\u{43e}\u{43c}",
    ),
];
const FILE_VIEW_LIST: u8 = 13;
const FILE_VIEW_TILES: u8 = 14;
const FILE_VIEW_WIDTH: u32 = 96;
const FILE_VIEW_CONTROLS: [(u8, FileView, &str, &str); 2] = [
    (
        FILE_VIEW_LIST,
        FileView::List,
        "List",
        "\u{421}\u{43f}\u{438}\u{441}\u{43e}\u{43a}",
    ),
    (
        FILE_VIEW_TILES,
        FileView::Tiles,
        "Tiles",
        "\u{41f}\u{43b}\u{438}\u{442}\u{43a}\u{438}",
    ),
];
pub(super) const FILE_OPEN: u8 = 16;
const FILE_SPLIT: u8 = 32;
const FILE_FOCUS_LEFT: u8 = 33;
const FILE_FOCUS_RIGHT: u8 = 34;
const FILE_LOCATION_EDIT: u8 = 35;
const FILE_LOCATION_GO: u8 = 36;
const FILE_LOCATION_CANCEL: u8 = 37;
const TERM_RUN: u8 = 1;
const TERM_PREVIOUS: u8 = 2;
const TERM_NEXT: u8 = 3;
const TERM_SCROLL_EARLIER: u8 = 4;
const TERM_SCROLL_LATER: u8 = 5;
const TERM_SCROLL_LIVE: u8 = 6;
const STORE_CLEAR: u8 = 4;
const STORE_BACK: u8 = 5;
const STORE_CALCULATOR: u8 = 16;
const STORE_EDITOR: u8 = 17;
const TERMINAL_ROWS: usize = 11;
const TERMINAL_COLUMNS: usize = 84;
const TERMINAL_SCROLLBACK: usize = 32;
const MAX_COMMAND: usize = 192;

#[derive(Clone, Copy)]
struct File {
    id: u64,
    directory: u64,
    name: &'static str,
    text: Option<&'static str>,
}

impl File {
    fn identity(self) -> Identity {
        Identity {
            directory: nonzero(self.directory),
            entry: nonzero(self.id),
            generation: NonZeroU64::MIN,
        }
    }
}

const FIXTURE_DIRECTORIES: [(u64, &str); 2] = [(1, "/"), (2, "/Documents")];

const FILES: [File; 5] = [
    File {
        id: 2,
        directory: 1,
        name: "Documents",
        text: None,
    },
    File {
        id: 3,
        directory: 1,
        name: "Welcome.txt",
        text: Some("This is a local preview fixture.\nOpen Documents to browse further."),
    },
    File {
        id: 4,
        directory: 2,
        name: "Notes.txt",
        text: Some("Search this fixture directory, then select a matching file."),
    },
    File {
        id: 5,
        directory: 2,
        name: "Readme.txt",
        text: Some("The native Files application will use authorized VFS handles."),
    },
    File {
        id: 6,
        directory: 1,
        name: "License.txt",
        text: Some("This fixture does not read the host filesystem."),
    },
];

struct FileChrome {
    location: &'static str,
    back: &'static str,
    forward: &'static str,
    parent: &'static str,
    filter: &'static str,
    clear: &'static str,
    empty: &'static str,
    keyboard: &'static str,
    pane_keyboard: &'static str,
    location_go: &'static str,
    location_cancel: &'static str,
    location_hint: &'static str,
    location_invalid: &'static str,
    location_long: &'static str,
    location_missing: &'static str,
    bytes: &'static str,
    split: &'static str,
    single: &'static str,
    left: &'static str,
    right: &'static str,
}

const FILE_CHROME_EN: FileChrome = FileChrome {
    location: "Preview fixtures",
    back: "Back",
    forward: "Forward",
    parent: "Up",
    filter: "Type to filter entries",
    clear: "Clear",
    empty: "No matching entries",
    keyboard: "Arrow keys to select / Enter to open",
    pane_keyboard: "Tab / Shift+Tab to switch panes",
    location_go: "Go",
    location_cancel: "Cancel",
    location_hint: "Enter to open / Escape to cancel",
    location_invalid: "Enter a valid absolute path",
    location_long: "Location exceeds the byte limit",
    location_missing: "Fixture directory unavailable",
    bytes: "B",
    split: "Split",
    single: "Single pane",
    left: "Left",
    right: "Right",
};

const FILE_CHROME_UK: FileChrome = FileChrome {
    location: "\u{414}\u{435}\u{43c}\u{43e}\u{43d}\u{441}\u{442}\u{440}\u{430}\u{446}\u{456}\u{439}\u{43d}\u{456} \u{444}\u{430}\u{439}\u{43b}\u{438}",
    back: "\u{41d}\u{430}\u{437}\u{430}\u{434}",
    forward: "\u{423}\u{43f}\u{435}\u{440}\u{435}\u{434}",
    parent: "\u{412}\u{433}\u{43e}\u{440}\u{443}",
    filter: "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{442}\u{435}\u{43a}\u{441}\u{442} \u{434}\u{43b}\u{44f} \u{444}\u{456}\u{43b}\u{44c}\u{442}\u{440}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
    clear: "\u{421}\u{43a}\u{438}\u{43d}\u{443}\u{442}\u{438}",
    empty: "\u{41d}\u{435}\u{43c}\u{430}\u{454} \u{437}\u{431}\u{456}\u{433}\u{456}\u{432}",
    keyboard: "\u{421}\u{442}\u{440}\u{456}\u{43b}\u{43a}\u{438} \u{2014} \u{432}\u{438}\u{431}\u{440}\u{430}\u{442}\u{438}, Enter \u{2014} \u{432}\u{456}\u{434}\u{43a}\u{440}\u{438}\u{442}\u{438}",
    pane_keyboard: "Tab / Shift+Tab \u{43f}\u{435}\u{440}\u{435}\u{43c}\u{438}\u{43a}\u{430}\u{44e}\u{442}\u{44c} \u{43f}\u{430}\u{43d}\u{435}\u{43b}\u{456}",
    location_go: "\u{41f}\u{435}\u{440}\u{435}\u{439}\u{442}\u{438}",
    location_cancel: "\u{421}\u{43a}\u{430}\u{441}\u{443}\u{432}\u{430}\u{442}\u{438}",
    location_hint: "Enter \u{2014} \u{43f}\u{435}\u{440}\u{435}\u{439}\u{442}\u{438}, Esc \u{2014} \u{441}\u{43a}\u{430}\u{441}\u{443}\u{432}\u{430}\u{442}\u{438}",
    location_invalid: "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{434}\u{456}\u{439}\u{441}\u{43d}\u{438}\u{439} \u{430}\u{431}\u{441}\u{43e}\u{43b}\u{44e}\u{442}\u{43d}\u{438}\u{439} \u{448}\u{43b}\u{44f}\u{445}",
    location_long: "\u{428}\u{43b}\u{44f}\u{445} \u{43f}\u{435}\u{440}\u{435}\u{432}\u{438}\u{449}\u{443}\u{454} \u{43b}\u{456}\u{43c}\u{456}\u{442} \u{431}\u{430}\u{439}\u{442}\u{456}\u{432}",
    location_missing: "\u{414}\u{435}\u{43c}\u{43e}\u{43d}\u{441}\u{442}\u{440}\u{430}\u{446}\u{456}\u{439}\u{43d}\u{438}\u{439} \u{43a}\u{430}\u{442}\u{430}\u{43b}\u{43e}\u{433} \u{43d}\u{435}\u{434}\u{43e}\u{441}\u{442}\u{443}\u{43f}\u{43d}\u{438}\u{439}",
    bytes: "\u{411}",
    split: "\u{414}\u{432}\u{456} \u{43f}\u{430}\u{43d}\u{435}\u{43b}\u{456}",
    single: "\u{41e}\u{434}\u{43d}\u{430} \u{43f}\u{430}\u{43d}\u{435}\u{43b}\u{44c}",
    left: "\u{41b}\u{456}\u{432}\u{430}",
    right: "\u{41f}\u{440}\u{430}\u{432}\u{430}",
};

struct DirectoryView {
    id: u64,
    query: String,
    selected: Option<Identity>,
    opened: Option<Identity>,
}

impl DirectoryView {
    fn new(id: u64) -> Self {
        Self {
            id,
            query: String::new(),
            selected: None,
            opened: None,
        }
    }
}

type FileHistory = Navigation<8, DirectoryView>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FileView {
    List,
    Tiles,
}

struct FilePane {
    history: Box<FileHistory>,
    sort: FileSort,
    view: FileView,
    location: Option<LocationEdit>,
}

struct FileTab {
    left: FilePane,
    right: Option<FilePane>,
    split: bool,
    right_has_focus: bool,
}

impl FileTab {
    fn new(path: &str, id: u64) -> Self {
        Self {
            left: FilePane::new(path, id),
            right: None,
            split: false,
            right_has_focus: false,
        }
    }

    fn visible_right(&self) -> Option<&FilePane> {
        self.right.as_ref().filter(|_| self.split)
    }

    fn toggle_split(&mut self) {
        if self.split {
            self.right_has_focus = false;
        } else {
            self.right.get_or_insert_with(|| {
                FilePane::new(self.left.history.current().as_str(), self.left.state().id)
            });
        }
        self.split = !self.split;
    }
}

impl FilePane {
    fn new(path: &str, id: u64) -> Self {
        Self {
            history: Box::new(
                Navigation::with_state(Files::path(path), DirectoryView::new(id))
                    .expect("Files fixture history has capacity"),
            ),
            sort: FileSort::Name,
            view: FileView::List,
            location: None,
        }
    }

    fn state(&self) -> &DirectoryView {
        self.history.current_state()
    }

    fn listing<'a>(&self, entries: &'a [ListedEntry]) -> crate::Result<Listing<'a, 5>> {
        let snapshot = DirectorySnapshot::new(nonzero(self.state().id), entries)
            .map_err(|error| format!("Files preview snapshot: {error:?}"))?;
        snapshot
            .browse(FileFilter {
                query: &self.state().query,
                sort: self.sort,
                ..FileFilter::default()
            })
            .map_err(|error| format!("Files preview listing: {error:?}").into())
    }

    fn items(&self) -> crate::Result<Vec<ListedEntry>> {
        FILES
            .iter()
            .filter(|file| file.directory == self.state().id)
            .map(|file| {
                let name = EntryName::parse(file.name.as_bytes())
                    .map_err(|error| format!("invalid Files preview fixture: {error:?}"))?;
                Ok(ListedEntry {
                    entry: Entry {
                        name,
                        identity: file.identity(),
                    },
                    kind: if file.text.is_some() {
                        Kind::File
                    } else {
                        Kind::Directory
                    },
                    hidden: false,
                    size_bytes: file.text.map(|text| text.len() as u64),
                })
            })
            .collect()
    }
}

struct Files {
    tabs: [Option<FileTab>; FILE_TAB_CAPACITY],
    active_tab: usize,
}

impl Files {
    fn new() -> Self {
        let (id, path) = FIXTURE_DIRECTORIES[0];
        let mut tabs = std::array::from_fn(|_| None);
        tabs[0] = Some(FileTab::new(path, id));
        Self {
            tabs,
            active_tab: 0,
        }
    }

    fn active_tab(&self) -> &FileTab {
        self.tabs[self.active_tab]
            .as_ref()
            .expect("active Files tab")
    }

    fn active_tab_mut(&mut self) -> &mut FileTab {
        self.tabs[self.active_tab]
            .as_mut()
            .expect("active Files tab")
    }

    fn active_pane(&self) -> &FilePane {
        let tab = self.active_tab();
        if tab.right_has_focus {
            tab.visible_right().expect("focused right Files pane")
        } else {
            &tab.left
        }
    }

    fn active_pane_mut(&mut self) -> &mut FilePane {
        let tab = self.active_tab_mut();
        if tab.right_has_focus {
            tab.right.as_mut().expect("focused right Files pane")
        } else {
            &mut tab.left
        }
    }

    fn history(&self) -> &FileHistory {
        &self.active_pane().history
    }

    fn history_mut(&mut self) -> &mut FileHistory {
        &mut self.active_pane_mut().history
    }

    fn new_tab(&mut self) {
        if let Some(index) = self.tabs.iter().position(Option::is_none) {
            self.tabs[index] = Some(FileTab::new(
                self.history().current().as_str(),
                self.view().id,
            ));
            self.active_tab = index;
        }
    }

    fn close_tab(&mut self) {
        let index = self.active_tab;
        let neighbor = (0..index)
            .rev()
            .chain(index + 1..self.tabs.len())
            .find(|&candidate| self.tabs[candidate].is_some());
        if let Some(neighbor) = neighbor {
            self.tabs[index] = None;
            self.active_tab = neighbor;
            self.revalidate_selection();
        }
    }

    fn select_tab(&mut self, index: usize) {
        if self.tabs.get(index).is_some_and(Option::is_some) {
            self.active_tab = index;
            self.revalidate_selection();
        }
    }

    fn path(path: &str) -> AbsolutePath {
        AbsolutePath::normalize(path.as_bytes()).expect("canonical Files fixture directory")
    }

    fn view(&self) -> &DirectoryView {
        self.history().current_state()
    }

    fn change_directory(&mut self, id: u64) {
        if let Some((_, path)) = FIXTURE_DIRECTORIES
            .iter()
            .find(|&&(directory, _)| directory == id)
        {
            self.history_mut()
                .visit_with_state(Self::path(path), DirectoryView::new(id));
        }
    }

    fn move_history(&mut self, direction: FileDirection) {
        let Some(target) = self.history().target(direction) else {
            return;
        };
        let Some(&(id, path)) = FIXTURE_DIRECTORIES
            .iter()
            .find(|&&(_, path)| path == target.as_str())
        else {
            return;
        };
        if self
            .history_mut()
            .confirm_history_matching(direction, &Self::path(path), |view| view.id == id)
            .is_ok()
        {
            self.revalidate_selection();
        }
    }

    fn edit_query(&mut self, input: &str) {
        let query = &mut self.history_mut().current_state_mut().query;
        input
            .chars()
            .for_each(|scalar| edit(query, scalar, FILE_QUERY_BYTES));
        self.revalidate_selection();
    }

    fn revalidate_selection(&mut self) {
        if self
            .view()
            .selected
            .is_some_and(|identity| !self.visible(identity))
        {
            let view = self.history_mut().current_state_mut();
            view.selected = None;
            view.opened = None;
        }
    }

    fn step_selection(&mut self, previous: bool) -> crate::Result {
        let entries = self.items()?;
        let listing = self.listing(&entries)?;
        let last = listing.entries().len().checked_sub(1);
        let current = self
            .view()
            .selected
            .and_then(|identity| listing.index_of(identity));
        let next = match (previous, current, last) {
            (_, _, None) => None,
            (true, Some(index), _) => Some(index.saturating_sub(1)),
            (false, Some(index), Some(last)) => Some((index + 1).min(last)),
            (true, None, last) => last,
            (false, None, Some(_)) => Some(0),
        };
        let selection = next
            .and_then(|index| listing.entries().nth(index))
            .map(|row| row.entry.identity);
        let view = self.history_mut().current_state_mut();
        if view.selected != selection {
            view.selected = selection;
            view.opened = None;
        }
        Ok(())
    }

    fn open_entry(&mut self, identity: Identity) {
        if !self.visible(identity) {
            self.revalidate_selection();
            return;
        }
        if let Some(file) = FILES.iter().find(|file| file.identity() == identity) {
            if file.text.is_none() {
                self.change_directory(file.id);
            } else {
                let view = self.history_mut().current_state_mut();
                view.selected = Some(identity);
                view.opened = Some(identity);
            }
        }
    }

    fn cancel_location(&mut self) -> bool {
        self.active_pane_mut().location.take().is_some()
    }

    fn admit_location(&mut self) {
        let Some(editor) = &mut self.active_pane_mut().location else {
            return;
        };
        let admitted = editor.lookup(|path| {
            FIXTURE_DIRECTORIES
                .iter()
                .find_map(|&(id, known)| (known == path.as_str()).then_some(id))
        });
        if let Some(id) = admitted {
            self.cancel_location();
            if self.view().id != id {
                self.change_directory(id);
            }
        }
    }

    fn key(&mut self, event: Event<'_>) -> crate::Result {
        match event {
            Event::FocusTab { .. } if self.active_tab().split => {
                // Forward and backward both reach the other pane in a two-pane loop.
                self.cancel_location();
                let tab = self.active_tab_mut();
                tab.right_has_focus = !tab.right_has_focus;
            }
            Event::Text(text) => self.text(text),
            Event::Backspace => {
                if let Some(editor) = &mut self.active_pane_mut().location {
                    editor.backspace();
                } else {
                    self.edit_query("\u{8}");
                }
            }
            Event::Enter if self.active_pane().location.is_some() => self.admit_location(),
            Event::UpKey | Event::DownKey if self.active_pane().location.is_some() => {}
            Event::UpKey => self.step_selection(true)?,
            Event::DownKey => self.step_selection(false)?,
            Event::Enter => {
                if let Some(identity) = self.view().selected {
                    self.open_entry(identity);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, text: &str) {
        if let Some(editor) = &mut self.active_pane_mut().location {
            editor.insert(text);
        } else {
            self.edit_query(text);
        }
    }

    fn visible(&self, identity: Identity) -> bool {
        self.items()
            .and_then(|entries| Ok(self.listing(&entries)?.index_of(identity).is_some()))
            .unwrap_or(false)
    }

    fn listing<'a>(&self, entries: &'a [ListedEntry]) -> crate::Result<Listing<'a, 5>> {
        self.active_pane().listing(entries)
    }

    fn items(&self) -> crate::Result<Vec<ListedEntry>> {
        self.active_pane().items()
    }

    fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let uk = ui.locale_uk();
        let chrome = if uk { &FILE_CHROME_UK } else { &FILE_CHROME_EN };
        let view = self.view();
        self.draw_location(ui, chrome)?;
        ui.field(
            if view.query.is_empty() {
                chrome.filter
            } else {
                &view.query
            },
            20,
            46,
            408,
        )?;
        ui.button(chrome.clear, 440, 46, 82, FILE_CLEAR, false)?;
        for (x, width, action, sort, english, ukrainian) in FILE_SORT_CONTROLS {
            ui.button(
                if uk { ukrainian } else { english },
                x,
                46,
                width,
                action,
                self.active_pane().sort == sort,
            )?;
        }
        let tab = self.active_tab();
        let active = self.active_pane();
        let mut controls_y = 228;
        let mut tabs_y = 268;
        if let Some(right) = tab.visible_right() {
            for (left, action, label, pane, focused) in [
                (
                    20,
                    FILE_FOCUS_LEFT,
                    chrome.left,
                    &tab.left,
                    !tab.right_has_focus,
                ),
                (
                    388,
                    FILE_FOCUS_RIGHT,
                    chrome.right,
                    right,
                    tab.right_has_focus,
                ),
            ] {
                ui.button(
                    &format!("{label} \u{b7} {}", pane.history.current().as_str()),
                    left,
                    84,
                    346,
                    action,
                    focused,
                )?;
                Self::draw_entries(ui, chrome, pane, left, 124, focused)?;
            }
            controls_y = 268;
            tabs_y = 308;
            ui.text(
                chrome.pane_keyboard,
                20,
                287,
                346,
                tokens::CAPTION,
                theme.secondary_text,
            )?;
            Self::draw_details(ui, active, 20, 351, 712)?;
        } else {
            Self::draw_entries(ui, chrome, active, 20, 94, true)?;
            Self::draw_details(ui, active, 388, 96, 344)?;
        }
        let guidance = match active.location.as_ref().map(LocationEdit::issue) {
            None => chrome.keyboard,
            Some(None) => chrome.location_hint,
            Some(Some(LocationIssue::InvalidPath | LocationIssue::RejectedInput)) => {
                chrome.location_invalid
            }
            Some(Some(LocationIssue::TooLong)) => chrome.location_long,
            Some(Some(LocationIssue::Unavailable)) => chrome.location_missing,
        };
        ui.text(
            guidance,
            20,
            controls_y,
            346,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        for (index, (action, mode, english, ukrainian)) in
            FILE_VIEW_CONTROLS.into_iter().enumerate()
        {
            ui.button(
                if uk { ukrainian } else { english },
                388 + index as u32 * 104,
                controls_y,
                FILE_VIEW_WIDTH,
                action,
                active.view == mode,
            )?;
        }
        ui.button(
            if tab.split {
                chrome.single
            } else {
                chrome.split
            },
            596,
            controls_y,
            132,
            FILE_SPLIT,
            tab.split,
        )?;
        self.draw_tabs(ui, tabs_y)
    }

    fn draw_location(&self, ui: &mut Ui<'_, '_>, chrome: &FileChrome) -> crate::Result {
        if let Some(editor) = &self.active_pane().location {
            ui.field(editor.draft(), 20, 9, 330)?;
            ui.button(chrome.location_go, 360, 9, 96, FILE_LOCATION_GO, false)?;
            return ui.button(
                chrome.location_cancel,
                464,
                9,
                96,
                FILE_LOCATION_CANCEL,
                false,
            );
        }
        let location = self.history().current().as_str();
        ui.button(
            &format!("{} \u{b7} {location}", chrome.location),
            20,
            9,
            330,
            FILE_LOCATION_EDIT,
            false,
        )?;
        let disabled = ui.theme().disabled_text;
        for (x, label, action, available) in [
            (
                360,
                chrome.back,
                FILE_BACK,
                self.history().target(FileDirection::Back).is_some(),
            ),
            (
                464,
                chrome.forward,
                FILE_FORWARD,
                self.history().target(FileDirection::Forward).is_some(),
            ),
            (
                568,
                chrome.parent,
                FILE_PARENT,
                self.history().current().parent().is_some(),
            ),
        ] {
            if available {
                ui.button(label, x, 9, 96, action, false)?;
            } else {
                ui.text(label, x + 10, 16, 76, tokens::BUTTON, disabled)?;
            }
        }
        Ok(())
    }

    fn draw_entries(
        ui: &mut Ui<'_, '_>,
        chrome: &FileChrome,
        pane: &FilePane,
        left: u32,
        top: u32,
        interactive: bool,
    ) -> crate::Result {
        let theme = ui.theme();
        let entries = pane.items()?;
        let listing = pane.listing(&entries)?;
        for (index, listed) in listing.entries().enumerate() {
            let identity = listed.entry.identity;
            let name = listed.entry.name.as_str();
            let caption = match listed.kind {
                Kind::Directory => format!("{name}/"),
                Kind::File | Kind::Other if pane.view == FileView::List => format!(
                    "{name}   {} {}",
                    listed.size_bytes.unwrap_or_default(),
                    chrome.bytes
                ),
                Kind::File | Kind::Other => name.to_owned(),
            };
            let (x, y, width) = match pane.view {
                FileView::List => (left, top + 42 * index as u32, 346),
                FileView::Tiles => (
                    left + 178 * (index % 2) as u32,
                    top + 62 * (index / 2) as u32,
                    168,
                ),
            };
            let selected = pane.state().selected == Some(identity);
            if interactive {
                ui.button(
                    &caption,
                    x,
                    y,
                    width,
                    FILE_OPEN + identity.entry.get() as u8,
                    selected,
                )?;
            } else {
                ui.text(
                    &caption,
                    x + 10,
                    y + 7,
                    width - 20,
                    tokens::BUTTON,
                    if selected {
                        theme.text
                    } else {
                        theme.secondary_text
                    },
                )?;
            }
            if pane.view == FileView::Tiles
                && let Some(bytes) = listed.size_bytes
            {
                ui.text(
                    &format!("{bytes} {}", chrome.bytes),
                    x + 10,
                    y + 37,
                    width - 20,
                    tokens::CAPTION,
                    theme.secondary_text,
                )?;
            }
        }
        if listing.entries().len() == 0 {
            ui.text(
                chrome.empty,
                left,
                top,
                340,
                tokens::BODY,
                theme.secondary_text,
            )?;
        }
        Ok(())
    }

    fn draw_details(
        ui: &mut Ui<'_, '_>,
        pane: &FilePane,
        x: u32,
        y: u32,
        width: u32,
    ) -> crate::Result {
        let theme = ui.theme();
        if let Some(selected) = pane.state().opened
            && let Some(file) = FILES.iter().find(|file| file.identity() == selected)
            && let Some(text) = file.text
        {
            ui.text(file.name, x, y, width, tokens::BUTTON, theme.text)?;
            for (index, line) in text.lines().enumerate() {
                ui.text(
                    line,
                    x,
                    y + 32 + index as u32 * 25,
                    width,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
            }
        }
        Ok(())
    }

    fn draw_tabs(&self, ui: &mut Ui<'_, '_>, y: u32) -> crate::Result {
        let (name, new, close) = if ui.locale_uk() {
            (
                "\u{412}\u{43a}\u{43b}\u{430}\u{434}\u{43a}\u{430}",
                "\u{41d}\u{43e}\u{432}\u{430} \u{432}\u{43a}\u{43b}\u{430}\u{434}\u{43a}\u{430}",
                "\u{417}\u{430}\u{43a}\u{440}\u{438}\u{442}\u{438}",
            )
        } else {
            ("Tab", "New tab", "Close tab")
        };
        for (index, tab) in self.tabs.iter().enumerate() {
            if tab.is_some() {
                ui.button(
                    &format!("{name} {}", index + 1),
                    20 + index as u32 * 104,
                    y,
                    98,
                    FILE_TAB_SELECT + index as u8,
                    index == self.active_tab,
                )?;
            }
        }

        let disabled = ui.theme().disabled_text;
        let count = self.tabs.iter().flatten().count();
        for (x, width, caption, action, available) in [
            (444, 130, new, FILE_TAB_NEW, count < FILE_TAB_CAPACITY),
            (582, 120, close, FILE_TAB_CLOSE, count > 1),
        ] {
            if available {
                ui.button(caption, x, y, width, action, false)?;
            } else {
                ui.text(caption, x + 10, y + 9, width - 20, tokens::BUTTON, disabled)?;
            }
        }
        Ok(())
    }

    fn activate(&mut self, action: u8) {
        match action {
            FILE_LOCATION_EDIT => {
                self.active_pane_mut().location = Some(LocationEdit::new(self.history().current()));
                return;
            }
            FILE_LOCATION_GO => {
                self.admit_location();
                return;
            }
            _ => {
                self.cancel_location();
            }
        }
        match action {
            FILE_BACK => self.move_history(FileDirection::Back),
            FILE_FORWARD => self.move_history(FileDirection::Forward),
            FILE_PARENT => {
                if let Some(parent) = self.history().current().parent()
                    && let Some(&(id, _)) = FIXTURE_DIRECTORIES
                        .iter()
                        .find(|&&(_, path)| path == parent)
                {
                    self.change_directory(id);
                }
            }
            FILE_CLEAR => {
                self.history_mut().current_state_mut().query.clear();
                self.revalidate_selection();
            }
            FILE_TAB_NEW => self.new_tab(),
            FILE_TAB_CLOSE => self.close_tab(),
            FILE_SORT_NAME => self.active_pane_mut().sort = FileSort::Name,
            FILE_SORT_SIZE => self.active_pane_mut().sort = FileSort::Size,
            FILE_VIEW_LIST => self.active_pane_mut().view = FileView::List,
            FILE_VIEW_TILES => self.active_pane_mut().view = FileView::Tiles,
            FILE_SPLIT => self.active_tab_mut().toggle_split(),
            FILE_FOCUS_LEFT => self.active_tab_mut().right_has_focus = false,
            FILE_FOCUS_RIGHT if self.active_tab().split => {
                self.active_tab_mut().right_has_focus = true;
            }
            FILE_OPEN..=31 => {
                let id = u64::from(action - FILE_OPEN);
                if let Some(file) = FILES
                    .iter()
                    .find(|file| file.id == id && file.directory == self.view().id)
                {
                    self.open_entry(file.identity());
                }
            }
            FILE_TAB_SELECT..=FILE_TAB_LAST => {
                self.select_tab(usize::from(action - FILE_TAB_SELECT));
            }
            _ => {}
        }
    }
}

struct Terminal {
    screen: Box<Scrollback<TERMINAL_ROWS, TERMINAL_COLUMNS, TERMINAL_SCROLLBACK>>,
    decoder: Decoder,
    input: CommandLine<16, MAX_COMMAND>,
}

impl Terminal {
    fn new() -> crate::Result<Self> {
        let mut terminal = Self {
            screen: Box::new(Scrollback::new().map_err(|_| "invalid Terminal preview viewport")?),
            decoder: Decoder::default(),
            input: CommandLine::default(),
        };
        terminal.output("Host preview commands: help, echo TEXT, clear\r\n");
        Ok(terminal)
    }

    fn output(&mut self, text: &str) {
        self.decoder
            .feed(text.as_bytes(), |event| self.screen.apply(event));
    }

    fn execute(&mut self) {
        let screen = &mut self.screen;
        let decoder = &mut self.decoder;
        let result = self.input.submit(true, |command| {
            let command = command.trim();
            if command == "clear" {
                **screen = Scrollback::new().expect("fixed nonempty viewport");
                *decoder = Decoder::default();
                return Ok(());
            }
            let mut output = |text: &str| {
                decoder.feed(text.as_bytes(), |event| screen.apply(event));
            };
            output("$ ");
            output(command);
            output("\r\n");
            match command {
                "help" => output("help   echo TEXT   clear\r\n"),
                "echo" => output("\r\n"),
                _ if command.starts_with("echo ") => {
                    output(&command[5..]);
                    output("\r\n");
                }
                _ => output("Command unavailable in this preview. Try help.\r\n"),
            }
            Ok::<_, Infallible>(())
        });
        let _ = result.unwrap();
    }

    fn activate(&mut self, action: u8) {
        match action {
            TERM_RUN if self.screen.is_live() => self.execute(),
            TERM_PREVIOUS if self.screen.is_live() => self.input.navigate(Direction::Up),
            TERM_NEXT if self.screen.is_live() => self.input.navigate(Direction::Down),
            TERM_SCROLL_EARLIER | TERM_SCROLL_LATER | TERM_SCROLL_LIVE => {
                let command = [Browse::Earlier, Browse::Later, Browse::Live]
                    [usize::from(action - TERM_SCROLL_EARLIER)];
                self.screen.browse(command);
            }
            _ => {}
        }
    }

    fn text(&mut self, input: &str) {
        if self.screen.is_live() {
            let _ = self.input.insert(input);
        }
    }

    fn backspace(&mut self) {
        if self.screen.is_live() {
            self.input.backspace();
        }
    }

    fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let title = if self.screen.is_live() {
            String::from("Host preview terminal")
        } else {
            format!(
                "Preview scrollback: {} rows behind live",
                self.screen.offset()
            )
        };
        ui.text(&title, 20, 16, 328, tokens::BODY, theme.secondary_text)?;
        let older = self.screen.offset() < self.screen.retained_rows();
        for (x, name, action, enabled) in [
            (360, "Earlier", TERM_SCROLL_EARLIER, older),
            (476, "Later", TERM_SCROLL_LATER, !self.screen.is_live()),
            (592, "Live", TERM_SCROLL_LIVE, !self.screen.is_live()),
        ] {
            if enabled {
                ui.button(name, x, 9, 104, action, false)?;
            } else {
                ui.text(name, x + 10, 16, 84, tokens::BUTTON, theme.disabled_text)?;
            }
        }
        for row in 0..TERMINAL_ROWS {
            let line: String = self
                .screen
                .row(row)
                .expect("in viewport")
                .iter()
                .map(|cell| cell.scalar.unwrap_or(' '))
                .collect();
            ui.text(
                line.trim_end_matches(' '),
                20,
                50 + row as u32 * 22,
                704,
                tokens::CODE,
                theme.text,
            )?;
        }
        if !self.screen.is_live() {
            return ui.text(
                "Live prompt hidden  /  PageDown or Live to return to input",
                20,
                315,
                620,
                tokens::BODY,
                theme.secondary_text,
            );
        }
        let prompt = format!("$ {}", self.input.text());
        ui.field(&prompt, 20, 308, 594)?;
        ui.button("Run", 626, 308, 100, TERM_RUN, false)?;
        ui.button("Previous", 20, 354, 110, TERM_PREVIOUS, false)?;
        ui.button("Next", 142, 354, 100, TERM_NEXT, false)
    }
}

struct Settings {
    panel: Panel,
    mode: Option<Mode>,
    status: &'static str,
}

impl Settings {
    fn new() -> Self {
        Self {
            panel: Panel::new(Preferences::default()),
            mode: None,
            status: "Preview session settings",
        }
    }

    fn sync_appearance(&mut self, mode: Mode, uk: bool, reduced: bool, controls: WindowControls) {
        let mut applied = self.panel.applied();
        applied.theme = match mode {
            Mode::Light => PreferenceTheme::Light,
            Mode::Dark => PreferenceTheme::Dark,
            Mode::HighContrast => PreferenceTheme::HighContrast,
        };
        applied.locale = if uk {
            Locale::Ukrainian
        } else {
            Locale::English
        };
        applied.reduced_motion = reduced;
        applied.window_controls = controls;
        if applied != self.panel.applied() {
            self.panel.observe_applied(applied);
            self.mode = self.mode.map(|_| mode);
        }
    }

    fn activate(&mut self, action: u8) {
        let Some(&row) = ROWS.get(usize::from(action)) else {
            return;
        };
        self.panel.focus(row);
        let result = self.panel.handle(Input::Activate, |bytes| {
            Preferences::decode(bytes).map(|_| ())
        });
        self.status = match result {
            Ok(Effect::Applied) => {
                self.mode = Some(match self.panel.applied().theme {
                    PreferenceTheme::Light => Mode::Light,
                    PreferenceTheme::Dark => Mode::Dark,
                    PreferenceTheme::HighContrast => Mode::HighContrast,
                });
                "Applied to this preview session"
            }
            Ok(Effect::Discarded) => "Draft discarded",
            Ok(Effect::DraftChanged) => "Draft changes",
            Ok(_) => "No pending changes",
            Err(_) => "Could not apply preview settings",
        };
    }

    fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let prefs = self.panel.draft();
        let draft_theme = match prefs.theme {
            PreferenceTheme::Light => "Light",
            PreferenceTheme::Dark => "Dark",
            PreferenceTheme::HighContrast => "High contrast",
        };
        let locale = match prefs.locale {
            Locale::English => "English",
            Locale::Ukrainian => "Ukrainian",
        };
        let (numerator, denominator) = prefs.scale.ratio();
        let scale = u32::from(numerator) * 100 / u32::from(denominator);
        let motion = if prefs.reduced_motion { "On" } else { "Off" };
        let controls = match prefs.window_controls {
            WindowControls::Right => "Right",
            WindowControls::Left => "Left",
        };
        ui.text(self.status, 20, 16, 700, tokens::BODY, theme.secondary_text)?;
        for (index, caption) in [
            format!("Theme   {draft_theme}"),
            format!("Language   {locale}"),
            format!("Scale   {scale}%"),
            format!("Reduced motion   {motion}"),
            format!("Window controls   {controls}"),
        ]
        .iter()
        .enumerate()
        {
            ui.button(
                caption,
                20,
                52 + 49 * index as u32,
                454,
                index as u8,
                self.panel.focused() == ROWS[index],
            )?;
        }
        ui.button(
            "Apply",
            20,
            307,
            120,
            Row::Apply as u8,
            self.panel.is_modified(),
        )?;
        ui.button("Discard", 152, 307, 120, Row::Discard as u8, false)?;
        ui.text(
            "Changes apply to this preview session.",
            20,
            358,
            708,
            tokens::CAPTION,
            theme.secondary_text,
        )
    }
}

const SAMPLE_EDITOR: &str = concat!(
    "BNIX-PACKAGE\t1\nid\torg.bnix.editor\nversion\t2.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\n",
    "min-os\t2.0.0\ntitle\tText Editor\ndescription\tEditor preview manifest\npublisher\tB-nix\ncategory\tutilities\n",
    "license\tPreview fixture\nentry\tbin/editor\nicon\t-\n",
    "file\tbin/editor\texec\t1\t0000000000000000000000000000000000000000000000000000000000000000\n",
);
const SAMPLE_EDITOR_INSTALLED: &str = concat!(
    "BNIX-PACKAGE\t1\nid\torg.bnix.editor\nversion\t1.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\n",
    "min-os\t2.0.0\ntitle\tText Editor\ndescription\tInstalled preview record\npublisher\tB-nix\ncategory\tutilities\n",
    "license\tPreview fixture\nentry\tbin/editor\nicon\t-\n",
    "file\tbin/editor\texec\t1\t0000000000000000000000000000000000000000000000000000000000000000\n",
);
const SAMPLE_EDITOR_BETA: &str = concat!(
    "BNIX-PACKAGE\t1\nid\torg.bnix.editor\nversion\t3.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\n",
    "min-os\t2.0.0\ntitle\tText Editor Beta\ndescription\tBeta preview manifest\npublisher\tB-nix\ncategory\tutilities\n",
    "license\tPreview fixture\nentry\tbin/editor\nicon\t-\n",
    "file\tbin/editor\texec\t1\t0000000000000000000000000000000000000000000000000000000000000000\n",
);
const SAMPLE_CALCULATOR: &str = concat!(
    "BNIX-PACKAGE\t1\nid\torg.bnix.calculator\nversion\t1.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\n",
    "min-os\t2.0.0\ntitle\tCalculator\ndescription\tCalculator preview manifest\npublisher\tB-nix\ncategory\tutilities\n",
    "license\tPreview fixture\nentry\tbin/calculator\nicon\t-\n",
    "file\tbin/calculator\texec\t1\t0000000000000000000000000000000000000000000000000000000000000000\n",
);
const STORE_FIXTURE_CHANNELS: [Channel; 3] = [Channel::Stable, Channel::Stable, Channel::Beta];
const STORE_REQUEST_CHANNEL: Channel = Channel::Stable;
const STORE_FIXTURE_TARGET: Target = Target {
    scope: Scope::User,
    architecture: Architecture::X86_64,
    os: Version(2, 0, 0),
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StoreItem {
    Calculator,
    Editor,
}

impl StoreItem {
    const ALL: [Self; 2] = [Self::Calculator, Self::Editor];

    const fn action(self) -> u8 {
        match self {
            Self::Calculator => STORE_CALCULATOR,
            Self::Editor => STORE_EDITOR,
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Calculator => "org.bnix.calculator",
            Self::Editor => "org.bnix.editor",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.id() == id)
    }
}

struct Store {
    releases: [Manifest<'static>; 3],
    installed: Manifest<'static>,
    query: String,
    section: Section,
    language: Language,
    detail: Option<StoreItem>,
}

impl Store {
    fn new() -> crate::Result<Self> {
        fn parse(text: &'static str) -> crate::Result<Manifest<'static>> {
            Manifest::parse(text.as_bytes())
                .map_err(|error| format!("Store preview manifest: {error:?}").into())
        }
        Ok(Self {
            releases: [
                parse(SAMPLE_CALCULATOR)?,
                parse(SAMPLE_EDITOR)?,
                parse(SAMPLE_EDITOR_BETA)?,
            ],
            installed: parse(SAMPLE_EDITOR_INSTALLED)?,
            query: String::new(),
            section: Section::Catalog,
            language: Language::English,
            detail: None,
        })
    }

    fn activate(&mut self, action: u8) {
        let section = match action {
            1 => Some(Section::Catalog),
            2 => Some(Section::Installed),
            3 => Some(Section::Updates),
            _ => None,
        };
        if let Some(section) = section {
            self.section = section;
            self.detail = None;
            return;
        }
        match action {
            STORE_CLEAR => {
                self.query.clear();
                self.detail = None;
            }
            STORE_BACK => self.detail = None,
            STORE_CALCULATOR | STORE_EDITOR => {
                let item = if action == STORE_CALCULATOR {
                    StoreItem::Calculator
                } else {
                    StoreItem::Editor
                };
                if self
                    .browse(|rows| find_store_item(&rows, item).is_some())
                    .unwrap_or(false)
                {
                    self.detail = Some(item);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, input: &str) {
        if self.detail.is_none() {
            input.chars().for_each(|scalar| {
                edit(
                    &mut self.query,
                    scalar,
                    bnix_package::store::MAX_QUERY_BYTES,
                );
            });
        }
    }

    fn browse<T>(&self, show: impl FnOnce(StoreResults<'_, 2>) -> T) -> crate::Result<T> {
        let snapshot = Snapshot::new(&self.releases, &STORE_FIXTURE_CHANNELS, Coverage::Partial)
            .map_err(|error| format!("Store preview fixture snapshot: {error:?}"))?;
        let session = snapshot
            .session(
                std::slice::from_ref(&self.installed),
                STORE_FIXTURE_TARGET,
                STORE_REQUEST_CHANNEL,
            )
            .map_err(|error| format!("Store preview fixture scope: {error:?}"))?;
        let mut offers = Vec::with_capacity(StoreItem::ALL.len());
        for item in StoreItem::ALL {
            let choice = session
                .browse_offer(item.id())
                .map_err(|error| format!("Store preview fixture offer: {error:?}"))?;
            if let Some(mut offer) = choice.release.store_offer() {
                if offer.availability == Availability::Available {
                    offer.availability = Availability::Offline;
                }
                offers.push(offer);
            }
        }
        let installed = [&self.installed];
        let rows = Catalog::new(&offers, &installed)
            .and_then(|catalog| {
                catalog.browse_localized::<2>(
                    StoreFilter {
                        section: self.section,
                        query: &self.query,
                        category: None,
                        sort: Sort::Name,
                    },
                    self.language,
                )
            })
            .map_err(|error| format!("Store preview browse: {error:?}"))?;
        Ok(show(rows))
    }

    fn draw(&mut self, ui: &mut Ui<'_, '_>) -> crate::Result {
        self.language = if ui.locale_uk() {
            Language::Ukrainian
        } else {
            Language::English
        };
        self.browse(|rows| {
            if let Some(item) = self.detail
                && let Some(row) = find_store_item(&rows, item)
            {
                self.draw_detail(ui, row)
            } else {
                self.draw_list(ui, rows)
            }
        })?
    }

    fn draw_detail(&self, ui: &mut Ui<'_, '_>, row: StoreRow<'_>) -> crate::Result {
        let theme = ui.theme();
        let (title, description) = row.display_text(self.language);
        let Version(major, minor, patch) = row.manifest.version;
        ui.button("Back", 20, 16, 106, STORE_BACK, false)?;
        ui.text(title, 20, 64, 700, tokens::HEADING, theme.text)?;
        ui.text(
            description,
            20,
            102,
            700,
            tokens::BODY,
            theme.secondary_text,
        )?;
        for (index, line) in [
            format!("Package ID: {}", row.manifest.id),
            format!("Version: {major}.{minor}.{patch}"),
            format!("Category: {}", row.manifest.category),
            format!("License: {}", row.manifest.license),
        ]
        .into_iter()
        .enumerate()
        {
            ui.text(
                &line,
                20,
                138 + index as u32 * 28,
                700,
                tokens::BODY,
                theme.text,
            )?;
        }
        ui.text(
            install_status(row),
            20,
            266,
            700,
            tokens::BODY,
            theme.secondary_text,
        )
    }

    fn draw_list(&self, ui: &mut Ui<'_, '_>, rows: StoreResults<'_, 2>) -> crate::Result {
        let theme = ui.theme();
        ui.text(
            "Local package fixtures  /  Installation unavailable",
            20,
            16,
            700,
            tokens::BODY,
            theme.secondary_text,
        )?;
        for (index, (section, caption)) in [
            (Section::Catalog, "Catalog"),
            (Section::Installed, "Installed"),
            (Section::Updates, "Updates"),
        ]
        .into_iter()
        .enumerate()
        {
            ui.button(
                caption,
                20 + 130 * index as u32,
                45,
                116,
                index as u8 + 1,
                section == self.section,
            )?;
        }
        ui.field(
            if self.query.is_empty() {
                "Type to search package metadata"
            } else {
                &self.query
            },
            20,
            91,
            592,
        )?;
        ui.button("Clear", 624, 91, 100, STORE_CLEAR, false)?;
        if rows.rows().len() == 0 {
            ui.text(
                "No matching packages",
                20,
                144,
                700,
                tokens::BODY,
                theme.secondary_text,
            )?;
        }
        for (index, row) in rows.rows().enumerate() {
            let y = 144 + index as u32 * 78;
            let (title, description) = row.display_text(self.language);
            let Version(major, minor, patch) = row.manifest.version;
            ui.text(title, 20, y, 548, tokens::BUTTON, theme.text)?;
            ui.text(
                description,
                20,
                y + 24,
                548,
                tokens::BODY,
                theme.secondary_text,
            )?;
            ui.text(
                &format!(
                    "{major}.{minor}.{patch}   {}",
                    row_status(row, self.section)
                ),
                20,
                y + 46,
                548,
                tokens::CAPTION,
                theme.secondary_text,
            )?;
            if let Some(item) = StoreItem::from_id(row.manifest.id) {
                ui.button("Details", 624, y + 4, 100, item.action(), false)?;
            }
        }
        Ok(())
    }
}

fn find_store_item<'a>(rows: &StoreResults<'a, 2>, item: StoreItem) -> Option<StoreRow<'a>> {
    rows.rows()
        .find(|row| StoreItem::from_id(row.manifest.id) == Some(item))
}

fn row_status(row: StoreRow<'_>, section: Section) -> &'static str {
    if section == Section::Installed && row.installed_version.is_some() {
        return "Installed in fixture";
    }
    install_status(row)
}

fn install_status(row: StoreRow<'_>) -> &'static str {
    match row.candidate.map(|candidate| candidate.availability) {
        Some(Availability::Available) => "Installation unavailable in the host preview",
        Some(Availability::Offline) => "Installation unavailable: offline fixture",
        Some(Availability::Incompatible) => "Installation unavailable: incompatible package",
        Some(Availability::PolicyBlocked) => "Installation unavailable: policy blocked",
        None => "Installation unavailable: no package offer",
    }
}

fn nonzero(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("nonzero preview fixture ID")
}

fn t<'a>(uk: bool, english: &'a str, ukrainian: &'a str) -> &'a str {
    if uk { ukrainian } else { english }
}

fn edit(text: &mut String, scalar: char, limit: usize) {
    if scalar == '\u{8}' {
        text.pop();
    } else if !scalar.is_control() && text.len() + scalar.len_utf8() <= limit {
        text.push(scalar);
    }
}

pub(super) struct Apps {
    files: Files,
    terminal: Terminal,
    settings: Settings,
    store: Store,
    calculator: Calculator,
    editor: Box<Editor>,
    monitor: Monitor,
}

impl Apps {
    pub(super) fn new() -> crate::Result<Self> {
        Ok(Self {
            files: Files::new(),
            terminal: Terminal::new()?,
            settings: Settings::new(),
            store: Store::new()?,
            calculator: Calculator::default(),
            editor: Box::default(),
            monitor: Monitor::new()?,
        })
    }

    pub(super) fn mode(&self) -> Option<Mode> {
        self.settings.mode
    }

    pub(super) fn sync_appearance(
        &mut self,
        mode: Mode,
        uk: bool,
        reduced: bool,
        controls: WindowControls,
    ) {
        self.settings.sync_appearance(mode, uk, reduced, controls);
        self.editor.set_locale(uk);
    }

    pub(super) fn applied_preferences(&self) -> Preferences {
        self.settings.panel.applied()
    }

    pub(super) fn draw(&mut self, app: App, ui: &mut Ui<'_, '_>) -> crate::Result {
        match app {
            App::Files => self.files.draw(ui),
            App::Terminal => self.terminal.draw(ui),
            App::Settings => self.settings.draw(ui),
            App::Store => self.store.draw(ui),
            App::Calculator => self.calculator.draw(ui),
            App::Editor => self.editor.draw(ui),
            App::Monitor => self.monitor.draw(ui),
        }
    }

    pub(super) fn activate(&mut self, app: App, action: u8) {
        match app {
            App::Files => self.files.activate(action),
            App::Terminal => self.terminal.activate(action),
            App::Settings => self.settings.activate(action),
            App::Store => self.store.activate(action),
            App::Calculator => self.calculator.activate(action),
            App::Editor => self.editor.activate(action),
            App::Monitor => self.monitor.activate(action),
        }
    }

    pub(super) fn text(&mut self, app: App, input: &str) {
        match app {
            App::Terminal => self.terminal.text(input),
            App::Files => self.files.text(input),
            App::Store => self.store.text(input),
            App::Calculator => self.calculator.text(input),
            App::Editor => self.editor.text(input),
            App::Settings | App::Monitor => {}
        }
    }

    pub(super) fn begin_editor_find(&mut self) {
        self.editor.activate(5);
    }

    pub(super) fn select_editor(&mut self, anchor: usize, cursor: usize) -> bool {
        self.editor.select(anchor, cursor)
    }

    #[cfg(test)]
    pub(super) fn editor_contents(&self) -> (&str, bnix_text_buffer::Selection) {
        self.editor.contents()
    }

    pub(super) fn editor_claims_tab(&self) -> bool {
        self.editor.find_open() || self.editor.restore_open()
    }

    pub(super) fn editor_restore_open(&self) -> bool {
        self.editor.restore_open()
    }

    pub(super) fn dismiss_editor_restore(&mut self) -> bool {
        self.editor.dismiss_restore()
    }

    pub(super) fn editor_key(&mut self, event: Event<'_>) -> bool {
        self.editor.key(event)
    }

    pub(super) fn files_claims_tab(&self) -> bool {
        self.files.active_tab().split
    }

    pub(super) fn dismiss_files_location(&mut self) -> bool {
        self.files.cancel_location()
    }

    pub(super) fn files_key(&mut self, event: Event<'_>) -> crate::Result {
        self.files.key(event)
    }

    pub(super) fn monitor_step(&mut self, previous: bool) {
        self.monitor.step_selection(previous);
    }

    pub(super) fn terminal_key(&mut self, event: Event<'_>) -> bool {
        match event {
            Event::Text(text) => self.text(App::Terminal, text),
            Event::Enter => self.terminal.activate(TERM_RUN),
            Event::UpKey => self.terminal.activate(TERM_PREVIOUS),
            Event::DownKey => self.terminal.activate(TERM_NEXT),
            Event::Backspace => self.terminal.backspace(),
            Event::TerminalPage { earlier } => {
                return self.terminal.screen.browse(if earlier {
                    Browse::Earlier
                } else {
                    Browse::Later
                });
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests;
