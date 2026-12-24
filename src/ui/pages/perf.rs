use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::glib;

use crate::core::fsutil::human;
use crate::core::optimizer::{self, AppUnit};
use crate::core::procs::{self, Proc};
use crate::ui::widgets::{self, Confirm, Tone, plural};
use crate::ui::{Page, Sh};

#[derive(Default)]
struct State {
    apps: Vec<AppUnit>,
    top: Vec<Proc>,
    samples: HashMap<String, (u64, Instant)>,
    /// Units this session put to sleep; woken on exit.
    frozen_by_us: HashSet<String>,
    /// What the lists show now; while it stays the same only the numbers change, so focus stays put.
    app_key: Vec<(String, bool)>,
    proc_key: Vec<i32>,
    app_cells: Vec<(gtk::Label, gtk::Label)>,
    proc_cells: Vec<gtk::Label>,
}

struct PerfPage {
    sh: Sh,
    root: adw::ToolbarView,
    wake: gtk::Button,
    memory: adw::ActionRow,
    bar: gtk::LevelBar,
    load: gtk::Label,
    overview: adw::PreferencesGroup,
    apps: gtk::ListBox,
    procs: gtk::ListBox,
    st: RefCell<State>,
}

/// A number column with a fixed width, so the rows line up.
fn cell(text: &str, chars: i32) -> gtk::Label {
    let l = widgets::num(text);
    l.set_width_chars(chars);
    l
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let wake = widgets::secondary(tr!("Wake all"), "media-playback-start-symbolic");
    view.header.pack_end(&wake);

    let overview = widgets::group(tr!("This computer"), "");
    let memory = widgets::row(tr!("Memory"), "");
    let bar = widgets::bar(0.0, 200);
    memory.add_suffix(&bar);
    let load_row = widgets::row(tr!("Load"), "");
    let load = widgets::num("");
    load.set_tooltip_text(Some(tr!("1, 5 and 15 minute load averages")));
    load_row.add_suffix(&load);
    overview.add(&memory);
    overview.add(&load_row);

    let list = |title: &str, empty: &str| {
        let g = widgets::group(title, "");
        let l = widgets::boxed_list();
        l.set_placeholder(Some(&widgets::placeholder(empty)));
        g.add(&l);
        (g, l)
    };
    let (apps_group, apps) =
        list(tr!("Running apps"), tr!("No apps in their own scope were found. GNOME, KDE and most launchers start apps that way."));
    let (procs_group, procs) = list(tr!("Your processes using the most memory"), "");
    view.body.append(&overview);
    view.body.append(&apps_group);
    view.body.append(&procs_group);

    let me = Rc::new(PerfPage {
        sh: sh.clone(),
        root: view.root.clone(),
        wake: wake.clone(),
        memory,
        bar,
        load,
        overview,
        apps,
        procs,
        st: RefCell::default(),
    });
    let m = me.clone();
    wake.connect_clicked(move |_| {
        let asleep: Vec<String> = m.st.borrow().apps.iter().filter(|a| a.frozen).map(|a| a.unit.clone()).collect();
        for u in asleep {
            m.set_frozen(&u, false);
        }
        m.refresh();
    });
    let m = me.clone();
    sh.on_show(Page::Performance, move || m.refresh());
    let m = me.clone();
    sh.on_exit(move || {
        for u in m.st.borrow_mut().frozen_by_us.drain() {
            let _ = optimizer::set_frozen(&u, false);
        }
    });
    let w = Rc::downgrade(&me);
    glib::timeout_add_seconds_local(2, move || {
        let Some(m) = w.upgrade() else { return glib::ControlFlow::Break };
        // Only while the page is on screen.
        if m.root.is_mapped() {
            m.refresh();
        }
        glib::ControlFlow::Continue
    });
    view.root.upcast()
}

