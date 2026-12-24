//! Settings, a page like the others: changes wait in a draft until Save. Ctrl+, opens it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;

use crate::core::browsers;
use crate::core::fsutil::{self, human};
use crate::core::schedule;
use crate::core::settings::{Settings, Theme};
use crate::ui::widgets::{self, Confirm};
use crate::ui::{Page, Sh, apply_theme};

/// The voluntary donation link; tools/donate_qr.py draws and checks the QR code for it.
pub const DONATE_URL: &str = "https://paypal.me/AdamBouafia";

fn backup_dir() -> PathBuf {
    fsutil::data_dir().join("dustpan/backups")
}

/// Why a folder cannot be excluded, if it cannot.
fn check_exclusion(text: &str, existing: &[PathBuf]) -> Result<PathBuf, String> {
    let t = text.trim();
    if !(t.starts_with('/') || t.starts_with('~')) {
        return Err(tr!("Use a full path, starting with / or ~").into());
    }
    let path = PathBuf::from(t);
    if existing.contains(&path) {
        return Err(tr!("Already in the list").into());
    }
    Ok(path)
}

/// Why a cookie domain is not valid, if it is not.
fn check_domain(text: &str, existing: &[String]) -> Result<String, String> {
    let d = text.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_lowercase();
    if d.is_empty() || d.contains(char::is_whitespace) || d.contains('/') {
        return Err(tr!("Enter a domain such as github.com").into());
    }
    if !(d.contains('.') || d == "localhost") || !d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(tr!("Enter a domain such as github.com").into());
    }
    if existing.contains(&d) {
        return Err(tr!("Already in the list").into());
    }
    Ok(d)
}

fn apply_watcher(sh: &Sh) {
    let want = {
        let s = sh.settings.borrow();
        s.smart_threshold_mb > 0 || !s.clean_on_browser_close.is_empty()
    };
    if (want != schedule::watcher_installed() || want)
        && let Err(e) = schedule::set_watcher(want)
    {
        sh.error(tr!("Background watcher: {0}", e));
    }
}

struct SettingsPage {
    sh: Sh,
    body: gtk::Box,
    note: gtk::Label,
    /// What the page shows; the saved settings change only on Save.
    draft: RefCell<Settings>,
}

type Me = Rc<SettingsPage>;

impl SettingsPage {
    /// The draft with what other pages keep in the settings file (the ticks in Custom Clean).
    fn merged(&self) -> Settings {
        let saved = self.sh.settings();
        Settings { selected: saved.selected, problem: saved.problem, ..self.draft.borrow().clone() }
    }

    fn dirty(&self) -> bool {
        self.merged() != self.sh.settings()
    }

    /// Changes the draft; the bar with Save shows while it differs from the saved settings.
    fn edit(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.draft.borrow_mut());
        self.changed();
    }

    fn changed(&self) {
        let dirty = self.dirty();
        self.note.set_label(if dirty { tr!("Unsaved changes") } else { "" });
        widgets::reveal_bar(&self.note, dirty);
    }

    fn save(self: &Me) {
        let old = self.sh.settings();
        let mut new = self.merged();
        let mut refused = false;
        if new.schedule != old.schedule
            && let Err(e) = schedule::set_schedule(&new.schedule)
        {
            // The system refused the timer: keep the old schedule, save the rest.
            self.sh.error(e.to_string());
            new.schedule = old.schedule.clone();
            self.draft.borrow_mut().schedule = old.schedule.clone();
            refused = true;
        }
        let watcher = new.smart_threshold_mb != old.smart_threshold_mb || new.clean_on_browser_close != old.clean_on_browser_close;
        apply_theme(new.theme);
        *self.sh.settings.borrow_mut() = new;
        self.sh.save();
        if watcher {
            apply_watcher(&self.sh);
        }
        self.sh.toast(tr!("Settings saved"));
        if refused {
            self.render();
        }
        self.changed();
    }

    /// Back to the saved settings.
    fn reload(self: &Me) {
        *self.draft.borrow_mut() = self.sh.settings();
        self.render();
        self.changed();
    }

    fn render(self: &Me) {
        widgets::clear(&self.body);
        for g in groups(self) {
            self.body.append(&g);
        }
    }
}

