use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::core::privilege::{self, RootOp};
use crate::core::sysinfo::{self, Section, Temp};
use crate::core::wiper;
use crate::ui::task;
use crate::ui::widgets::{self, Busy, Tone};
use crate::ui::{Page, Sh};

/// SMART results per drive: (device, label-value lines).
type SmartReport = Vec<(String, Vec<(String, String)>)>;

/// The few SMART facts people care about, from `smartctl -j`.
fn summarize_smart(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![(tr!("Result").into(), tr!("No SMART data").into())] };
    let mut rows = Vec::new();
    if let Some(m) = v.get("model_name").and_then(|x| x.as_str()) {
        rows.push((tr!("Model").into(), m.into()));
    }
    if let Some(passed) = v.pointer("/smart_status/passed").and_then(|x| x.as_bool()) {
        rows.push((tr!("Overall health").into(), if passed { tr!("Passed").into() } else { tr!("FAILING - back up now").into() }));
    }
    if let Some(t) = v.pointer("/temperature/current").and_then(|x| x.as_i64()) {
        rows.push((tr!("Temperature").into(), format!("{t} °C")));
    }
    if let Some(h) = v.pointer("/power_on_time/hours").and_then(|x| x.as_i64()) {
        rows.push((tr!("Powered on").into(), tr!("{0} hours", h)));
    }
    if let Some(u) = v.pointer("/nvme_smart_health_information_log/percentage_used").and_then(|x| x.as_i64()) {
        rows.push((tr!("Wear").into(), tr!("{0}% of rated life used", u)));
    }
    if let Some(e) = v.pointer("/nvme_smart_health_information_log/media_errors").and_then(|x| x.as_i64()) {
        rows.push((tr!("Media errors").into(), e.to_string()));
    }
    for attr in v.pointer("/ata_smart_attributes/table").and_then(|x| x.as_array()).into_iter().flatten() {
        let id = attr.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
        if matches!(id, 5 | 187 | 197 | 198) {
            let name = attr.get("name").and_then(|x| x.as_str()).unwrap_or("").replace('_', " ");
            let raw = attr.pointer("/raw/value").and_then(|x| x.as_i64()).unwrap_or(0);
            rows.push((name, raw.to_string()));
        }
    }
    if rows.is_empty() {
        let msg = v.pointer("/smartctl/messages/0/string").and_then(|x| x.as_str()).unwrap_or(tr!("No SMART data for this device"));
        rows.push((tr!("Result").into(), msg.into()));
    }
    rows
}

fn section_icon(title: &str) -> &'static str {
    // Titles come translated from the engine, so compare in the same language.
    [
        (tr!("Operating system"), "computer-symbolic"),
        (tr!("Computer"), "computer-symbolic"),
        (tr!("Processor"), "processor-symbolic"),
        (tr!("Memory"), "memory-symbolic"),
        (tr!("Graphics"), "video-display-symbolic"),
        (tr!("Storage"), "drive-harddisk-symbolic"),
        (tr!("Battery"), "battery-full-symbolic"),
        (tr!("Network"), "network-wireless-symbolic"),
    ]
    .into_iter()
    .find(|(t, _)| *t == title)
    .map_or("dialog-information-symbolic", |(_, i)| i)
}

/// A label on the left and its value under it, as GNOME's About panel shows facts.
fn fact(key: &str, value: &str) -> adw::ActionRow {
    let r = widgets::row(key, value);
    r.add_css_class("property");
    r.set_subtitle_selectable(true);
    r
}

fn temp_tone(c: f32) -> Tone {
    if c >= 85.0 {
        Tone::Danger
    } else if c >= 70.0 {
        Tone::Warning
    } else {
        Tone::Success
    }
}

#[derive(Default)]
struct State {
    sections: Option<Vec<Section>>,
    loading: bool,
    smart: bool,
    /// The bar and number of each temperature row, while the sensors stay the same.
    temps: Vec<(String, adw::ActionRow, gtk::LevelBar, gtk::Label)>,
}

