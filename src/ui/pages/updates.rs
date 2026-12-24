use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;

use crate::core::pkgmgr::{self, Update, UpdateKind};
use crate::core::privilege::{self, RootOp};
use crate::ui::task::{self, Task};
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};
use crate::ui::{Page, Sh};

/// One item being installed: (name the output mentions, what the user reads, "1.0 -> 1.1").
type Item = (String, String, String);
type Job = Rc<Task<Result<String, String>>>;

/// "[ 3/12] ..." (dnf5) or "(3/12) ..." (pacman, zypper) at the start of a line.
fn counter(line: &str) -> Option<(u32, u32)> {
    let t = line.trim_start();
    let close = match t.chars().next()? {
        '[' => ']',
        '(' => ')',
        _ => return None,
    };
    let (n, m) = t[1..t.find(close)?].split_once('/')?;
    let (n, m): (u32, u32) = (n.trim().parse().ok()?, m.trim().parse().ok()?);
    (m > 0 && n <= m).then_some((n, m))
}

/// The state of one item in the checklist.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Done,
    Now,
    Failed,
    Waiting,
}

fn set_mark(slot: &gtk::Box, mark: Mark) {
    widgets::clear(slot);
    let (w, tip): (gtk::Widget, &str) = match mark {
        Mark::Now => (gtk::Spinner::builder().spinning(true).build().upcast(), tr!("Installing now")),
        Mark::Done => {
            let i = widgets::icon("object-select-symbolic");
            i.add_css_class("success");
            (i.upcast(), tr!("Installed"))
        }
        Mark::Failed => {
            let i = widgets::icon("dialog-error-symbolic");
            i.add_css_class("error");
            (i.upcast(), tr!("Not installed"))
        }
        Mark::Waiting => {
            let i = widgets::icon("radio-symbolic");
            i.add_css_class("dim-label");
            (i.upcast(), tr!("Waiting"))
        }
    };
    w.set_tooltip_text(Some(tip));
    w.update_property(&[gtk::accessible::Property::Label(tip)]);
    slot.append(&w);
}

/// The checklist of items, scrolling past a few hundred pixels. Returns the slots for the marks.
fn item_list(items: &[(&Item, Mark)]) -> (gtk::ScrolledWindow, Vec<gtk::Box>) {
    let list = widgets::boxed_list();
    let mut slots = Vec::new();
    for ((name, title, change), mark) in items {
        let row = widgets::row(title, change);
        if title != name {
            row.set_tooltip_text(Some(name));
        }
        let slot = gtk::Box::builder().width_request(16).valign(gtk::Align::Center).build();
        set_mark(&slot, *mark);
        row.add_prefix(&slot);
        list.append(&row);
        slots.push(slot);
    }
    let s = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(260)
        .propagate_natural_height(true)
        .build();
    (s, slots)
}

/// The tool's output behind a disclosure, kept scrolled to the end.
struct Log {
    expander: gtk::Expander,
    view: gtk::TextView,
}

impl Log {
    fn new(lines: &[String]) -> Self {
        let view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        view.add_css_class("card");
        let scroll = gtk::ScrolledWindow::builder()
            .child(&view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(120)
            .max_content_height(220)
            .propagate_natural_height(true)
            .build();
        let expander = gtk::Expander::builder().child(&scroll).build();
        let log = Self { expander, view };
        log.set(lines);
        log
    }

    fn set(&self, lines: &[String]) {
        self.expander.set_label(Some(&tr!("Output ({0} lines)", lines.len())));
        let b = self.view.buffer();
        b.set_text(&lines.join("\n"));
        b.place_cursor(&b.end_iter());
        self.view.scroll_mark_onscreen(&b.get_insert());
    }
}

struct RunView {
    root: gtk::Box,
    busy: Busy,
    slots: Vec<gtk::Box>,
    shown: Vec<Mark>,
    log: Log,
}

/// An install in progress. Output lines are read once each, as they arrive.
struct Run {
    kind: UpdateKind,
    items: Vec<Item>,
    done: Vec<bool>,
    current: Option<usize>,
    seen: usize,
    lines: Vec<String>,
    /// The last "[ 3/12]" or "(3/12)" step counter the tool printed (downloads, transaction).
    counter: Option<(u32, u32)>,
    task: Option<Job>,
    view: Option<RunView>,
}

impl Run {
    /// Returns true when new lines came in.
    fn read_output(&mut self, task: &Task<Result<String, String>>) -> bool {
        let (new, total) = task.log_since(self.seen);
        self.seen = total;
        let any = !new.is_empty();
        for line in new {
            if let Some(i) = self.items.iter().position(|(name, ..)| pkgmgr::mentions(&line, name)) {
                if let Some(c) = self.current.filter(|&c| c != i) {
                    self.done[c] = true;
                }
                self.current = Some(i);
            }
            if let Some(c) = counter(&line) {
                self.counter = Some(c);
            }
            if self.lines.len() >= 300 {
                self.lines.remove(0);
            }
            self.lines.push(line);
        }
        any
    }

