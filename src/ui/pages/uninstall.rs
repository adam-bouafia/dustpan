use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;

use crate::core::fsutil::{self, human};
use crate::core::pkgmgr::{self, App, Source};
use crate::core::privilege::{self, RootOp};
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};
use crate::ui::{Page, Sh};

fn key(a: &App) -> String {
    format!("{:?}:{}", a.source, a.id)
}

fn hidden_launcher(a: &App) -> Option<PathBuf> {
    let file = a.desktop_file.as_ref()?.file_name()?;
    Some(fsutil::data_dir().join("applications").join(file))
}

fn is_hidden(a: &App) -> bool {
    hidden_launcher(a).is_some_and(|h| h.exists() && pkgmgr::read_desktop(&h).get("NoDisplay").is_some_and(|v| v == "true"))
}

/// Hides an app from the app grid with a user copy of its launcher, or removes that copy.
fn set_hidden(a: &App, hide: bool) -> std::io::Result<()> {
    let (Some(src), Some(dst)) = (a.desktop_file.as_ref(), hidden_launcher(a)) else { return Ok(()) };
    if hide {
        std::fs::create_dir_all(dst.parent().unwrap_or(&dst))?;
        let text = std::fs::read_to_string(src)?;
        std::fs::write(&dst, text.replacen("[Desktop Entry]", "[Desktop Entry]\nNoDisplay=true", 1))
    } else {
        std::fs::remove_file(&dst)
    }
}

#[derive(Default)]
struct State {
    apps: Option<Vec<App>>,
    /// Indexes into `apps` in the order shown, and the text the filter searches, row by row.
    order: Vec<usize>,
    hay: Vec<String>,
    loading: bool,
    removing: bool,
    picked: HashSet<String>,
    leftovers: Vec<(PathBuf, bool, u64)>,
}

struct UninstallPage {
    sh: Sh,
    go: gtk::Button,
    refresh: gtk::Button,
    filter: gtk::SearchEntry,
    every: gtk::CheckButton,
    by_size: gtk::CheckButton,
    delete_data: gtk::CheckButton,
    busy_slot: gtk::Box,
    leftovers: gtk::Box,
    summary: gtk::Label,
    list: gtk::ListBox,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let refresh = widgets::icon_button("view-refresh-symbolic", tr!("Refresh"));
    view.header.pack_end(&refresh);
    let (_, buttons) = widgets::action_bar(&view);
    let go = widgets::danger(&tr!("Uninstall {0}", plural(0u64, "app", "apps")), "user-trash-symbolic");
    go.set_sensitive(false);
    buttons.append(&go);

    let filter = gtk::SearchEntry::builder().placeholder_text(tr!("{0}  Search apps", "").trim()).hexpand(true).build();
    let option = |label: &str, tip: &str| gtk::CheckButton::builder().label(label).tooltip_text(tip).build();
    let every = option(tr!("Every package"), tr!("Show every installed package"));
    let by_size = option(tr!("Largest first"), tr!("Largest first"));
    let delete_data = option(tr!("Delete Flatpak app data"), tr!("Also delete Flatpak app data"));
    let tools = gtk::Box::builder().spacing(12).build();
    tools.append(&filter);
    // Wraps in a narrow window instead of setting the page's minimum width.
    let opts = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(12)
        .max_children_per_line(3)
        .halign(gtk::Align::Start)
        .build();
    for c in [&every, &by_size, &delete_data] {
        opts.append(c);
        // Only the check button takes focus, not the cell around it.
        opts.last_child().inspect(|cell| cell.set_focusable(false));
    }
    let summary = widgets::dim("");
    summary.add_css_class("caption");
    let list = widgets::boxed_list();
    list.set_placeholder(Some(&widgets::placeholder(tr!("Reading installed apps"))));
    let leftovers = widgets::slot();
    let busy_slot = widgets::slot();
    for w in [
        busy_slot.upcast_ref::<gtk::Widget>(),
        leftovers.upcast_ref(),
        tools.upcast_ref(),
        opts.upcast_ref(),
        summary.upcast_ref(),
        list.upcast_ref(),
    ] {
        view.body.append(w);
    }
    let me = Rc::new(UninstallPage {
        sh: sh.clone(),
        go: go.clone(),
        refresh: refresh.clone(),
        filter: filter.clone(),
        every: every.clone(),
        by_size: by_size.clone(),
        delete_data,
        busy_slot,
        leftovers,
        summary,
        list: list.clone(),
        st: RefCell::default(),
    });

