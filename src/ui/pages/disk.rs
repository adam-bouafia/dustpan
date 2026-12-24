use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;

use super::date;
use crate::core::disk::{self, Analysis};
use crate::core::fsutil::{self, human};
use crate::ui::Sh;
use crate::ui::task::{self, Task};
use crate::ui::widgets::{self, Busy, Confirm, plural};

#[derive(Default)]
struct State {
    task: Option<Rc<Task<Analysis>>>,
    result: Option<Analysis>,
    picked: HashSet<PathBuf>,
}

struct DiskPage {
    sh: Sh,
    root: adw::EntryRow,
    place: adw::PreferencesGroup,
    hidden: adw::SwitchRow,
    analyse: gtk::Button,
    trash: gtk::Button,
    total: gtk::Label,
    busy_slot: gtk::Box,
    content: gtk::Box,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let (total, buttons) = widgets::action_bar(&view);
    let trash = widgets::danger(&tr!("Move {0} to trash", plural(0u64, "file", "files")), "user-trash-symbolic");
    trash.set_sensitive(false);
    buttons.append(&trash);

    let place = widgets::group(tr!("Folder to analyse"), "");
    let root = adw::EntryRow::builder()
        .title(tr!("Folder to analyse"))
        .text(fsutil::home().display().to_string())
        .show_apply_button(false)
        .build();
    let pick = widgets::icon_button("folder-open-symbolic", tr!("Choose a folder"));
    pick.add_css_class("flat");
    root.add_suffix(&pick);
    let hidden = adw::SwitchRow::builder().title(tr!("Include hidden files")).active(true).build();
    let analyse = widgets::primary(tr!("Analyse"), "drive-harddisk-symbolic");
    place.set_header_suffix(Some(&analyse));
    place.add(&root);
    place.add(&hidden);
    let busy_slot = widgets::slot();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&place);
    view.body.append(&busy_slot);
    view.body.append(&content);
    let me = Rc::new(DiskPage {
        sh: sh.clone(),
        root: root.clone(),
        place,
        hidden,
        analyse: analyse.clone(),
        trash: trash.clone(),
        total,
        busy_slot,
        content,
        st: RefCell::default(),
    });

    let m = me.clone();
    root.connect_changed(move |_| m.check_root());
    let m = me.clone();
    root.connect_entry_activated(move |_| m.start());
    let m = me.clone();
    analyse.connect_clicked(move |_| m.start());
    let m = me.clone();
    trash.connect_clicked(move |b| m.ask(b));
    let m = me.clone();
    pick.connect_clicked(move |_| {
        let d = gtk::FileDialog::builder()
            .title(tr!("Choose a folder"))
            .modal(true)
            .initial_folder(&gtk::gio::File::for_path(m.path()))
            .build();
        let entry = m.root.clone();
        d.select_folder(Some(m.sh.window()), gtk::gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|f| f.path()) {
                entry.set_text(&p.display().to_string());
            }
        });
    });
    me.check_root();
    me.render();
    view.root.upcast()
}

impl DiskPage {
    fn path(&self) -> PathBuf {
        PathBuf::from(self.root.text().trim())
    }

    /// Shows the free space of the chosen folder's drive, or that it does not exist.
    fn check_root(&self) {
        let p = self.path();
        let ok = p.is_dir();
        if ok {
            self.root.remove_css_class("error");
        } else {
            self.root.add_css_class("error");
        }
        let text = if !ok {
            tr!("This folder does not exist.").to_string()
        } else {
            fsutil::fs_space(&p).map(|(free, total)| tr!("{0} free of {1}", human(free), human(total))).unwrap_or_default()
        };
        self.place.set_description(Some(&glib_escape(&text)));
        self.analyse.set_sensitive(ok && self.st.borrow().task.is_none());
    }