/// What a list editor shows and how it changes the settings.
struct ListSpec {
    empty: &'static str,
    hint: &'static str,
    get: fn(&Settings) -> Vec<String>,
    add: fn(&mut Settings, &str) -> Result<(), String>,
    remove: fn(&mut Settings, usize),
}

/// A list of removable rows plus an entry row that adds one, with the reason shown when it cannot.
fn list_group(me: &Me, title: &str, description: &str, spec: ListSpec) -> adw::PreferencesGroup {
    let g = widgets::group(title, description);
    let list = widgets::boxed_list();
    g.add(&list);
    fill_list(&list, me, Rc::new(spec));
    g
}

fn fill_list(list: &gtk::ListBox, me: &Me, spec: Rc<ListSpec>) {
    list.remove_all();
    let items = (spec.get)(&me.draft.borrow());
    if items.is_empty() {
        let r = widgets::row(spec.empty, "");
        r.add_css_class("dim-label");
        list.append(&r);
    }
    for (i, item) in items.iter().enumerate() {
        let r = widgets::row(item, "");
        let b = widgets::icon_button("user-trash-symbolic", &tr!("Remove {0}", item));
        b.add_css_class("flat");
        let (l, me, spec) = (list.downgrade(), me.clone(), spec.clone());
        b.connect_clicked(move |_| {
            me.edit(|s| (spec.remove)(s, i));
            if let Some(l) = l.upgrade() {
                fill_list(&l, &me, spec.clone());
            }
        });
        r.add_suffix(&b);
        list.append(&r);
    }
    let entry = adw::EntryRow::builder().title(spec.hint).show_apply_button(true).build();
    let (l, me, spec) = (list.downgrade(), me.clone(), spec.clone());
    entry.connect_apply(move |e| {
        let r = (spec.add)(&mut me.draft.borrow_mut(), &e.text());
        let Some(l) = l.upgrade() else { return };
        match r {
            Ok(()) => {
                me.changed();
                fill_list(&l, &me, spec.clone());
            }
            Err(msg) => {
                e.add_css_class("error");
                me.sh.toast(msg);
            }
        }
    });
    entry.connect_changed(|e| e.remove_css_class("error"));
    list.append(&entry);
}

#[allow(clippy::too_many_arguments)] // a row builder: every argument is one SpinRow property
fn spin(title: &str, subtitle: &str, unit: &str, min: f64, max: f64, step: f64, value: u64, set: impl Fn(u64) + 'static) -> adw::SpinRow {
    let r = adw::SpinRow::with_range(min, max, step);
    r.set_use_markup(false);
    r.set_title(title);
    r.set_subtitle(subtitle);
    r.set_value(value as f64);
    let u = widgets::dim(unit);
    u.set_wrap(false);
    r.add_suffix(&u);
    r.connect_value_notify(move |r| set(r.value() as u64));
    r
}

fn switch(title: &str, subtitle: &str, on: bool, set: impl Fn(bool) + 'static) -> adw::SwitchRow {
    let r = adw::SwitchRow::builder().use_markup(false).active(on).build();
    r.set_title(title);
    r.set_subtitle(subtitle);
    r.connect_active_notify(move |r| set(r.is_active()));
    r
}

pub fn build(sh: &Sh) -> gtk::Widget {
    let view = widgets::page();
    let (note, buttons) = widgets::action_bar(&view);
    let discard = widgets::secondary(tr!("Discard"), "");
    let save = widgets::primary(tr!("Save"), "document-save-symbolic");
    buttons.append(&discard);
    buttons.append(&save);
    let me = Rc::new(SettingsPage { sh: sh.clone(), body: view.body.clone(), note, draft: RefCell::new(sh.settings()) });
    let m = me.clone();
    save.connect_clicked(move |_| m.save());
    let m = me.clone();
    discard.connect_clicked(move |_| m.reload());
    // Other pages can change the settings too (an exclusion, a reset): show them, unless a change waits for Save.
    let m = me.clone();
    sh.on_show(Page::Settings, move || {
        if !m.dirty() {
            m.reload();
        }
    });
    me.render();
    me.changed();
    view.root.upcast()
}

