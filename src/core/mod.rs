//! The engine: everything that reads or changes the system. No UI code here.

pub mod browsers;
pub mod cleaner;
pub mod disk;
pub mod dupes;
pub mod fsutil;
pub mod health;
pub mod hygiene;
pub mod optimizer;
pub mod pkgmgr;
pub mod privilege;
pub mod procs;
pub mod safe_rm;
pub mod schedule;
pub mod settings;
pub mod snapshots;
pub mod startup;
pub mod sysinfo;
pub mod targets;
pub mod wiper;

/// Progress sink for long jobs. The UI shows it, the CLI mostly ignores it.
pub trait Reporter: Sync {
    fn report(&self, message: &str, fraction: Option<f32>);
    fn cancelled(&self) -> bool {
        false
    }
}

/// A reporter that drops everything.
pub struct Silent;

impl Reporter for Silent {
    fn report(&self, _message: &str, _fraction: Option<f32>) {}
}
