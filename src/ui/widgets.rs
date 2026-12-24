//! Shared GTK pieces: the page frame, groups and rows, buttons, badges, progress, the score ring,
//! empty states and the confirmation dialog. Stock libadwaita widgets wherever one exists, so the
//! app follows the desktop's style, accent colour, dark mode and font like any GNOME app.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

/// Status colours carry meaning only: never decoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

impl Tone {
    /// libadwaita's style class for the colour.
    pub fn class(self) -> &'static str {
        match self {
            Tone::Neutral => "dim-label",
            Tone::Accent => "accent",
            Tone::Success => "success",
            Tone::Warning => "warning",
            Tone::Danger => "error",
        }
    }

    /// The icon that goes with the tone, so colour is never the only signal.
    pub fn icon(self) -> &'static str {
        match self {
            Tone::Neutral | Tone::Accent => "dialog-information-symbolic",
            Tone::Success => "object-select-symbolic",
            Tone::Warning => "dialog-warning-symbolic",
            Tone::Danger => "dialog-error-symbolic",
        }
    }
}

/// "1 issue", "3 issues".
pub fn plural(n: impl Into<u64>, one: &str, many: &str) -> String {
    let n = n.into();
    // shortcut: English one/many forms only; languages with more plural forms (Polish, Russian ...)
    // use the "many" word for 2 and up. Upgrade to CLDR plural rules if translators ask.
    format!("{n} {}", tr!(if n == 1 { one } else { many }))
}

pub fn score_tone(score: u8) -> Tone {
    match score {
        80..=100 => Tone::Success,
        40..=79 => Tone::Warning,
        _ => Tone::Danger,
    }
}

/// One tool's view: its own header bar (title from the window, actions on the right) over a
/// scrolled, width-clamped column. `body` takes the content; `bottom` an optional action bar.
pub struct PageView {
    pub root: adw::ToolbarView,
    pub header: adw::HeaderBar,
    pub body: gtk::Box,
}

pub fn page() -> PageView {
    let header = adw::HeaderBar::new();
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    let clamp = adw::Clamp::builder().maximum_size(960).tightening_threshold(720).child(&body).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build();
    let root = adw::ToolbarView::new();
    root.add_top_bar(&header);
    // A 1 px line under the header bar, also when the page is not scrolled.
    root.set_top_bar_style(adw::ToolbarStyle::RaisedBorder);
    root.set_content(Some(&scroll));
    PageView { root, header, body }
}

/// A bar at the bottom of a page for its totals and main action.
pub fn action_bar(view: &PageView) -> (gtk::Label, gtk::Box) {
    let total = gtk::Label::builder().xalign(0.0).hexpand(true).wrap(true).build();
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let bar = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).margin_start(12).margin_end(12).build();
    bar.append(&total);
    bar.append(&buttons);
    view.root.add_bottom_bar(&bar);
    view.root.set_bottom_bar_style(adw::ToolbarStyle::Raised);
    (total, buttons)
}

/// Shows or hides the bottom bar `w` sits in; a page shows it only when there is something to act on.
pub fn reveal_bar(w: &impl IsA<gtk::Widget>, show: bool) {
    if let Some(t) = w.ancestor(adw::ToolbarView::static_type()).and_downcast::<adw::ToolbarView>() {
        t.set_reveal_bottom_bars(show);
    }
}

/// A wrapping, left-aligned label for plain text (never markup).
pub fn label(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).xalign(0.0).build()
}

pub fn dim(text: &str) -> gtk::Label {
    let l = label(text);
    l.add_css_class("dim-label");
    l
}

/// A heading-sized label ("title-2" .. "title-4", "heading").
pub fn title(text: &str, class: &str) -> gtk::Label {
    let l = label(text);
    l.add_css_class(class);
    l
}

/// Right-aligned number (sizes, counts) with tabular figures so a column of them lines up.
pub fn num(text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(1.0).build();
    l.add_css_class("numeric");
    l
}

/// Shown in a number column while there is no value yet: an en dash, wider and easier to see than "-".
pub const NO_VALUE: &str = "\u{2013}";

