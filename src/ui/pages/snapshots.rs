use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;

use crate::core::privilege::{self, RootOp};
use crate::core::snapshots::{self, Snapshot};
use crate::ui::Sh;
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};

#[derive(Default)]
struct State {
    list: Option<Vec<Snapshot>>,
    busy: bool,
    picked: HashSet<usize>,
}

struct SnapshotsPage {
    sh: Sh,
    reload: gtk::Button,
    show: gtk::Button,
    delete: gtk::Button,
    content: gtk::Box,
    st: RefCell<State>,
}

/// The newest snapshot of each config is locked so a restore point always stays.
fn locked(list: &[Snapshot], i: usize) -> bool {
    let s = &list[i];
    !list.iter().enumerate().any(|(j, o)| j > i && o.tool == s.tool && o.config == s.config)
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let reload = widgets::icon_button("view-refresh-symbolic", tr!("Reload"));
    view.header.pack_end(&reload);
    let (_, buttons) = widgets::action_bar(&view);
    let show = widgets::primary(tr!("Show snapshots"), "document-open-recent-symbolic");
    show.set_tooltip_text(Some(tr!("Listing snapshots needs your password, because the snapshot tools run as root.")));
    let delete = widgets::danger(&tr!("Delete {0}", plural(0u64, "snapshot", "snapshots")), "user-trash-symbolic");
    buttons.append(&show);
    buttons.append(&delete);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&content);
    let me = Rc::new(SnapshotsPage {
        sh: sh.clone(),
        reload: reload.clone(),
        show: show.clone(),
        delete: delete.clone(),
        content,
        st: RefCell::default(),
    });
    let m = me.clone();
    reload.connect_clicked(move |_| m.load());
    let m = me.clone();
    show.connect_clicked(move |_| m.load());
    let m = me.clone();
    delete.connect_clicked(move |b| m.ask(b));
    me.render();
    view.root.upcast()
}

impl SnapshotsPage {
    fn footer(&self) {
        let st = self.st.borrow();
        let n = st.picked.len();
        self.delete.set_child(Some(
            &adw::ButtonContent::builder()
                .label(tr!("Delete {0}", plural(n as u64, "snapshot", "snapshots")))
                .icon_name("user-trash-symbolic")
                .build(),
        ));
        self.delete.set_sensitive(n > 0 && !st.busy);
        let avail = snapshots::available();
        // Before the first listing the bar holds only the button that lists them.
        let fresh = avail && st.list.is_none() && !st.busy;
        self.show.set_visible(fresh);
        self.delete.set_visible(avail && st.list.is_some());
        self.reload.set_visible(avail && st.list.is_some());
        self.reload.set_sensitive(!st.busy);
        widgets::reveal_bar(&self.delete, fresh || avail && st.list.as_ref().is_some_and(|l| !l.is_empty()));
    }

