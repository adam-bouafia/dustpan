use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use adw::prelude::*;

use crate::core::cleaner::{self, CleanReport, Finding, with_commas};
use crate::core::fsutil::{self, human};
use crate::core::procs;
use crate::core::targets::{self, Group, Risk, Target};
use crate::ui::task::{self, Task};
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};
use crate::ui::{Page, Sh};

#[derive(Default)]
struct State {
    targets: Vec<Target>,
    findings: HashMap<String, Finding>,
    group: usize,
    filter: String,
    scan: Option<Rc<Task<Vec<Finding>>>>,
    clean: Option<Rc<Task<CleanReport>>>,
    loaded: bool,
}

struct CleanPage {
    sh: Sh,
    busy_slot: gtk::Box,
    list: gtk::Box,
    total: gtk::Label,
    analyse: gtk::Button,
    clean: gtk::Button,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let (total, buttons) = widgets::action_bar(&view);
    let analyse = widgets::secondary(tr!("Analyse"), "system-search-symbolic");
    let clean = widgets::primary(tr!("Clean selected"), "edit-clear-all-symbolic");
    buttons.append(&analyse);
    buttons.append(&clean);

    // Group switcher and filter, then the busy line, then one boxed list per app.
    let groups: Vec<String> = Group::ALL.iter().map(|g| g.label().to_string()).collect();
    let tools = gtk::Box::builder().spacing(12).build();
    let filter = gtk::SearchEntry::builder().placeholder_text(tr!("Filter items")).hexpand(true).build();
    let all = widgets::flat(tr!("Select all"), "");
    let none = widgets::flat(tr!("Select none"), "");
    tools.append(&filter);
    tools.append(&all);
    tools.append(&none);
    let busy_slot = widgets::slot();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let me = Rc::new(CleanPage {
        sh: sh.clone(),
        busy_slot: busy_slot.clone(),
        list: list.clone(),
        total,
        analyse: analyse.clone(),
        clean: clean.clone(),
        st: RefCell::default(),
    });
    let m = me.clone();
    let switcher = widgets::segmented(&groups, 0, move |i| {
        m.st.borrow_mut().group = i;
        m.fill();
    });
    switcher.set_halign(gtk::Align::Center);
    widgets::shrinkable(&switcher);
    view.body.append(&switcher);
    view.body.append(&tools);
    view.body.append(&busy_slot);
    view.body.append(&list);

    let m = me.clone();
    filter.connect_search_changed(move |e| {
        m.st.borrow_mut().filter = e.text().to_lowercase();
        m.fill();
    });
    let m = me.clone();
    all.connect_clicked(move |_| m.select_shown(true));
    let m = me.clone();
    none.connect_clicked(move |_| m.select_shown(false));
    let m = me.clone();
    analyse.connect_clicked(move |_| m.analyze());
    let m = me.clone();
    clean.connect_clicked(move |b| m.ask_clean(b));
    let m = me.clone();
    sh.on_show(Page::Clean, move || {
        let st = m.st.borrow();
        let idle = !st.loaded && st.scan.is_none() && st.clean.is_none();
        drop(st);
        if idle {
            m.analyze();
        }
    });
    me.footer();
    view.root.upcast()
}

impl CleanPage {
    fn busy(&self, b: Option<&Busy>) {
        widgets::fill(&self.busy_slot, b.map(|b| b.root.upcast_ref()));
        let idle = b.is_none();
        self.analyse.set_sensitive(idle);
        self.clean.set_sensitive(idle && self.selected().next().is_some());
    }

    fn analyze(self: &Rc<Self>) {
        let targets = targets::build(&self.sh.settings.borrow());
        let (t, s) = (targets.clone(), self.sh.settings());
        let busy = Rc::new(Busy::new(false));
        let (me, b) = (self.clone(), busy.clone());
        let task = task::run(
            move |p| cleaner::scan(&t, &s, p),
            move |t| {
                let (m, f) = t.progress();
                b.set(&tr!("Measuring: {0}", m), f);
            },
            move |found| {
                {
                    let mut st = me.st.borrow_mut();
                    st.findings = found.into_iter().map(|f| (f.id.clone(), f)).collect();
                    st.scan = None;
                }
                me.busy(None);
                me.fill();
            },
        );
        {
            let mut st = self.st.borrow_mut();
            st.targets = targets;
            st.findings.clear();
            st.scan = Some(task);
            st.loaded = true;
        }
        self.busy(Some(&busy));
        self.fill();
    }

