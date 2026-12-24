use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;

use crate::core::fsutil::{self, human};
use crate::core::privilege::{self, RootOp};
use crate::core::wiper::{self, Drive, WipeMethod};
use crate::ui::Sh;
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};

fn cow_or_flash_warning(path: &Path) -> Option<String> {
    let fs = fsutil::fs_type(path).unwrap_or_default();
    match fs.as_str() {
        "btrfs" | "zfs" | "bcachefs" => Some(tr!(
            "This folder is on {0}, a copy-on-write filesystem: overwriting writes new blocks and the old ones can survive. Full-disk encryption is the reliable protection; TRIM helps on SSDs.",
            fs
        )),
        _ => None,
    }
}

/// The first line of a root answer: its output on success, the error otherwise.
fn root_answer(r: anyhow::Result<Vec<privilege::OpResult>>) -> Result<String, String> {
    let x = r.map_err(|e| e.to_string())?.into_iter().next().ok_or(tr!("no answer"))?;
    if x.ok { Ok(x.output) } else { Err(x.output) }
}

#[derive(Default)]
struct State {
    files: Vec<PathBuf>,
    drives: Vec<Drive>,
    drive: Option<String>,
}

struct WiperPage {
    sh: Sh,
    method: adw::ComboRow,
    form: gtk::Box,
    busy_slot: gtk::Box,
    files: gtk::ListBox,
    file_note: gtk::Box,
    shred: gtk::Button,
    folder: adw::EntryRow,
    free: gtk::Label,
    folder_note: gtk::Box,
    wipe: gtk::Button,
    trim: gtk::Button,
    drives: gtk::ListBox,
    erase: gtk::Button,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let busy_slot = widgets::slot();
    let form = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&busy_slot);
    view.body.append(&form);

    // The red warning panel.
    let warn = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    warn.add_css_class("danger-panel");
    let icon = widgets::icon("dialog-warning-symbolic");
    icon.set_pixel_size(24);
    icon.add_css_class("error");
    icon.set_valign(gtk::Align::Start);
    warn.append(&icon);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 4);
    text.append(&widgets::title(tr!("Everything on this page is permanent"), "heading"));
    text.append(&widgets::label(tr!(
        "Shredded files skip the trash and wiped drives cannot be restored. Check the target twice before you start."
    )));
    warn.append(&text);
    form.append(&warn);

    let mg = widgets::group("", "");
    let names: Vec<&str> = WipeMethod::ALL.iter().map(|m| m.label()).collect();
    let method = adw::ComboRow::builder()
        .title(tr!("Method"))
        .subtitle(tr!("One pass is enough for modern drives; more passes only take longer."))
        .model(&gtk::StringList::new(&names))
        .build();
    method.set_use_subtitle(false);
    widgets::full_choices(&method);
    method.set_selected(WipeMethod::ALL.iter().position(|m| *m == WipeMethod::Random).unwrap_or(0) as u32);
    mg.add(&method);
    form.append(&mg);

    // Shred files.
    let fg = widgets::group(tr!("Shred files"), tr!("Drop files on this window or type a path. Folders are shredded file by file."));
    let shred = widgets::danger(&tr!("Shred {0}", plural(0u64, "item", "items")), "edit-delete-symbolic");
    fg.set_header_suffix(Some(&shred));
    let files = widgets::boxed_list();
    fg.add(&files);
    let add_file = adw::EntryRow::builder().title("/path/to/file").show_apply_button(true).build();
    let pick = widgets::icon_button("document-open-symbolic", tr!("Choose files"));
    pick.add_css_class("flat");
    add_file.add_suffix(&pick);
    let lone = widgets::boxed_list();
    lone.set_margin_top(12);
    lone.append(&add_file);
    fg.add(&lone);
    let file_note = widgets::slot();
    file_note.set_margin_top(12);
    fg.add(&file_note);
    form.append(&fg);

    // Wipe free space.
    let wg = widgets::group(
        tr!("Wipe free space"),
        tr!(
            "Fills the empty space of a drive with the chosen pattern, then removes the fill. Your files are not touched. Close other programs: the drive is full for a moment."
        ),
    );
    let tools = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let trim = widgets::secondary(tr!("Trim free space (SSD)"), "drive-harddisk-solidstate-symbolic");
    trim.set_tooltip_text(Some(tr!("Tells the SSD which blocks are free so it can erase them. Asks for your password.")));
    let wipe = widgets::danger(tr!("Wipe free space"), "edit-delete-symbolic");
    tools.append(&trim);
    tools.append(&wipe);
    wg.set_header_suffix(Some(&tools));
    let folder = adw::EntryRow::builder().title(tr!("Folder")).text(wiper::default_wipe_dir().display().to_string()).build();
    let free = widgets::dim("");
    free.set_wrap(false);
    folder.add_suffix(&free);
    wg.add(&folder);
    let folder_note = widgets::slot();
    folder_note.set_margin_top(12);
    wg.add(&folder_note);
    form.append(&wg);

    // Erase a whole drive.
    let dg = widgets::group(
        tr!("Erase a whole drive"),
        tr!("Only drives that are not in use can be erased: unmount them first. The drive holding your system is never offered."),
    );
    let dtools = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let refresh = widgets::icon_button("view-refresh-symbolic", tr!("Refresh drives"));
    refresh.add_css_class("flat");
    let erase = widgets::danger(tr!("Erase drive"), "edit-delete-symbolic");
    dtools.append(&refresh);
    dtools.append(&erase);
    dg.set_header_suffix(Some(&dtools));
    let drives = widgets::boxed_list();
    drives.set_placeholder(Some(&widgets::placeholder(tr!("No other drives found."))));
    dg.add(&drives);
    form.append(&dg);

    let me = Rc::new(WiperPage {
        sh: sh.clone(),
        method,
        form,
        busy_slot,
        files,
        file_note,
        shred: shred.clone(),
        folder: folder.clone(),
        free,
        folder_note,
        wipe: wipe.clone(),
        trim: trim.clone(),
        drives,
        erase: erase.clone(),
        st: RefCell::default(),
    });

    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let m = me.clone();
    drop.connect_drop(move |_, v, _, _| {
        let Ok(list) = v.get::<gdk::FileList>() else { return false };
        m.add_files(list.files().iter().filter_map(|f| f.path()));
        true
    });
    view.root.add_controller(drop);
    add_file.connect_changed(|e| {
        let t = e.text();
        if !t.trim().is_empty() && !Path::new(t.trim()).exists() {
            e.add_css_class("error");
        } else {
            e.remove_css_class("error");
        }
    });
    let m = me.clone();
    add_file.connect_apply(move |e| {
        let p = PathBuf::from(e.text().trim());
        if p.exists() {
            m.add_files([p]);
            e.set_text("");
        }
    });
    let m = me.clone();
    pick.connect_clicked(move |_| {
        let d = gtk::FileDialog::builder().title(tr!("Choose files")).modal(true).build();
        let m2 = m.clone();
        d.open_multiple(Some(m.sh.window()), gtk::gio::Cancellable::NONE, move |r| {
            if let Ok(list) = r {
                m2.add_files((0..list.n_items()).filter_map(|i| list.item(i).and_downcast::<gtk::gio::File>()).filter_map(|f| f.path()));
            }
        });
    });
    let m = me.clone();
    folder.connect_changed(move |_| m.check_folder());
    let m = me.clone();
    shred.connect_clicked(move |b| m.ask_shred(b));
    let m = me.clone();
    wipe.connect_clicked(move |b| m.ask_wipe(b));
    let m = me.clone();
    trim.connect_clicked(move |_| m.trim());
    let m = me.clone();
    erase.connect_clicked(move |b| m.ask_erase(b));
    let m = me.clone();
    refresh.connect_clicked(move |_| m.load_drives());
    me.show_files();
    me.check_folder();
    me.load_drives();
    view.root.upcast()
}

