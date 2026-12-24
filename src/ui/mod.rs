//! The desktop app in GTK 4 and libadwaita, laid out like GNOME's own apps: a sidebar of tools
//! and one tool at a time, each with its own header bar; Settings and About at the foot of the sidebar.

mod pages;
pub mod task;
pub mod widgets;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::SystemTime;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::core::settings::{Settings, Theme};
use widgets::Tone;

pub const APP_ID: &str = "io.github.adam_bouafia.DustPan";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Health,
    Clean,
    Issues,
    Startup,
    Performance,
    Updates,
    Uninstall,
    Disk,
    Duplicates,
    Snapshots,
    Wiper,
    Info,
    Settings,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::Health => tr!("Health Check"),
            Page::Clean => tr!("Custom Clean"),
            Page::Issues => tr!("Fix Issues"),
            Page::Startup => tr!("Startup"),
            Page::Performance => tr!("Performance"),
            Page::Updates => tr!("Updates"),
            Page::Uninstall => tr!("Uninstaller"),
            Page::Disk => tr!("Disk Usage"),
            Page::Duplicates => tr!("Duplicates"),
            Page::Snapshots => tr!("Snapshots"),
            Page::Wiper => tr!("Drive Wiper"),
            Page::Info => tr!("System Info"),
            Page::Settings => tr!("Settings"),
        }
    }

    /// Icon names from the freedesktop / Adwaita icon theme.
    fn icon(self) -> &'static str {
        match self {
            Page::Health => "emote-love-symbolic",
            Page::Clean => "edit-clear-all-symbolic",
            Page::Issues => "applications-engineering-symbolic",
            Page::Startup => "system-run-symbolic",
            Page::Performance => "power-profile-performance-symbolic",
            Page::Updates => "software-update-available-symbolic",
            Page::Uninstall => "package-x-generic-symbolic",
            Page::Disk => "drive-harddisk-symbolic",
            Page::Duplicates => "edit-copy-symbolic",
            Page::Snapshots => "document-open-recent-symbolic",
            Page::Wiper => "edit-delete-symbolic",
            Page::Info => "computer-symbolic",
            Page::Settings => "emblem-system-symbolic",
        }
    }

    fn id(self) -> String {
        format!("{self:?}")
    }
}

/// Sidebar groups: overview, cleaning, speed, space, tools. Told apart by space, like Tuba.
const SECTIONS: &[&[Page]] = &[
    &[Page::Health],
    &[Page::Clean, Page::Issues],
    &[Page::Startup, Page::Performance, Page::Updates],
    &[Page::Uninstall, Page::Disk, Page::Duplicates, Page::Snapshots],
    &[Page::Wiper, Page::Info],
];

/// Every page: the tools, then Settings at the foot of the sidebar.
fn all_pages() -> impl Iterator<Item = Page> {
    SECTIONS.iter().flat_map(|s| s.iter().copied()).chain([Page::Settings])
}

/// State every page can reach.
pub struct Shared {
    pub settings: RefCell<Settings>,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    rows: HashMap<Page, gtk::ListBoxRow>,
    badges: HashMap<Page, gtk::Label>,
    /// Run when a page is shown (pages that load their list on first view).
    on_show: RefCell<HashMap<Page, Rc<dyn Fn()>>>,
    /// Run when the window closes (wake every app put to sleep).
    on_exit: RefCell<Vec<Box<dyn Fn()>>>,
    /// Set by Fix Issues, fed by every Health Check, so its issues show there without a second scan.
    pub issues_found: RefCell<Box<dyn Fn(Vec<crate::core::hygiene::Issue>)>>,
}

pub type Sh = Rc<Shared>;

impl Shared {
    pub fn toast(&self, text: impl AsRef<str>) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text.as_ref())).timeout(5).build());
    }

    pub fn error(&self, text: impl AsRef<str>) {
        let text = crate::core::fsutil::friendly(text.as_ref());
        self.toasts
            .add_toast(adw::Toast::builder().title(glib::markup_escape_text(&text)).timeout(9).priority(adw::ToastPriority::High).build());
    }

    pub fn save(&self) {
        let r = self.settings.borrow().save();
        if let Err(e) = r {
            self.error(tr!("Could not save settings: {0}", e));
        }
    }

    /// A clone of the settings, for jobs on another thread.
    pub fn settings(&self) -> Settings {
        self.settings.borrow().clone()
    }

    /// The count next to a sidebar item, or none.
    pub fn badge(&self, page: Page, value: Option<(String, Tone)>) {
        let Some(l) = self.badges.get(&page) else { return };
        for c in ["neutral", "accent", "success", "warning", "error"] {
            l.remove_css_class(c);
        }
        match value {
            Some((text, tone)) => {
                l.set_label(&text);
                l.add_css_class(match tone {
                    Tone::Neutral => "neutral",
                    Tone::Accent => "accent",
                    Tone::Success => "success",
                    Tone::Warning => "warning",
                    Tone::Danger => "error",
                });
                l.set_visible(true);
            }
            None => l.set_visible(false),
        }
    }

    pub fn goto(&self, page: Page) {
        if let Some(r) = self.rows.get(&page)
            && let Some(list) = r.parent().and_downcast::<gtk::ListBox>()
        {
            list.select_row(Some(r));
        }
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.window
    }

    pub fn on_show(&self, page: Page, f: impl Fn() + 'static) {
        self.on_show.borrow_mut().insert(page, Rc::new(f));
    }

    pub fn on_exit(&self, f: impl Fn() + 'static) {
        self.on_exit.borrow_mut().push(Box::new(f));
    }
}

