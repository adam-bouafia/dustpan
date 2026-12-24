use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::SystemTime;

use adw::prelude::*;

use crate::core::cleaner::{self, with_commas};
use crate::core::fsutil::{self, human};
use crate::core::health::{self, Area, Report};
use crate::core::hygiene;
use crate::ui::task::{self, Task};
use crate::ui::widgets::{self, Busy, Confirm, Ring, Tone, plural};
use crate::ui::{Page, Sh, when};

/// What "Fix selected" did.
struct FixResult {
    freed: u64,
    fixed: usize,
    errors: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Rowkind {
    Junk,
    Privacy,
    Updates,
    Broken,
    Startup,
    Space,
}

impl Rowkind {
    const ALL: [Rowkind; 6] = [Rowkind::Junk, Rowkind::Privacy, Rowkind::Updates, Rowkind::Broken, Rowkind::Startup, Rowkind::Space];

    fn area(self) -> Area {
        match self {
            Rowkind::Junk => Area::Junk,
            Rowkind::Privacy => Area::Privacy,
            Rowkind::Updates => Area::Updates,
            Rowkind::Broken => Area::Issues,
            Rowkind::Startup => Area::Startup,
            Rowkind::Space => Area::Space,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Rowkind::Junk => tr!("Junk files"),
            Rowkind::Privacy => tr!("Privacy traces"),
            Rowkind::Updates => tr!("Updates"),
            Rowkind::Broken => tr!("Broken items"),
            Rowkind::Startup => tr!("Startup load"),
            Rowkind::Space => tr!("Free space"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Rowkind::Junk => "edit-clear-all-symbolic",
            Rowkind::Privacy => "view-conceal-symbolic",
            Rowkind::Updates => "software-update-available-symbolic",
            Rowkind::Broken => "applications-engineering-symbolic",
            Rowkind::Startup => "system-run-symbolic",
            Rowkind::Space => "drive-harddisk-symbolic",
        }
    }

    /// Fixed right here by "Fix selected"; the others open their page.
    fn fixable(self) -> bool {
        matches!(self, Rowkind::Junk | Rowkind::Privacy | Rowkind::Broken)
    }

    fn page(self) -> (Page, &'static str) {
        match self {
            Rowkind::Junk | Rowkind::Privacy => (Page::Clean, tr!("Review")),
            Rowkind::Updates => (Page::Updates, tr!("Open Updates")),
            Rowkind::Broken => (Page::Issues, tr!("Review")),
            Rowkind::Startup => (Page::Startup, tr!("Manage")),
            Rowkind::Space => (Page::Disk, tr!("Analyse")),
        }
    }

    fn value(self, r: &Report) -> String {
        match self {
            Rowkind::Junk => {
                if r.junk_bytes == 0 {
                    tr!("None").into()
                } else {
                    tr!("{0} in {1}", human(r.junk_bytes), plural(r.junk_ids.len() as u64, "item", "items"))
                }
            }
            Rowkind::Privacy => {
                plural(r.privacy_items, "trace", "traces").replace(&r.privacy_items.to_string(), &with_commas(r.privacy_items))
            }
            Rowkind::Updates => plural(r.updates as u64, "update", "updates"),
            Rowkind::Broken => plural(r.issues.len() as u64, "item", "items"),
            Rowkind::Startup => plural(r.startup_apps as u64, "app", "apps"),
            Rowkind::Space => free_percent(r.free_percent),
        }
    }

    fn has_work(self, r: &Report) -> bool {
        match self {
            Rowkind::Junk => r.junk_bytes > 0,
            Rowkind::Privacy => r.privacy_items > 0,
            Rowkind::Broken => !r.issues.is_empty(),
            _ => false,
        }
    }
}

fn free_percent(pct: f32) -> String {
    tr!("{0} free", format!("{pct:.0}%"))
}

fn penalty(r: &Report, area: Area) -> f32 {
    r.points.iter().filter(|x| x.area == area).map(|x| x.penalty).sum()
}

/// Badge colour for lost points: yellow, red from 10.
fn impact_tone(points: f32) -> Tone {
    if points < 10.0 { Tone::Warning } else { Tone::Danger }
}

#[derive(Default)]
struct State {
    report: Option<Report>,
    at: Option<SystemTime>,
    /// Areas ticked for "Fix selected".
    chosen: HashSet<Rowkind>,
    check: Option<Rc<Task<Report>>>,
    fix: Option<Rc<Task<FixResult>>>,
    busy: Option<Rc<Busy>>,
}

struct HealthPage {
    sh: Sh,
    content: gtk::Box,
    rerun: gtk::Button,
    ring: Rc<Ring>,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let rerun = widgets::icon_button("view-refresh-symbolic", tr!("Run again"));
    view.header.pack_end(&rerun);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&content);
    let me = Rc::new(HealthPage { sh: sh.clone(), content, rerun: rerun.clone(), ring: Ring::new(112), st: RefCell::default() });
    let m = me.clone();
    rerun.connect_clicked(move |_| m.start());
    me.render();
    view.root.upcast()
}

impl HealthPage {
    fn start(self: &Rc<Self>) {
        let settings = self.sh.settings();
        self.ring.reset();
        let busy = Rc::new(Busy::new(true));
        let me = self.clone();
        let b = busy.clone();
        let t = task::run(
            move |p| health::check(&settings, settings.health_updates, p),
            move |t| {
                let (m, f) = t.progress();
                b.set(&tr!("Checking: {0}", m), f);
            },
            move |r| me.done(r),
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        {
            let mut st = self.st.borrow_mut();
            st.check = Some(t);
            st.busy = Some(busy);
        }
        self.render();
    }

    fn done(self: &Rc<Self>, r: Report) {
        let sh = &self.sh;
        sh.badge(Page::Health, Some((r.score.to_string(), widgets::score_tone(r.score))));
        sh.badge(Page::Clean, (r.junk_bytes > 50 << 20).then(|| (human(r.junk_bytes), Tone::Neutral)));
        sh.badge(Page::Issues, (!r.issues.is_empty()).then(|| (r.issues.len().to_string(), Tone::Warning)));
        sh.badge(Page::Updates, (r.updates > 0).then(|| (r.updates.to_string(), Tone::Accent)));
        (sh.issues_found.borrow())(r.issues.clone());
        {
            let mut st = self.st.borrow_mut();
            st.chosen = Rowkind::ALL.into_iter().filter(|k| matches!(k, Rowkind::Junk | Rowkind::Broken) && k.has_work(&r)).collect();
            st.report = Some(r);
            st.at = Some(SystemTime::now());
            st.check = None;
            st.busy = None;
        }
        self.render();
    }

    fn start_fix(self: &Rc<Self>) {
        let st = self.st.borrow();
        let Some(r) = &st.report else { return };
        let mut ids: Vec<String> = Vec::new();
        if st.chosen.contains(&Rowkind::Junk) {
            ids.extend(r.junk_ids.iter().cloned());
        }
        if st.chosen.contains(&Rowkind::Privacy) {
            ids.extend(r.privacy_ids.iter().cloned());
        }
        let targets: Vec<_> = r.targets.iter().filter(|t| ids.contains(&t.id)).cloned().collect();
        let issues = if st.chosen.contains(&Rowkind::Broken) { r.issues.clone() } else { Vec::new() };
        drop(st);
        let settings = self.sh.settings();
        let busy = Rc::new(Busy::new(true));
        let (me, b) = (self.clone(), busy.clone());
        let t = task::run(
            move |p| {
                let refs: Vec<_> = targets.iter().collect();
                let clean = if refs.is_empty() { cleaner::CleanReport::default() } else { cleaner::clean(&refs, &settings, p) };
                let (fixed, mut errors) = if issues.is_empty() { (0, Vec::new()) } else { hygiene::fix(&issues) };
                errors.extend(clean.errors);
                FixResult { freed: clean.freed, fixed, errors }
            },
            move |t| {
                let (m, f) = t.progress();
                b.set(&m, f);
            },
            move |r| me.fixed(r),
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        {
            let mut st = self.st.borrow_mut();
            st.fix = Some(t);
            st.busy = Some(busy);
        }
        self.render();
    }

    fn fixed(self: &Rc<Self>, r: FixResult) {
        let mut parts = Vec::new();
        if r.freed > 0 {
            parts.push(tr!("Freed {0}", human(r.freed)));
        }
        if r.fixed > 0 {
            parts.push(tr!("fixed {0}", plural(r.fixed as u64, "item", "items")));
        }
        self.sh.toast(if parts.is_empty() { tr!("Nothing needed fixing").to_string() } else { parts.join(", ") });
        for e in r.errors.iter().take(3) {
            self.sh.error(e);
        }
        {
            let mut st = self.st.borrow_mut();
            st.fix = None;
            st.busy = None;
        }
        // Show the new score straight away; the ring counts from the old score to the new one.
        let settings = self.sh.settings();
        let me = self.clone();
        let busy = Rc::new(Busy::new(true));
        let b = busy.clone();
        let t = task::run(
            move |p| health::check(&settings, settings.health_updates, p),
            move |t| {
                let (m, f) = t.progress();
                b.set(&tr!("Checking: {0}", m), f);
            },
            move |r| me.done(r),
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        let mut st = self.st.borrow_mut();
        st.check = Some(t);
        st.busy = Some(busy);
        drop(st);
        self.render();
    }

    fn confirm_fix(self: &Rc<Self>, anchor: &gtk::Button) {
        let st = self.st.borrow();
        let Some(r) = &st.report else { return };
        let mut items = Vec::new();
        let mut root = 0;
        if st.chosen.contains(&Rowkind::Junk) {
            items.push(tr!("Junk files: {0}", Rowkind::Junk.value(r)));
            root += r.targets.iter().filter(|t| r.junk_ids.contains(&t.id) && t.needs_root()).count();
        }
        if st.chosen.contains(&Rowkind::Privacy) {
            items.push(tr!(
                "Privacy traces: {0} (browsing history and cookies; sites you keep are not touched)",
                with_commas(r.privacy_items)
            ));
        }
        if st.chosen.contains(&Rowkind::Broken) {
            items.push(tr!("Broken items: {0} (each file is backed up first)", r.issues.len()));
        }
        let mut body = tr!("These will be removed or fixed:").to_string();
        if root > 0 {
            body = tr!("These will be removed or fixed. {0} needs your password.", plural(root as u64, "system item", "system items"));
        }
        let privacy = st.chosen.contains(&Rowkind::Privacy);
        drop(st);
        if self.sh.settings.borrow().confirm_clean || privacy {
            let mut c = Confirm::new(tr!("Fix the selected items?"), body, tr!("Fix selected")).items(items);
            if privacy {
                c = c.danger();
            }
            let me = self.clone();
            c.show(anchor, move || me.start_fix());
        } else {
            self.start_fix();
        }
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        let st = self.st.borrow();
        let busy = st.busy.clone();
        self.rerun.set_visible(st.report.is_some() && busy.is_none());
        if let Some(b) = &busy {
            self.content.append(&b.root);
            if st.fix.is_some() {
                return;
            }
        }
        match (&st.report, &busy) {
            (Some(r), None) => self.content.append(&self.summary(r, &st)),
            (None, None) => {
                // Before the first scan: what we already know, the action, and what will be checked.
                self.content.append(&vitals());
                let run = widgets::primary(tr!("Run Health Check"), "");
                run.add_css_class("pill");
                run.set_halign(gtk::Align::Center);
                let me = self.clone();
                run.connect_clicked(move |_| me.start());
                self.content.append(&run);
            }
            _ => {}
        }
        // The same list the result fills in, so nothing jumps when the scan ends.
        let report = if busy.is_some() { None } else { st.report.as_ref() };
        self.content.append(&self.areas(report, &st.chosen));
    }

    /// Ring, status sentence, last scan, actions. The ring colour and the words carry the state.
    fn summary(self: &Rc<Self>, r: &Report, st: &State) -> gtk::Widget {
        let card = gtk::Box::builder().spacing(18).build();
        card.add_css_class("card");
        let inner = gtk::Box::builder().spacing(18).margin_top(18).margin_bottom(18).margin_start(18).margin_end(18).hexpand(true).build();
        card.append(&inner);
        if self.ring.root.parent().is_some() {
            self.ring.root.unparent();
        }
        inner.append(&self.ring.root);
        self.ring.set(r.score);
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).valign(gtk::Align::Center).hexpand(true).build();
        let issues_found = r.points.len();
        if issues_found == 0 {
            let s = widgets::status(Tone::Success, tr!("No issues found"));
            s.add_css_class("title-4");
            text.append(&s);
        } else {
            let tone = widgets::score_tone(r.score);
            let mut line = tr!("{0} found", plural(issues_found as u64, "issue", "issues"));
            if r.junk_bytes > 0 {
                line = tr!("{0}. {1} can be freed", line, human(r.junk_bytes));
            }
            let s = widgets::status(tone, &format!("{line}."));
            s.add_css_class("title-4");
            text.append(&s);
        }
        if let Some(at) = st.at {
            text.append(&widgets::dim(&tr!("Last scan {0}", when(at))));
        }
        inner.append(&text);
        let buttons = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).valign(gtk::Align::Center).build();
        let fix = widgets::primary(tr!("Fix selected"), "object-select-symbolic");
        fix.set_sensitive(st.chosen.iter().any(|k| k.has_work(r)));
        let me = self.clone();
        fix.connect_clicked(move |b| me.confirm_fix(b));
        let review = widgets::secondary(tr!("Review details"), "view-list-bullet-symbolic");
        let sh = self.sh.clone();
        review.connect_clicked(move |_| sh.goto(Page::Clean));
        buttons.append(&fix);
        buttons.append(&review);
        inner.append(&buttons);
        card.upcast()
    }

    /// One row per area, fixed or not, so the breakdown always adds up. Without a report (before
    /// and during the scan) the numbers wait as a dash.
    fn areas(self: &Rc<Self>, r: Option<&Report>, chosen: &HashSet<Rowkind>) -> adw::PreferencesGroup {
        let g = widgets::group(tr!("What is checked"), "");
        for kind in Rowkind::ALL {
            let pts = r.map_or(0.0, |r| penalty(r, kind.area()));
            // The numbers on the right say what was found; a subtitle only for an area with nothing to do.
            // A little junk costs no points but can still be cleaned: do not call it nothing.
            let idle = r.is_some_and(|r| !kind.has_work(r) && !r.points.iter().any(|x| x.area == kind.area()));
            let row = widgets::row(kind.title(), if idle { tr!("Nothing to do") } else { "" });
            // Every row has the same checkbox slot, so icons and titles line up.
            let check = gtk::CheckButton::builder().valign(gtk::Align::Center).active(chosen.contains(&kind)).build();
            if kind.fixable() {
                check.set_sensitive(r.is_some_and(|r| kind.has_work(r)));
                check.set_tooltip_text(Some(&tr!("Include {0} in Fix selected", kind.title().to_lowercase())));
                check
                    .update_property(&[gtk::accessible::Property::Label(&tr!("Include {0} in Fix selected", kind.title().to_lowercase()))]);
                let me = self.clone();
                check.connect_toggled(move |c| {
                    {
                        let mut st = me.st.borrow_mut();
                        if c.is_active() {
                            st.chosen.insert(kind);
                        } else {
                            st.chosen.remove(&kind);
                        }
                    }
                    // Only the button's state depends on the ticks; rebuild after the click is handled.
                    let me = me.clone();
                    gtk::glib::idle_add_local_once(move || me.render());
                });
            } else {
                check.set_opacity(0.0);
                check.set_can_target(false);
                check.set_can_focus(false);
                check.update_state(&[gtk::accessible::State::Hidden(true)]);
            }
            // Prefixes are added from the title outwards: the icon, then the checkbox before it.
            row.add_prefix(&widgets::icon(kind.icon()));
            row.add_prefix(&check);
            // Lost points are a badge like the sidebar's, so they read yellow (red from 10 points), not as dark text.
            let impact: gtk::Widget = match r {
                None => widgets::dim_num(widgets::NO_VALUE).upcast(),
                Some(_) if pts > 0.0 => widgets::badge(&tr!("-{0} points", format!("{pts:.0}")), impact_tone(pts)).upcast(),
                Some(_) => {
                    let l = widgets::num(tr!("None"));
                    l.add_css_class(Tone::Success.class());
                    l.upcast()
                }
            };
            impact.set_hexpand(true);
            impact.set_halign(gtk::Align::End);
            // A fixed column, so the values after it line up whatever the badge's width.
            let column = gtk::Box::builder().width_request(96).build();
            column.append(&impact);
            row.add_suffix(&column);
            let value = match r {
                Some(r) => widgets::num(&kind.value(r)),
                // Free space is known without a scan; the rest waits for it.
                None if kind == Rowkind::Space => widgets::num(
                    &fsutil::fs_space(&fsutil::home())
                        .filter(|(_, t)| *t > 0)
                        .map(|(f, t)| free_percent(f as f32 / t as f32 * 100.0))
                        .unwrap_or_default(),
                ),
                None => widgets::dim_num(widgets::NO_VALUE),
            };
            value.set_width_chars(16);
            row.add_suffix(&value);
            let (page, label) = kind.page();
            row.add_suffix(&widgets::icon("go-next-symbolic"));
            row.set_activatable(true);
            row.set_tooltip_text(Some(label));
            let sh = self.sh.clone();
            row.connect_activated(move |_| sh.goto(page));
            g.add(&row);
        }
        g
    }
}

/// System, package manager and free space, read without a scan.
fn vitals() -> adw::PreferencesGroup {
    let g = widgets::group(tr!("This computer"), "");
    let space =
        fsutil::fs_space(&fsutil::home()).map(|(free, total)| tr!("{0} free of {1}", human(free), human(total))).unwrap_or_default();
    let pm = crate::core::pkgmgr::detect().map(|p| p.name().to_string()).unwrap_or_default();
    for (label, value) in
        [(tr!("System"), crate::core::sysinfo::os_release("PRETTY_NAME")), (tr!("Package manager"), pm), (tr!("Free space"), space)]
    {
        let r = widgets::row(label, "");
        r.add_suffix(&widgets::value(if value.is_empty() { "-" } else { &value }));
        g.add(&r);
    }
    g
}
