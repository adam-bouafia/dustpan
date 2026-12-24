use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;

use crate::core::privilege::{self, RootOp};
use crate::core::startup::{self, Entry, Kind};
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Tone};
use crate::ui::{Page, Sh};

#[derive(Default, Clone)]
struct Lists {
    autostart: Vec<Entry>,
    user: Vec<Entry>,
    system: Vec<Entry>,
    cron: Vec<Entry>,
    boot: (String, Vec<(String, String)>),
    /// Unit name -> start time at the last boot (system and user).
    impact: HashMap<String, String>,
}

/// What the switches show; when a reload gives the same, nothing is redrawn and focus stays put.
fn key(l: &Lists) -> Vec<(&str, &str, bool)> {
    l.autostart.iter().chain(&l.user).chain(&l.system).chain(&l.cron).map(|e| (e.id.as_str(), e.command.as_str(), e.enabled)).collect()
}

fn blame(user: bool) -> Vec<(String, String)> {
    let mut args = vec!["blame", "--no-pager"];
    if user {
        args.insert(0, "--user");
    }
    crate::core::fsutil::run("systemd-analyze", &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (time, unit) = l.trim().rsplit_once(' ')?;
            Some((unit.to_string(), time.trim().to_string()))
        })
        .collect()
}

/// "1min 2.345s", "812ms", "1h 3min" (systemd-analyze) in milliseconds.
fn span_ms(s: &str) -> Option<f64> {
    let mut total = 0.0;
    for part in s.split_whitespace() {
        let split = part.find(|c: char| c.is_ascii_alphabetic())?;
        let (num, unit) = part.split_at(split);
        let n: f64 = num.parse().ok()?;
        total += n * match unit {
            "us" | "\u{b5}s" => 0.001,
            "ms" => 1.0,
            "s" => 1000.0,
            "min" => 60_000.0,
            "h" => 3_600_000.0,
            _ => return None,
        };
    }
    Some(total)
}

const LOGIN: usize = 0;
const USER: usize = 1;
const SYSTEM: usize = 2;
const CRON: usize = 3;

fn tab_names() -> [&'static str; 5] {
    [tr!("Login apps"), tr!("User services"), tr!("System services"), tr!("Scheduled jobs"), tr!("Boot time")]
}

#[derive(Default)]
struct State {
    lists: Option<Lists>,
    loading: bool,
    /// A change happened while a reload was running: its result may be stale, so read again.
    again: bool,
    tab: usize,
    sort: u32,
    list: Option<gtk::ListBox>,
}

struct StartupPage {
    sh: Sh,
    tabs: gtk::Box,
    refresh: gtk::Button,
    busy_slot: gtk::Box,
    content: gtk::Box,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let refresh = widgets::icon_button("view-refresh-symbolic", tr!("Refresh"));
    view.header.pack_end(&refresh);
    let names: Vec<String> = tab_names().iter().map(|s| s.to_string()).collect();
    let me = Rc::new_cyclic(|w: &Weak<StartupPage>| {
        let w = w.clone();
        let tabs = widgets::segmented(&names, 0, move |i| {
            if let Some(m) = w.upgrade() {
                m.st.borrow_mut().tab = i;
                m.render();
            }
        });
        tabs.set_halign(gtk::Align::Center);
        widgets::shrinkable(&tabs);
        StartupPage {
            sh: sh.clone(),
            tabs,
            refresh: refresh.clone(),
            busy_slot: widgets::slot(),
            content: gtk::Box::new(gtk::Orientation::Vertical, 24),
            st: RefCell::default(),
        }
    });
    view.body.append(&me.tabs);
    view.body.append(&me.busy_slot);
    view.body.append(&me.content);
    let m = me.clone();
    refresh.connect_clicked(move |_| m.reload());
    let m = me.clone();
    sh.on_show(Page::Startup, move || {
        let idle = m.st.borrow().lists.is_none() && !m.st.borrow().loading;
        if idle {
            m.reload();
        }
    });
    view.root.upcast()
}