impl WiperPage {
    fn method(&self) -> WipeMethod {
        WipeMethod::ALL.get(self.method.selected() as usize).copied().unwrap_or(WipeMethod::Random)
    }

    fn add_files(self: &Rc<Self>, paths: impl IntoIterator<Item = PathBuf>) {
        {
            let mut st = self.st.borrow_mut();
            for p in paths {
                if !st.files.contains(&p) {
                    st.files.push(p);
                }
            }
        }
        self.show_files();
    }

    fn show_files(self: &Rc<Self>) {
        widgets::clear_rows(&self.files);
        let st = self.st.borrow();
        self.files.set_visible(!st.files.is_empty());
        for (i, f) in st.files.iter().enumerate() {
            let r = widgets::row(&f.display().to_string(), "");
            r.add_prefix(&widgets::icon(if f.is_dir() { "folder-symbolic" } else { "text-x-generic-symbolic" }));
            let x = widgets::icon_button("window-close-symbolic", tr!("Remove from the list"));
            x.add_css_class("flat");
            let me = self.clone();
            x.connect_clicked(move |_| {
                me.st.borrow_mut().files.remove(i);
                me.show_files();
            });
            r.add_suffix(&x);
            self.files.append(&r);
        }
        let note = st.files.first().and_then(|f| cow_or_flash_warning(f)).map(|w| widgets::status(Tone::Warning, &w));
        widgets::fill(&self.file_note, note.as_ref().map(|n| n.upcast_ref()));
        self.shred.set_child(Some(
            &adw::ButtonContent::builder()
                .label(tr!("Shred {0}", plural(st.files.len() as u64, "item", "items")))
                .icon_name("edit-delete-symbolic")
                .build(),
        ));
        self.shred.set_sensitive(!st.files.is_empty());
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(self.folder.text().trim())
    }