pub fn dim_num(text: &str) -> gtk::Label {
    let l = num(text);
    l.add_css_class("dim-label");
    l
}

/// A titled group of rows (libadwaita's boxed list), for use on any page.
pub fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::new();
    if !title.is_empty() {
        g.set_title(&glib::markup_escape_text(title));
    }
    if !description.is_empty() {
        g.set_description(Some(&glib::markup_escape_text(description)));
    }
    g
}

/// A list row. Titles are plain text: paths and package names may hold `&` or `<`.
pub fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    // Title after build: in the builder GObject may set it before use-markup is off.
    let r = adw::ActionRow::builder().use_markup(false).build();
    r.set_title(title);
    if !subtitle.is_empty() {
        r.set_subtitle(subtitle);
    }
    r
}

/// A row with a checkbox in front; clicking anywhere on the row ticks it.
pub fn check_row(title: &str, subtitle: &str, on: bool) -> (adw::ActionRow, gtk::CheckButton) {
    let r = row(title, subtitle);
    let c = gtk::CheckButton::builder().active(on).valign(gtk::Align::Center).build();
    c.update_property(&[gtk::accessible::Property::Label(title)]);
    r.add_prefix(&c);
    r.set_activatable_widget(Some(&c));
    (r, c)
}

/// Lets a combo row show its choices in full. libadwaita's own items stop at about 20 characters,
/// which cut "Simple overwrite (1 pass)" and the translations of most choices.
pub fn full_choices(row: &adw::ComboRow) {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk::ListItem>() else { return };
        let b = gtk::Box::builder().spacing(6).build();
        b.append(&gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let tick = gtk::Image::builder().icon_name("object-select-symbolic").accessible_role(gtk::AccessibleRole::Presentation).build();
        item.bind_property("selected", &tick, "opacity")
            .transform_to(|_, on: bool| Some(if on { 1.0_f64 } else { 0.0 }))
            .sync_create()
            .build();
        b.append(&tick);
        item.set_child(Some(&b));
    });
    factory.connect_bind(|_, obj| {
        let Some(item) = obj.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(b), Some(text)) = (item.child(), item.item().and_downcast::<gtk::StringObject>()) else { return };
        if let Some(label) = b.first_child().and_downcast::<gtk::Label>() {
            label.set_label(&text.string());
        }
        // The tick marks the chosen item in the open list; the row itself shows only the name.
        if let Some(tick) = b.last_child() {
            tick.set_visible(b.ancestor(gtk::Popover::static_type()).is_some());
        }
    });
    row.set_factory(Some(&factory));
}

/// The line an empty boxed list shows.
pub fn placeholder(text: &str) -> gtk::Label {
    let l = dim(text);
    l.set_justify(gtk::Justification::Center);
    l.set_xalign(0.5);
    l.set_margin_top(18);
    l.set_margin_bottom(18);
    l.set_margin_start(18);
    l.set_margin_end(18);
    l
}

/// A boxed list for rows that are not in a group.
pub fn boxed_list() -> gtk::ListBox {
    let l = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    l.add_css_class("boxed-list");
    l
}

pub fn icon(name: &str) -> gtk::Image {
    gtk::Image::from_icon_name(name)
}

fn button_with(label: &str, icon: &str) -> gtk::Button {
    let b = gtk::Button::new();
    if icon.is_empty() {
        b.set_label(label);
    } else if label.is_empty() {
        b.set_icon_name(icon);
    } else {
        b.set_child(Some(&adw::ButtonContent::builder().label(label).icon_name(icon).use_underline(false).build()));
    }
    b.set_valign(gtk::Align::Center);
    b
}

/// The one main action of a screen, in the accent colour.
pub fn primary(label: &str, icon: &str) -> gtk::Button {
    let b = button_with(label, icon);
    b.add_css_class("suggested-action");
    b
}

pub fn secondary(label: &str, icon: &str) -> gtk::Button {
    button_with(label, icon)
}

/// For actions that delete or overwrite.
pub fn danger(label: &str, icon: &str) -> gtk::Button {
    let b = button_with(label, icon);
    b.add_css_class("destructive-action");
    b
}