impl StartupPage {
    fn busy(&self, b: Option<&Busy>) {
        widgets::fill(&self.busy_slot, b.map(|b| b.root.upcast_ref()));
    }

    fn reload(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            if st.loading {
                st.again = true;
                return;
            }
            st.loading = true;
        }
        self.refresh.set_sensitive(false);
        let busy = Rc::new(Busy::new(false));
        if self.st.borrow().lists.is_none() {
            busy.set(tr!("Reading startup entries"), None);
            self.busy(Some(&busy));
        }
        let me = self.clone();
        task::run(
            |_| Lists {
                autostart: startup::autostart_entries(),
                user: startup::user_units(),
                system: startup::system_units(),
                cron: startup::cron_entries(),
                boot: startup::boot_time(),
                impact: blame(false).into_iter().chain(blame(true)).collect(),
            },
            move |_| {
                let _ = &busy;
            },
            move |l| {
                let again = {
                    let mut st = me.st.borrow_mut();
                    st.loading = false;
                    std::mem::take(&mut st.again)
                };
                if again {
                    me.reload();
                    return;
                }
                me.refresh.set_sensitive(true);
                me.busy(None);
                let same = me.st.borrow().lists.as_ref().is_some_and(|old| key(old) == key(&l));
                me.st.borrow_mut().lists = Some(l);
                if !same {
                    me.render();
                }
            },
        );
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        let st = self.st.borrow();
        let Some(l) = &st.lists else { return };
        let names = tab_names();
        for (i, n) in [l.autostart.len(), l.user.len(), l.system.len(), l.cron.len(), 0].into_iter().enumerate() {
            // On the label itself: the button's set_label gives it a new label, which drops the ellipsizing.
            if let Some(l) = widgets::segment(&self.tabs, i).and_then(|t| t.child()).and_downcast::<gtk::Label>() {
                l.set_label(&if n > 0 { format!("{}  {n}", names[i]) } else { names[i].to_string() });
            }
        }
        let tab = st.tab;
        match tab {
            LOGIN | USER | SYSTEM => {
                if tab == SYSTEM {
                    self.content.append(&widgets::status(
                        Tone::Neutral,
                        tr!("Changing a system service asks for your password. Services the desktop needs cannot be switched off here."),
                    ));
                }
                let g = widgets::group(names[tab], "");
                let sorts = gtk::StringList::new(&[
                    tr!("Name (A-Z)"),
                    tr!("Name (Z-A)"),
                    tr!("Slowest first"),
                    tr!("Fastest first"),
                    tr!("Switched on first"),
                    tr!("Switched off first"),
                ]);
                let sort = gtk::DropDown::builder()
                    .model(&sorts)
                    .selected(st.sort)
                    .valign(gtk::Align::Center)
                    .tooltip_text(tr!("Sort by"))
                    .build();
                sort.update_property(&[gtk::accessible::Property::Label(tr!("Sort by"))]);
                g.set_header_suffix(Some(&sort));
                let list = widgets::boxed_list();
                list.set_placeholder(Some(&widgets::placeholder(tr!("Nothing starts automatically here."))));
                g.add(&list);
                self.content.append(&g);
                if tab == LOGIN {
                    self.content.append(&self.add_group());
                }
                drop(st);
                self.st.borrow_mut().list = Some(list);
                let me = self.clone();
                sort.connect_selected_notify(move |d| {
                    me.st.borrow_mut().sort = d.selected();
                    me.fill();
                });
                self.fill();
            }
            CRON => {
                let g = widgets::group(
                    names[CRON],
                    tr!("Edit them with crontab -e. Systemd timers are listed under User services and System services."),
                );
                let list = widgets::boxed_list();
                list.set_placeholder(Some(&widgets::placeholder(tr!("No cron jobs for your account."))));
                for e in &l.cron {
                    let r = widgets::row(&e.command, "");
                    r.add_css_class("monospace");
                    r.set_title_selectable(true);
                    list.append(&r);
                }
                g.add(&list);
                self.content.append(&g);
            }
            _ => {
                let g = widgets::group(names[4], "");
                g.add(&widgets::row(if l.boot.0.is_empty() { tr!("Boot time is not available") } else { &l.boot.0 }, ""));
                self.content.append(&g);
                let g = widgets::group(tr!("Slowest units at the last boot"), "");
                for (unit, time) in l.boot.1.iter().take(15) {
                    let r = widgets::row(unit, "");
                    r.add_suffix(&widgets::dim_num(time));
                    g.add(&r);
                }
                self.content.append(&g);
            }
        }
    }

    /// The rows of the current list, in the chosen order.
    fn fill(self: &Rc<Self>) {
        let st = self.st.borrow();
        let (Some(l), Some(list)) = (&st.lists, &st.list) else { return };
        widgets::clear_rows(list);
        let entries = match st.tab {
            LOGIN => &l.autostart,
            USER => &l.user,
            _ => &l.system,
        };
        let mut rows: Vec<&Entry> = entries.iter().collect();
        let impact = |e: &Entry| l.impact.get(&e.id).and_then(|t| span_ms(t)).unwrap_or(-1.0);
        // Name first, so rows with the same impact or state stay in A-Z order.
        rows.sort_by_key(|e| e.name.to_lowercase());
        let by = st.sort / 2;
        // Z-A, slowest first and on first are the "descending" choices.
        let desc = if by == 0 { st.sort % 2 == 1 } else { st.sort.is_multiple_of(2) };
        let dir = |o: std::cmp::Ordering| if desc { o.reverse() } else { o };
        match by {
            0 => rows.sort_by(|a, b| dir(a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
            1 => rows.sort_by(|a, b| dir(impact(a).total_cmp(&impact(b)))),
            _ => rows.sort_by(|a, b| dir(a.enabled.cmp(&b.enabled))),
        }
        for e in rows {
            list.append(&self.entry_row(e, l.impact.get(&e.id)));
        }
    }

    fn entry_row(self: &Rc<Self>, e: &Entry, impact: Option<&String>) -> adw::ActionRow {
        let sub = if e.command.is_empty() { &e.id } else { &e.command };
        let row = widgets::row(&e.name, sub);
        row.set_subtitle_lines(1);
        row.set_tooltip_text(Some(sub));
        let time = widgets::dim_num(impact.map_or(widgets::NO_VALUE, |s| s.as_str()));
        time.set_tooltip_text(Some(if impact.is_some() {
            tr!("Start time at the last boot (systemd-analyze blame)")
        } else {
            tr!("Not measured by systemd")
        }));
        row.add_suffix(&time);
        let protected = e.kind == Kind::SystemUnit && privilege::is_protected_unit(&e.id);
        let global = e.kind == Kind::UserUnit && e.system_file;
        if protected {
            row.add_suffix(&widgets::icon("changes-prevent-symbolic"));
            row.add_suffix(&widgets::badge(tr!("{0} Required", "").trim(), Tone::Neutral));
        } else if global {
            let l = widgets::dim(tr!("{0} All users", "").trim());
            l.set_wrap(false);
            l.set_tooltip_text(Some(tr!("Switched on for every account by the system, so it cannot be switched off for yours alone.")));
            row.add_suffix(&widgets::icon("changes-prevent-symbolic"));
            row.add_suffix(&l);
        }
        let sw = gtk::Switch::builder().active(e.enabled).valign(gtk::Align::Center).sensitive(!protected && !global).build();
        sw.update_property(&[gtk::accessible::Property::Label(&tr!("{0} starts automatically", e.name))]);
        row.add_suffix(&sw);
        if !protected && !global {
            row.set_activatable_widget(Some(&sw));
            let (me, e2) = (self.clone(), e.clone());
            sw.connect_active_notify(move |s| me.act(&e2, Some(s.is_active())));
        }
        if e.kind == Kind::Autostart && !e.system_file {
            let del = widgets::icon_button("user-trash-symbolic", &tr!("Delete {0}", e.name));
            del.add_css_class("flat");
            let (me, e2) = (self.clone(), e.clone());
            del.connect_clicked(move |_| me.act(&e2, None));
            row.add_suffix(&del);
        }
        row
    }

    fn add_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let g = widgets::group(tr!("Add login app"), "");
        let name = adw::EntryRow::builder().title(tr!("Name")).build();
        let cmd = adw::EntryRow::builder().title(tr!("Command, e.g. syncthing --no-browser")).build();
        let add = widgets::secondary(tr!("Add login app"), "list-add-symbolic");
        add.set_sensitive(false);
        g.set_header_suffix(Some(&add));
        g.add(&name);
        g.add(&cmd);
        let ready = {
            let (n, c, a) = (name.clone(), cmd.clone(), add.clone());
            move || a.set_sensitive(!n.text().trim().is_empty() && !c.text().trim().is_empty())
        };
        let r = ready.clone();
        name.connect_changed(move |_| r());
        cmd.connect_changed(move |_| ready());
        let me = self.clone();
        add.connect_clicked(move |_| match startup::add_autostart(name.text().trim(), cmd.text().trim()) {
            Ok(_) => {
                me.sh.toast(tr!("{0} will start at login", name.text().trim()));
                name.set_text("");
                cmd.set_text("");
                me.reload();
            }
            Err(e) => me.sh.error(e.to_string()),
        });
        g
    }

    /// `Some(on)` switches an entry, `None` deletes a login app.
    fn act(self: &Rc<Self>, e: &Entry, what: Option<bool>) {
        // Show the new state at once; the reload afterwards corrects it if the change did not stick.
        if let Some(l) = &mut self.st.borrow_mut().lists {
            for list in [&mut l.autostart, &mut l.user, &mut l.system] {
                match what {
                    Some(on) => list.iter_mut().filter(|x| x.kind == e.kind && x.id == e.id).for_each(|x| x.enabled = on),
                    None => list.retain(|x| !(x.kind == e.kind && x.id == e.id)),
                }
            }
        }
        let result = match (e.kind, what) {
            (Kind::Autostart, Some(on)) => startup::set_autostart(e, on),
            (Kind::Autostart, None) => startup::delete_autostart(e),
            (Kind::UserUnit, Some(on)) => startup::set_user_unit(&e.id, on),
            (Kind::SystemUnit, Some(on)) => {
                self.as_root(RootOp::Service { unit: e.id.clone(), enable: on });
                return;
            }
            _ => Ok(()),
        };
        match result {
            Ok(()) => self.sh.toast(match what {
                Some(true) => tr!("{0} starts again", e.name),
                Some(false) => tr!("{0} no longer starts automatically", e.name),
                None => tr!("{0} removed from login apps", e.name),
            }),
            Err(err) => self.sh.error(err.to_string()),
        }
        if what.is_none() {
            self.fill();
        }
        self.reload();
    }

    fn as_root(self: &Rc<Self>, op: RootOp) {
        let busy = Rc::new(Busy::new(false));
        busy.set(tr!("Waiting for your password"), None);
        self.busy(Some(&busy));
        self.content.set_sensitive(false);
        let me = self.clone();
        task::run(
            move |p| privilege::run_as_root(&[op], p),
            move |_| {
                let _ = &busy;
            },
            move |r| {
                match r {
                    Ok(res) => {
                        for x in res.iter().filter(|x| !x.ok) {
                            me.sh.error(x.output.clone());
                        }
                    }
                    Err(e) => me.sh.error(e.to_string()),
                }
                me.busy(None);
                me.content.set_sensitive(true);
                me.reload();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::span_ms;

    #[test]
    fn systemd_spans_become_milliseconds() {
        assert_eq!(span_ms("812ms"), Some(812.0));
        assert_eq!(span_ms("2.5s"), Some(2500.0));
        assert_eq!(span_ms("1min 2.345s"), Some(62_345.0));
        assert_eq!(span_ms("500us"), Some(0.5));
        assert_eq!(span_ms("soon"), None);
    }
}