    fn selected(&self) -> impl Iterator<Item = Target> {
        let s = self.sh.settings.borrow();
        let chosen: Vec<Target> = self.st.borrow().targets.iter().filter(|t| s.is_selected(&t.id, t.default_on)).cloned().collect();
        chosen.into_iter()
    }

    fn bytes(&self, t: &Target) -> u64 {
        self.st.borrow().findings.get(&t.id).filter(|f| f.blocked.is_none()).map(|f| f.bytes).unwrap_or(0)
    }

    /// The selected total and the two actions in the bottom bar.
    fn footer(&self) {
        let selected: Vec<Target> = self.selected().collect();
        let bytes: u64 = selected.iter().map(|t| self.bytes(t)).sum();
        let root = selected.iter().filter(|t| t.needs_root()).count();
        let mut text = format!(
            "<b>{}</b>   {}",
            human(bytes),
            gtk::glib::markup_escape_text(&tr!("Selected: {0}", plural(selected.len() as u64, "item", "items")))
        );
        if root > 0 {
            text.push_str(&format!("   {}", gtk::glib::markup_escape_text(tr!("{0}  {1} need your password", "", root).trim())));
        }
        self.total.set_markup(&text);
        let st = self.st.borrow();
        let idle = st.scan.is_none() && st.clean.is_none();
        self.clean.set_sensitive(idle && !selected.is_empty());
    }

    /// Rows that match the group and the filter.
    fn shown(&self) -> Vec<Target> {
        let st = self.st.borrow();
        let group = Group::ALL[st.group.min(Group::ALL.len() - 1)];
        st.targets
            .iter()
            .filter(|t| t.group == group)
            .filter(|t| {
                st.filter.is_empty()
                    || t.label.to_lowercase().contains(&st.filter)
                    || t.app.to_lowercase().contains(&st.filter)
                    || t.detail.to_lowercase().contains(&st.filter)
            })
            .cloned()
            .collect()
    }

    fn select_shown(self: &Rc<Self>, on: bool) {
        let ids: Vec<String> = self.shown().into_iter().map(|t| t.id).collect();
        {
            let mut s = self.sh.settings.borrow_mut();
            for id in ids {
                s.selected.insert(id, on);
            }
        }
        self.sh.save();
        self.fill();
    }

    /// One boxed list per app, its selected size in the heading; an open app that holds items
    /// back says so and offers to close it.
    fn fill(self: &Rc<Self>) {
        widgets::clear(&self.list);
        let rows = self.shown();
        let group = Group::ALL[self.st.borrow().group.min(Group::ALL.len() - 1)];
        if rows.is_empty() && self.st.borrow().scan.is_none() {
            let text = if group == Group::Browsers { tr!("No browser profiles found.") } else { tr!("No items here.") };
            self.list.append(&widgets::status(Tone::Neutral, text));
        }
        let mut by_app: BTreeMap<String, Vec<Target>> = BTreeMap::new();
        for t in rows {
            by_app.entry(t.app.clone()).or_default().push(t);
        }
        for (app, items) in by_app {
            let held: Vec<&Target> =
                items.iter().filter(|t| self.st.borrow().findings.get(&t.id).is_some_and(|f| f.blocked.is_some())).collect();
            let description = if held.is_empty() {
                String::new()
            } else {
                tr!("{0} is open: {1} held back until it is closed.", app, plural(held.len() as u64, "item is", "items are"))
            };
            let g = widgets::group(&app, &description);
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let app_size = widgets::dim_num("");
            header.append(&app_size);
            let procs: Vec<String> = held.first().map(|t| t.processes.clone()).unwrap_or_default();
            if !procs.is_empty() {
                let close = widgets::secondary(&tr!("Close {0}", app), "window-close-symbolic");
                close.set_tooltip_text(Some(tr!("Asks the app to quit, like closing its window")));
                let (sh, app) = (self.sh.clone(), app.clone());
                close.connect_clicked(move |_| {
                    let n = procs::terminate(&procs);
                    sh.toast(tr!(
                        "Asked {0} to quit ({1}). Press Analyse when it has closed.",
                        app,
                        plural(n as u64, "process", "processes")
                    ));
                });
                header.append(&close);
            }
            g.set_header_suffix(Some(&header));
            let update_size = {
                let (me, items, l) = (Rc::downgrade(self), items.clone(), app_size.downgrade());
                move || {
                    let (Some(me), Some(l)) = (me.upgrade(), l.upgrade()) else { return };
                    let s = me.sh.settings.borrow();
                    let b: u64 = items.iter().filter(|t| s.is_selected(&t.id, t.default_on)).map(|t| me.bytes(t)).sum();
                    l.set_label(&if b > 0 { human(b) } else { String::new() });
                }
            };
            update_size();
            let update_size = Rc::new(update_size);
            for t in &items {
                g.add(&self.item_row(t, update_size.clone()));
            }
            self.list.append(&g);
        }
        self.footer();
    }

