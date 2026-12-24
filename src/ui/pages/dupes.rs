use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;

use super::date;
use crate::core::dupes::{self, Group, Keep, Options};
use crate::core::fsutil::{self, human};
use crate::ui::Sh;
use crate::ui::task::{self, Task};
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};

/// Groups shown at most; the biggest come first.
const SHOWN: usize = 500;

#[derive(Default)]
struct State {
    roots: Vec<PathBuf>,
    task: Option<Rc<Task<Vec<Group>>>>,
    groups: Option<Vec<Group>>,
    picked: HashSet<PathBuf>,
    /// The checkboxes and "every copy ticked" badge of each shown group.
    checks: Vec<Vec<gtk::CheckButton>>,
    badges: Vec<gtk::Label>,
}

struct DupesPage {
    sh: Sh,
    folders: gtk::ListBox,
    add: adw::EntryRow,
    min_kb: adw::SpinRow,
    hidden: adw::SwitchRow,
    names_only: adw::SwitchRow,
    find: gtk::Button,
    trash: gtk::Button,
    total: gtk::Label,
    busy_slot: gtk::Box,
    content: gtk::Box,
    /// Set while many boxes are ticked at once, so each one does not redo the totals.
    quiet: Cell<bool>,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let (total, buttons) = widgets::action_bar(&view);
    let trash = widgets::danger(&tr!("Move {0} to trash", plural(0u64, "copy", "copies")), "user-trash-symbolic");
    trash.set_sensitive(false);
    buttons.append(&trash);

    let where_ = widgets::group(tr!("Folders to search"), "");
    let find = widgets::primary(tr!("Find duplicates"), "system-search-symbolic");
    where_.set_header_suffix(Some(&find));
    let folders = widgets::boxed_list();
    folders.set_placeholder(Some(&widgets::placeholder(tr!("No folders yet. Add one below."))));
    where_.add(&folders);
    let add_group = widgets::group("", "");
    let add = adw::EntryRow::builder().title(tr!("Add a folder, e.g. /run/media/you/Backup")).show_apply_button(true).build();
    let pick = widgets::icon_button("folder-open-symbolic", tr!("Choose a folder"));
    pick.add_css_class("flat");
    add.add_suffix(&pick);
    add_group.add(&add);
    let options = widgets::group("", "");
    let min_kb = adw::SpinRow::with_range(0.0, 10_000_000.0, 64.0);
    min_kb.set_title(tr!("Ignore files under"));
    min_kb.set_value(64.0);
    let kb = widgets::dim(tr!(" KB").trim());
    kb.set_wrap(false);
    min_kb.add_suffix(&kb);
    let hidden = adw::SwitchRow::builder().title(tr!("Include hidden")).build();
    let names_only =
        adw::SwitchRow::builder().title(tr!("Same name and size is enough")).subtitle(tr!("Faster, but does not compare contents")).build();
    options.add(&min_kb);
    options.add(&hidden);
    options.add(&names_only);
    let busy_slot = widgets::slot();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    for w in
        [where_.upcast_ref::<gtk::Widget>(), add_group.upcast_ref(), options.upcast_ref(), busy_slot.upcast_ref(), content.upcast_ref()]
    {
        view.body.append(w);
    }
    let h = fsutil::home();
    let roots =
        ["Documents", "Downloads", "Pictures", "Music", "Videos", "Desktop"].iter().map(|d| h.join(d)).filter(|p| p.is_dir()).collect();
    let me = Rc::new(DupesPage {
        sh: sh.clone(),
        folders,
        add: add.clone(),
        min_kb,
        hidden,
        names_only,
        find: find.clone(),
        trash: trash.clone(),
        total,
        busy_slot,
        content,
        quiet: Cell::new(false),
        st: RefCell::new(State { roots, ..Default::default() }),
    });

    add.connect_changed(|e| {
        let t = e.text();
        let bad = !t.trim().is_empty() && !PathBuf::from(t.trim()).is_dir();
        if bad {
            e.add_css_class("error");
        } else {
            e.remove_css_class("error");
        }
    });
    let m = me.clone();
    add.connect_apply(move |e| m.add_root(PathBuf::from(e.text().trim())));
    let m = me.clone();
    pick.connect_clicked(move |_| {
        let d = gtk::FileDialog::builder().title(tr!("Choose a folder")).modal(true).build();
        let m2 = m.clone();
        d.select_folder(Some(m.sh.window()), gtk::gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|f| f.path()) {
                m2.add_root(p);
            }
        });
    });
    let m = me.clone();
    find.connect_clicked(move |_| m.start());
    let m = me.clone();
    trash.connect_clicked(move |b| m.ask(b));
    me.show_roots();
    me.render();
    view.root.upcast()
}

impl DupesPage {
    fn add_root(self: &Rc<Self>, path: PathBuf) {
        if !path.is_dir() || self.st.borrow().roots.contains(&path) {
            return;
        }
        self.st.borrow_mut().roots.push(path);
        self.add.set_text("");
        self.show_roots();
    }