/// Borderless button for actions inside rows.
pub fn flat(label: &str, icon: &str) -> gtk::Button {
    let b = button_with(label, icon);
    b.add_css_class("flat");
    b
}

/// Icon-only button; the tooltip is also its accessible name.
pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b.set_valign(gtk::Align::Center);
    b
}

/// A coloured line with an icon for its tone.
pub fn status(tone: Tone, text: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let i = icon(tone.icon());
    i.add_css_class(tone.class());
    let l = label(text);
    l.add_css_class(tone.class());
    b.append(&i);
    b.append(&l);
    b
}

/// A small pill with text, never colour alone.
pub fn badge(text: &str, tone: Tone) -> gtk::Label {
    let l = gtk::Label::builder().label(text).valign(gtk::Align::Center).build();
    l.add_css_class("badge");
    l.add_css_class(match tone {
        Tone::Neutral => "neutral",
        Tone::Accent => "accent",
        Tone::Success => "success",
        Tone::Warning => "warning",
        Tone::Danger => "error",
    });
    l
}

/// An empty box for a busy line or note; hidden while empty, so it adds no spacing.
pub fn slot() -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).build()
}

/// Puts `w` alone in a slot, or empties and hides it.
pub fn fill(slot: &gtk::Box, w: Option<&gtk::Widget>) {
    clear(slot);
    if let Some(w) = w {
        slot.append(w);
    }
    slot.set_visible(w.is_some());
}

/// Removes the rows of a list but keeps its placeholder (`remove_all` drops that too).
pub fn clear_rows(l: &gtk::ListBox) {
    while let Some(r) = l.row_at_index(0) {
        l.remove(&r);
    }
}

/// Removes every child of a box.
pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A share of a whole as a level bar (disk use, memory).
pub fn bar(fraction: f64, width: i32) -> gtk::LevelBar {
    let l = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .value(fraction.clamp(0.0, 1.0))
        .width_request(width)
        .valign(gtk::Align::Center)
        .build();
    // No "low/high/full" colours: the bars here measure size, not a battery.
    for o in ["low", "high", "full"] {
        l.remove_offset_value(Some(o));
    }
    l
}

/// Progress of a running task: what it is doing now, how far, and Cancel.
pub struct Busy {
    pub root: gtk::Box,
    label: gtk::Label,
    bar: gtk::ProgressBar,
    pub cancel: gtk::Button,
}

impl Busy {
    pub fn new(can_cancel: bool) -> Self {
        let label = label("");
        label.set_hexpand(true);
        let cancel = secondary(tr!("Cancel"), "");
        cancel.set_visible(can_cancel);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        top.append(&label);
        top.append(&cancel);
        let bar = gtk::ProgressBar::new();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.append(&top);
        root.append(&bar);
        Busy { root, label, bar, cancel }
    }

    /// Shows the message; an unknown fraction makes the bar pulse.
    pub fn set(&self, message: &str, fraction: Option<f32>) {
        self.label.set_label(message);
        self.bar.update_property(&[gtk::accessible::Property::Label(message)]);
        match fraction {
            Some(f) => self.bar.set_fraction(f.clamp(0.0, 1.0) as f64),
            None => self.bar.pulse(),
        }
    }
}

thread_local! {
    static TUX: RefCell<Option<gdk::Texture>> = const { RefCell::new(None) };
}

/// DustPan's Tux sweeping into a dustpan, no background (see THIRD_PARTY_NOTICES.md).
pub const TUX_PNG: &[u8] = include_bytes!("../../assets/dustpan-tux.png");

pub fn tux_texture() -> gdk::Texture {
    TUX.with(|t| {
        t.borrow_mut()
            .get_or_insert_with(|| gdk::Texture::from_bytes(&glib::Bytes::from_static(TUX_PNG)).expect("bundled PNG is valid"))
            .clone()
    })
}

pub fn tux(size: i32) -> gtk::Image {
    let i = gtk::Image::from_paintable(Some(&tux_texture()));
    i.set_pixel_size(size);
    i.set_accessible_role(gtk::AccessibleRole::Presentation);
    i
}