    fn item_row(self: &Rc<Self>, t: &Target, update_size: Rc<dyn Fn()>) -> adw::ActionRow {
        let on = self.sh.settings.borrow().is_selected(&t.id, t.default_on);
        let (row, check) = widgets::check_row(&t.label, &t.detail, on);
        row.set_subtitle_lines(1);
        row.set_tooltip_text(Some(&t.detail));
        let f = self.st.borrow().findings.get(&t.id).cloned();
        let size = match &f {
            Some(f) if f.blocked.is_some() => {
                let l = widgets::num(&human(f.bytes));
                l.add_css_class("warning");
                l.set_tooltip_text(f.blocked.as_deref());
                l
            }
            // A note such as "Checked when cleaned" says more than a size of 0.
            Some(f) if f.bytes == 0 && f.note.is_some() => widgets::dim_num(f.note.as_deref().unwrap_or("")),
            Some(f) if f.bytes > 0 => widgets::num(&human(f.bytes)),
            Some(_) => widgets::dim_num(&human(0)),
            None => widgets::dim_num(widgets::NO_VALUE),
        };
        size.set_width_chars(9);
        // Password items have their own group, so only data loss gets a badge.
        if t.risk == Risk::Caution {
            row.add_suffix(&widgets::badge(tr!("Removes data"), Tone::Danger));
        }
        row.add_suffix(&size);
        let files = widgets::dim_num(&match &f {
            Some(f) if f.items > 0 => with_commas(f.items),
            _ => widgets::NO_VALUE.into(),
        });
        files.set_width_chars(7);
        files.set_tooltip_text(Some(tr!("Files")));
        row.add_suffix(&files);
        let (me, id) = (self.clone(), t.id.clone());
        check.connect_toggled(move |c| {
            me.sh.settings.borrow_mut().selected.insert(id.clone(), c.is_active());
            me.sh.save();
            me.footer();
            update_size();
        });
        row
    }

    fn ask_clean(self: &Rc<Self>, anchor: &gtk::Button) {
        let selected: Vec<Target> = self.selected().collect();
        let bytes: u64 = selected.iter().map(|t| self.bytes(t)).sum();
        let root = selected.iter().filter(|t| t.needs_root()).count();
        let held: Vec<&Target> =
            selected.iter().filter(|t| self.st.borrow().findings.get(&t.id).is_some_and(|f| f.blocked.is_some())).collect();
        let risky = selected.iter().any(|t| t.risk == Risk::Caution);
        let mut items: Vec<String> = selected
            .iter()
            .filter(|t| !held.iter().any(|h| h.id == t.id))
            .map(|t| {
                let mut line = format!("{} / {}  ({})", t.app, t.label, human(self.bytes(t)));
                if t.risk == Risk::Caution {
                    line.push_str("  - removes your data");
                }
                if t.needs_root() {
                    line.push_str("  - needs password");
                }
                line
            })
            .collect();
        for h in &held {
            items.push(tr!("Skipped: {0} / {1} ({2} is open)", h.app, h.label, h.app));
        }
        let mut body = tr!("{0}, about {1} in total.", plural(selected.len() as u64 - held.len() as u64, "item", "items"), human(bytes));
        if root > 0 {
            body.push_str(&tr!(" {0} will ask for your password once.", plural(root as u64, "system item", "system items")));
        }
        let mut c = Confirm::new(tr!("Clean the selected items?"), body, tr!("Clean selected")).items(items);
        if risky {
            c = c.danger();
        }
        let me = self.clone();
        if self.sh.settings.borrow().confirm_clean || risky {
            c.show(anchor, move || me.start_clean());
        } else {
            me.start_clean();
        }
    }