/// "14:02" today, "21 Dec, 18:03" on another day.
pub fn when(t: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    if dt.date_naive() == chrono::Local::now().date_naive() {
        dt.format(tr!("today, %H:%M")).to_string()
    } else {
        dt.format("%-d %b, %H:%M").to_string()
    }
}

pub fn apply_theme(theme: Theme) {
    adw::StyleManager::default().set_color_scheme(match theme {
        Theme::System => adw::ColorScheme::Default,
        Theme::Light => adw::ColorScheme::ForceLight,
        Theme::Dark => adw::ColorScheme::ForceDark,
    });
}

/// Count pills on sidebar rows, the disk bar's warning colours and the ring.
const CSS: &str = "
.badge { border-radius: 999px; padding: 1px 7px; font-size: 0.8em; font-weight: bold; min-width: 10px; }
.badge.accent { background: @accent_bg_color; color: @accent_fg_color; }
.badge.success { background: @success_bg_color; color: @success_fg_color; }
.badge.warning { background: @warning_bg_color; color: @warning_fg_color; }
.badge.error { background: @error_bg_color; color: @error_fg_color; }
.badge.neutral { background: alpha(currentColor, 0.1); }
levelbar.warning block.filled { background: @warning_bg_color; }
levelbar.error block.filled { background: @error_bg_color; }
.storage { padding: 6px 12px 12px 12px; }
.danger-panel { padding: 12px 18px; border-radius: 12px; border: 1px solid @error_bg_color; background: alpha(@error_bg_color, 0.1); }
";