fn groups(me: &Me) -> Vec<gtk::Widget> {
    let mut out: Vec<gtk::Widget> = Vec::new();
    let s = me.draft.borrow().clone();

    // Appearance.
    let g = widgets::group(tr!("Appearance"), "");
    // With no language chosen, the one picked from the system is the active one.
    let active = crate::i18n::LANGUAGES.iter().find(|l| l.0 == crate::i18n::current()).map_or("English", |l| l.1);
    let system = if s.language.is_empty() { tr!("System ({0})", active) } else { tr!("System language").to_string() };
    let mut names = vec![system, "English".to_string()];
    names.extend(crate::i18n::LANGUAGES.iter().map(|l| l.1.to_string()));
    let codes: Vec<String> =
        [String::new(), "en".into()].into_iter().chain(crate::i18n::LANGUAGES.iter().map(|l| l.0.to_string())).collect();
    let lang = adw::ComboRow::builder()
        .use_markup(false)
        .title(tr!("Language"))
        .subtitle(tr!("DustPan switches language the next time it opens."))
        .model(&gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>()))
        .build();
    widgets::full_choices(&lang);
    lang.set_selected(codes.iter().position(|c| *c == s.language).unwrap_or(0) as u32);
    let m = me.clone();
    lang.connect_selected_notify(move |r| {
        let code = codes.get(r.selected() as usize).cloned().unwrap_or_default();
        m.edit(|s| s.language = code);
    });
    g.add(&lang);
    let theme = widgets::row(tr!("Theme"), tr!("Follow the system switches with your desktop's dark style."));
    let themes = [Theme::System, Theme::Light, Theme::Dark];
    let m = me.clone();
    theme.add_suffix(&widgets::segmented(
        &[tr!("System").into(), tr!("Light").into(), tr!("Dark").into()],
        themes.iter().position(|t| *t == s.theme).unwrap_or(0),
        move |i| m.edit(|s| s.theme = themes[i.min(2)]),
    ));
    g.add(&theme);
    out.push(g.upcast());

    // Cleaning.
    let g = widgets::group(tr!("Cleaning"), "");
    let m = me.clone();
    g.add(&spin(
        tr!("System journal to keep"),
        tr!("Older log entries are removed when you clean the journal."),
        tr!(" MB").trim(),
        16.0,
        10_000.0,
        16.0,
        s.journal_keep_mb,
        move |v| m.edit(|s| s.journal_keep_mb = v),
    ));
    let m = me.clone();
    g.add(&spin(
        tr!("Temporary files count as junk after"),
        tr!("Newer files in /tmp and /var/tmp may still be in use."),
        tr!("days"),
        1.0,
        365.0,
        1.0,
        s.temp_age_days,
        move |v| m.edit(|s| s.temp_age_days = v),
    ));
    out.push(g.upcast());

    out.push(
        list_group(
            me,
            tr!("Exclusions"),
            tr!("Folders DustPan never scans, cleans, shreds or analyses. ~ means your home folder."),
            ListSpec {
                empty: tr!("No exclusions. Every ticked item is cleaned."),
                hint: "~/.cache/huggingface",
                get: |s| s.exclusions.iter().map(|p| p.display().to_string()).collect(),
                add: |s, t| check_exclusion(t, &s.exclusions).map(|p| s.exclusions.push(p)),
                remove: |s, i| {
                    s.exclusions.remove(i);
                },
            },
        )
        .upcast(),
    );
    out.push(
        list_group(
            me,
            tr!("Cookies to keep"),
            tr!("These sites keep their cookies when cookies are cleaned, so you stay logged in."),
            ListSpec {
                empty: tr!("No sites kept. Cleaning cookies logs you out everywhere."),
                hint: "github.com",
                get: |s| s.keep_cookies.clone(),
                add: |s, t| check_domain(t, &s.keep_cookies).map(|d| s.keep_cookies.push(d)),
                remove: |s, i| {
                    s.keep_cookies.remove(i);
                },
            },
        )
        .upcast(),
    );

    // Automation.
    let g = widgets::group(
        tr!("Automation"),
        tr!("Uses the items ticked in Custom Clean. Items that need your password are never cleaned automatically."),
    );
    let when = ["off", "daily", "weekly", "monthly"];
    let sched = adw::ComboRow::builder()
        .use_markup(false)
        .title(tr!("Clean on a schedule"))
        .subtitle(tr!("Runs as a systemd user timer and catches up after the computer was off."))
        .model(&gtk::StringList::new(&[tr!("Off"), tr!("Every day"), tr!("Every week"), tr!("Every month")]))
        .selected(when.iter().position(|w| *w == s.schedule).unwrap_or(0) as u32)
        .build();
    widgets::full_choices(&sched);
    let m = me.clone();
    sched.connect_selected_notify(move |r| m.edit(|s| s.schedule = when[(r.selected() as usize).min(3)].into()));
    g.add(&sched);
    let smart = adw::ExpanderRow::builder()
        .use_markup(false)
        .title(tr!("Clean when junk passes a size"))
        .subtitle(tr!("Checked every 30 minutes in the background."))
        .show_enable_switch(true)
        .enable_expansion(s.smart_threshold_mb > 0)
        .expanded(s.smart_threshold_mb > 0)
        .build();
    let m = me.clone();
    let limit = spin(tr!("Size"), "", tr!(" MB").trim(), 50.0, 100_000.0, 50.0, s.smart_threshold_mb.max(500), move |v| {
        if m.draft.borrow().smart_threshold_mb > 0 {
            m.edit(|s| s.smart_threshold_mb = v);
        }
    });
    smart.add_row(&limit);
    let m = me.clone();
    smart.connect_enable_expansion_notify(move |r| {
        let mb = if r.enables_expansion() { limit.value() as u64 } else { 0 };
        m.edit(|s| s.smart_threshold_mb = mb);
    });
    g.add(&smart);
    let found: Vec<(String, String)> = browsers::detect().into_iter().map(|b| (b.key, b.name)).collect();
    if found.is_empty() {
        g.add(&widgets::row(tr!("Clean browsers when they close"), tr!("No browsers found.")));
    }
    for (key, name) in found {
        let m = me.clone();
        let on = s.clean_on_browser_close.contains(&key);
        g.add(&switch(
            &tr!("Clean {0} when it closes", name),
            tr!("Cleans the browser's ticked items a few seconds after it closes."),
            on,
            move |on| {
                m.edit(|s| {
                    s.clean_on_browser_close.retain(|k| *k != key);
                    if on {
                        s.clean_on_browser_close.push(key.clone());
                    }
                })
            },
        ));
    }
    let m = me.clone();
    g.add(&switch(tr!("Notify after automatic cleaning"), tr!("A desktop notification with the space freed."), s.notify, move |on| {
        m.edit(|s| s.notify = on)
    }));
    out.push(g.upcast());

    // Safety.
    let g = widgets::group(tr!("Safety"), "");
    let m = me.clone();
    g.add(&switch(
        tr!("Ask before cleaning"),
        tr!("Shows exactly what will be removed. Items that remove your data always ask."),
        s.confirm_clean,
        move |on| m.edit(|s| s.confirm_clean = on),
    ));
    let m = me.clone();
    g.add(&switch(
        tr!("Check for updates in the Health Check"),
        tr!("Asks your distribution and Flathub for updates. When this is off, the Health Check makes no network requests."),
        s.health_updates,
        move |on| m.edit(|s| s.health_updates = on),
    ));
    let (bytes, _) = fsutil::tree_size(&backup_dir(), &[]);
    let backups = widgets::row(tr!("Backups of fixed issues"), &tr!("{0} in {1}", human(bytes), backup_dir().display()));
    let open = widgets::secondary(tr!("Open folder"), "folder-open-symbolic");
    open.connect_clicked(|_| {
        let _ = std::fs::create_dir_all(backup_dir());
        fsutil::open(&backup_dir().display().to_string());
    });
    backups.add_suffix(&open);
    g.add(&backups);
    let file = widgets::row(tr!("Settings file"), &Settings::path().display().to_string());
    file.set_subtitle_selectable(true);
    g.add(&file);
    out.push(g.upcast());

    // Voluntary, outside the app: the browser opens PayPal; nothing is unlocked or tracked.
    let g = widgets::group(tr!("Support DustPan"), "");
    let card = gtk::Box::builder().spacing(18).build();
    card.add_css_class("card");
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .build();
    text.append(&widgets::label(tr!("DustPan is free and open source. If it helped you, you can support development with a voluntary donation. Every feature remains free.")));
    let donate = widgets::primary(tr!("Donate with PayPal"), "emote-love-symbolic");
    donate.set_halign(gtk::Align::Start);
    donate.set_tooltip_text(Some(DONATE_URL));
    donate.connect_clicked(|_| fsutil::open(DONATE_URL));
    text.append(&donate);
    let note = widgets::dim(tr!("Opens paypal.me/AdamBouafia in your browser."));
    note.add_css_class("caption");
    text.append(&note);
    card.append(&text);
    let qr = widgets::donate_qr(112);
    qr.set_margin_end(16);
    qr.set_valign(gtk::Align::Center);
    card.append(&qr);
    g.add(&card);
    out.push(g.upcast());

    // Kept apart from everything else, in red. These act at once, after their own question.
    let g = widgets::group(tr!("Danger zone"), "");
    let reset = widgets::row(
        tr!("Reset all settings"),
        tr!(
            "Ticked items, exclusions, kept cookies and automation go back to the defaults. Scheduled and automatic cleaning are turned off."
        ),
    );
    let b = widgets::danger(tr!("Reset"), "");
    let m = me.clone();
    b.connect_clicked(move |b| {
        let m = m.clone();
        Confirm::new(
            tr!("Reset all settings?"),
            tr!("Every setting goes back to its default. This cannot be undone."),
            tr!("Reset settings"),
        )
        .danger()
        .show(b, move || {
            let _ = schedule::set_schedule("off");
            let _ = schedule::set_watcher(false);
            *m.sh.settings.borrow_mut() = Settings::default();
            m.sh.save();
            apply_theme(Theme::System);
            m.sh.toast(tr!("Settings reset to the defaults"));
            m.reload();
        });
    });
    reset.add_suffix(&b);
    g.add(&reset);
    let del = widgets::row(
        tr!("Delete backups of fixed issues"),
        tr!("Moves the backups folder to the trash. Fixed issues can no longer be restored from it."),
    );
    let b = widgets::danger(tr!("Delete backups"), "");
    b.set_sensitive(bytes > 0);
    let sh = me.sh.clone();
    b.connect_clicked(move |b| {
        let sh = sh.clone();
        let button = b.downgrade();
        Confirm::new(
            tr!("Delete the backups?"),
            tr!("{0} in {1} goes to the trash.", human(bytes), backup_dir().display()),
            tr!("Move to trash"),
        )
        .danger()
        .show(b, move || match fsutil::trash(&backup_dir()) {
            Ok(()) => {
                if let Some(b) = button.upgrade() {
                    b.set_sensitive(false);
                }
                sh.toast(tr!("Backups moved to the trash"));
            }
            Err(e) => sh.error(tr!("Could not move the backups: {0}", e)),
        });
    });
    del.add_suffix(&b);
    g.add(&del);
    out.push(g.upcast());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donate_qr_encodes_the_same_link() {
        assert!(include_str!("../../../tools/donate_qr.py").contains(DONATE_URL));
    }

    #[test]
    fn domain_validation() {
        assert_eq!(check_domain(" https://GitHub.com/ ", &[]), Ok("github.com".to_string()));
        assert!(check_domain("not a domain", &[]).is_err());
        assert!(check_domain("github.com", &["github.com".into()]).is_err());
        assert_eq!(check_domain("localhost", &[]), Ok("localhost".to_string()));
    }

    #[test]
    fn exclusion_validation() {
        assert!(check_exclusion("relative/path", &[]).is_err());
        assert!(check_exclusion("~/x", &[]).is_ok());
        assert!(check_exclusion("/a", &[PathBuf::from("/a")]).is_err());
    }
}