struct InfoPage {
    sh: Sh,
    root: adw::ToolbarView,
    copy: gtk::Button,
    check: gtk::Button,
    content: gtk::Box,
    temps: adw::PreferencesGroup,
    smart: gtk::Box,
    st: RefCell<State>,
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let copy = widgets::icon_button("edit-copy-symbolic", tr!("Copy as text"));
    copy.set_sensitive(false);
    let check = widgets::secondary(tr!("Check drive health"), "drive-harddisk-symbolic");
    check.set_tooltip_text(Some(tr!("Reads SMART data. Asks for your password.")));
    view.header.pack_end(&copy);
    view.header.pack_end(&check);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let temps = widgets::group(tr!("{0}  Temperatures", "").trim(), "");
    temps.set_visible(false);
    let smart = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(24).visible(false).build();
    view.body.append(&content);
    view.body.append(&temps);
    view.body.append(&smart);
    let me = Rc::new(InfoPage {
        sh: sh.clone(),
        root: view.root.clone(),
        copy: copy.clone(),
        check: check.clone(),
        content,
        temps,
        smart,
        st: RefCell::default(),
    });
    let m = me.clone();
    copy.connect_clicked(move |b| m.copy(b));
    let m = me.clone();
    check.connect_clicked(move |_| m.check_smart());
    let m = me.clone();
    sh.on_show(Page::Info, move || {
        let idle = m.st.borrow().sections.is_none() && !m.st.borrow().loading;
        if idle {
            m.load();
        }
        m.update_temps();
    });
    let w = Rc::downgrade(&me);
    glib::timeout_add_seconds_local(2, move || {
        let Some(m) = w.upgrade() else { return glib::ControlFlow::Break };
        if m.root.is_mapped() {
            m.update_temps();
        }
        glib::ControlFlow::Continue
    });
    view.root.upcast()
}