impl PerfPage {
    fn refresh(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            st.apps = optimizer::app_units(&st.samples);
            st.samples = st.apps.iter().map(|a| (a.unit.clone(), (a.cpu_usec, Instant::now()))).collect();
            st.top = optimizer::top_processes(15);
        }
        let m = optimizer::memory();
        let used = m.total.saturating_sub(m.available);
        let share = used as f64 / m.total.max(1) as f64;
        self.memory.set_subtitle(&tr!("{0} of {1} in use", human(used), human(m.total)));
        self.bar.set_value(share);
        if share > 0.85 {
            self.bar.add_css_class("error")
        } else {
            self.bar.remove_css_class("error")
        }
        let (a, b, c) = optimizer::load_average();
        self.load.set_label(&format!("{a:.2}  {b:.2}  {c:.2}"));
        self.overview.set_description(if m.swap_total == 0 { Some(tr!("No swap: sleeping apps keep their memory in RAM")) } else { None });
        self.fill_apps();
        self.fill_procs();
    }

    fn fill_apps(self: &Rc<Self>) {
        let mut st = self.st.borrow_mut();
        self.wake.set_sensitive(st.apps.iter().any(|a| a.frozen));
        let key: Vec<(String, bool)> = st.apps.iter().map(|a| (a.unit.clone(), a.frozen)).collect();
        if key == st.app_key {
            for (a, (mem, cpu)) in st.apps.iter().zip(&st.app_cells) {
                mem.set_label(&human(a.memory));
                cpu.set_label(&format!("{:.0}%", a.cpu_percent));
            }
            return;
        }
        widgets::clear_rows(&self.apps);
        let mut cells = Vec::new();
        for a in &st.apps {
            let row = widgets::row(&a.name, &plural(a.processes as u64, "process", "processes"));
            row.set_tooltip_text(Some(&a.unit));
            let mem = cell(&human(a.memory), 9);
            mem.set_tooltip_text(Some(tr!("Memory")));
            let cpu = cell(&format!("{:.0}%", a.cpu_percent), 5);
            cpu.set_tooltip_text(Some(tr!("Processor")));
            row.add_suffix(&mem);
            row.add_suffix(&cpu);
            if a.frozen {
                row.add_suffix(&widgets::badge(tr!("{0} Asleep", "").trim(), Tone::Warning));
            } else {
                let l = widgets::dim(tr!("Running"));
                l.set_width_chars(8);
                row.add_suffix(&l);
            }
            let (icon, label) =
                if a.frozen { ("media-playback-start-symbolic", tr!("Wake")) } else { ("media-playback-pause-symbolic", tr!("Sleep")) };
            let b = widgets::secondary(label, icon);
            b.update_property(&[gtk::accessible::Property::Label(&format!("{label} {}", a.name))]);
            let (me, unit, freeze) = (self.clone(), a.unit.clone(), !a.frozen);
            b.connect_clicked(move |_| {
                me.set_frozen(&unit, freeze);
                me.refresh();
            });
            row.add_suffix(&b);
            self.apps.append(&row);
            cells.push((mem, cpu));
        }
        st.app_key = key;
        st.app_cells = cells;
    }

    fn fill_procs(self: &Rc<Self>) {
        let mut st = self.st.borrow_mut();
        let key: Vec<i32> = st.top.iter().map(|p| p.pid).collect();
        if key == st.proc_key {
            for (p, mem) in st.top.iter().zip(&st.proc_cells) {
                mem.set_label(&human(p.rss));
            }
            return;
        }
        widgets::clear_rows(&self.procs);
        let mut cells = Vec::new();
        for p in &st.top {
            let row = widgets::row(&p.name, "");
            let pid = cell(&p.pid.to_string(), 8);
            pid.add_css_class("dim-label");
            pid.set_tooltip_text(Some(tr!("PID")));
            let mem = cell(&human(p.rss), 9);
            mem.set_tooltip_text(Some(tr!("Memory")));
            row.add_suffix(&pid);
            row.add_suffix(&mem);
            let end = widgets::flat(tr!("End"), "process-stop-symbolic");
            end.update_property(&[gtk::accessible::Property::Label(&tr!("End {0}?", p.name))]);
            let (me, pid, name) = (self.clone(), p.pid, p.name.clone());
            end.connect_clicked(move |b| {
                let m = me.clone();
                Confirm::new(
                    tr!("End {0}?", name),
                    tr!("Sends a quit signal to {0} (PID {1}). Unsaved work in it is lost.", name, pid),
                    tr!("End process"),
                )
                .danger()
                .show(b, move || {
                    if procs::terminate_pid(pid) {
                        m.sh.toast(tr!("Process asked to quit"));
                    } else {
                        m.sh.error(tr!("Could not end the process"));
                    }
                    m.refresh();
                });
            });
            row.add_suffix(&end);
            self.procs.append(&row);
            cells.push(mem);
        }
        st.proc_key = key;
        st.proc_cells = cells;
    }

    fn set_frozen(&self, unit: &str, freeze: bool) {
        match optimizer::set_frozen(unit, freeze) {
            Ok(()) => {
                let mut st = self.st.borrow_mut();
                if freeze {
                    st.frozen_by_us.insert(unit.to_string());
                } else {
                    st.frozen_by_us.remove(unit);
                }
            }
            Err(e) => self.sh.error(tr!("Could not change {0}: {1}", unit, e)),
        }
    }
}