    fn mark(&self, i: usize) -> Mark {
        if self.done[i] {
            Mark::Done
        } else if self.current == Some(i) {
            Mark::Now
        } else {
            Mark::Waiting
        }
    }

    /// The view, built on first use.
    fn view(&mut self) -> gtk::Box {
        if self.view.is_none() {
            let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
            let busy = Busy::new(false);
            root.append(&busy.root);
            let g = widgets::group(&tr!("Updating {0}", noun(self.kind, self.items.len())), "");
            let shown: Vec<Mark> = (0..self.items.len()).map(|i| self.mark(i)).collect();
            let items: Vec<(&Item, Mark)> = self.items.iter().zip(shown.iter().copied()).collect();
            let (list, slots) = item_list(&items);
            g.add(&list);
            root.append(&g);
            let log = Log::new(&self.lines);
            root.append(&log.expander);
            self.view = Some(RunView { root, busy, slots, shown, log });
            self.update_view(false);
        }
        self.view.as_ref().map(|v| v.root.clone()).expect("built above")
    }

    fn update_view(&mut self, new_lines: bool) {
        let total = self.items.len();
        let done = self.done.iter().filter(|d| **d).count();
        let marks: Vec<Mark> = (0..total).map(|i| self.mark(i)).collect();
        let Some(v) = &mut self.view else { return };
        let message = match self.current {
            Some(i) => tr!("Installing {0}  ({1} of {2})", self.items[i].1, (done + 1).min(total), total),
            None => self.lines.last().cloned().unwrap_or_else(|| self.task.as_ref().map(|t| t.progress().0).unwrap_or_default()),
        };
        // Items done once installing has started; before that the tool's own step counter
        // (downloads), and an empty bar while the password prompt is open.
        let fraction = if self.current.is_some() && total > 0 {
            done as f32 / total as f32
        } else {
            self.counter.map_or(0.0, |(n, m)| n as f32 / m as f32)
        };
        v.busy.set(&message, Some(fraction));
        for (i, m) in marks.into_iter().enumerate() {
            if v.shown[i] != m {
                set_mark(&v.slots[i], m);
                v.shown[i] = m;
            }
        }
        if new_lines {
            v.log.set(&self.lines);
        }
    }
}

/// What the last install did; shown until the user closes it.
struct Outcome {
    kind: UpdateKind,
    error: Option<String>,
    /// Set once the list fetched after the install has been compared with what was installed.
    checked: bool,
    items: Vec<(Item, bool)>,
    lines: Vec<String>,
}

#[derive(Default)]
struct State {
    check: Option<Rc<Busy>>,
    apply: Option<Run>,
    outcome: Option<Outcome>,
    updates: Option<Vec<Update>>,
    error: Option<String>,
    skip: HashSet<String>,
}

struct UpdatesPage {
    sh: Sh,
    recheck: gtk::Button,
    content: gtk::Box,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let recheck = widgets::icon_button("view-refresh-symbolic", tr!("Check for updates"));
    view.header.pack_end(&recheck);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&content);
    let me = Rc::new(UpdatesPage { sh: sh.clone(), recheck: recheck.clone(), content, st: RefCell::default() });
    let m = me.clone();
    recheck.connect_clicked(move |_| m.start());
    let m = me.clone();
    // Opening the page (also from the Health Check count) shows the list straight away.
    sh.on_show(Page::Updates, move || {
        let st = m.st.borrow();
        let idle = st.updates.is_none() && st.check.is_none() && st.apply.is_none();
        drop(st);
        if idle {
            m.start();
        }
    });
    view.root.upcast()
}