/// The PayPal QR code.
pub fn donate_qr(size: i32) -> gtk::Picture {
    let tex =
        gdk::Texture::from_bytes(&glib::Bytes::from_static(include_bytes!("../../assets/donate-qr.png"))).expect("bundled PNG is valid");
    let p = gtk::Picture::for_paintable(&tex);
    p.set_size_request(size, size);
    p.set_can_shrink(false);
    p.set_alternative_text(Some(tr!("QR code for PayPal donation to Adam Bouafia")));
    p
}

/// A dimmed value at the end of a row; one line, cut with an ellipsis when too long.
pub fn value(text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).ellipsize(gtk::pango::EllipsizeMode::End).xalign(1.0).selectable(false).build();
    l.add_css_class("dim-label");
    l
}

/// Score ring: the arc is the score, coloured by how good it is. The number counts up in 0.6 s
/// when the score changes (libadwaita skips the animation when the desktop turns animations off).
pub struct Ring {
    pub root: gtk::Overlay,
    area: gtk::DrawingArea,
    number: gtk::Label,
    shown: Rc<Cell<f64>>,
    anim: RefCell<Option<adw::TimedAnimation>>,
}

impl Ring {
    pub fn new(diameter: i32) -> Rc<Self> {
        let area = gtk::DrawingArea::builder().content_width(diameter).content_height(diameter).build();
        let shown = Rc::new(Cell::new(0.0));
        let s = shown.clone();
        area.set_draw_func(move |a, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let thick = (w.min(h) / 11.0).round();
            let r = w.min(h) / 2.0 - thick / 2.0 - 1.0;
            let c = a.color();
            cr.set_line_width(thick);
            cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.15);
            cr.arc(w / 2.0, h / 2.0, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            let frac = s.get() / 100.0;
            if frac > 0.0 {
                let start = -std::f64::consts::FRAC_PI_2;
                cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0);
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                cr.arc(w / 2.0, h / 2.0, r, start, start + std::f64::consts::TAU * frac);
                let _ = cr.stroke();
            }
        });
        let number = gtk::Label::new(Some("0"));
        number.add_css_class("title-1");
        number.add_css_class("numeric");
        let of = gtk::Label::new(Some(tr!("of 100")));
        of.add_css_class("dim-label");
        of.add_css_class("caption");
        let text =
            gtk::Box::builder().orientation(gtk::Orientation::Vertical).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        text.append(&number);
        text.append(&of);
        let root = gtk::Overlay::builder().child(&area).valign(gtk::Align::Center).build();
        root.add_overlay(&text);
        Rc::new(Ring { root, area, number, shown, anim: RefCell::new(None) })
    }

    /// Moves to `score`, counting from where it is (0 after `reset`).
    pub fn set(self: &Rc<Self>, score: u8) {
        for t in [Tone::Success, Tone::Warning, Tone::Danger] {
            self.area.remove_css_class(t.class());
        }
        self.area.add_css_class(score_tone(score).class());
        self.root.update_property(&[gtk::accessible::Property::Label(&tr!("Health score {0} out of 100", score))]);
        let me = Rc::downgrade(self);
        let target = adw::CallbackAnimationTarget::new(move |v| {
            if let Some(me) = me.upgrade() {
                me.shown.set(v);
                me.number.set_label(&format!("{v:.0}"));
                me.area.queue_draw();
            }
        });
        let a = adw::TimedAnimation::new(&self.area, self.shown.get(), score as f64, 600, target);
        a.play();
        *self.anim.borrow_mut() = Some(a);
    }

    /// The next `set` counts up from 0 (a fresh Health Check).
    pub fn reset(&self) {
        self.shown.set(0.0);
        self.number.set_label("0");
        self.area.queue_draw();
    }
}

