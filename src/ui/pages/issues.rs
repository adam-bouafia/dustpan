use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;

use crate::core::fsutil::human;
use crate::core::hygiene::{self, Issue};
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Confirm, Tone, plural};
use crate::ui::{Page, Sh};

#[derive(Default)]
struct State {
    issues: Option<Vec<Issue>>,
    unticked: HashSet<usize>,
    busy: bool,
}

struct IssuesPage {
    sh: Sh,
    content: gtk::Box,
    rescan: gtk::Button,
    scan: gtk::Button,
    fix: gtk::Button,
    total: gtk::Label,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let rescan = widgets::icon_button("view-refresh-symbolic", tr!("Scan again"));
    view.header.pack_end(&rescan);
    let (total, buttons) = widgets::action_bar(&view);
    let scan = widgets::primary(tr!("Scan for issues"), "system-search-symbolic");
    let fix = widgets::primary("", "applications-engineering-symbolic");
    buttons.append(&scan);
    buttons.append(&fix);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    view.body.append(&content);
    let me = Rc::new(IssuesPage {
        sh: sh.clone(),
        content,
        rescan: rescan.clone(),
        scan: scan.clone(),
        fix: fix.clone(),
        total,
        st: RefCell::default(),
    });
    let m = me.clone();
    rescan.connect_clicked(move |_| m.start());
    let m = me.clone();
    scan.connect_clicked(move |_| m.start());
    let m = me.clone();
    fix.connect_clicked(move |b| m.ask(b));
    let m = me.clone();
    *sh.issues_found.borrow_mut() = Box::new(move |found| {
        // A scan or fix running here ends with its own list.
        if !m.st.borrow().busy {
            m.set(found);
        }
    });
    me.render();
    view.root.upcast()
}

impl IssuesPage {
    fn start(self: &Rc<Self>) {
        let busy = Rc::new(Busy::new(false));
        let (me, b) = (self.clone(), busy.clone());
        task::run(|_| hygiene::scan(), move |t| b.set(&t.progress().0, None), move |found| me.set(found));
        self.st.borrow_mut().busy = true;
        self.render();
        self.content.prepend(&busy.root);
    }

    fn set(self: &Rc<Self>, found: Vec<Issue>) {
        let mut st = self.st.borrow_mut();
        st.issues = Some(found);
        st.unticked.clear();
        st.busy = false;
        drop(st);
        self.render();
    }

    fn chosen(&self) -> Vec<Issue> {
        let st = self.st.borrow();
        st.issues.iter().flatten().enumerate().filter(|(i, _)| !st.unticked.contains(i)).map(|(_, x)| x.clone()).collect()
    }

    fn footer(&self) {
        let n = self.chosen().len();
        let st = self.st.borrow();
        let has = st.issues.as_ref().is_some_and(|v| !v.is_empty());
        self.fix.set_child(Some(
            &adw::ButtonContent::builder().label(tr!("Fix {0} selected", n)).icon_name("applications-engineering-symbolic").build(),
        ));
        self.fix.set_sensitive(has && n > 0 && !st.busy);
        self.fix.set_visible(has);
        self.total.set_label(&if has { tr!("Selected: {0}", plural(n as u64, "issue", "issues")) } else { String::new() });
        self.rescan.set_visible(st.issues.is_some() && !st.busy);
        // Before the first scan the bar holds only the scan button.
        let fresh = st.issues.is_none() && !st.busy;
        self.scan.set_visible(fresh);
        widgets::reveal_bar(&self.total, has || fresh);
    }

    fn ask(self: &Rc<Self>, anchor: &gtk::Button) {
        let chosen = self.chosen();
        let items: Vec<String> = chosen.iter().map(|x| format!("{}: {}", x.kind.label(), x.path.display())).collect();
        let me = self.clone();
        Confirm::new(
            tr!("Fix {0}?", plural(chosen.len() as u64, "issue", "issues")),
            tr!("Each changed file is backed up to ~/.local/share/dustpan/backups first, and leftover folders go to the trash."),
            tr!("Fix"),
        )
        .items(items)
        .show(anchor, move || {
            let chosen = me.chosen();
            let busy = Rc::new(Busy::new(false));
            busy.set(tr!("Fixing and backing up"), None);
            let (m, b) = (me.clone(), busy.clone());
            task::run(
                move |_| hygiene::fix(&chosen),
                move |_| b.set(tr!("Fixing and backing up"), None),
                move |(n, errors)| {
                    m.sh.toast(tr!("Fixed {0}. Backups are in ~/.local/share/dustpan/backups", plural(n as u64, "issue", "issues")));
                    m.sh.badge(Page::Issues, None);
                    for e in errors.iter().take(3) {
                        m.sh.error(e);
                    }
                    m.st.borrow_mut().busy = false;
                    m.start();
                },
            );
            me.st.borrow_mut().busy = true;
            widgets::clear(&me.content);
            me.content.append(&busy.root);
            me.footer();
        });
    }

    fn render(self: &Rc<Self>) {
        widgets::clear(&self.content);
        self.footer();
        let st = self.st.borrow();
        if st.busy {
            return;
        }
        let Some(issues) = &st.issues else { return };
        if issues.is_empty() {
            self.content.append(&widgets::status(Tone::Success, tr!("No issues found")));
            return;
        }
        // One group per kind of problem.
        let mut by_kind: BTreeMap<&str, Vec<(usize, &Issue)>> = BTreeMap::new();
        for (i, x) in issues.iter().enumerate() {
            by_kind.entry(x.kind.label()).or_default().push((i, x));
        }
        for (kind, items) in by_kind {
            let g = widgets::group(kind, "");
            for (i, issue) in items {
                let path = issue.path.display().to_string();
                let (row, check) = widgets::check_row(&path, &issue.detail, !st.unticked.contains(&i));
                row.set_title_lines(1);
                row.set_tooltip_text(Some(&path));
                row.add_suffix(&widgets::dim_num(&if issue.bytes > 0 { human(issue.bytes) } else { widgets::NO_VALUE.into() }));
                let me = self.clone();
                check.connect_toggled(move |c| {
                    if c.is_active() {
                        me.st.borrow_mut().unticked.remove(&i);
                    } else {
                        me.st.borrow_mut().unticked.insert(i);
                    }
                    me.footer();
                });
                g.add(&row);
            }
            self.content.append(&g);
        }
    }
}
