use bnix_task_monitor::{
    Snapshot,
    view::{Identity, Sort, View},
};
use bnix_ui_theme::tokens;

use super::{Ui, t};

const SAMPLES: usize = 3;
const FIRST_ROW_ACTION: u8 = 16;

struct Sample {
    pid: u32,
    previous: Option<u64>,
    current: Option<u64>,
    resident_kib: Option<u64>,
}

const FIXTURES: [Sample; SAMPLES] = [
    Sample {
        pid: 11,
        previous: Some(250_000_000),
        current: Some(375_000_000),
        resident_kib: Some(512),
    },
    Sample {
        pid: 23,
        previous: Some(100_000_000),
        current: Some(350_000_000),
        resident_kib: Some(128),
    },
    Sample {
        pid: 37,
        previous: None,
        current: None,
        resident_kib: None,
    },
];

// Assemble explicit samples in the portable model's local test format.
fn sample_bytes(previous: bool) -> Vec<u8> {
    let mut bytes = b"BNXM\x01\x00\x20\x00\x03\x00\x00\x00\x00\x00\x00\x00".to_vec();
    let timestamp = if previous {
        1_000_000_000_u64
    } else {
        2_000_000_000
    };
    bytes.extend(timestamp.to_le_bytes());
    for sample in FIXTURES {
        let runtime = if previous {
            sample.previous
        } else {
            sample.current
        };
        bytes.extend(sample.pid.to_le_bytes());
        bytes.extend([
            u8::from(runtime.is_some()) | (u8::from(sample.resident_kib.is_some()) << 1),
            0,
            0,
            0,
        ]);
        bytes.extend(1_u64.to_le_bytes());
        bytes.extend(runtime.unwrap_or_default().to_le_bytes());
        bytes.extend((sample.resident_kib.unwrap_or_default() * 1024).to_le_bytes());
    }
    bytes
}

pub(super) struct Monitor {
    view: View<SAMPLES>,
    sort: Sort,
    painted_rows: [Option<Identity>; SAMPLES],
}

impl Monitor {
    pub(super) fn new() -> crate::Result<Self> {
        let previous = sample_bytes(true);
        let current = sample_bytes(false);
        let previous = Snapshot::decode(&previous)
            .map_err(|error| format!("previous Task Monitor sample: {error:?}"))?;
        let current = Snapshot::decode(&current)
            .map_err(|error| format!("current Task Monitor sample: {error:?}"))?;
        let mut view = View::default();
        view.refresh(&current, Some(&previous), Sort::Pid)
            .map_err(|_| "Task Monitor sample capacity exceeded")?;
        Ok(Self {
            view,
            sort: Sort::Pid,
            painted_rows: [None; SAMPLES],
        })
    }

    pub(super) fn activate(&mut self, action: u8) {
        match action {
            1..=3 => {
                self.sort =
                    [Sort::Pid, Sort::CpuUsage, Sort::ResidentBytes][usize::from(action - 1)];
                self.view.sort(self.sort);
                self.painted_rows.fill(None);
            }
            FIRST_ROW_ACTION.. => {
                let index = usize::from(action - FIRST_ROW_ACTION);
                let Some(&Some(painted)) = self.painted_rows.get(index) else {
                    return;
                };
                if self
                    .view
                    .rows()
                    .nth(index)
                    .map(|row| Identity::from(row.process))
                    == Some(painted)
                {
                    self.view.select(painted);
                }
            }
            _ => {}
        }
    }