    fn load(self: &Rc<Self>) {
        let busy = Rc::new(Busy::new(false));
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            |p| {
                let res = privilege::run_as_root(&[RootOp::ListSnapshots], p).map_err(|e| e.to_string())?;
                let first = res.into_iter().next().ok_or(tr!("no answer"))?;
                if !first.ok {
                    return Err(first.output);
                }
                serde_json::from_str(&first.output).map_err(|e| e.to_string())
            },
            move |t| b.set(&t.progress().0, None),
            move |r: Result<Vec<Snapshot>, String>| {
                match r {
                    Ok(l) => me.st.borrow_mut().list = Some(l),
                    Err(e) => me.sh.error(e),
                }
                me.st.borrow_mut().busy = false;
                me.render();
            },
        );
        {
            let mut st = self.st.borrow_mut();
            st.busy = true;
            st.picked.clear();
        }
        self.render();
        self.content.prepend(&busy.root);
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        self.footer();
        if !snapshots::available() {
            self.content.append(&widgets::status(Tone::Neutral, tr!("No snapshot tool installed")));
            return;
        }
        let st = self.st.borrow();
        if st.busy {
            return;
        }
        let Some(list) = &st.list else { return };
        if list.is_empty() {
            self.content.append(&widgets::status(Tone::Neutral, tr!("No snapshots")));
            return;
        }
        // One group per tool and set, newest last as the tools list them.
        let mut groups: Vec<((String, String), adw::PreferencesGroup)> = Vec::new();
        for (i, s) in list.iter().enumerate() {
            let k = (s.tool.clone(), s.config.clone());
            if !groups.iter().any(|(g, _)| *g == k) {
                groups.push((k.clone(), widgets::group(&format!("{} {}", s.tool, s.config), "")));
            }
            let g = &groups.iter().find(|(g, _)| *g == k).expect("added above").1;
            let lock = locked(list, i);
            let title = format!("#{}  {}", s.id, s.date);
            let row = if lock {
                let r = widgets::row(&title, &s.description);
                let c = gtk::CheckButton::builder()
                    .sensitive(false)
                    .valign(gtk::Align::Center)
                    .tooltip_text(tr!("The newest snapshot of each set is protected"))
                    .build();
                r.add_prefix(&c);
                r.add_suffix(&widgets::icon("changes-prevent-symbolic"));
                r.add_suffix(&widgets::badge(tr!("{0} Protected", "").trim(), Tone::Success));
                r
            } else {
                let (r, c) = widgets::check_row(&title, &s.description, st.picked.contains(&i));
                let me = self.clone();
                c.connect_toggled(move |c| {
                    {
                        let mut st = me.st.borrow_mut();
                        if c.is_active() {
                            st.picked.insert(i);
                        } else {
                            st.picked.remove(&i);
                        }
                    }
                    me.footer();
                });
                r
            };
            g.add(&row);
        }
        for (_, g) in groups {
            self.content.append(&g);
        }
    }

    fn ask(self: &Rc<Self>, anchor: &gtk::Button) {
        let (items, n) = {
            let st = self.st.borrow();
            let items: Vec<String> = st
                .list
                .iter()
                .flatten()
                .enumerate()
                .filter(|(i, _)| st.picked.contains(i))
                .map(|(_, s)| format!("{} {} #{}  {}  {}", s.tool, s.config, s.id, s.date, s.description))
                .collect();
            let n = items.len() as u64;
            (items, n)
        };
        let me = self.clone();
        Confirm::new(
            tr!("Delete {0}?", plural(n, "snapshot", "snapshots")),
            tr!("You cannot roll back to them afterwards. The newest snapshot of each set always stays. Asks for your password."),
            tr!("Delete"),
        )
        .danger()
        .items(items)
        .show(anchor, move || me.delete());
    }

    fn delete(self: &Rc<Self>) {
        let ops: Vec<RootOp> = {
            let st = self.st.borrow();
            let Some(list) = &st.list else { return };
            st.picked
                .iter()
                .filter(|i| !locked(list, **i))
                .map(|i| {
                    let s = &list[*i];
                    RootOp::DeleteSnapshot { tool: s.tool.clone(), config: s.config.clone(), id: s.id.clone() }
                })
                .collect()
        };
        let busy = Rc::new(Busy::new(false));
        busy.set(tr!("Deleting snapshots"), None);
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            move |p| match privilege::run_as_root(&ops, p) {
                Ok(r) => r.into_iter().filter(|x| !x.ok).map(|x| x.output).collect::<Vec<String>>(),
                Err(e) => vec![e.to_string()],
            },
            move |_| {
                let _ = &b;
            },
            move |errors| {
                if errors.is_empty() {
                    me.sh.toast(tr!("Snapshots deleted"));
                }
                for e in errors.iter().take(3) {
                    me.sh.error(e);
                }
                me.st.borrow_mut().busy = false;
                me.load();
            },
        );
        {
            let mut st = self.st.borrow_mut();
            st.busy = true;
        }
        self.render();
        self.content.prepend(&busy.root);
    }
}
