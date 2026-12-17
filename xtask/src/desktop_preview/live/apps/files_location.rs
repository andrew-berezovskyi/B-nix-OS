//! Bounded editing for a Files directory location before provider admission.

use bnix_files_path::{AbsolutePath, MAX_PATH_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Issue {
    RejectedInput,
    TooLong,
    InvalidPath,
    Unavailable,
}

pub(super) struct LocationEdit {
    draft: String,
    replace_all: bool,
    issue: Option<Issue>,
}

impl LocationEdit {
    pub(super) fn new(path: &AbsolutePath) -> Self {
        Self {
            draft: path.as_str().to_owned(),
            replace_all: true,
            issue: None,
        }
    }

    pub(super) fn draft(&self) -> &str {
        &self.draft
    }

    pub(super) fn issue(&self) -> Option<Issue> {
        self.issue
    }

    pub(super) fn insert(&mut self, input: &str) {
        if input.is_empty() {
            return;
        }
        if input.chars().any(char::is_control) {
            self.issue = Some(Issue::RejectedInput);
            return;
        }
        let retained = if self.replace_all {
            0
        } else {
            self.draft.len()
        };
        if input.len() > MAX_PATH_BYTES - retained {
            self.issue = Some(Issue::TooLong);
            return;
        }
        if self.replace_all {
            self.draft.clear();
            self.replace_all = false;
        }
        self.draft.push_str(input);
        self.issue = None;
    }

    pub(super) fn backspace(&mut self) {
        if self.replace_all {
            self.draft.clear();
            self.replace_all = false;
        } else {
            self.draft.pop();
        }
        self.issue = None;
    }

    pub(super) fn lookup(
        &mut self,
        provider: impl FnOnce(&AbsolutePath) -> Option<u64>,
    ) -> Option<u64> {
        if matches!(self.issue, Some(Issue::RejectedInput | Issue::TooLong)) {
            return None;
        }
        let Ok(path) = AbsolutePath::normalize(self.draft.as_bytes()) else {
            self.issue = Some(Issue::InvalidPath);
            return None;
        };
        let id = provider(&path);
        self.issue = id.is_none().then_some(Issue::Unavailable);
        id
    }
}