    pub(super) fn step_selection(&mut self, previous: bool) {
        let Some(last) = self.view.rows().len().checked_sub(1) else {
            return;
        };
        let selected = self.view.selected();
        let current = self
            .view
            .rows()
            .position(|row| Some(Identity::from(row.process)) == selected);
        let next = match (previous, current) {
            (true, Some(index)) => index.saturating_sub(1),
            (false, Some(index)) => (index + 1).min(last),
            (true, None) => last,
            (false, None) => 0,
        };
        let identity = self
            .view
            .rows()
            .nth(next)
            .map(|row| Identity::from(row.process));
        if let Some(identity) = identity {
            self.view.select(identity);
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui<'_, '_>) -> crate::Result {
        self.painted_rows.fill(None);
        let mut painted = [None; SAMPLES];
        let theme = ui.theme();
        let uk = ui.locale_uk();
        ui.text(
            t(uk, "Sample data  /  No live process metrics", "\u{417}\u{440}\u{430}\u{437}\u{43a}\u{438}  /  \u{411}\u{435}\u{437} \u{43f}\u{43e}\u{442}\u{43e}\u{447}\u{43d}\u{438}\u{445} \u{434}\u{430}\u{43d}\u{438}\u{445}"),
            20,
            16,
            300,
            tokens::BODY,
            theme.secondary_text,
        )?;
        for (index, (name, sort)) in [
            ("PID", Sort::Pid),
            (t(uk, "CPU", "\u{426}\u{41f}"), Sort::CpuUsage),
            (
                t(
                    uk,
                    "Memory",
                    "\u{41f}\u{430}\u{43c}\u{2019}\u{44f}\u{442}\u{44c}",
                ),
                Sort::ResidentBytes,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            ui.button(
                name,
                20 + index as u32 * 101,
                48,
                92,
                index as u8 + 1,
                self.sort == sort,
            )?;
        }
        ui.text(
            t(uk, "Process           CPU            Resident", "\u{41f}\u{440}\u{43e}\u{446}\u{435}\u{441}            \u{426}\u{41f}             \u{41f}\u{430}\u{43c}\u{2019}\u{44f}\u{442}\u{44c}"),
            20,
            92,
            300,
            tokens::CODE,
            theme.secondary_text,
        )?;
        for (index, row) in self.view.rows().enumerate() {
            let identity = Identity::from(row.process);
            let y = 118 + index as u32 * 40;
            let cpu = row.cpu_basis_points.map_or_else(
                || t(uk, "N/A", "\u{41d}\u{435}\u{43c}\u{430}\u{454}").into(),
                |bp| format!("{}.{:02}%", bp / 100, bp % 100),
            );
            let resident = row.process.resident_bytes.map_or_else(
                || t(uk, "N/A", "\u{41d}\u{435}\u{43c}\u{430}\u{454}").into(),
                |bytes| format!("{} {}", bytes / 1024, t(uk, "KiB", "\u{41a}\u{456}\u{411}")),
            );
            ui.button(
                &format!("PID {}", row.process.pid),
                20,
                y,
                102,
                FIRST_ROW_ACTION + index as u8,
                self.view.selected() == Some(identity),
            )?;
            ui.text(&cpu, 153, y + 7, 69, tokens::CODE, theme.text)?;
            ui.text(&resident, 258, y + 7, 70, tokens::CODE, theme.text)?;
            painted[index] = Some(identity);
        }
        ui.text(
            t(uk, "Up / Down to select a sample", "\u{421}\u{442}\u{440}\u{456}\u{43b}\u{43a}\u{438} \u{432}\u{433}\u{43e}\u{440}\u{443} \u{456} \u{432}\u{43d}\u{438}\u{437} \u{43f}\u{435}\u{440}\u{435}\u{43c}\u{438}\u{43a}\u{430}\u{44e}\u{442}\u{44c} \u{437}\u{440}\u{430}\u{437}\u{43e}\u{43a}"),
            20, 249, 300, tokens::CAPTION, theme.secondary_text,
        )?;
        self.painted_rows = painted;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_available_sample_metrics_and_retains_raw_identity() {
        let mut monitor = Monitor::new().unwrap();
        let selected = monitor.view.rows().nth(1).unwrap().process.into();
        monitor.view.select(selected);
        monitor.activate(2);
        let mut cpu = monitor.view.rows();
        let first = cpu.next().unwrap();
        assert_eq!(first.process.pid.get(), 23);
        assert_eq!(first.cpu_basis_points, Some(2500));
        let missing = cpu.last().unwrap();
        assert_eq!(missing.cpu_basis_points, None);
        assert_eq!(missing.process.resident_bytes, None);
        monitor.activate(3);
        assert_eq!(monitor.view.rows().next().unwrap().process.pid.get(), 11);
        assert_eq!(monitor.view.selected().unwrap().pid.get(), 23);
    }
    #[test]
    fn keyboard_navigation_uses_sorted_rows_and_revalidates_generation() -> crate::Result {
        let mut monitor = Monitor::new()?;
        monitor.activate(2);
        monitor.step_selection(false);
        assert_eq!(monitor.view.selected().unwrap().pid.get(), 23);
        monitor.step_selection(true);
        assert_eq!(monitor.view.selected().unwrap().pid.get(), 23);
        monitor.step_selection(false);
        assert_eq!(monitor.view.selected().unwrap().pid.get(), 11);
        monitor.step_selection(false);
        let unknown = monitor.view.selected().unwrap();
        assert_eq!(unknown.pid.get(), 37);
        let row = monitor
            .view
            .rows()
            .find(|row| Identity::from(row.process) == unknown)
            .unwrap();
        assert!(row.cpu_basis_points.is_none());
        assert!(row.process.resident_bytes.is_none());
        monitor.step_selection(false);
        assert_eq!(monitor.view.selected(), Some(unknown));

        monitor.activate(3);
        monitor.step_selection(true);
        assert_eq!(monitor.view.selected().unwrap().pid.get(), 23);
        let old = monitor.view.selected().unwrap();
        let mut current = sample_bytes(false);
        let generation_offset = 24 + 32 + 8;
        current[generation_offset..generation_offset + 8].copy_from_slice(&2_u64.to_le_bytes());
        monitor
            .view
            .refresh(&Snapshot::decode(&current).unwrap(), None, Sort::Pid)
            .unwrap();
        assert_eq!(monitor.view.selected(), None);
        monitor.step_selection(false);
        monitor.step_selection(false);
        let replacement = monitor.view.selected().unwrap();
        assert_eq!(replacement.pid, old.pid);
        assert_ne!(replacement.generation, old.generation);

        current.truncate(24);
        current[8..10].copy_from_slice(&0_u16.to_le_bytes());
        monitor
            .view
            .refresh(&Snapshot::decode(&current).unwrap(), None, Sort::Pid)
            .unwrap();
        monitor.step_selection(true);
        monitor.step_selection(false);
        assert_eq!(monitor.view.selected(), None);
        Ok(())
    }

    #[test]
    fn session_arrow_keys_only_select_in_focused_uncovered_task_monitor() -> crate::Result {
        use crate::desktop_preview::live::{
            App, Command, Event, Overlay, Session, paint::Renderer,
        };
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Monitor)?;
        renderer.frame(&mut session)?;
        session.event(Event::DownKey)?;
        let first = session.apps.monitor.view.selected().unwrap();
        assert_eq!(first.pid.get(), 11);
        session.event(Event::DownKey)?;
        assert_eq!(session.apps.monitor.view.selected().unwrap().pid.get(), 23);
        session.event(Event::UpKey)?;
        assert_eq!(session.apps.monitor.view.selected(), Some(first));

        for overlay in [Overlay::Controls, Overlay::Lock] {
            session.command(Command::Overlay(overlay))?;
            session.event(Event::DownKey)?;
            assert_eq!(session.apps.monitor.view.selected(), Some(first));
        }
        session.command(Command::Dismiss)?;
        session.launch(App::Files)?;
        session.event(Event::DownKey)?;
        assert_eq!(session.apps.monitor.view.selected(), Some(first));

        session.launch(App::Monitor)?;
        session.event(Event::DownKey)?;
        session.event(Event::DownKey)?;
        let selected = session.apps.monitor.view.selected().unwrap();
        assert_eq!(selected.pid.get(), 37);
        renderer.frame(&mut session)?;
        assert_eq!(session.apps.monitor.view.selected(), Some(selected));
        Ok(())
    }
    #[test]
    fn rendered_monitor_actions_reject_stale_rows_and_follow_the_new_paint() -> crate::Result {
        use crate::desktop_preview::live::{
            App, Command, Event, Overlay, Session, paint::Renderer,
        };
        use bnix_ui_theme::Mode;

        fn point(session: &mut Session, action: u8) -> (u32, u32) {
            let id = session.windows[App::Monitor.offset()].unwrap().id;
            let window = session
                .scene
                .windows()
                .windows()
                .iter()
                .find(|window| window.id == id)
                .unwrap()
                .bounds;
            let action = session.action_maps[App::Monitor.offset()]
                .iter()
                .find(|target| target.action == action)
                .unwrap()
                .bounds;
            (
                (window.x + action.x + 8) as u32,
                (window.y + action.y + 8) as u32,
            )
        }

        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Monitor)?;
        renderer.frame(&mut session)?;
        let (first_x, first_y) = point(&mut session, FIRST_ROW_ACTION);
        let (sort_x, sort_y) = point(&mut session, 2);
        session.event(Event::Down(sort_x, sort_y))?;
        session.event(Event::Down(first_x, first_y))?;
        assert_eq!(session.apps.monitor.view.selected(), None);

        renderer.frame(&mut session)?;
        session.event(Event::Down(first_x, first_y))?;
        assert_eq!(session.apps.monitor.view.selected().unwrap().pid.get(), 23);
        let mut current = sample_bytes(false);
        let generation_offset = 24 + 32 + 8;
        current[generation_offset..generation_offset + 8].copy_from_slice(&2_u64.to_le_bytes());
        let wide_pid_offset = 24 + 2 * 32;
        current[wide_pid_offset..wide_pid_offset + 4].copy_from_slice(&267_u32.to_le_bytes());
        let previous = sample_bytes(true);
        session
            .apps
            .monitor
            .view
            .refresh(
                &Snapshot::decode(&current).unwrap(),
                Some(&Snapshot::decode(&previous).unwrap()),
                Sort::Pid,
            )
            .unwrap();
        let (second_x, second_y) = point(&mut session, FIRST_ROW_ACTION + 1);
        session.event(Event::Down(first_x, first_y))?;
        session.event(Event::Down(second_x, second_y))?;
        assert_eq!(session.apps.monitor.view.selected(), None);

        renderer.frame(&mut session)?;
        session.event(Event::Down(second_x, second_y))?;
        let updated = session.apps.monitor.view.selected().unwrap();
        assert_eq!(updated.pid.get(), 23);
        assert_eq!(updated.generation.get(), 2);

        let (wide_x, wide_y) = point(&mut session, FIRST_ROW_ACTION + 2);
        for overlay in [Overlay::Controls, Overlay::Lock] {
            session.command(Command::Overlay(overlay))?;
            renderer.frame(&mut session)?;
            session.event(Event::Down(wide_x, wide_y))?;
            session.command(Command::Dismiss)?;
            session.event(Event::Down(wide_x, wide_y))?;
            assert_eq!(session.apps.monitor.view.selected(), Some(updated));
        }
        renderer.frame(&mut session)?;
        session.event(Event::Down(wide_x, wide_y))?;
        assert_eq!(session.apps.monitor.view.selected().unwrap().pid.get(), 267);
        Ok(())
    }

    #[test]
    fn painted_identity_rejects_pid_reuse_even_when_row_index_does_not_change() -> crate::Result {
        let mut monitor = Monitor::new()?;
        // Model the exact row token from the current paint, independent of any
        // later order or identity in the refreshed sample.
        let identity = Identity::from(monitor.view.rows().nth(1).unwrap().process);
        monitor.painted_rows[1] = Some(identity);
        let mut current = sample_bytes(false);
        let generation_offset = 24 + 32 + 8;
        current[generation_offset..generation_offset + 8].copy_from_slice(&2_u64.to_le_bytes());
        monitor
            .view
            .refresh(&Snapshot::decode(&current).unwrap(), None, Sort::Pid)
            .unwrap();
        let replacement = Identity::from(monitor.view.rows().nth(1).unwrap().process);
        assert_eq!(replacement.pid, identity.pid);
        assert_ne!(replacement.generation, identity.generation);
        monitor.activate(FIRST_ROW_ACTION + 1);
        assert_eq!(monitor.view.selected(), None);
        Ok(())
    }
}
