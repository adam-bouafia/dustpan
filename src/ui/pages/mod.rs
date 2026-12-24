//! One module per sidebar entry, Settings included.

mod clean;
mod disk;
mod dupes;
mod health;
mod issues;
mod perf;
mod settings;
mod snapshots;
mod startup;
mod sysinfo;
mod uninstall;
mod updates;
mod wiper;

use super::{Page, Sh};

pub fn build(page: Page, sh: &Sh) -> gtk::Widget {
    match page {
        Page::Health => health::build(sh),
        Page::Clean => clean::build(sh),
        Page::Issues => issues::build(sh),
        Page::Startup => startup::build(sh),
        Page::Performance => perf::build(sh),
        Page::Updates => updates::build(sh),
        Page::Uninstall => uninstall::build(sh),
        Page::Disk => disk::build(sh),
        Page::Duplicates => dupes::build(sh),
        Page::Snapshots => snapshots::build(sh),
        Page::Wiper => wiper::build(sh),
        Page::Info => sysinfo::build(sh),
        Page::Settings => settings::build(sh),
    }
}

/// Formats a modification time as YYYY-MM-DD.
pub fn date(t: std::time::SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    dt.format("%Y-%m-%d").to_string()
}