    fn start_clean(self: &Rc<Self>) {
        let chosen: Vec<Target> = self.selected().collect();
        let s = self.sh.settings();
        let busy = Rc::new(Busy::new(true));
        let (me, b) = (self.clone(), busy.clone());
        let task = task::run(
            move |p| {
                let refs: Vec<&Target> = chosen.iter().collect();
                cleaner::clean(&refs, &s, p)
            },
            move |t| {
                let (m, f) = t.progress();
                b.set(&tr!("Cleaning: {0}", m), f);
            },
            move |r| {
                me.sh.toast(tr!("Freed {0}", human(r.freed)));
                me.sh.badge(Page::Clean, None);
                me.st.borrow_mut().clean = None;
                me.busy(None);
                result_dialog(&me.list, &r);
                me.analyze();
            },
        );
        let t = task.clone();
        busy.cancel.connect_clicked(move |_| t.cancel());
        self.st.borrow_mut().clean = Some(task);
        self.busy(Some(&busy));
    }
}

/// After a clean: what was freed, and every skipped or failed item with its reason.
fn result_dialog(parent: &impl IsA<gtk::Widget>, r: &CleanReport) {
    let d = adw::AlertDialog::new(Some(tr!("Cleaning finished")), Some(&tr!("Freed {0}", human(r.freed))));
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
    // Tux when everything went well; a warning sign when something failed.
    if r.errors.is_empty() {
        extra.append(&widgets::tux(64));
    } else {
        extra.append(&widgets::status(Tone::Warning, &plural(r.errors.len() as u64, "item failed", "items failed")));
    }
    let list = widgets::boxed_list();
    for (label, value) in [
        (tr!("Space freed"), human(r.freed)),
        (tr!("Files removed"), with_commas(r.files)),
        (tr!("Items cleaned"), r.per_target.len().to_string()),
        (tr!("Skipped"), r.skipped.len().to_string()),
        (tr!("Failed"), r.errors.len().to_string()),
    ] {
        let row = widgets::row(label, "");
        row.add_suffix(&widgets::num(&value));
        list.append(&row);
    }
    extra.append(&list);
    if !r.skipped.is_empty() || !r.errors.is_empty() {
        let lines: Vec<String> = r
            .skipped
            .iter()
            .map(|s| tr!("Skipped: {0}", s))
            .chain(r.errors.iter().take(200).map(|e| tr!("Failed: {0}", fsutil::friendly(e))))
            .collect();
        let l = widgets::label(&lines.join("\n"));
        l.add_css_class("caption");
        l.set_selectable(true);
        extra.append(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .max_content_height(180)
                .propagate_natural_height(true)
                .child(&l)
                .build(),
        );
    }
    d.set_extra_child(Some(&extra));
    d.add_response("copy", tr!("Copy log"));
    d.add_response("close", tr!("Close"));
    d.set_default_response(Some("close"));
    d.set_close_response("close");
    let mut log = tr!("Freed {0}\nFiles removed {1}\n", human(r.freed), r.files);
    for (id, b) in &r.per_target {
        log.push_str(&tr!("cleaned {0}: {1}\n", id, human(*b)));
    }
    for s in &r.skipped {
        log.push_str(&tr!("skipped: {0}\n", s));
    }
    for e in &r.errors {
        log.push_str(&tr!("failed: {0}\n", e));
    }
    d.connect_response(Some("copy"), move |d, _| d.clipboard().set_text(&log));
    d.present(Some(parent));
}