    fn start(self: &Rc<Self>) {
        let root = self.path();
        if !root.is_dir() || self.st.borrow().task.is_some() {
            return;
        }
        let hidden = self.hidden.is_active();
        let ex = self.sh.settings.borrow().exclusion_paths();
        let busy = Rc::new(Busy::new(true));
        let (me, b) = (self.clone(), busy.clone());
        let t = task::run(
            move |p| disk::analyze(&root, 200, hidden, &ex, p),
            move |t| {
                let (m, f) = t.progress();
                b.set(&m, f);
            },
            move |r| {
                {
                    let mut st = me.st.borrow_mut();
                    st.result = Some(r);
                    st.task = None;
                }
                widgets::fill(&me.busy_slot, None);
                me.check_root();
                me.render();
            },
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        {
            let mut st = self.st.borrow_mut();
            st.task = Some(t);
            st.picked.clear();
        }
        widgets::clear(&self.content);
        widgets::fill(&self.busy_slot, Some(busy.root.upcast_ref()));
        self.check_root();
        self.footer();
    }

    fn footer(&self) {
        let st = self.st.borrow();
        let n = st.picked.len();
        let bytes: u64 =
            st.result.as_ref().map(|a| a.largest.iter().filter(|f| st.picked.contains(&f.path)).map(|f| f.bytes).sum()).unwrap_or(0);
        self.trash.set_child(Some(
            &adw::ButtonContent::builder()
                .label(tr!("Move {0} to trash", plural(n as u64, "file", "files")))
                .icon_name("user-trash-symbolic")
                .build(),
        ));
        self.trash.set_sensitive(n > 0);
        self.total.set_label(&if n > 0 { tr!("Selected: {0}", human(bytes)) } else { String::new() });
        widgets::reveal_bar(&self.total, st.result.as_ref().is_some_and(|a| !a.largest.is_empty()));
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        self.footer();
        let st = self.st.borrow();
        let Some(a) = &st.result else { return };
        let share = |b: u64| b as f64 / a.total.max(1) as f64;
        let types = widgets::group(tr!("By file type"), &tr!("{0} in {1}", human(a.total), plural(a.files, "file", "files")));
        for (c, bytes, n) in &a.by_category {
            let r = widgets::row(c.label(), &format!("{}  ({})", human(*bytes), plural(*n, "file", "files")));
            r.add_suffix(&widgets::bar(share(*bytes), 140));
            types.add(&r);
        }
        self.content.append(&types);

        let folders = widgets::group(tr!("Largest folders"), "");
        for (path, bytes) in a.folders.iter().take(12) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let r = widgets::row(&name, "");
            r.add_prefix(&widgets::icon("folder-symbolic"));
            r.set_tooltip_text(Some(&tr!("Open {0} in the file manager", path.display())));
            r.add_suffix(&widgets::bar(share(*bytes), 120));
            let size = widgets::num(&human(*bytes));
            size.set_width_chars(9);
            r.add_suffix(&size);
            r.add_suffix(&widgets::icon("go-next-symbolic"));
            r.set_activatable(true);
            let p = path.display().to_string();
            r.connect_activated(move |_| fsutil::open(&p));
            folders.add(&r);
        }
        self.content.append(&folders);

        let files = widgets::group(tr!("Largest files"), "");
        for f in &a.largest {
            let shown = f.path.strip_prefix(&a.root).unwrap_or(&f.path).display().to_string();
            let sub = format!("{}  ·  {}", f.category.label(), f.modified.map(date).unwrap_or_default());
            let (r, check) = widgets::check_row(&shown, sub.trim_end_matches(['·', ' ']), st.picked.contains(&f.path));
            r.set_title_lines(1);
            r.set_tooltip_text(Some(&f.path.display().to_string()));
            check.set_tooltip_text(Some(tr!("Select for the trash")));
            let size = widgets::num(&human(f.bytes));
            size.set_width_chars(9);
            r.add_suffix(&size);
            let open = widgets::icon_button("folder-open-symbolic", tr!("Show the folder"));
            open.add_css_class("flat");
            let dir = f.path.parent().map(|p| p.display().to_string());
            open.connect_clicked(move |_| {
                if let Some(d) = &dir {
                    fsutil::open(d);
                }
            });
            r.add_suffix(&open);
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
                me.footer();
            });
            files.add(&r);
        }
        self.content.append(&files);
    }

    fn ask(self: &Rc<Self>, anchor: &gtk::Button) {
        let (items, n, bytes) = {
            let st = self.st.borrow();
            let bytes: u64 = st.result.iter().flat_map(|a| &a.largest).filter(|f| st.picked.contains(&f.path)).map(|f| f.bytes).sum();
            (st.picked.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(), st.picked.len(), bytes)
        };
        let me = self.clone();
        Confirm::new(
            tr!("Move {0} ({1}) to the trash?", plural(n as u64, "file", "files"), human(bytes)),
            tr!("You can restore them from the trash until you empty it."),
            tr!("Move to trash"),
        )
        .danger()
        .items(items)
        .show(anchor, move || {
            let picked: Vec<PathBuf> = me.st.borrow_mut().picked.drain().collect();
            me.render();
            let me = me.clone();
            // Off the main thread: a file on another drive goes through `gio trash`, one process each.
            task::run(
                move |_| {
                    let errors: Vec<String> = picked.iter().filter_map(|p| fsutil::trash(p).err().map(|e| e.to_string())).collect();
                    (picked.len() - errors.len(), errors)
                },
                |_| {},
                move |(moved, errors)| {
                    for e in errors.iter().take(3) {
                        me.sh.error(e);
                    }
                    if let Some(r) = &mut me.st.borrow_mut().result {
                        r.largest.retain(|f| Path::new(&f.path).exists());
                    }
                    me.sh.toast(tr!("Moved {0} to the trash", plural(moved as u64, "file", "files")));
                    me.render();
                },
            );
        });
    }
}

fn glib_escape(s: &str) -> String {
    gtk::glib::markup_escape_text(s).to_string()
}
