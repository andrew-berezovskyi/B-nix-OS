use bnix_task_monitor::{
    Snapshot,
    view::{Identity, Sort, View},
};
use bnix_ui_theme::tokens;

use super::{Ui, t};

const SAMPLES: usize = 3;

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
        })
    }

    pub(super) fn activate(&mut self, action: u8) {
        match action {
            1..=3 => {
                self.sort =
                    [Sort::Pid, Sort::CpuUsage, Sort::ResidentBytes][usize::from(action - 1)];
                self.view.sort(self.sort);
            }
            11 | 23 | 37 => {
                let identity = self
                    .view
                    .rows()
                    .find(|row| row.process.pid.get() == u32::from(action))
                    .map(|row| Identity::from(row.process));
                if let Some(identity) = identity {
                    self.view.select(identity);
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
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
                row.process.pid.get() as u8,
                self.view.selected() == Some(row.process.into()),
            )?;
            ui.text(&cpu, 153, y + 7, 69, tokens::CODE, theme.text)?;
            ui.text(&resident, 258, y + 7, 70, tokens::CODE, theme.text)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_available_sample_metrics_and_retains_raw_identity() {
        let mut monitor = Monitor::new().unwrap();
        monitor.activate(23);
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
}