/// One choice out of a few: linked toggle buttons, the classic GNOME segmented control.
/// `on_change` gets the new index. (adw::ToggleGroup needs libadwaita 1.7, too new for Ubuntu 24.04.)
pub fn segmented(options: &[String], selected: usize, on_change: impl Fn(usize) + 'static) -> gtk::Box {
    let g = gtk::Box::builder().valign(gtk::Align::Center).css_classes(["linked"]).build();
    let on_change = Rc::new(on_change);
    let mut first: Option<gtk::ToggleButton> = None;
    for (i, o) in options.iter().enumerate() {
        let b = gtk::ToggleButton::builder().label(o).active(i == selected).build();
        b.set_group(first.as_ref());
        first.get_or_insert_with(|| b.clone());
        let f = on_change.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                f(i);
            }
        });
        g.append(&b);
    }
    g
}

/// Lets a [`segmented`] tab bar shrink: long labels end in "…" instead of widening, and clipping, the whole page,
/// and the tooltip then gives the full name. Not for row suffixes: there the control would always be squeezed.
pub fn shrinkable(g: &gtk::Box) {
    for b in (0..).map_while(|i| segment(g, i)) {
        let Some(l) = b.child().and_downcast::<gtk::Label>() else { continue };
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        b.set_has_tooltip(true);
        b.connect_query_tooltip(move |_, _, _, _, tip| {
            tip.set_text(Some(l.text().as_str()));
            l.layout().is_ellipsized()
        });
    }
}

/// The `i`th button of a [`segmented`] control.
pub fn segment(g: &gtk::Box, i: usize) -> Option<gtk::ToggleButton> {
    let mut c = g.first_child();
    for _ in 0..i {
        c = c.and_then(|w| w.next_sibling());
    }
    c.and_downcast()
}

/// A question in a dialog, with the exact scope listed.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub button: String,
    pub danger: bool,
    /// What exactly will be changed, one line each.
    pub items: Vec<String>,
    /// When set, the user must type this text to enable the button.
    pub typed: Option<String>,
}

impl Confirm {
    pub fn new(title: impl Into<String>, body: impl Into<String>, button: impl Into<String>) -> Self {
        Self { title: title.into(), body: body.into(), button: button.into(), danger: false, items: Vec::new(), typed: None }
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn typed(mut self, text: impl Into<String>) -> Self {
        self.typed = Some(text.into());
        self
    }

    pub fn items(mut self, items: Vec<String>) -> Self {
        self.items = items;
        self
    }

    /// Shows the dialog over `parent`; `yes` runs only when the action button is pressed.
    pub fn show(self, parent: &impl IsA<gtk::Widget>, yes: impl Fn() + 'static) {
        let d = adw::AlertDialog::new(Some(&self.title), Some(&self.body));
        d.add_response("cancel", tr!("Cancel"));
        d.add_response("ok", &self.button);
        d.set_response_appearance(
            "ok",
            if self.danger { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested },
        );
        d.set_default_response(Some(if self.danger { "cancel" } else { "ok" }));
        d.set_close_response("cancel");
        let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
        if !self.items.is_empty() {
            let list = label(&self.items.join("\n"));
            list.add_css_class("caption");
            list.set_selectable(true);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .max_content_height(160)
                .propagate_natural_height(true)
                .child(&list)
                .build();
            scroll.add_css_class("card");
            list.set_margin_top(8);
            list.set_margin_bottom(8);
            list.set_margin_start(10);
            list.set_margin_end(10);
            extra.append(&scroll);
        }
        if let Some(t) = self.typed.clone() {
            let entry = gtk::Entry::builder().placeholder_text(tr!("Type {0} to confirm", t)).build();
            entry.update_property(&[gtk::accessible::Property::Label(&tr!("Type {0} to confirm", t))]);
            d.set_response_enabled("ok", false);
            let dd = d.downgrade();
            entry.connect_changed(move |e| {
                if let Some(d) = dd.upgrade() {
                    d.set_response_enabled("ok", e.text().trim() == t);
                }
            });
            extra.append(&dim(&tr!("Type {0} to confirm", self.typed.as_deref().unwrap_or_default())));
            extra.append(&entry);
        }
        if extra.first_child().is_some() {
            d.set_extra_child(Some(&extra));
        }
        d.connect_response(None, move |_, r| {
            if r == "ok" {
                yes();
            }
        });
        d.present(Some(parent));
    }
}