/// Light theme only (not High Contrast, which has its own borders): empty checkboxes at 3:1 on
/// white rows, darker dash placeholders, and warning text in the badges' yellow instead of libadwaita's brown.
const CSS_LIGHT: &str = "
checkbutton check:not(:checked):not(:indeterminate), checkbutton radio:not(:checked) { box-shadow: inset 0 0 0 2px #8E95A1; }
check:not(:checked):not(:indeterminate):hover, radio:not(:checked):hover { box-shadow: inset 0 0 0 2px #7A818D; }
.numeric.dim-label { opacity: 0.75; }
.warning:not(.badge) { color: @warning_bg_color; }
";

/// A sidebar row: icon and name; the box takes a badge after them.
fn side_row(icon: &str, label: &str) -> (gtk::ListBoxRow, gtk::Box) {
    let b = gtk::Box::builder().spacing(12).margin_top(2).margin_bottom(2).build();
    b.append(&widgets::icon(icon));
    b.append(&gtk::Label::builder().label(label).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
    let row = gtk::ListBoxRow::builder().child(&b).build();
    row.update_property(&[gtk::accessible::Property::Label(label)]);
    (row, b)
}

fn nav_row(page: Page) -> (gtk::ListBoxRow, gtk::Label) {
    let (row, b) = side_row(page.icon(), page.label());
    row.set_widget_name(&page.id());
    let badge = widgets::badge("", Tone::Accent);
    badge.set_visible(false);
    b.append(&badge);
    (row, badge)
}

/// Free space on the home folder's disk under the sidebar: the numbers and a bar of the used
/// share, orange under 20 % free and red under 10 % (the Health Check's limits).
fn storage() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("storage");
    let Some((free, total)) = dirs::home_dir().and_then(|h| crate::core::fsutil::fs_space(&h)).filter(|(_, t)| *t > 0) else { return b };
    let human = crate::core::fsutil::human;
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let f = gtk::Label::builder().label(tr!("{0} free", human(free))).xalign(0.0).hexpand(true).build();
    f.add_css_class("caption");
    f.add_css_class("numeric");
    let t = widgets::dim_num(&human(total));
    t.add_css_class("caption");
    line.append(&f);
    line.append(&t);
    let share = free as f64 / total as f64;
    let bar = widgets::bar(1.0 - share, 0);
    if share < 0.10 {
        bar.add_css_class("error");
    } else if share < 0.20 {
        bar.add_css_class("warning");
    }
    b.append(&line);
    b.append(&bar);
    b.set_tooltip_text(Some(&tr!("{0} free of {1}", human(free), human(total))));
    b
}

fn build(app: &adw::Application) {
    let css = gtk::CssProvider::new();
    css.load_from_string(CSS);
    let display = gtk::gdk::Display::default().expect("a display");
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    // About shows Tux without the app icon's tile, installed or not. AboutDialog takes only an icon name, and GTK also
    // finds an image placed straight in a search path; the runtime folder is the user's own.
    let dir = glib::user_runtime_dir().join("dustpan-icon");
    if std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("dustpan-tux.png"), widgets::TUX_PNG)).is_ok() {
        gtk::IconTheme::for_display(&display).add_search_path(&dir);
    }
    // Light-only CSS, swapped with the style (libadwaita 1.5 has no prefers-color-scheme media query).
    let light = gtk::CssProvider::new();
    light.load_from_string(CSS_LIGHT);
    let sync = move |sm: &adw::StyleManager| {
        gtk::style_context_remove_provider_for_display(&display, &light);
        if !sm.is_dark() && !sm.is_high_contrast() {
            gtk::style_context_add_provider_for_display(&display, &light, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    };
    let sm = adw::StyleManager::default();
    sync(&sm);
    sm.connect_high_contrast_notify(sync.clone());
    sm.connect_dark_notify(sync);
    let settings = Settings::load();
    apply_theme(settings.theme);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("DustPan")
        .default_width(1180)
        .default_height(780)
        // With breakpoints the window does not grow to fit its pages: below 600 px some pages, in some languages, are cut.
        // shortcut: no phone layout; make the Wiper, Clean and System Info headers wrap if a 360 px window is wanted.
        .width_request(600)
        .height_request(480)
        .build();
    let toasts = adw::ToastOverlay::new();

    // Sidebar: the name over the list of tools; Settings, About and the free space at the bottom.
    let sidebar = gtk::ListBox::builder().margin_top(12).build();
    sidebar.add_css_class("navigation-sidebar");
    let mut rows = HashMap::new();
    let mut badges = HashMap::new();
    let mut first_of_group = Vec::new();
    for pages in SECTIONS {
        for (i, page) in pages.iter().enumerate() {
            let (row, badge) = nav_row(*page);
            if i == 0 {
                first_of_group.push(row.clone());
            }
            sidebar.append(&row);
            rows.insert(*page, row);
            badges.insert(*page, badge);
        }
    }
    sidebar.set_header_func(move |row, _| {
        let gap = row.index() > 0 && first_of_group.contains(row);
        row.set_header(gap.then(|| gtk::Box::builder().height_request(12).build()).as_ref());
    });
    // Settings is a page like the tools; About opens a dialog, so its row is never selected.
    let extras = gtk::ListBox::new();
    extras.add_css_class("navigation-sidebar");
    let (row, badge) = nav_row(Page::Settings);
    extras.append(&row);
    rows.insert(Page::Settings, row);
    badges.insert(Page::Settings, badge);
    let (about_row, _) = side_row("help-about-symbolic", tr!("About DustPan"));
    about_row.set_selectable(false);
    about_row.set_action_name(Some("app.about"));
    extras.append(&about_row);
    let foot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    foot.append(&extras);
    foot.append(&storage());
    let side_header = adw::HeaderBar::new();
    side_header.set_title_widget(Some(&adw::WindowTitle::new("DustPan", "")));
    let side_view = adw::ToolbarView::new();
    side_view.add_top_bar(&side_header);
    side_view.set_top_bar_style(adw::ToolbarStyle::RaisedBorder);
    side_view.set_content(Some(
        &gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_width(true).child(&sidebar).build(),
    ));
    side_view.add_bottom_bar(&foot);
    let side_page = adw::NavigationPage::builder().title("DustPan").child(&side_view).build();

    // Content: one view per tool, each with its own header bar.
    // Not homogeneous: each page needs only its own width, not that of the widest page.
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).hhomogeneous(false).build();
    let content_page = adw::NavigationPage::builder().title(Page::Health.label()).child(&stack).build();
    let split = adw::NavigationSplitView::builder().sidebar(&side_page).content(&content_page).build();
    toasts.set_child(Some(&split));
    window.set_content(Some(&toasts));
    // As wide as the names plus a little air, and wider while a badge shows next to one, so no badge cuts a name.
    // shortcut: a text-size change while running keeps the old width until a badge changes; re-measure on the
    // text-scaling-factor change if anyone asks.
    split.set_sidebar_width_unit(adw::LengthUnit::Px);
    // The names, not the header: its natural width keeps "DustPan" centred and is wider than the names.
    let fit = {
        let (split, view, list, extras) = (split.downgrade(), side_view.downgrade(), sidebar.downgrade(), extras.downgrade());
        move || {
            let (Some(split), Some(view), Some(list), Some(extras)) = (split.upgrade(), view.upgrade(), list.upgrade(), extras.upgrade())
            else {
                return;
            };
            let names = list.measure(gtk::Orientation::Horizontal, -1).1.max(extras.measure(gtk::Orientation::Horizontal, -1).1);
            let width = (names + 18).max(view.measure(gtk::Orientation::Horizontal, -1).0) as f64;
            split.set_min_sidebar_width(width);
            split.set_max_sidebar_width(width);
        }
    };
    fit();
    for b in badges.values() {
        let f = fit.clone();
        b.connect_visible_notify(move |_| f());
        let f = fit.clone();
        b.connect_label_notify(move |_| f());
    }
    let bp = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 720sp").expect("valid condition"));
    bp.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(bp);

    let sh: Sh = Rc::new(Shared {
        settings: RefCell::new(settings),
        window: window.clone(),
        toasts,
        rows,
        badges,
        on_show: RefCell::new(HashMap::new()),
        on_exit: RefCell::new(Vec::new()),
        issues_found: RefCell::new(Box::new(|_| {})),
    });
    for page in all_pages() {
        stack.add_named(&pages::build(page, &sh), Some(&page.id()));
    }
    let s = sh.clone();
    let sp = split.clone();
    let show = Rc::new(move |row: &gtk::ListBoxRow| {
        let Some(page) = all_pages().find(|p| p.id() == row.widget_name()) else { return };
        stack.set_visible_child_name(&page.id());
        content_page.set_title(page.label());
        sp.set_show_content(true);
        let f = s.on_show.borrow().get(&page).cloned();
        if let Some(f) = f {
            f();
        }
    });
    // Two lists, one selection: picking a row in one clears the other.
    for (list, other) in [(&sidebar, &extras), (&extras, &sidebar)] {
        // Also for the page already selected: in a narrow window the sidebar covers it, and "selected" does not fire again.
        let sp = split.clone();
        list.connect_row_activated(move |_, row| {
            if row.is_selectable() {
                sp.set_show_content(true);
            }
        });
        let (show, other) = (show.clone(), other.clone());
        list.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                other.unselect_all();
                show(row);
            }
        });
    }
    sh.goto(Page::Health);

    let about = gio::SimpleAction::new("about", None);
    let w = window.clone();
    about.connect_activate(move |_, _| {
        let d = adw::AboutDialog::builder()
            .application_name("DustPan")
            .application_icon("dustpan-tux")
            .developer_name("Adam Bouafia")
            .version(env!("CARGO_PKG_VERSION"))
            .website(env!("CARGO_PKG_REPOSITORY"))
            .issue_url(format!("{}/issues", env!("CARGO_PKG_REPOSITORY")))
            .license_type(gtk::License::Gpl30)
            .copyright("© 2026 Adam Bouafia")
            .comments(env!("CARGO_PKG_DESCRIPTION"))
            .build();
        d.add_credit_section(Some(tr!("Tux")), &["Larry Ewing <lewing@isc.tamu.edu>"]);
        d.present(Some(&w));
    });
    app.add_action(&about);
    let prefs = gio::SimpleAction::new("preferences", None);
    let s = sh.clone();
    prefs.connect_activate(move |_, _| s.goto(Page::Settings));
    app.add_action(&prefs);
    app.set_accels_for_action("app.preferences", &["<Control>comma"]);
    app.set_accels_for_action("window.close", &["<Control>w", "<Control>q"]);

    let s = sh.clone();
    window.connect_close_request(move |_| {
        for f in s.on_exit.borrow().iter() {
            f();
        }
        glib::Propagation::Proceed
    });
    window.present();
    let problem = sh.settings.borrow().problem.clone();
    if let Some(p) = problem {
        let d = adw::AlertDialog::new(Some(tr!("Settings file")), Some(&p));
        d.add_response("close", tr!("Close"));
        d.present(Some(&window));
    }
}

pub fn run() -> anyhow::Result<()> {
    // Fails cleanly (no window system, no display) before GTK would abort.
    gtk::init().map_err(|e| anyhow::anyhow!("{e}"))?;
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build);
    // main() already read our own arguments; GTK gets none.
    let code = app.run_with_args::<&str>(&[]);
    if code != glib::ExitCode::SUCCESS {
        anyhow::bail!("GTK exited with {code:?}");
    }
    Ok(())
}