    let w = Rc::downgrade(&me);
    list.set_filter_func(move |row| {
        let Some(m) = w.upgrade() else { return true };
        let f = m.filter.text().to_lowercase();
        f.is_empty() || m.st.borrow().hay.get(row.index() as usize).is_some_and(|h| h.contains(&f))
    });
    let m = me.clone();
    filter.connect_search_changed(move |_| {
        m.list.invalidate_filter();
        m.summary();
    });
    let m = me.clone();
    every.connect_toggled(move |_| m.reload());
    let m = me.clone();
    by_size.connect_toggled(move |_| m.fill());
    let m = me.clone();
    refresh.connect_clicked(move |_| m.reload());
    let m = me.clone();
    go.connect_clicked(move |b| m.ask(b));
    let m = me.clone();
    sh.on_show(Page::Uninstall, move || {
        let idle = m.st.borrow().apps.is_none() && !m.st.borrow().loading;
        if idle {
            m.reload();
        }
    });
    view.root.upcast()
}

impl UninstallPage {
    fn busy(&self, b: Option<&Busy>) {
        widgets::fill(&self.busy_slot, b.map(|b| b.root.upcast_ref()));
    }

    fn reload(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            if st.loading {
                return;
            }
            st.loading = true;
            st.picked.clear();
            st.apps = None;
        }
        widgets::clear_rows(&self.list);
        self.list.set_placeholder(Some(&widgets::placeholder(tr!("Reading installed apps"))));
        self.summary.set_label("");
        self.refresh.set_sensitive(false);
        self.update_go();
        let all = self.every.is_active();
        let me = self.clone();
        task::run(
            move |_| {
                if all {
                    let mut v = pkgmgr::detect().map(|p| p.all_packages()).unwrap_or_default();
                    v.extend(pkgmgr::flatpak_apps());
                    v.extend(pkgmgr::snap_apps());
                    v
                } else {
                    pkgmgr::desktop_apps()
                }
            },
            |_| {},
            move |apps| {
                {
                    let mut st = me.st.borrow_mut();
                    st.apps = Some(apps);
                    st.loading = false;
                }
                me.refresh.set_sensitive(true);
                // The box was switched while this was loading: read again with the new choice.
                if all != me.every.is_active() {
                    me.reload();
                } else {
                    me.fill();
                }
            },
        );
    }

    /// Builds every row once; the filter only hides rows.
    fn fill(self: &Rc<Self>) {
        let rows: Vec<adw::ActionRow> = {
            let mut st = self.st.borrow_mut();
            let Some(apps) = &st.apps else { return };
            let mut order: Vec<usize> = (0..apps.len()).collect();
            if self.by_size.is_active() {
                order.sort_by(|&a, &b| apps[b].size.cmp(&apps[a].size));
            }
            let hay = order.iter().map(|&i| format!("{}\n{}\n{}", apps[i].name, apps[i].id, apps[i].summary).to_lowercase()).collect();
            let rows = order.iter().map(|&i| self.app_row(&apps[i], st.picked.contains(&key(&apps[i])))).collect();
            st.order = order;
            st.hay = hay;
            rows
        };
        widgets::clear_rows(&self.list);
        for r in &rows {
            self.list.append(r);
        }
        self.list.set_placeholder(Some(&widgets::placeholder(tr!("Nothing matches the search."))));
        self.summary();
    }

    fn app_row(self: &Rc<Self>, a: &App, picked: bool) -> adw::ActionRow {
        let sub = if a.summary.is_empty() { &a.id } else { &a.summary };
        let (row, check) = widgets::check_row(&a.name, sub, picked);
        row.set_subtitle_lines(1);
        row.set_tooltip_text(Some(&a.id));
        check.set_tooltip_text(Some(&tr!("Select {0}", a.name)));
        let k = key(a);
        let me = self.clone();
        check.connect_toggled(move |c| {
            {
                let mut st = me.st.borrow_mut();
                if c.is_active() {
                    st.picked.insert(k.clone());
                } else {
                    st.picked.remove(&k);
                }
            }
            me.update_go();
        });
        // Hide first, so version and size line up at the right edge in every row.
        if hidden_launcher(a).is_some() {
            let b = gtk::Button::builder().valign(gtk::Align::Center).build();
            b.add_css_class("flat");
            let show = |b: &gtk::Button, hidden: bool| {
                let (icon, label, tip) = if hidden {
                    ("view-reveal-symbolic", tr!("Show"), tr!("Show the app in the app grid again"))
                } else {
                    ("view-conceal-symbolic", tr!("Hide"), tr!("Hide the app from the app grid without uninstalling it"))
                };
                b.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name(icon).build()));
                b.set_tooltip_text(Some(tip));
            };
            show(&b, is_hidden(a));
            let (me, app) = (self.clone(), a.clone());
            b.connect_clicked(move |b| {
                let hide = !is_hidden(&app);
                match set_hidden(&app, hide) {
                    Ok(()) => {
                        me.sh.toast(if hide { tr!("{0} hidden from the app grid", app.name) } else { tr!("{0} shown again", app.name) });
                        show(b, hide);
                    }
                    Err(e) => me.sh.error(e.to_string()),
                }
            });
            row.add_suffix(&b);
        }
        row.add_suffix(&widgets::badge(a.source.label(), Tone::Neutral));
        let version = widgets::dim(&a.version);
        version.set_wrap(false);
        version.set_ellipsize(gtk::pango::EllipsizeMode::End);
        version.set_width_chars(12);
        version.set_max_width_chars(12);
        version.set_tooltip_text(Some(&a.version));
        row.add_suffix(&version);
        let size = widgets::num(&if a.size > 0 { human(a.size) } else { widgets::NO_VALUE.into() });
        size.set_width_chars(9);
        row.add_suffix(&size);
        row
    }

    fn summary(&self) {
        let st = self.st.borrow();
        let Some(apps) = &st.apps else { return };
        let f = self.filter.text().to_lowercase();
        let shown: Vec<&App> =
            st.order.iter().zip(&st.hay).filter(|(_, h)| f.is_empty() || h.contains(&f)).map(|(&i, _)| &apps[i]).collect();
        let total: u64 = shown.iter().map(|a| a.size).sum();
        self.summary.set_label(&tr!("{0} shown, {1} in total", plural(shown.len() as u64, "app", "apps"), human(total)));
    }

    fn update_go(&self) {
        let st = self.st.borrow();
        let n = st.picked.len();
        self.go.set_child(Some(
            &adw::ButtonContent::builder()
                .label(tr!("Uninstall {0}", plural(n as u64, "app", "apps")))
                .icon_name("user-trash-symbolic")
                .build(),
        ));
        self.go.set_sensitive(n > 0 && !st.removing);
    }

    fn chosen(&self) -> Vec<App> {
        let st = self.st.borrow();
        st.apps.iter().flatten().filter(|a| st.picked.contains(&key(a))).cloned().collect()
    }

    fn ask(self: &Rc<Self>, anchor: &gtk::Button) {
        let picked = self.chosen();
        let n = picked.len() as u64;
        let items: Vec<String> = picked
            .iter()
            .map(|a| format!("{}  ({}, {})", a.name, a.source.label(), if a.size > 0 { human(a.size) } else { tr!("size unknown").into() }))
            .collect();
        let mut body = tr!("These apps will be removed.").to_string();
        if picked.iter().any(|a| a.source == Source::System) {
            body.push_str(tr!(" System packages ask for your password. If other packages need one of them, nothing is removed."));
        }
        if self.delete_data.is_active() && picked.iter().any(|a| a.source == Source::Flatpak) {
            body.push_str(tr!(" Flatpak app data is deleted as well."));
        }
        let me = self.clone();
        Confirm::new(tr!("Uninstall {0}?", plural(n, "app", "apps")), body, tr!("Uninstall"))
            .danger()
            .items(items)
            .show(anchor, move || me.remove());
    }

    fn remove(self: &Rc<Self>) {
        let chosen = self.chosen();
        let delete_data = self.delete_data.is_active();
        {
            let mut st = self.st.borrow_mut();
            st.picked.clear();
            st.removing = true;
        }
        self.update_go();
        let busy = Rc::new(Busy::new(false));
        self.busy(Some(&busy));
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            move |p| {
                let mut errors = Vec::new();
                // Leftovers are offered only for sources whose removal worked.
                let mut gone = Vec::new();
                let system: Vec<String> = chosen.iter().filter(|a| a.source == Source::System).map(|a| a.id.clone()).collect();
                if !system.is_empty() {
                    match privilege::run_as_root(&[RootOp::RemovePackages { names: system }], p) {
                        Ok(r) => {
                            if !r.is_empty() && r.iter().all(|x| x.ok) {
                                gone.push(Source::System);
                            }
                            errors.extend(r.into_iter().filter(|x| !x.ok).map(|x| x.output));
                        }
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                crate::core::Reporter::report(p, tr!("Removing Flatpaks"), None);
                match pkgmgr::remove_flatpaks(&chosen, delete_data) {
                    Ok(_) => gone.push(Source::Flatpak),
                    Err(e) => errors.push(e.to_string()),
                }
                match pkgmgr::remove_snaps(&chosen) {
                    Ok(_) => gone.push(Source::Snap),
                    Err(e) => errors.push(e.to_string()),
                }
                let mut leftovers: Vec<PathBuf> = chosen
                    .iter()
                    .filter(|a| gone.contains(&a.source) && (a.source != Source::Flatpak || !delete_data))
                    .flat_map(|a| {
                        let mut v = pkgmgr::leftovers_for(&a.id);
                        if a.source == Source::Flatpak {
                            let d = fsutil::home().join(".var/app").join(&a.id);
                            if d.exists() {
                                v.push(d);
                            }
                        }
                        v
                    })
                    .collect();
                leftovers.sort();
                leftovers.dedup();
                let sized: Vec<(PathBuf, bool, u64)> = leftovers
                    .into_iter()
                    .map(|p| {
                        let b = fsutil::tree_size(&p, &[]).0;
                        (p, true, b)
                    })
                    .collect();
                (errors, sized)
            },
            move |t| b.set(&t.progress().0, None),
            move |(errors, leftovers)| {
                if errors.is_empty() {
                    me.sh.toast(tr!("Uninstalled"));
                }
                for e in errors.iter().take(3) {
                    me.sh.error(e);
                }
                {
                    let mut st = me.st.borrow_mut();
                    st.removing = false;
                    st.leftovers = leftovers;
                }
                me.busy(None);
                me.show_leftovers();
                me.reload();
            },
        );
    }

    fn show_leftovers(self: &Rc<Self>) {
        widgets::fill(&self.leftovers, None);
        let st = self.st.borrow();
        if st.leftovers.is_empty() {
            return;
        }
        let g = widgets::group(
            tr!("Leftovers to review"),
            tr!("Settings and data folders that seem to belong to what you removed. Untick anything you want to keep."),
        );
        let tools = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
        let keep = widgets::secondary(tr!("Keep all"), "");
        let trash = widgets::primary(tr!("Move ticked to trash"), "user-trash-symbolic");
        tools.append(&keep);
        tools.append(&trash);
        g.set_header_suffix(Some(&tools));
        for (i, (path, on, bytes)) in st.leftovers.iter().enumerate() {
            let (row, check) = widgets::check_row(&path.display().to_string(), "", *on);
            row.add_suffix(&widgets::dim_num(&human(*bytes)));
            let me = self.clone();
            check.connect_toggled(move |c| {
                if let Some(x) = me.st.borrow_mut().leftovers.get_mut(i) {
                    x.1 = c.is_active();
                }
            });
            g.add(&row);
        }
        widgets::fill(&self.leftovers, Some(g.upcast_ref()));
        let me = self.clone();
        keep.connect_clicked(move |_| {
            me.st.borrow_mut().leftovers.clear();
            me.show_leftovers();
        });
        let me = self.clone();
        trash.connect_clicked(move |_| {
            let all = std::mem::take(&mut me.st.borrow_mut().leftovers);
            me.show_leftovers();
            let paths: Vec<PathBuf> = all.into_iter().filter(|x| x.1).map(|x| x.0).collect();
            let me = me.clone();
            task::run(
                move |_| paths.iter().filter_map(|p| fsutil::trash(p).err().map(|e| e.to_string())).collect::<Vec<_>>(),
                |_| {},
                move |errors| {
                    for e in errors.iter().take(3) {
                        me.sh.error(e);
                    }
                    if errors.is_empty() {
                        me.sh.toast(tr!("Leftovers moved to the trash"));
                    }
                },
            );
        });
    }
}