const KINDS: [UpdateKind; 4] = [UpdateKind::System, UpdateKind::Flatpak, UpdateKind::Snap, UpdateKind::Firmware];

impl UpdatesPage {
    fn start(self: &Rc<Self>) {
        if self.st.borrow().check.is_some() {
            return;
        }
        let busy = Rc::new(Busy::new(false));
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            |p| {
                p.report_msg(tr!("Checking system packages"));
                let mut error = None;
                let mut all = match pkgmgr::detect().map(|pm| pm.updates()) {
                    Some(Ok(v)) => v,
                    Some(Err(e)) => {
                        error = Some(e.to_string());
                        Vec::new()
                    }
                    None => Vec::new(),
                };
                p.report_msg(tr!("Checking Flatpaks"));
                all.extend(pkgmgr::flatpak_updates());
                p.report_msg(tr!("Checking snaps"));
                all.extend(pkgmgr::snap_updates());
                p.report_msg(tr!("Checking firmware (LVFS)"));
                all.extend(pkgmgr::firmware_updates());
                (all, error)
            },
            move |t| b.set(&t.progress().0, None),
            move |(u, e)| me.checked(u, e),
        );
        self.st.borrow_mut().check = Some(busy);
        self.render();
    }

    fn checked(self: &Rc<Self>, u: Vec<Update>, e: Option<String>) {
        {
            let mut st = self.st.borrow_mut();
            // An item the fresh list still offers was not updated, whatever the tool's exit status said.
            if let Some(o) = st.outcome.as_mut().filter(|o| !o.checked) {
                o.checked = true;
                for ((name, _, _), done) in &mut o.items {
                    if u.iter().any(|x| x.kind == o.kind && x.name == *name) {
                        *done = false;
                    }
                }
                if o.error.is_none() && o.items.iter().all(|(_, d)| *d) {
                    self.sh.toast(tr!("Updates installed"));
                }
            }
            self.sh.badge(Page::Updates, (!u.is_empty()).then(|| (u.len().to_string(), Tone::Accent)));
            st.updates = Some(u);
            st.error = e;
            st.check = None;
        }
        self.render();
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        let mut st = self.st.borrow_mut();
        self.recheck.set_sensitive(st.check.is_none() && st.apply.is_none());
        if let Some(run) = &mut st.apply {
            self.content.append(&run.view());
            return;
        }
        if let Some(o) = &st.outcome {
            self.content.append(&self.outcome_view(o));
        }
        if let Some(b) = &st.check {
            self.content.append(&b.root);
            return;
        }
        let Some(updates) = &st.updates else { return };
        if let Some(e) = &st.error {
            self.content.append(&widgets::status(Tone::Danger, &tr!("System packages could not be checked: {0}", e)));
        }
        if updates.is_empty() {
            self.content.append(&widgets::status(Tone::Success, tr!("Everything is up to date")));
            return;
        }
        for kind in KINDS {
            let list: Vec<&Update> = updates.iter().filter(|u| u.kind == kind).collect();
            if !list.is_empty() {
                self.content.append(&self.kind_group(kind, &list, &st.skip));
            }
        }
    }

    fn kind_group(self: &Rc<Self>, kind: UpdateKind, list: &[&Update], skip: &HashSet<String>) -> adw::PreferencesGroup {
        let title = match kind {
            UpdateKind::System => tr!("System packages"),
            UpdateKind::Flatpak => tr!("Flatpak apps"),
            UpdateKind::Snap => tr!("Snaps"),
            UpdateKind::Firmware => tr!("Firmware"),
        };
        let g = widgets::group(title, "");
        let system = kind == UpdateKind::System;
        let tools = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
        tools.append(&widgets::badge(&list.len().to_string(), Tone::Neutral));
        let label = move |chosen: usize| match kind {
            UpdateKind::System => tr!("Update {0}", plural(chosen as u64, "package", "packages")),
            UpdateKind::Flatpak => tr!("Update all Flatpaks").to_string(),
            UpdateKind::Snap => tr!("Refresh all snaps").to_string(),
            UpdateKind::Firmware => tr!("Install firmware").to_string(),
        };
        let chosen = if system { list.iter().filter(|u| !skip.contains(&u.name)).count() } else { list.len() };
        let go = widgets::primary(&label(chosen), "folder-download-symbolic");
        go.set_sensitive(chosen > 0);
        // One button that flips: "Select all" and "Select none" side by side left the title "…" in a narrow window.
        let pick_label = |all: bool| if all { tr!("Select none") } else { tr!("Select all") };
        let pick = system.then(|| {
            let b = widgets::flat(pick_label(chosen == list.len()), "");
            let me = self.clone();
            b.connect_clicked(move |_| {
                {
                    let mut st = me.st.borrow_mut();
                    let names: Vec<String> =
                        st.updates.iter().flatten().filter(|u| u.kind == UpdateKind::System).map(|u| u.name.clone()).collect();
                    let all = names.iter().all(|n| !st.skip.contains(n));
                    st.skip.clear();
                    if all {
                        st.skip.extend(names);
                    }
                }
                me.render();
            });
            tools.append(&b);
            b
        });
        tools.append(&go);
        g.set_header_suffix(Some(&tools));
        let me = self.clone();
        go.connect_clicked(move |b| me.ask(kind, b));
        for u in list.iter().take(400) {
            let new = if !u.version.is_empty() && u.version == u.current { tr!("{0} (new build)", u.version) } else { change(u) };
            let row = if system {
                let (row, check) = widgets::check_row(&u.title, &new, !skip.contains(&u.name));
                check.set_tooltip_text(Some(&tr!("Include {0}", u.name)));
                let (me, name, go, pick, total) = (self.clone(), u.name.clone(), go.clone(), pick.clone(), list.len());
                check.connect_toggled(move |c| {
                    let n = {
                        let mut st = me.st.borrow_mut();
                        if c.is_active() {
                            st.skip.remove(&name);
                        } else {
                            st.skip.insert(name.clone());
                        }
                        st.updates.iter().flatten().filter(|u| u.kind == UpdateKind::System && !st.skip.contains(&u.name)).count()
                    };
                    go.set_child(Some(&adw::ButtonContent::builder().label(label(n)).icon_name("folder-download-symbolic").build()));
                    go.set_sensitive(n > 0);
                    if let Some(p) = &pick {
                        p.set_label(pick_label(n == total));
                    }
                });
                row
            } else {
                widgets::row(&u.title, &new)
            };
            if !u.version.is_empty() && u.version == u.current {
                row.set_tooltip_text(Some(tr!("Same version number, rebuilt with newer libraries or fixes")));
            } else if u.title != u.name {
                row.set_tooltip_text(Some(&u.name));
            }
            let src = widgets::dim(&u.source);
            src.set_wrap(false);
            src.set_ellipsize(gtk::pango::EllipsizeMode::End);
            src.set_max_width_chars(20);
            src.add_css_class("caption");
            row.add_suffix(&src);
            g.add(&row);
        }
        if list.len() > 400 {
            g.add(&widgets::dim(&tr!("and {0} more", list.len() - 400)));
        }
        g
    }

    fn picked(&self, kind: UpdateKind) -> Vec<Update> {
        let st = self.st.borrow();
        st.updates
            .iter()
            .flatten()
            .filter(|u| u.kind == kind && (kind != UpdateKind::System || !st.skip.contains(&u.name)))
            .cloned()
            .collect()
    }

    fn ask(self: &Rc<Self>, kind: UpdateKind, anchor: &gtk::Button) {
        let picked = self.picked(kind);
        let names: Vec<String> = picked.iter().map(|u| format!("{}  {}", u.title, change(u)).trim_end().to_string()).collect();
        let n = names.len() as u64;
        let c = match kind {
            UpdateKind::Firmware => Confirm::new(
                tr!("Install {0}?", plural(n, "firmware update", "firmware updates")),
                tr!("Keep the computer plugged in. Some devices update at the next restart."),
                tr!("Install"),
            )
            .danger(),
            UpdateKind::System => Confirm::new(
                tr!("Update {0}?", plural(n, "system package", "system packages")),
                tr!("Asks for your password. Restart afterwards if the kernel was updated."),
                tr!("Update"),
            ),
            UpdateKind::Flatpak => Confirm::new(
                tr!("Update {0}?", plural(n, "Flatpak", "Flatpaks")),
                tr!("Running apps pick up the new version when you restart them."),
                tr!("Update"),
            ),
            UpdateKind::Snap => Confirm::new(
                tr!("Refresh {0}?", plural(n, "snap", "snaps")),
                tr!("Running apps pick up the new version when you restart them."),
                tr!("Refresh"),
            ),
        };
        let me = self.clone();
        c.items(names).show(anchor, move || {
            let picked = me.picked(kind);
            let items = picked.iter().map(|u| (u.name.clone(), u.title.clone(), change(u))).collect();
            // An empty list means "everything", which also pulls in new dependencies.
            let names = if kind == UpdateKind::System && !me.st.borrow().skip.is_empty() {
                picked.iter().map(|u| u.name.clone()).collect()
            } else {
                Vec::new()
            };
            me.run(kind, names, items);
        });
    }

    fn run(self: &Rc<Self>, kind: UpdateKind, names: Vec<String>, items: Vec<Item>) {
        let n = items.len();
        {
            let mut st = self.st.borrow_mut();
            st.outcome = None;
            st.apply = Some(Run {
                kind,
                items,
                done: vec![false; n],
                current: None,
                seen: 0,
                lines: Vec::new(),
                counter: None,
                task: None,
                view: None,
            });
        }
        self.render();
        let (me, me2) = (self.clone(), self.clone());
        let job = task::run(
            move |p| {
                let r = match kind {
                    UpdateKind::System => {
                        privilege::run_as_root(&[RootOp::Upgrade { names }], p).and_then(|v| match v.into_iter().find(|x| !x.ok) {
                            Some(x) => Err(anyhow::anyhow!(x.output)),
                            None => Ok(String::new()),
                        })
                    }
                    UpdateKind::Flatpak => {
                        p.report_msg(tr!("Updating Flatpaks"));
                        pkgmgr::flatpak_update_all(p)
                    }
                    UpdateKind::Snap => {
                        p.report_msg(tr!("Refreshing snaps"));
                        pkgmgr::snap_refresh_all(p)
                    }
                    UpdateKind::Firmware => {
                        p.report_msg(tr!("Installing firmware"));
                        pkgmgr::firmware_update_all(p)
                    }
                };
                r.map_err(|e| e.to_string())
            },
            move |t| {
                if let Some(run) = &mut me.st.borrow_mut().apply {
                    let new = run.read_output(t);
                    run.update_view(new);
                }
            },
            move |r| me2.finished(r),
        );
        if let Some(run) = &mut self.st.borrow_mut().apply {
            run.task = Some(job);
        }
    }

    fn finished(self: &Rc<Self>, r: Result<String, String>) {
        let Some(mut run) = self.st.borrow_mut().apply.take() else { return };
        if let Some(t) = run.task.take() {
            run.read_output(&t);
        }
        let error = r.err();
        if error.is_none() {
            // The tool reported success; the check that follows unticks anything still on offer.
            run.done.iter_mut().for_each(|d| *d = true);
        } else if let Some(c) = run.current {
            run.done[c] = false; // it was in progress when the tool stopped
        }
        self.st.borrow_mut().outcome =
            Some(Outcome { kind: run.kind, error, checked: false, items: run.items.into_iter().zip(run.done).collect(), lines: run.lines });
        self.start();
    }

    fn outcome_view(self: &Rc<Self>, o: &Outcome) -> gtk::Box {
        let done = o.items.iter().filter(|(_, d)| *d).count();
        let total = o.items.len();
        let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
        card.add_css_class("card");
        let inner = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(18)
            .margin_end(18)
            .build();
        card.append(&inner);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let status = match &o.error {
            None if done == total => widgets::status(Tone::Success, &tr!("Updated {0}", noun(o.kind, total))),
            None => widgets::status(Tone::Warning, &tr!("Updated {0} of {1}. The rest are still waiting.", done, total)),
            Some(e) => widgets::status(Tone::Danger, &tr!("The update stopped after {0} of {1}: {2}", done, total, e)),
        };
        status.set_hexpand(true);
        top.append(&status);
        let close = widgets::icon_button("window-close-symbolic", tr!("Close"));
        close.add_css_class("flat");
        let me = self.clone();
        close.connect_clicked(move |_| {
            me.st.borrow_mut().outcome = None;
            me.render();
        });
        top.append(&close);
        inner.append(&top);
        let kernel = o.items.iter().any(|((name, ..), d)| {
            *d && (name.starts_with("kernel") || name == "linux" || name.starts_with("linux-image") || name.starts_with("linux-lts"))
        });
        let note = match o.kind {
            UpdateKind::System if kernel => {
                Some((Tone::Warning, tr!("A new kernel was installed. Restart the computer to start using it.")))
            }
            UpdateKind::System if done > 0 => Some((Tone::Neutral, tr!("Restart apps and services you use to load the new versions."))),
            UpdateKind::Flatpak | UpdateKind::Snap if done > 0 => {
                Some((Tone::Neutral, tr!("Apps that were open keep the old version until you restart them.")))
            }
            UpdateKind::Firmware if done > 0 => Some((Tone::Warning, tr!("Some devices finish the update at the next restart."))),
            _ => None,
        };
        if let Some((tone, text)) = note {
            inner.append(&widgets::status(tone, text));
        }
        let items: Vec<(&Item, Mark)> = o.items.iter().map(|(i, d)| (i, if *d { Mark::Done } else { Mark::Failed })).collect();
        let (list, _) = item_list(&items);
        inner.append(&gtk::Expander::builder().label(tr!("What was installed ({0} of {1})", done, total)).child(&list).build());
        inner.append(&Log::new(&o.lines).expander);
        card
    }
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() { "-" } else { s }
}