    fn show_roots(self: &Rc<Self>) {
        widgets::clear_rows(&self.folders);
        let st = self.st.borrow();
        for (i, r) in st.roots.iter().enumerate() {
            let row = widgets::row(&r.display().to_string(), "");
            row.add_prefix(&widgets::icon("folder-symbolic"));
            let x = widgets::icon_button("edit-delete-symbolic", tr!("Remove this folder"));
            x.add_css_class("flat");
            let me = self.clone();
            x.connect_clicked(move |_| {
                me.st.borrow_mut().roots.remove(i);
                me.show_roots();
            });
            row.add_suffix(&x);
            self.folders.append(&row);
        }
        self.find.set_sensitive(!st.roots.is_empty() && st.task.is_none());
    }

    fn start(self: &Rc<Self>) {
        let opts = Options {
            roots: self.st.borrow().roots.clone(),
            min_size: self.min_kb.value() as u64 * 1024,
            include_hidden: self.hidden.is_active(),
            match_names_only: self.names_only.is_active(),
        };
        let ex = self.sh.settings.borrow().exclusion_paths();
        let busy = Rc::new(Busy::new(true));
        let (me, b) = (self.clone(), busy.clone());
        let t = task::run(
            move |p| dupes::find(&opts, &ex, p),
            move |t| {
                let (m, f) = t.progress();
                b.set(&m, f);
            },
            move |g| {
                {
                    let mut st = me.st.borrow_mut();
                    st.groups = Some(g);
                    st.picked.clear();
                    st.task = None;
                }
                widgets::fill(&me.busy_slot, None);
                me.show_roots();
                me.render();
            },
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        self.st.borrow_mut().task = Some(t);
        widgets::clear(&self.content);
        widgets::fill(&self.busy_slot, Some(busy.root.upcast_ref()));
        self.find.set_sensitive(false);
    }

    fn footer(&self) {
        let st = self.st.borrow();
        let n = st.picked.len();
        let bytes: u64 =
            st.groups.iter().flatten().map(|g| g.bytes * g.files.iter().filter(|f| st.picked.contains(&f.path)).count() as u64).sum();
        self.trash.set_child(Some(
            &adw::ButtonContent::builder()
                .label(tr!("Move {0} to trash", plural(n as u64, "copy", "copies")))
                .icon_name("user-trash-symbolic")
                .build(),
        ));
        self.trash.set_sensitive(n > 0);
        self.total.set_label(&if n > 0 { tr!("Selected: {0}", human(bytes)) } else { String::new() });
        widgets::reveal_bar(&self.total, st.groups.as_ref().is_some_and(|g| !g.is_empty()));
        for (gi, b) in st.badges.iter().enumerate() {
            b.set_visible(st.checks.get(gi).is_some_and(|c| c.iter().all(|c| c.is_active())));
        }
    }

    /// Ticks boxes to match `picked` without each one redoing the totals.
    fn sync_checks(&self) {
        self.quiet.set(true);
        {
            let st = self.st.borrow();
            for (g, checks) in st.groups.iter().flatten().zip(&st.checks) {
                for (f, c) in g.files.iter().zip(checks) {
                    c.set_active(st.picked.contains(&f.path));
                }
            }
        }
        self.quiet.set(false);
        self.footer();
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        let mut checks_all = Vec::new();
        let mut badges = Vec::new();
        {
            let st = self.st.borrow();
            let Some(groups) = &st.groups else {
                drop(st);
                self.footer();
                return;
            };
            if groups.is_empty() {
                self.content.append(&widgets::status(Tone::Success, tr!("No duplicates found")));
            } else {
                let wasted: u64 = groups.iter().map(|g| g.wasted()).sum();
                let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let head = widgets::title(
                    &tr!("{0} with {1} in extra copies", plural(groups.len() as u64, "group", "groups"), human(wasted)),
                    "title-4",
                );
                head.set_hexpand(true);
                top.append(&head);
                let menu = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let pop = gtk::Popover::builder().child(&menu).build();
                pop.add_css_class("menu");
                for (label, rule) in [
                    (tr!("Keep the newest"), Keep::Newest),
                    (tr!("Keep the oldest"), Keep::Oldest),
                    (tr!("Keep the shortest path"), Keep::ShortestPath),
                ] {
                    let b = widgets::flat(label, "");
                    let (me, p) = (self.clone(), pop.clone());
                    b.connect_clicked(move |_| {
                        p.popdown();
                        me.auto_select(rule);
                    });
                    menu.append(&b);
                }
                let keep = gtk::MenuButton::builder().label(tr!("Keep one per group")).popover(&pop).valign(gtk::Align::Center).build();
                let clear = widgets::flat(tr!("Clear"), "edit-clear-symbolic");
                let me = self.clone();
                clear.connect_clicked(move |_| {
                    me.st.borrow_mut().picked.clear();
                    me.sync_checks();
                });
                top.append(&keep);
                top.append(&clear);
                self.content.append(&top);
                for (gi, g) in groups.iter().take(SHOWN).enumerate() {
                    let grp =
                        widgets::group(&tr!("{0} copies of {1}", g.files.len(), human(g.bytes)), &tr!("{0} wasted", human(g.wasted())));
                    let badge = widgets::badge(tr!("Every copy ticked: will be skipped"), Tone::Danger);
                    grp.set_header_suffix(Some(&badge));
                    let mut checks = Vec::new();
                    for (i, f) in g.files.iter().enumerate() {
                        let (row, check) =
                            widgets::check_row(&f.path.display().to_string(), &date(f.modified), st.picked.contains(&f.path));
                        row.set_title_lines(2);
                        check.set_tooltip_text(Some(tr!("Remove")));
                        let keep = widgets::flat(tr!("Keep"), "");
                        keep.set_tooltip_text(Some(tr!("Keep this copy, remove the others")));
                        let me = self.clone();
                        keep.connect_clicked(move |_| me.keep(gi, i));
                        row.add_suffix(&keep);
                        let open = widgets::icon_button("document-open-symbolic", tr!("Open the file"));
                        open.add_css_class("flat");
                        let p = f.path.display().to_string();
                        open.connect_clicked(move |_| fsutil::open(&p));
                        row.add_suffix(&open);
                        let (me, path) = (self.clone(), f.path.clone());
                        check.connect_toggled(move |c| {
                            {
                                let mut st = me.st.borrow_mut();
                                if c.is_active() {
                                    st.picked.insert(path.clone());
                                } else {
                                    st.picked.remove(&path);
                                }
                            }
                            if !me.quiet.get() {
                                me.footer();
                            }
                        });
                        grp.add(&row);
                        checks.push(check);
                    }
                    self.content.append(&grp);
                    checks_all.push(checks);
                    badges.push(badge);
                }
                if groups.len() > SHOWN {
                    self.content.append(&widgets::dim(tr!("Showing the 500 biggest groups. Clean these, then search again.")));
                }
            }
        }
        {
            let mut st = self.st.borrow_mut();
            st.checks = checks_all;
            st.badges = badges;
        }
        self.footer();
    }

    fn keep(&self, gi: usize, i: usize) {
        {
            let mut st = self.st.borrow_mut();
            let Some(paths) =
                st.groups.as_ref().and_then(|gs| gs.get(gi)).map(|g| g.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>())
            else {
                return;
            };
            for (j, p) in paths.into_iter().enumerate() {
                if j == i {
                    st.picked.remove(&p);
                } else {
                    st.picked.insert(p);
                }
            }
        }
        self.sync_checks();
    }

    fn auto_select(&self, rule: Keep) {
        {
            let mut st = self.st.borrow_mut();
            let mut picked = HashSet::new();
            for g in st.groups.iter().flatten() {
                let keep = dupes::keeper(g, rule);
                picked.extend(g.files.iter().enumerate().filter(|(i, _)| *i != keep).map(|(_, f)| f.path.clone()));
            }
            st.picked = picked;
        }
        self.sync_checks();
    }

    fn ask(self: &Rc<Self>, anchor: &gtk::Button) {
        let (items, n, bytes) = {
            let st = self.st.borrow();
            let bytes: u64 =
                st.groups.iter().flatten().map(|g| g.bytes * g.files.iter().filter(|f| st.picked.contains(&f.path)).count() as u64).sum();
            (st.picked.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(), st.picked.len(), bytes)
        };
        let me = self.clone();
        Confirm::new(
            tr!("Move {0} ({1}) to the trash?", plural(n as u64, "copy", "copies"), human(bytes)),
            tr!("Groups where every copy is ticked are skipped, so one copy always stays. You can restore files from the trash."),
            tr!("Move to trash"),
        )
        .danger()
        .items(items)
        .show(anchor, move || {
            // Groups with every copy ticked are skipped, so one copy always stays.
            let (paths, skipped) = {
                let mut st = me.st.borrow_mut();
                let picked = std::mem::take(&mut st.picked);
                let mut skipped = 0u64;
                let mut paths = Vec::new();
                for g in st.groups.iter().flatten() {
                    if g.files.iter().all(|f| picked.contains(&f.path)) {
                        skipped += 1;
                    } else {
                        paths.extend(g.files.iter().filter(|f| picked.contains(&f.path)).map(|f| f.path.clone()));
                    }
                }
                (paths, skipped)
            };
            me.render();
            let me = me.clone();
            // Off the main thread: a copy on another drive goes through `gio trash`, one process each.
            task::run(
                move |_| paths.into_iter().filter(|p| fsutil::trash(p).is_ok()).collect::<HashSet<PathBuf>>(),
                |_| {},
                move |moved| {
                    if let Some(groups) = &mut me.st.borrow_mut().groups {
                        for g in groups.iter_mut() {
                            g.files.retain(|f| !moved.contains(&f.path));
                        }
                        groups.retain(|g| g.files.len() > 1);
                    }
                    me.sh.toast(tr!(
                        "Moved {0} to the trash{1}",
                        plural(moved.len() as u64, "copy", "copies"),
                        if skipped > 0 {
                            tr!(", skipped {0} with every copy ticked", plural(skipped, "group", "groups"))
                        } else {
                            String::new()
                        }
                    ));
                    me.render();
                },
            );
        });
    }
}