    fn check_folder(&self) {
        let p = self.path();
        let ok = p.is_dir();
        if ok {
            self.folder.remove_css_class("error");
        } else {
            self.folder.add_css_class("error");
        }
        self.free.set_label(&if ok {
            fsutil::fs_space(&p).map(|(f, _)| tr!("{0} free", human(f))).unwrap_or_default()
        } else {
            tr!("This folder does not exist.").to_string()
        });
        let note = ok.then(|| cow_or_flash_warning(&p)).flatten().map(|w| widgets::status(Tone::Warning, &w));
        widgets::fill(&self.folder_note, note.as_ref().map(|n| n.upcast_ref()));
        self.wipe.set_sensitive(ok);
        self.trim.set_sensitive(ok);
    }

    fn load_drives(self: &Rc<Self>) {
        let drives = wiper::drives();
        widgets::clear_rows(&self.drives);
        let mut first: Option<gtk::CheckButton> = None;
        {
            let mut st = self.st.borrow_mut();
            if !st.drive.as_ref().is_some_and(|c| drives.iter().any(|d| &d.path == c && !d.in_use)) {
                st.drive = None;
            }
            for d in &drives {
                let kind = if d.rotational { tr!("Hard disk") } else { tr!("SSD / flash") };
                let kind = if d.removable { tr!("{0}, removable", kind) } else { kind.to_string() };
                let model = if d.model.is_empty() { "-" } else { &d.model };
                let r = widgets::row(&d.path, &format!("{model}  ·  {}  ·  {kind}", human(d.size)));
                let radio = gtk::CheckButton::builder()
                    .valign(gtk::Align::Center)
                    .sensitive(!d.in_use)
                    .active(st.drive.as_deref() == Some(d.path.as_str()))
                    .tooltip_text(tr!("Choose {0}", d.path))
                    .build();
                if let Some(f) = &first {
                    radio.set_group(Some(f));
                } else {
                    first = Some(radio.clone());
                }
                r.add_prefix(&radio);
                if d.in_use {
                    let why = if d.mounts.is_empty() { tr!("In use").to_string() } else { tr!("Mounted at {0}", d.mounts.join(", ")) };
                    // A system disk can carry dozens of mounts (containers, snaps): cut the badge, list them in the tooltip.
                    let b = widgets::badge(&why, Tone::Neutral);
                    b.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    b.set_max_width_chars(28);
                    b.set_tooltip_text(Some(&why));
                    r.add_suffix(&b);
                } else {
                    r.add_suffix(&widgets::badge(tr!("Can be erased"), Tone::Warning));
                    r.set_activatable_widget(Some(&radio));
                }
                let (me, path) = (self.clone(), d.path.clone());
                radio.connect_toggled(move |c| {
                    if c.is_active() {
                        me.st.borrow_mut().drive = Some(path.clone());
                        me.erase_label();
                    }
                });
                self.drives.append(&r);
            }
            st.drives = drives;
        }
        self.erase_label();
    }