/// "1.0 -> 1.1", just the new version when the installed one is unknown, or nothing.
fn change(u: &Update) -> String {
    if u.current.is_empty() || u.current == u.version {
        u.version.clone()
    } else {
        format!("{} \u{2192} {}", u.current, or_dash(&u.version))
    }
}

fn noun(kind: UpdateKind, n: usize) -> String {
    let n = n as u64;
    match kind {
        UpdateKind::System => plural(n, "package", "packages"),
        UpdateKind::Flatpak => plural(n, tr!("Flatpak"), tr!("Flatpaks")),
        UpdateKind::Snap => plural(n, "snap", "snaps"),
        UpdateKind::Firmware => plural(n, tr!("firmware update"), tr!("firmware updates")),
    }
}

trait Msg {
    fn report_msg(&self, m: &str);
}

impl<T: crate::core::Reporter + ?Sized> Msg for T {
    fn report_msg(&self, m: &str) {
        self.report(m, None);
    }
}

#[cfg(test)]
mod tests {
    use super::counter;

    #[test]
    fn reads_step_counters_of_package_tools() {
        assert_eq!(counter("[ 3/12] foo-0:1.2-1.fc44.x86_64  100% |"), Some((3, 12)));
        assert_eq!(counter("(2/5) upgrading bar"), Some((2, 5)));
        assert_eq!(counter("[9/3] nonsense"), None);
        assert_eq!(counter("Upgrading foo"), None);
    }
}