impl InfoPage {
    fn load(self: &Rc<Self>) {
        self.st.borrow_mut().loading = true;
        let busy = Rc::new(Busy::new(false));
        busy.set(tr!("Reading hardware"), None);
        self.content.append(&busy.root);
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            |_| sysinfo::collect(),
            move |_| {
                let _ = &b;
            },
            move |s| {
                {
                    let mut st = me.st.borrow_mut();
                    st.sections = Some(s);
                    st.loading = false;
                }
                me.render();
            },
        );
    }

    fn render(&self) {
        widgets::clear(&self.content);
        let st = self.st.borrow();
        let Some(sections) = &st.sections else { return };
        self.copy.set_sensitive(true);
        for s in sections {
            let g = widgets::group(&s.title, "");
            let head = widgets::icon(section_icon(&s.title));
            head.add_css_class("dim-label");
            g.set_header_suffix(Some(&head));
            for (k, v) in &s.rows {
                g.add(&fact(k, v));
            }
            self.content.append(&g);
        }
    }

    fn update_temps(&self) {
        let temps: Vec<Temp> = sysinfo::temperatures();
        let mut st = self.st.borrow_mut();
        self.temps.set_visible(!temps.is_empty());
        let same = st.temps.len() == temps.len() && st.temps.iter().zip(&temps).all(|((k, ..), t)| *k == format!("{}/{}", t.chip, t.label));
        if !same {
            for (_, row, ..) in st.temps.drain(..) {
                self.temps.remove(&row);
            }
            for t in &temps {
                let r = widgets::row(&t.label, &t.chip);
                let bar = widgets::bar(0.0, 140);
                let num = widgets::num("");
                num.set_width_chars(7);
                r.add_suffix(&bar);
                r.add_suffix(&num);
                self.temps.add(&r);
                st.temps.push((format!("{}/{}", t.chip, t.label), r, bar, num));
            }
        }
        for ((_, _, bar, num), t) in st.temps.iter().zip(&temps) {
            let tone = temp_tone(t.celsius);
            bar.set_value((t.celsius as f64 / 100.0).clamp(0.0, 1.0));
            num.set_label(&format!("{:.0} °C", t.celsius));
            for c in ["warning", "error", "success"] {
                bar.remove_css_class(c);
                num.remove_css_class(c);
            }
            if tone != Tone::Success {
                bar.add_css_class(tone.class());
                num.add_css_class(tone.class());
            }
        }
    }

    fn copy(&self, b: &gtk::Button) {
        let st = self.st.borrow();
        let mut text = String::new();
        for s in st.sections.iter().flatten() {
            text.push_str(&format!("{}\n", s.title));
            for (k, v) in &s.rows {
                text.push_str(&tr!("  {0}: {1}\n", k, v));
            }
        }
        b.clipboard().set_text(&text);
        self.sh.toast(tr!("System info copied"));
    }

    fn check_smart(self: &Rc<Self>) {
        if self.st.borrow().smart {
            return;
        }
        self.st.borrow_mut().smart = true;
        self.check.set_sensitive(false);
        widgets::clear(&self.smart);
        self.smart.set_visible(true);
        let busy = Rc::new(Busy::new(false));
        busy.set(tr!("Reading drive health"), None);
        self.smart.append(&busy.root);
        let drives: Vec<String> = wiper::drives().into_iter().map(|d| d.path).collect();
        let (me, b) = (self.clone(), busy.clone());
        task::run(
            move |pr| {
                let ops: Vec<RootOp> = drives.iter().map(|d| RootOp::Smart { device: d.clone() }).collect();
                let res = privilege::run_as_root(&ops, pr).map_err(|e| e.to_string())?;
                Ok(drives
                    .into_iter()
                    .zip(res)
                    .map(|(d, r)| (d, if r.ok { summarize_smart(&r.output) } else { vec![(tr!("Result").into(), r.output)] }))
                    .collect::<Vec<_>>())
            },
            move |_| {
                let _ = &b;
            },
            move |r: Result<SmartReport, String>| {
                me.st.borrow_mut().smart = false;
                me.check.set_sensitive(true);
                widgets::clear(&me.smart);
                me.smart.set_visible(r.as_ref().is_ok_and(|d| !d.is_empty()));
                match r {
                    Ok(rows) => me.show_smart(&rows),
                    Err(e) => me.sh.error(e),
                }
            },
        );
    }

    fn show_smart(&self, drives: &[(String, Vec<(String, String)>)]) {
        if drives.is_empty() {
            return;
        }
        self.smart.append(&widgets::title(tr!("{0}  Drive health (SMART)", "").trim(), "title-4"));
        for (dev, rows) in drives {
            let g = widgets::group(dev, "");
            let failing = rows.iter().any(|(_, v)| *v == tr!("FAILING - back up now"));
            let passed = rows.iter().any(|(k, v)| k == tr!("Overall health") && v == tr!("Passed"));
            if failing {
                g.set_header_suffix(Some(&widgets::badge(tr!("{0} Failing", "").trim(), Tone::Danger)));
            } else if passed {
                g.set_header_suffix(Some(&widgets::badge(tr!("{0} Passed", "").trim(), Tone::Success)));
            }
            for (k, v) in rows {
                let r = fact(k, v);
                if v.starts_with("FAILING") || *v == tr!("FAILING - back up now") {
                    r.add_css_class("error");
                }
                g.add(&r);
            }
            self.smart.append(&g);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn smart_summary_reads_nvme_fields() {
        let json = r#"{"model_name":"X","smart_status":{"passed":true},"temperature":{"current":41},"nvme_smart_health_information_log":{"percentage_used":3}}"#;
        let rows = super::summarize_smart(json);
        assert!(rows.iter().any(|(k, v)| k == "Overall health" && v == "Passed"));
        assert!(rows.iter().any(|(k, _)| k == "Wear"));
    }
}
