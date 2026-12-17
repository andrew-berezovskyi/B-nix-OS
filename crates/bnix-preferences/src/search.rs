//! Localizable search and stable routes for the Settings panel.

use crate::panel::Row;

pub const MAX_QUERY_BYTES: usize = 96;
const MAX_LABEL_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setting {
    Theme,
    Locale,
    Scale,
    ReducedMotion,
    WindowControls,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Category {
    Appearance,
    Language,
    Display,
    Accessibility,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Labels<'a> {
    pub setting: &'a str,
    pub category: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    pub setting: Setting,
    pub key: &'static str,
    pub category: Category,
    pub row: Row,
    pub english: Labels<'static>,
}

pub const ROUTES: [Route; 5] = [
    Route {
        setting: Setting::Theme,
        key: "appearance.theme",
        category: Category::Appearance,
        row: Row::Theme,
        english: Labels {
            setting: "Theme",
            category: "Appearance",
        },
    },
    Route {
        setting: Setting::Locale,
        key: "language.locale",
        category: Category::Language,
        row: Row::Locale,
        english: Labels {
            setting: "Language",
            category: "Language",
        },
    },
    Route {
        setting: Setting::Scale,
        key: "display.scale",
        category: Category::Display,
        row: Row::Scale,
        english: Labels {
            setting: "Display scale",
            category: "Display",
        },
    },
    Route {
        setting: Setting::ReducedMotion,
        key: "accessibility.reduced-motion",
        category: Category::Accessibility,
        row: Row::ReducedMotion,
        english: Labels {
            setting: "Reduced motion",
            category: "Accessibility",
        },
    },
    Route {
        setting: Setting::WindowControls,
        key: "appearance.window-controls",
        category: Category::Appearance,
        row: Row::WindowControls,
        english: Labels {
            setting: "Window controls",
            category: "Appearance",
        },
    },
];

pub fn route_by_key(key: &str) -> Option<Route> {
    ROUTES.into_iter().find(|route| route.key == key)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Availability {
    Available,
    #[default]
    MissingService,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub theme: Availability,
    pub locale: Availability,
    pub scale: Availability,
    pub reduced_motion: Availability,
    pub window_controls: Availability,
}

impl Capabilities {
    fn for_setting(self, setting: Setting) -> Availability {
        match setting {
            Setting::Theme => self.theme,
            Setting::Locale => self.locale,
            Setting::Scale => self.scale,
            Setting::ReducedMotion => self.reduced_motion,
            Setting::WindowControls => self.window_controls,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResultRow<'a> {
    pub route: Route,
    pub labels: Labels<'a>,
    pub availability: Availability,
}

pub struct Results<'a> {
    rows: [Option<ResultRow<'a>>; ROUTES.len()],
    count: usize,
}

impl<'a> Results<'a> {
    pub fn rows(&self) -> impl ExactSizeIterator<Item = ResultRow<'a>> + '_ {
        self.rows[..self.count]
            .iter()
            .map(|row| row.expect("populated Settings search row"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidQuery;

/// Search the selected category or all settings. The caller can
/// supply localized labels. Missing, empty, control-bearing or oversized
/// labels fall back independently to English. Results include the caller's
/// availability state and match displayed labels or the stable route key.
pub fn search<'a>(
    query: &str,
    category: Option<Category>,
    capabilities: Capabilities,
    mut localized: impl FnMut(Setting) -> Option<Labels<'a>>,
) -> Result<Results<'a>, InvalidQuery> {
    if query.len() > MAX_QUERY_BYTES || query.chars().any(char::is_control) {
        return Err(InvalidQuery);
    }
    let mut results = Results {
        rows: [None; ROUTES.len()],
        count: 0,
    };
    let query = query.trim();
    for route in ROUTES {
        if category.is_some_and(|category| route.category != category) {
            continue;
        }
        let labels = localized(route.setting).map_or(route.english, |translated| Labels {
            setting: label_or(translated.setting, route.english.setting),
            category: label_or(translated.category, route.english.category),
        });
        if query.is_empty()
            || [labels.setting, labels.category, route.key]
                .into_iter()
                .any(|label| {
                    label.char_indices().any(|(offset, _)| {
                        let mut tail = label[offset..].chars().flat_map(char::to_lowercase);
                        query
                            .chars()
                            .flat_map(char::to_lowercase)
                            .all(|wanted| tail.next() == Some(wanted))
                    })
                })
        {
            results.rows[results.count] = Some(ResultRow {
                route,
                labels,
                availability: capabilities.for_setting(route.setting),
            });
            results.count += 1;
        }
    }
    Ok(results)
}

fn label_or<'a>(label: &'a str, fallback: &'static str) -> &'a str {
    if label.len() > MAX_LABEL_BYTES
        || label.trim().is_empty()
        || label.chars().any(char::is_control)
    {
        fallback
    } else {
        label
    }
}

#[cfg(test)]
mod tests;