    fn erase_label(&self) {
        let st = self.st.borrow();
        let label = match &st.drive {
            Some(dev) => tr!("Erase {0}", dev),
            None => tr!("Erase drive").to_string(),
        };
        self.erase.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name("edit-delete-symbolic").build()));
        self.erase.set_sensitive(st.drive.is_some());
    }

    /// Runs one job with the page hidden behind its progress; the answer becomes a toast.
    fn run(self: &Rc<Self>, job: impl FnOnce(&task::Progress<Result<String, String>>) -> Result<String, String> + Send + 'static) {
        let busy = Rc::new(Busy::new(true));
        let (me, b) = (self.clone(), busy.clone());
        let t = task::run(
            job,
            move |t| {
                let (m, f) = t.progress();
                b.set(&m, f);
            },
            move |r| {
                match r {
                    Ok(m) => me.sh.toast(m),
                    Err(e) => me.sh.error(e),
                }
                widgets::fill(&me.busy_slot, None);
                me.form.set_visible(true);
                me.check_folder();
                me.load_drives();
            },
        );
        let tt = t.clone();
        busy.cancel.connect_clicked(move |_| tt.cancel());
        self.form.set_visible(false);
        widgets::fill(&self.busy_slot, Some(busy.root.upcast_ref()));
    }

    fn ask_shred(self: &Rc<Self>, anchor: &gtk::Button) {
        let (items, n) = {
            let st = self.st.borrow();
            (st.files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(), st.files.len() as u64)
        };
        let me = self.clone();
        Confirm::new(
            tr!("Shred {0}?", plural(n, "item", "items")),
            tr!("They are overwritten and deleted. They do not go to the trash and cannot be recovered."),
            tr!("Shred"),
        )
        .danger()
        .items(items)
        .show(anchor, move || {
            let files = std::mem::take(&mut me.st.borrow_mut().files);
            me.show_files();
            let method = me.method();
            me.run(move |p| {
                let mut n = 0;
                for f in &files {
                    n += wiper::shred_tree(f, method, p).map_err(|e| format!("{}: {e}", f.display()))?;
                }
                Ok(tr!("Shredded {0}", plural(n, "file", "files")))
            });
        });
    }

    fn ask_wipe(self: &Rc<Self>, anchor: &gtk::Button) {
        let folder = self.path();
        let target = fsutil::mount_point(&folder).map(|m| m.display().to_string()).unwrap_or_else(|| folder.display().to_string());
        let me = self.clone();
        Confirm::new(
            tr!("Wipe free space?"),
            tr!(
                "Fills and clears the free space of {0} with \"{1}\". This can take a long time on a large drive.",
                target,
                self.method().label()
            ),
            tr!("Wipe"),
        )
        .danger()
        .show(anchor, move || {
            let (folder, method) = (me.path(), me.method());
            me.run(move |p| {
                wiper::wipe_free_space(&folder, method, p).map(|b| tr!("Wiped {0} of free space", human(b))).map_err(|e| e.to_string())
            });
        });
    }

    fn trim(self: &Rc<Self>) {
        let Some(m) = fsutil::mount_point(&self.path()) else { return };
        let op = RootOp::Fstrim { mount: m.display().to_string() };
        self.run(move |p| root_answer(privilege::run_as_root(&[op], p)));
    }

    fn ask_erase(self: &Rc<Self>, anchor: &gtk::Button) {
        let (dev, d) = {
            let st = self.st.borrow();
            let Some(dev) = st.drive.clone() else { return };
            let d = st.drives.iter().find(|d| d.path == dev && !d.in_use).cloned();
            (dev, d)
        };
        // Only a drive that was free when listed; the helper checks again as root.
        let Some(d) = d else { return };
        let detail = format!("{}  {}  {}", d.path, if d.model.is_empty() { tr!("unknown model") } else { &d.model }, human(d.size));
        let me = self.clone();
        Confirm::new(
            tr!("Erase everything on {0}?", dev),
            tr!("Every partition and file on this drive is destroyed with \"{0}\". This cannot be undone.", self.method().label()),
            tr!("Erase drive"),
        )
        .danger()
        .items(vec![detail])
        .typed(dev.clone())
        .show(anchor, move || {
            let (method, dev, size, model) = (me.method(), dev.clone(), d.size, d.model.clone());
            me.run(move |p| root_answer(privilege::run_as_root(&[RootOp::WipeDevice { device: dev, method, size, model }], p)));
        });
    }
}
