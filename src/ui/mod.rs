pub mod bench;
pub mod canvas;
pub mod drop;
pub mod flower;
pub mod models;
pub mod paint;
mod queue;
pub mod strip;
pub mod viewer;

mod boxes;
mod grids;

use crate::catalogue::{self, File};
use crate::engine::{Download, Engine, Event, Problem, plain};
use crate::library::{self, Folder, Library};
use crate::paths::Settings;
use crate::recipe::{EditLora, EditNodes, LoraUse, Mode, Model, Recipe, Source, Task, size_for, size_like, speeds};
use crate::styles::{self, CONVERSIONS, STYLES};
use crate::{hf, png_meta, worker};
use bench::{AREAS, Bench, SAMPLERS, SCHEDULERS, SHAPES, Slot, UPSCALES};
use canvas::Canvas;
use drop::{Dropped, Offer};
use flower::Flower;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use models::Models;
use paint::Paint;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use strip::Strip;
use viewer::Viewer;

pub const APP_ID: &str = "io.github.cicalooo.bloom";

pub fn run() -> glib::ExitCode {
    let app = gtk::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| load_look(|e| eprintln!("style.css: {e}")));
    app.connect_activate(|gtk_app| match gtk_app.active_window() {
        Some(w) => w.present(),
        None => App::new(gtk_app, Settings::load()).window.present(),
    });
    app.run()
}

/// Neutral interface fonts. bloom ships none, so only those already installed are offered.
const FONTS: [&str; 10] = ["Noto Sans", "Adwaita Sans", "Inter", "Cantarell", "DejaVu Sans", "Liberation Sans", "FreeSans", "Ubuntu Sans", "Roboto", "Open Sans"];

fn installed_fonts(w: &impl IsA<gtk::Widget>) -> Vec<&'static str> {
    let have: Vec<String> = w.pango_context().list_families().iter().map(|f| f.name().to_string()).collect();
    FONTS.into_iter().filter(|f| have.iter().any(|h| h == f)).collect()
}

/// Uses one of `FONTS`, or the desktop's own font for anything else.
pub fn use_font(name: &str) {
    thread_local!(static CSS: gtk::CssProvider = {
        let css = gtk::CssProvider::new();
        let display = gdk::Display::default().expect("a display");
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        css
    });
    let rule = FONTS.iter().find(|f| **f == name).map(|f| format!("window {{ font-family: \"{f}\", sans-serif; }}"));
    CSS.with(|css| css.load_from_string(&rule.unwrap_or_default()));
}

/// The stylesheet. `complain` hears about anything in it GTK does not accept.
pub fn load_look(complain: impl Fn(String) + 'static) {
    let css = gtk::CssProvider::new();
    css.connect_parsing_error(move |_, at, e| complain(format!("line {}: {e}", at.start_location().lines() + 1)));
    css.load_from_string(include_str!("style.css"));
    let display = gdk::Display::default().expect("a display");
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    gtk::Settings::default().expect("settings").set_gtk_application_prefer_dark_theme(true);
}

/// Where a dropped, pasted or chosen image should go.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use {
    /// Whatever the open bench would want it for.
    Auto,
    /// A slot of the open bench.
    Source(usize),
    /// The same slot on the open model's Edit bench.
    Edit(usize),
    Upscale,
    Start,
    Trace,
    Reuse,
}

/// The one thing the main button offers right now.
#[derive(Debug, PartialEq)]
pub enum Next {
    SetUp,
    SettingUp,
    Download(Vec<File>),
    Downloading(u64, u64),
    Missing(String),
    Blocked(&'static str),
    Generate,
}

struct Trouble {
    root: gtk::Revealer,
    title: gtk::Label,
    detail: gtk::Label,
    more: gtk::Expander,
    again: gtk::Button,
}

pub struct App {
    pub window: gtk::ApplicationWindow,
    pub bench: Bench,
    pub canvas: Rc<Canvas>,
    pub paint: Rc<Paint>,
    pub strip: Rc<Strip>,
    star: gtk::ToggleButton,
    pub models: Rc<Models>,
    engine: Arc<Engine>,
    pages: gtk::Stack,
    booth: gtk::Stack,
    viewer: Viewer,
    tabs: Vec<gtk::ToggleButton>,
    models_button: gtk::ToggleButton,
    history: gtk::ToggleButton,
    gpu: gtk::Button,
    empty: Flower,
    empty_note: gtk::Label,
    zones: gtk::Box,
    trouble: Trouble,
    toast: gtk::Revealer,
    toast_text: gtk::Label,
    toast_timer: RefCell<Option<glib::SourceId>>,
    actions_bar: gtk::Box,
    facts: gtk::Label,
    compare: gtk::ToggleButton,
    settings_menu: gtk::MenuButton,
    drafts: RefCell<Vec<Recipe>>,
    mode: Cell<Mode>,
    lib: RefCell<Library>,
    /// Set while widgets are being filled from a draft, so they do not write back.
    loading: Cell<bool>,
    shown: RefCell<Option<(PathBuf, Option<Recipe>)>>,
    running: Cell<Option<u64>>,
    steps: Cell<u32>,
    follow: Cell<bool>,
    failed: RefCell<Option<Recipe>>,
    setting_up: Cell<bool>,
    made: Cell<u32>,
    grids: RefCell<Vec<grids::Grid>>,
    /// A save is on its way.
    saving: Cell<bool>,
}

impl App {
    pub fn new(gtk_app: &gtk::Application, mut settings: Settings) -> Rc<App> {
        let mut drafts: Vec<Recipe> = Mode::ALL.map(Recipe::new).into();
        for saved in &settings.drafts {
            drafts[saved.mode as usize] = saved.clone();
            // From when this was kept for each bench only.
            if saved.own_turbo && saved.hand_picked() && !settings.turbo_models.contains(&saved.model) {
                settings.turbo_models.push(saved.model.clone());
            }
        }
        let mode = Mode::ALL.get(settings.mode).copied().unwrap_or(Mode::Krea);
        use_font(&settings.font);
        let settings_history = settings.history;
        let (engine, events) = Engine::start(settings);

        // Header: models on the left, downloads and machine on the right.
        let switch = gtk::Box::builder().css_classes(["modes"]).build();
        let mut tabs: Vec<gtk::ToggleButton> = vec![];
        for (n, model) in Model::ALL.into_iter().enumerate() {
            let b = gtk::ToggleButton::builder().label(model.title()).tooltip_text(format!("Ctrl+{}", n + 1)).build();
            b.set_group(tabs.first());
            switch.append(&b);
            tabs.push(b);
        }
        let gpu = gtk::Button::builder().css_classes(["quiet"]).tooltip_text("Click to free the models bloom has in GPU memory").visible(false).build();
        let models_button = gtk::ToggleButton::with_label("Models");
        let settings_menu = gtk::MenuButton::builder().icon_name("emblem-system-symbolic").tooltip_text("Settings").build();
        let header = gtk::HeaderBar::builder().title_widget(&gtk::Label::new(None)).build();
        header.pack_start(&switch);
        header.pack_end(&settings_menu);
        header.pack_end(&models_button);
        let history = gtk::ToggleButton::builder().label("History").active(settings_history).tooltip_text("Show or hide the images you have made").build();
        let outputs = gtk::Button::builder().icon_name("folder-open-symbolic").tooltip_text("Open the folder your images are saved in").action_name("win.outputs").build();
        header.pack_end(&outputs);
        header.pack_end(&history);
        header.pack_end(&gpu);

        // Booth: empty, an image, or the box canvas.
        let empty = Flower::new(140, 8);
        let empty_note = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).max_width_chars(42).css_classes(["note"]).build();
        let blank = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
        blank.append(&empty.area);
        blank.append(&empty_note);

        let viewer = Viewer::default();
        viewer.add_css_class("viewer");
        viewer.update_property(&[gtk::accessible::Property::Label("Image. Scroll to zoom, double-click for full size")]);
        let compare = gtk::ToggleButton::builder().label("Compare").tooltip_text("Drag the line between before and after").build();
        let star = gtk::ToggleButton::builder().icon_name("starred-symbolic").tooltip_text("Favourite (F)").build();
        let facts = gtk::Label::builder().hexpand(true).xalign(1.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["note"]).build();
        let actions_bar = gtk::Box::builder().spacing(6).margin_start(8).margin_end(8).margin_bottom(4).build();
        for (label, action) in [("Reuse settings", "win.reuse"), ("Vary", "win.vary"), ("Edit", "win.edit"), ("Upscale", "win.upscale")] {
            actions_bar.append(&gtk::Button::builder().label(label).action_name(action).build());
        }
        actions_bar.append(&compare);
        actions_bar.append(&star);
        actions_bar.append(&facts);
        actions_bar.append(&gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("More for this image").menu_model(&image_menu()).build());
        let image_page = gtk::Box::new(gtk::Orientation::Vertical, 4);
        image_page.append(&viewer);
        image_page.append(&actions_bar);

        let canvas = Canvas::new();
        let booth = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        booth.add_named(&blank, Some("empty"));
        booth.add_named(&image_page, Some("image"));
        booth.add_named(&canvas.root, Some("boxes"));
        let paint = Paint::new();
        booth.add_named(&paint.root, Some("paint"));

        let zones = gtk::Box::builder().spacing(5).halign(gtk::Align::Center).valign(gtk::Align::Start).visible(false).css_classes(["zones"]).build();
        let toast_text = gtk::Label::builder().wrap(true).max_width_chars(60).css_classes(["toast"]).build();
        let toast = gtk::Revealer::builder().child(&toast_text).valign(gtk::Align::End).halign(gtk::Align::Center).transition_type(gtk::RevealerTransitionType::Crossfade).can_target(false).build();
        let over = gtk::Overlay::builder().child(&booth).build();
        over.add_overlay(&zones);
        over.add_overlay(&toast);

        let trouble = trouble_bar();
        let strip = Strip::new(&engine);
        let right = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["booth"]).build();
        right.append(&trouble.root);
        right.append(&over);
        strip.root.set_visible(settings_history);
        right.append(&strip.root);

        let bench = Bench::new();
        let work = gtk::Paned::builder().start_child(&bench.root).end_child(&right).resize_start_child(false).shrink_start_child(false).shrink_end_child(false).position(340).build();
        let models = Models::new(&engine);
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
        pages.add_named(&work, Some("work"));
        pages.add_named(&models.root, Some("models"));

        let window = gtk::ApplicationWindow::builder().application(gtk_app).title("bloom").default_width(1280).default_height(800).titlebar(&header).child(&pages).build();

        let app = Rc::new(App {
            window, bench, canvas, paint, strip, star, models, engine, pages, booth, viewer, tabs, models_button, history, gpu, empty, empty_note, zones,
            trouble, toast, toast_text,
            toast_timer: RefCell::default(),
            actions_bar, facts, compare, settings_menu,
            drafts: RefCell::new(drafts),
            mode: Cell::new(mode),
            lib: RefCell::default(),
            loading: Cell::new(false),
            shown: RefCell::default(),
            running: Cell::new(None),
            steps: Cell::new(8),
            follow: Cell::new(true),
            failed: RefCell::default(),
            setting_up: Cell::new(false),
            made: Cell::new(0),
            grids: RefCell::default(),
            saving: Cell::new(false),
        });
        app.wire_header();
        app.wire_bench();
        app.wire_boxes();
        app.wire_grids();
        app.wire_booth();
        app.wire_drops();
        app.wire_keys(gtk_app);
        app.wire_models();
        app.open_mode(mode);
        app.rescan(false);
        app.watch_library();
        app.load_history();

        glib::spawn_future_local(glib::clone!(#[strong] app, async move {
            while let Ok(e) = events.recv().await {
                app.on_event(e);
            }
        }));
        app
    }

    // ---- drafts -------------------------------------------------------------------------

    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    pub fn draft(&self) -> Recipe {
        self.drafts.borrow()[self.mode.get() as usize].clone()
    }

    /// Changes the open draft from a control. Ignored while the controls are being filled.
    pub fn edit(self: &Rc<Self>, f: impl FnOnce(&mut Recipe)) {
        if self.loading.get() {
            return;
        }
        f(&mut self.drafts.borrow_mut()[self.mode.get() as usize]);
        self.after_edit();
        self.save_soon();
    }

    /// Changes the open draft from anywhere else, and fills the controls to match.
    pub fn set_draft(self: &Rc<Self>, f: impl FnOnce(&mut Recipe)) {
        f(&mut self.drafts.borrow_mut()[self.mode.get() as usize]);
        self.fill();
        self.save_soon();
    }

    pub fn open_mode(self: &Rc<Self>, mode: Mode) {
        self.mode.set(mode);
        self.tabs[mode.model() as usize].set_active(true);
        self.models_button.set_active(false);
        self.bench.show_steps(mode, glib::clone!(#[strong(rename_to = app)] self, move |n| {
            app.set_draft(|r| r.set_speed(&speeds(r.mode)[n]));
        }));
        let b = &self.bench;
        b.prompt.set_buffer(Some(&b.buffers[mode as usize]));
        b.prompt_hint.set_label(match (mode, mode.task()) {
            (Mode::QwenEdit, _) => "Say what to change, and what should stay. With several images, call them <image1>, <image2>",
            (_, Task::Edit) => "Say what to change, and what should stay",
            (Mode::Krea, _) => "Describe the image. Krea 2 likes detail: subject, setting, light, lens, style",
            (Mode::Moss, _) => "Describe the whole picture. Put words you want written in quotes",
            (Mode::Ideogram, _) => "Describe the picture. Put words you want written in quotes",
            _ => "Describe the picture in full sentences: subject, setting, light, look",
        });
        let (model, task) = (mode.model(), mode.task());
        for (button, t) in b.tasks.iter().zip(Task::ALL) {
            button.set_visible(Mode::of(model, t).is_some());
            button.set_active(t == task);
        }
        b.task_row.set_visible(Task::ALL.into_iter().filter(|t| Mode::of(model, *t).is_some()).count() > 1);
        let qwen_edit = mode == Mode::QwenEdit;
        for (n, slot) in (1..).zip(&b.pictures) {
            let called = format!("<image{n}>");
            slot.ask(&match n {
                1 if task == Task::Upscale => "Image to upscale".to_owned(),
                1 => "Image to edit".into(),
                2 if !qwen_edit => "Second reference".into(),
                _ => format!("Image {n}"),
            }, qwen_edit.then_some(&called));
        }
        b.edit_part.set_visible(task != Task::Create);
        b.protect.set_visible(task == Task::Edit);
        b.hold_still.set_visible(qwen_edit);
        b.extend.set_visible(qwen_edit);
        b.transparent.set_visible(matches!(mode, Mode::Qwen | Mode::QwenEdit));
        b.transparent.set_tooltip_text(Some(if qwen_edit {
            "Cuts out the subject, or keeps a background that is already see-through. It needs no prompt"
        } else {
            "Draws the subject alone on a see-through background, saved in the PNG"
        }));
        b.old_print.set_visible(mode == Mode::QwenUpscale);
        // Restoring with Qwen only works at one size.
        b.upscale_to.parent().unwrap().set_visible(mode == Mode::IdeogramUpscale);
        b.start_part.set_visible(task == Task::Create);
        b.convert_row.set_visible(mode.converts());
        b.match_source.set_visible(task == Task::Edit);
        b.snapback.set_visible(mode == Mode::IdeogramEdit);
        b.magic.set_visible(matches!(mode, Mode::Ideogram | Mode::IdeogramEdit));
        b.upscale_part.set_visible(task == Task::Upscale);
        b.words.set_visible(task != Task::Upscale);
        b.size_part.set_visible(task != Task::Upscale);
        b.boxes_menu.set_visible(!qwen_edit);
        b.draw_boxes.set_label(if qwen_edit { "Mark areas" } else { "Draw boxes" });
        b.draw_boxes.set_tooltip_text(Some(if qwen_edit {
            "Draw a box around each part to change, and say what to do there"
        } else {
            "Place objects, people and text where you want them"
        }));
        b.style_row.set_visible(mode.has_styles());
        // Only Krea 2's edit adapters have these.
        for w in [&b.adapter_part, &b.hold_row] {
            w.set_visible(mode == Mode::Edit);
        }
        b.edit_more.set_visible(mode == Mode::Edit);
        b.steps_part.set_visible(speeds(mode).len() > 1);
        // The newer models bring their own schedule, and Ideogram has no CFG at all.
        let own_schedule = !matches!(model, Model::Krea | Model::Moss);
        for (row, show) in [(1, model != Model::Ideogram), (3, !own_schedule)] {
            (0..2).filter_map(|col| b.tuning.child_at(col, row)).for_each(|w| w.set_visible(show));
        }
        let (name, about) = match model {
            Model::Flux2 => ("Guidance", "How closely to follow the prompt. 4 is usual"),
            _ => ("CFG", "1 turns the negative prompt off and halves the work"),
        };
        if let Some(l) = b.tuning.child_at(0, 1).and_downcast::<gtk::Label>() {
            l.set_label(name);
        }
        b.cfg.set_tooltip_text(Some(about));
        if mode.has_boxes() {
            self.canvas.open_for(model);
            self.fill_boxes_menu();
        }
        self.fill();
        self.show_page();
    }

    /// Opens another model on the same task if it has that, or to create. A bench with nothing on it
    /// takes the prompt and pictures along, so one idea can be tried on several models.
    pub fn open_model(self: &Rc<Self>, model: Model) {
        let from = self.draft();
        let task = from.mode.task();
        let Some(mode) = Mode::of(model, task).or_else(|| Mode::of(model, Task::Create)) else { return };
        self.open_mode(mode);
        let to = self.draft();
        let empty = to.prompt.trim().is_empty() && to.sources.is_empty() && !to.layout.has_boxes();
        if mode != from.mode && mode.task() == task && empty {
            self.set_draft(|r| {
                r.prompt = from.prompt;
                change_sources(r, |all| {
                    *all = from.sources;
                    all.truncate(mode.pictures());
                });
                if mode.converts() {
                    r.convert = from.convert;
                }
            });
        }
    }

    /// Writes a change of medium into the prompt, as one step for Ctrl+Z. It starts on the wording
    /// alone; the LoRA is only ever added by hand.
    fn convert(self: &Rc<Self>, change: Option<&styles::Conversion>) {
        let (mode, was) = (self.mode.get(), self.loading.replace(true));
        let words = styles::convert(&self.bench.text(mode), change.map_or("", |c| c.text));
        let buffer = &self.bench.buffers[mode as usize];
        buffer.begin_user_action();
        buffer.delete(&mut buffer.start_iter(), &mut buffer.end_iter());
        buffer.insert(&mut buffer.start_iter(), &words);
        buffer.end_user_action();
        self.loading.set(was);
        self.set_draft(|r| {
            r.prompt = words;
            r.convert = change.map_or("", |c| c.name).into();
            r.loras.retain(|l| !is_real(l));
        });
    }

    /// Adds the Anything to Real LoRA to the open draft, or takes it out again.
    fn use_real_lora(self: &Rc<Self>, on: bool) {
        let Some((file, strength)) = styles::real_lora(self.mode.get().model()) else { return };
        let name = self.lib.borrow().find(Folder::Loras, file).map_or_else(|| file.to_owned(), |e| e.name.clone());
        self.set_draft(|r| match on {
            true if r.loras.iter().any(is_real) => {}
            true => r.loras.push(LoraUse { name, strength, on: true }),
            false => r.loras.retain(|l| !is_real(l)),
        });
    }

    /// Fills every control from the open draft.
    fn fill(self: &Rc<Self>) {
        self.loading.set(true);
        let (r, b) = (self.draft(), &self.bench);
        if b.text(r.mode) != r.prompt {
            b.buffers[r.mode as usize].set_text(&r.prompt);
        }
        if b.negative.text() != r.negative {
            b.negative.set_text(&r.negative);
        }
        b.step_count.set_value(r.steps as f64);
        b.cfg.set_value(r.cfg);
        let pick = |d: &gtk::DropDown, all: &[&str], v: &str| d.set_selected(all.iter().position(|s| *s == v).unwrap_or(0) as u32);
        pick(&b.sampler, &SAMPLERS, &r.sampler);
        pick(&b.scheduler, &SCHEDULERS, &r.scheduler);

        b.style.set_selected(STYLES.iter().position(|s| s.0 == r.style).map_or(0, |n| n as u32 + 1));

        let source = |n: usize| r.source(n).map(|s| s.path.as_path());
        if r.mode.task() == Task::Create {
            b.start.show(source(0));
            b.change.set_value(r.change);
        } else {
            // One empty slot always waits after the filled ones, up to what the mode takes.
            let room = (r.sources.len() + 1).max(2).min(r.mode.pictures());
            for (n, slot) in b.pictures.iter().enumerate() {
                slot.show(source(n));
                slot.root.set_visible(n < room);
            }
            b.match_source.set_active(r.edit.match_source);
        }
        if r.mode == Mode::Edit {
            b.adapters[EditLora::ALL.iter().position(|l| *l == r.edit.lora).unwrap_or(0)].set_active(true);
            b.hold.set_value(r.edit.ref_boost);
            b.hold_a.set_value(r.edit.ref_boost_a);
            b.grounding.set_value(r.edit.grounding_px as f64);
            b.place.set_selected(r.edit.place as u32);
            b.place_a.set_selected(r.edit.place_a as u32);
        }
        if r.mode == Mode::QwenEdit {
            self.canvas.mark_on(source(0));
        }
        self.paint.load(source(0).filter(|_| r.mode.edits()), &r.edit.protect, r.edit.protect_rest, (r.width, r.height));
        b.hold_still.set_active(r.edit.hold_still);
        b.transparent.set_active(r.transparent);
        b.old_print.set_active(r.upscale.old_print);
        b.magic.set_active(r.magic);
        b.snapback.set_active(r.snapback);
        if b.background.text() != r.layout.background {
            b.background.set_text(&r.layout.background);
        }
        b.upscale_to.set_selected(UPSCALES.iter().position(|u| u.1 == r.upscale.megapixels).unwrap_or(0) as u32);
        b.upscale_strength.set_value(r.upscale.strength);
        self.canvas.load(&r.layout, (r.width, r.height));
        self.fill_boxes();
        self.fill_loras(&r);
        self.fill_files(&r);
        self.loading.set(false);
        self.after_edit();
    }

    /// Everything that follows from the draft rather than being part of it.
    fn after_edit(self: &Rc<Self>) {
        let was = self.loading.replace(true);
        let (r, b) = (self.draft(), &self.bench);
        b.prompt_hint.set_visible(r.prompt.is_empty());
        b.negative.set_visible(r.cfg > 1.0 && r.mode.takes_negative());
        b.magic.set_sensitive(!r.boxed());
        b.magic.set_tooltip_text(Some(if r.boxed() {
            "Boxes go to Ideogram as you drew them, so there is nothing to write"
        } else {
            "Ideogram fills your prompt out into a full description first"
        }));
        b.background.set_visible(r.mode == Mode::Ideogram && r.layout.has_boxes());
        b.snapback.set_sensitive(r.edit.match_source);
        b.extend.set_active(r.edit.extend);
        b.hold_still.set_sensitive(!r.extends());
        b.transparent.set_sensitive(!r.extends());
        b.extend_note.set_visible(r.inset().is_some());
        if let (Some((w, h)), Some(filled)) = (r.inset(), r.filled()) {
            b.extend_note.set_label(&format!("The image sits in the middle at {w} × {h}, {:.0}% of the whole", filled * 100.0));
        }
        // Areas are marked on the picture itself, so there has to be one, at its own shape.
        let can_draw = r.mode.has_boxes() && (!r.mode.edits() || r.edit.match_source && r.source(0).is_some());
        b.boxes_part.set_visible(can_draw);
        if !can_draw {
            b.draw_boxes.set_active(false);
        }
        let can_protect = r.edit.match_source && !r.see_through() && r.source(0).is_some();
        b.protect.set_sensitive(can_protect);
        b.protect.set_label(if r.protects() { "Protect areas, in use" } else { "Protect areas" });
        b.protect.set_tooltip_text(Some(if can_protect {
            "Paint over what must not change. Those parts of the image are put back after the edit"
        } else {
            "Needs an image to edit, a result of the same size, and a background that is not transparent"
        }));
        if !can_protect {
            b.protect.set_active(false);
        }
        let change = CONVERSIONS.iter().position(|c| c.name == r.convert);
        b.convert.set_selected(change.map_or(0, |n| n as u32 + 1));
        b.real_row.set_visible(r.mode.converts() && styles::real_lora(r.mode.model()).is_some() && change.is_some_and(|n| CONVERSIONS[n].to_real));
        b.real[r.loras.iter().any(is_real) as usize].set_active(true);
        if r.mode.task() == Task::Upscale {
            let ideogram = r.mode == Mode::IdeogramUpscale;
            let mut note = String::new();
            if let Some(s) = r.source(0) {
                note = format!("{} × {} becomes {} × {}. ", s.width, s.height, r.width, r.height);
                if ideogram && s.width as f64 * s.height as f64 > 1.2 * 1024.0 * 1024.0 {
                    note.push_str("It is redrawn from a 1 MP copy, so fine detail in a picture this large can change. ");
                }
            }
            b.upscale_note.set_label(&(note + if ideogram {
                "If it invents hair or texture, try a strength of 0.7 to 0.8"
            } else {
                "Try a strength of 0.75 for more texture, or 0.5 for a very blurry picture"
            }));
        }
        b.style.set_tooltip_text(Some(&styles::text(&r.style).map_or_else(
            || "Adds camera, light and detail to a short prompt".to_owned(),
            |t| format!("Added after your prompt: {t}"),
        )));
        b.choose_steps(r.speed());
        let bypassed = r.speed_lora.is_some() && r.turbo_lora().is_none();
        b.steps_note.set_label(r.speed().map_or("Your own settings", |n| if bypassed { "Runs on the Turbo in your own model" } else { speeds(r.mode)[n].about }));
        let other = self.lib.borrow().find(Folder::Models, &r.model).and_then(|e| e.family).filter(|m| *m != r.mode.model());
        b.model_warning.set_visible(other.is_some());
        b.model_warning.set_label(&other.map_or(String::new(), |m| format!("Made for {}, so it won't run here", m.title())));
        b.own_turbo.set_visible(r.speed_lora.is_some());
        b.own_turbo.set_sensitive(r.hand_picked());
        b.own_turbo.set_active(bypassed);
        b.own_turbo.set_tooltip_text(Some(if r.hand_picked() {
            "Leaves out the Turbo LoRA these steps add. Turn it on when your model already has one merged in"
        } else {
            "For a model of your own that has Turbo merged in. The one chosen now needs the Turbo LoRA"
        }));
        b.size.set_label(&format!("{} × {}", r.width, r.height));
        let near = |all: &[(&str, f64)], v: f64| {
            let off = |x: f64| (x / v).ln().abs();
            all.iter().enumerate().min_by(|a, b| off(a.1.1).total_cmp(&off(b.1.1))).map_or(0, |(n, _)| n) as u32
        };
        b.shape.set_selected(near(&SHAPES, r.width as f64 / r.height as f64));
        b.area.set_selected(near(&AREAS, r.width as f64 * r.height as f64 / (1024.0 * 1024.0)));
        let free = !r.mode.edits() || !r.edit.match_source;
        for w in [b.shape.upcast_ref::<gtk::Widget>(), b.area.upcast_ref(), b.flip.upcast_ref()] {
            w.set_sensitive(free);
        }
        b.change.parent().unwrap().set_visible(!r.sources.is_empty());
        if r.mode == Mode::Edit {
            let (two, v2) = (r.sources.len() > 1, r.edit.lora.nodes() == EditNodes::V2);
            b.adapter_note.set_label(match r.edit.lora {
                EditLora::Identity12 => "Keeps a person or subject recognisable. Uses the legacy edit nodes",
                EditLora::Identity2 => "Puts a person into a new scene, pose or outfit. Uses the 2.0 edit nodes",
                EditLora::General2 => "Removes, recolours, relights, restyles and rewrites text. Uses the 2.0 edit nodes",
            });
            for (row, show) in [(0, two), (2, v2), (3, v2 && two)] {
                for col in 0..2 {
                    if let Some(w) = b.edit_more.child_at(col, row) {
                        w.set_visible(show);
                    }
                }
            }
        }
        self.empty.set(r.steps, 0);
        self.loading.set(was);
        self.offer();
    }

    fn set_size(self: &Rc<Self>, w: u32, h: u32) {
        self.edit(|r| {
            let was = (r.width, r.height);
            (r.width, r.height) = (w, h);
            r.follow_source();
            r.layout.rescale(was, (r.width, r.height));
        });
        let r = self.draft();
        self.canvas.load(&r.layout, (r.width, r.height));
    }

    // ---- the main button ----------------------------------------------------------------

    pub fn next(&self) -> Next {
        if self.setting_up.get() {
            return Next::SettingUp;
        }
        if !worker::is_set_up() {
            return Next::SetUp;
        }
        let r = self.draft();
        if let Err(missing) = self.lib.borrow().resolve(&r) {
            let files: Vec<File> = missing.iter().filter_map(|m| catalogue::find(m)).collect();
            if let Some(m) = missing.iter().find(|m| catalogue::find(m).is_none()) {
                return Next::Missing(m.clone());
            }
            return match self.models.progress(&files) {
                Some((done, all)) => Next::Downloading(done, all),
                None => Next::Download(files),
            };
        }
        r.blocker().map_or(Next::Generate, Next::Blocked)
    }

    fn offer(&self) {
        let b = &self.bench;
        let next = self.next();
        let upscale = self.mode.get().task() == Task::Upscale;
        let go = if upscale { "Upscale" } else { "Generate" };
        let (label, on) = match &next {
            Next::SetUp => ("Set up ComfyUI".to_owned(), true),
            Next::SettingUp => ("Setting up ComfyUI".into(), false),
            Next::Download(files) => (format!("Download {}", hf::size(files.iter().map(|f| f.bytes).sum())), true),
            Next::Downloading(..) => ("Pause download".into(), true),
            Next::Missing(_) => (go.into(), false),
            Next::Blocked(_) | Next::Generate => (go.into(), next == Next::Generate),
        };
        b.generate_label.set_label(&label);
        b.generate.set_sensitive(on);
        b.flower.area.set_visible(matches!(next, Next::Generate | Next::Blocked(_)));
        b.progress.set_visible(matches!(next, Next::Downloading(..)));
        if self.running.get().is_none() {
            b.flower.set(self.draft().steps, 0);
            b.status.set_label(&match next {
                Next::SetUp => "bloom keeps its own copy of ComfyUI, about 7 GB".into(),
                Next::SettingUp => b.status.label().into(),
                Next::Download(files) => self.models.failure(&files).unwrap_or_else(|| {
                    let names: Vec<&str> = files.iter().map(|f| f.name().trim_end_matches(".safetensors")).collect();
                    format!("This choice still needs {}", names.join(", "))
                }),
                Next::Downloading(done, all) => {
                    b.progress.set_fraction(done as f64 / all.max(1) as f64);
                    format!("{} of {}. You can keep working", hf::size(done), hf::size(all))
                }
                Next::Missing(name) => format!("{name} is not in your library. Choose another, or drop the file here"),
                Next::Blocked(why) => why.into(),
                Next::Generate => "Ctrl+Enter".into(),
            });
        }
        let hint = "or drop an image here to edit it, start from it or trace it";
        self.empty_note.set_label(&match self.next() {
            Next::SetUp | Next::SettingUp => "Set up ComfyUI first, then choose the models you want.".into(),
            Next::Download(_) | Next::Downloading(..) => "Download what this choice needs, or pick another flower.".into(),
            _ if upscale => "Add a small, blurry or damaged picture and press Upscale.".into(),
            _ => format!("Write a prompt and press Generate, {hint}."),
        });
    }

    pub fn press(self: &Rc<Self>) {
        match self.next() {
            Next::SetUp => {
                self.setting_up.set(true);
                self.engine.set_up();
                self.offer();
            }
            Next::Download(files) => files.into_iter().for_each(|f| self.engine.download(f)),
            Next::Downloading(..) => {
                let missing = self.lib.borrow().resolve(&self.draft()).err().unwrap_or_default();
                missing.iter().filter(|m| self.models.is_active(m)).for_each(|m| self.engine.stop_download(m));
            }
            Next::Generate => {
                // Leave the box canvas to watch the image; going back to it meanwhile is up to them.
                self.bench.draw_boxes.set_active(false);
                self.bench.protect.set_active(false);
                let keep = self.bench.keep_seed.is_active();
                for n in 0..self.bench.count.value_as_int() as u64 {
                    let mut r = self.draft();
                    r.seed = if keep { r.seed.wrapping_add(n) } else { random_seed() };
                    self.enqueue(r);
                }
                self.follow.set(true);
                self.save_session();
            }
            Next::SettingUp | Next::Missing(_) | Next::Blocked(_) => {}
        }
    }

    // ---- events from the engine -----------------------------------------------------------

    pub fn on_event(self: &Rc<Self>, e: Event) {
        let b = &self.bench;
        match e {
            Event::Starting => b.status.set_label("Starting ComfyUI"),
            Event::Ready => b.status.set_label("Loading models"),
            Event::Started { id, recipe } => {
                self.running.set(Some(id));
                self.fill_queue();
                self.steps.set(recipe.steps);
                b.flower.set(recipe.steps, 0);
                self.empty.set(recipe.steps, 0);
                self.empty_note.set_visible(false);
                b.stop.set_visible(true);
                b.status.set_label("Loading models");
            }
            Event::Writing { id, on } if self.running.get() == Some(id) => b.status.set_label(if on { "Writing the prompt" } else { "Loading models" }),
            Event::Step { id, step } if self.running.get() == Some(id) => {
                b.flower.open_to(step);
                self.empty.open_to(step);
                let waiting = match self.engine.waiting() {
                    0 => String::new(),
                    n => format!(", {n} more waiting"),
                };
                b.status.set_label(&format!("Step {step} of {}{waiting}", self.steps.get()));
            }
            Event::Preview { id, image } if self.running.get() == Some(id) && self.follow.get() => {
                if let Ok(t) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(image)) {
                    self.actions_bar.set_visible(false);
                    self.display(Some(t), None);
                }
            }
            Event::Done { id, path } => {
                self.settle_grid(id, Some(path.clone()));
                self.made.set(self.made.get() + 1);
                self.strip.add(path.clone());
                if self.follow.get() {
                    self.show(&path);
                }
            }
            Event::Failed { id, recipe, problem } => {
                self.settle_grid(id, None);
                self.failed.replace(Some(*recipe));
                self.report(problem);
            }
            Event::Cancelled { .. } => self.reshow(),
            Event::Idle => {
                self.fill_queue();
                let made = self.made.replace(0);
                if self.running.replace(None).is_some() && made > 0 && !self.window.is_active() {
                    let note = gio::Notification::new(if made == 1 { "Your image is ready" } else { "Your images are ready" });
                    if let Some(a) = self.window.application() {
                        a.send_notification(Some("done"), &note);
                    }
                }
                b.stop.set_visible(false);
                self.empty_note.set_visible(true);
                self.offer();
            }
            Event::Download { file, state } => {
                let done = matches!(state, Download::Done);
                if let Download::Failed(why) = &state {
                    self.toast(why);
                }
                self.models.note(&file, state);
                if done {
                    self.rescan(false);
                } else {
                    self.models.refresh(&self.lib.borrow());
                    self.offer();
                }
            }
            Event::SetupLine(line) => {
                self.models.setup_note.set_label(&line);
                b.status.set_label(&line);
            }
            Event::SetupDone(end) => {
                self.setting_up.set(false);
                match end {
                    Ok(()) => self.toast("ComfyUI is ready. Choose the models you want"),
                    Err(e) => {
                        self.failed.replace(None);
                        self.report(Problem { title: "ComfyUI could not be set up".into(), detail: plain(&e) });
                    }
                }
                self.models_state();
                self.offer();
            }
            Event::Writing { .. } | Event::Step { .. } | Event::Preview { .. } => {}
        }
    }

    fn report(&self, p: Problem) {
        let t = &self.trouble;
        t.title.set_label(&p.title);
        // The first paragraph is for reading, the rest is for bug reports.
        let (first, rest) = p.detail.split_once("\n\n").unwrap_or((&p.detail, ""));
        t.detail.set_label(first);
        t.more.set_visible(!rest.trim().is_empty());
        t.more.set_expanded(false);
        t.more.child().and_downcast::<gtk::ScrolledWindow>().and_then(|s| s.child()).and_then(|v| v.first_child()).and_downcast::<gtk::Label>().inspect(|l| l.set_label(rest.trim()));
        t.again.set_visible(self.failed.borrow().is_some());
        t.root.set_reveal_child(true);
    }

    pub fn toast(self: &Rc<Self>, text: &str) {
        self.toast_text.set_label(text);
        self.toast.set_reveal_child(true);
        let hide = glib::timeout_add_local_once(Duration::from_secs(5), glib::clone!(#[strong(rename_to = app)] self, move || {
            app.toast_timer.take();
            app.toast.set_reveal_child(false);
        }));
        if let Some(old) = self.toast_timer.replace(Some(hide)) {
            old.remove();
        }
    }

    // ---- images --------------------------------------------------------------------------

    fn load_history(self: &Rc<Self>) {
        let dir = self.engine.settings.lock().unwrap().outputs.clone();
        let list = self.engine.rt.spawn_blocking(move || strip::history(&dir));
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            if let Ok(paths) = list.await {
                app.strip.fill(paths);
            }
        }));
    }

    fn display(&self, image: Option<gdk::Texture>, before: Option<gdk::Texture>) {
        self.canvas.backdrop.set_paintable(image.as_ref());
        self.compare.set_active(false);
        self.viewer.set_image(image, before);
        self.compare.set_visible(self.viewer.can_compare());
        self.show_page();
    }

    fn show_page(&self) {
        let boxes = self.mode.get().has_boxes() && self.bench.draw_boxes.is_active();
        let paint = self.mode.get().edits() && self.bench.protect.is_active();
        self.booth.set_visible_child_name(match () {
            _ if paint => "paint",
            _ if boxes => "boxes",
            _ if self.viewer.image().is_some() => "image",
            _ => "empty",
        });
    }

    /// Opens a finished image, with its source behind it when there is one to compare.
    pub fn show(self: &Rc<Self>, path: &Path) {
        let path = path.to_owned();
        let load = self.engine.rt.spawn_blocking({
            let path = path.clone();
            move || {
                let recipe = png_meta::read(&path);
                let image = gdk::Texture::from_filename(&path).ok()?;
                let ratio = |t: &gdk::Texture| t.width() as f64 / t.height() as f64;
                let source = recipe.as_ref().and_then(|r| r.source(0));
                let before = source.and_then(|s| gdk::Texture::from_filename(&s.path).ok()).filter(|b| (ratio(b) / ratio(&image) - 1.0).abs() < 0.04);
                Some((recipe, image, before))
            }
        });
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            let Ok(Some((recipe, image, before))) = load.await else {
                app.toast("That image can't be opened. It may have been moved or deleted");
                return;
            };
            app.facts.set_label(&match &recipe {
                Some(r) => format!("{} × {}, {} steps, seed {}", image.width(), image.height(), r.steps, r.seed),
                None => format!("{} × {}", image.width(), image.height()),
            });
            app.shown.replace(Some((path.clone(), recipe)));
            app.loading.set(true);
            app.strip.select(&path);
            app.star.set_active(app.strip.is_starred(&path));
            app.loading.set(false);
            app.actions_bar.set_visible(true);
            app.display(Some(image), before);
        }));
    }

    /// Goes back from a dropped preview to the image that was open before it.
    fn reshow(self: &Rc<Self>) {
        let was = self.shown.borrow().as_ref().map(|s| s.0.clone());
        match was {
            Some(p) => self.show(&p),
            None => self.display(None, None),
        }
    }

    fn shown_path(&self) -> Option<PathBuf> {
        self.shown.borrow().as_ref().map(|s| s.0.clone())
    }

    fn shown_recipe(self: &Rc<Self>) -> Option<Recipe> {
        let r = self.shown.borrow().as_ref().and_then(|s| s.1.clone());
        if r.is_none() {
            self.toast("This image has no bloom settings in it");
        }
        r
    }

    /// Loads every setting of a recipe onto its bench, and holds its seed.
    pub fn reuse(self: &Rc<Self>, r: Recipe) {
        let mode = r.mode;
        self.drafts.borrow_mut()[mode as usize] = r.clone();
        self.open_mode(mode);
        self.loading.set(true);
        self.bench.seed.set_text(&r.seed.to_string());
        self.bench.keep_seed.set_active(true);
        self.bench.draw_boxes.set_active(mode.has_boxes() && r.layout.has_boxes());
        self.loading.set(false);
        self.show_page();
    }

    /// Says what a reset clears, and does it once that is confirmed.
    fn ask_reset(self: &Rc<Self>, all: bool) {
        let dir = self.engine.settings.lock().unwrap().outputs.clone();
        let list = self.engine.rt.spawn_blocking({
            let dir = dir.clone();
            move || strip::made(&dir)
        });
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            let images = list.await.unwrap_or_default();
            let what = match images.len() {
                0 => format!("There are no bloom images in {}.", dir.display()),
                n => format!("{} in {} will move to the trash.", count(n), dir.display()),
            };
            let what = match images.iter().filter(|p| app.strip.is_starred(p)).count() {
                0 => what,
                n => format!("{what} That includes {}.", if n == 1 { "1 favourite".into() } else { format!("{n} favourites") }),
            };
            let rest = if all {
                "Settings, prompts, model choices and extra model folders go back to how bloom started. Downloaded models and ComfyUI stay."
            } else {
                "Settings, prompts and model choices stay."
            };
            let name = if all { "Factory reset" } else { "Partial reset" };
            let dialog = gtk::AlertDialog::builder()
                .modal(true)
                .message(format!("{name}?"))
                .detail(format!("{what} {rest} Images still being made are stopped."))
                .buttons(["Cancel", name])
                .cancel_button(0)
                .default_button(0)
                .build();
            if dialog.choose_future(Some(&app.window)).await == Ok(1) {
                app.reset(images, all).await;
            }
        }));
    }

    /// Clears `images`, and with `all` everything else a person has set. Model files are never touched.
    async fn reset(self: &Rc<Self>, images: Vec<PathBuf>, all: bool) {
        self.stop_all();
        self.trouble.root.set_reveal_child(false);
        self.failed.replace(None);
        self.shown.replace(None);
        self.display(None, None);
        let cleared = images.len();
        let (stayed, why) = self.engine.rt.spawn_blocking(move || {
            let left = strip::trash(&images);
            if all {
                // Copies of dropped and pasted pictures, which only the old prompts used, and what ComfyUI was sent of them.
                let copies: Vec<_> = [crate::paths::inputs(), worker::uploads()].iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).collect();
                strip::trash(&copies);
                // ComfyUI expects its folder to be there.
                let _ = std::fs::create_dir_all(worker::uploads());
            }
            left
        }).await.unwrap_or((cleared, None));
        if all {
            *self.engine.settings.lock().unwrap() = Settings::default();
            self.drafts.replace(Mode::ALL.map(Recipe::new).into());
            use_font("");
            self.history.set_active(true);
            let b = &self.bench;
            b.seed.set_text("");
            b.keep_seed.set_active(false);
            b.count.set_value(1.0);
            b.draw_boxes.set_active(false);
        } else {
            // Prompts that started from a cleared image can't use it any more.
            for r in self.drafts.borrow_mut().iter_mut() {
                change_sources(r, |all| all.iter_mut().filter(|s| !s.path.exists()).for_each(|s| *s = Source::default()));
            }
        }
        self.engine.settings.lock().unwrap().favourites = self.strip.drop_lost_stars();
        self.open_mode(if all { Mode::Krea } else { self.mode.get() });
        self.load_history();
        self.folders_changed();
        self.toast(&match (stayed, why) {
            (0, _) if all => "bloom is back to how it started".to_owned(),
            (0, _) => format!("Moved {} to the trash", count(cleared)),
            (n, why) => format!("{} could not be moved to the trash. {}", count(n), why.unwrap_or_default()),
        });
    }

    fn trash(self: &Rc<Self>) {
        let Some(path) = self.shown_path() else { return };
        match gio::File::for_path(&path).trash(gio::Cancellable::NONE) {
            Ok(()) => {
                self.shown.replace(None);
                self.strip.remove(&path);
                match self.strip.selected() {
                    Some(p) => self.show(&p),
                    None => self.display(None, None),
                }
                self.toast("Moved to the trash");
            }
            Err(e) => self.toast(&format!("That image could not be moved to the trash: {e}")),
        }
    }

    // ---- drops, pastes and file choices ----------------------------------------------------

    /// Puts something dropped, pasted or chosen to use.
    pub fn take(self: &Rc<Self>, what: Option<Dropped>, how: Use) {
        self.zones.set_visible(false);
        let Some(what) = what else {
            self.toast("Save that image first, then drop the file here");
            return;
        };
        let mut rest = vec![];
        let what = match what {
            Dropped::Files(files) => {
                let (models, mut images): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| drop::is_model(f));
                models.into_iter().for_each(|m| self.import(m));
                if images.is_empty() {
                    return;
                }
                if how == Use::Reuse {
                    match png_meta::read(&images[0]) {
                        Some(r) => self.reuse(r),
                        None => self.toast("That image has no bloom settings in it"),
                    }
                    return;
                }
                rest = images.split_off(1);
                Dropped::Files(images)
            }
            image => image,
        };
        let mode = self.mode.get();
        let how = match (how, mode.task()) {
            (Use::Auto, Task::Create) if mode == Mode::Moss || (mode.has_boxes() && self.bench.draw_boxes.is_active()) => Use::Trace,
            (Use::Auto, Task::Create) => Use::Start,
            (how, _) => how,
        };
        let http = self.engine.http.clone();
        if matches!(what, Dropped::Link(_)) {
            self.toast("Fetching that image");
        }
        let load = self.engine.rt.spawn(async move {
            let what = if let Dropped::Link(url) = &what { Dropped::Image(drop::fetch(&http, url).await?) } else { what };
            tokio::task::spawn_blocking(move || drop::ingest(&what)).await?
        });
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            match load.await {
                Ok(Ok(source)) => {
                    app.place(source, how);
                    // Several images at once fill the slots that follow, or every empty one if no slot was named.
                    let (next, slot) = match how {
                        Use::Source(n) | Use::Edit(n) => (Use::Source(n + 1), n + 1),
                        _ => (how, app.draft().free_slot()),
                    };
                    if !rest.is_empty() && slot < app.mode().pictures() {
                        app.take(Some(Dropped::Files(rest)), next);
                    }
                }
                Ok(Err(e)) => app.toast(&plain(&e)),
                Err(_) => app.toast("That image can't be read"),
            }
        }));
    }

    pub fn place(self: &Rc<Self>, source: Source, how: Use) {
        let (now, model) = (self.mode.get(), self.mode.get().model());
        let create = Mode::of(model, Task::Create).unwrap_or(Mode::Krea);
        // MOSS can't edit, so Krea 2 does it.
        let edit = Mode::of(model, Task::Edit).unwrap_or(Mode::Edit);
        let how = match how {
            // Chosen only now, so two quick pastes land side by side. A full bench swaps its last picture.
            Use::Auto if now.task() != Task::Create => Use::Source(self.draft().free_slot().min(now.pictures() - 1)),
            how => how,
        };
        match how {
            Use::Source(n) | Use::Edit(n) => {
                self.open_mode(if matches!(how, Use::Edit(_)) || now.task() == Task::Create { edit } else { now });
                self.set_draft(|r| put_source(r, n, source));
            }
            Use::Upscale => {
                self.open_mode(Mode::of(model, Task::Upscale).unwrap_or(Mode::IdeogramUpscale));
                self.set_draft(|r| put_source(r, 0, source));
            }
            Use::Trace => {
                self.open_mode(if create.has_boxes() { create } else { Mode::Moss });
                self.bench.draw_boxes.set_active(true);
                match gdk::Texture::from_filename(&source.path) {
                    Ok(t) => {
                        let r = self.draft();
                        if !r.layout.has_boxes() {
                            let (w, h) = size_like(&source);
                            self.set_size(w, h);
                        }
                        self.canvas.backdrop.set_paintable(Some(&t));
                        self.show_page();
                    }
                    Err(e) => self.toast(&e.to_string()),
                }
            }
            Use::Start | Use::Auto | Use::Reuse => {
                if now != create {
                    self.open_mode(create);
                }
                self.set_draft(|r| r.sources = vec![source]);
            }
        }
    }

    fn import(self: &Rc<Self>, path: PathBuf) {
        self.toast(&format!("Adding {}", path.file_name().unwrap_or_default().to_string_lossy()));
        let job = self.engine.rt.spawn_blocking(move || library::import(&path).map(|f| (f, path)));
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            match job.await {
                Ok(Ok((folder, path))) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    app.toast(&format!("Added {name} to {}", folder.dirs()[0].replace('_', " ")));
                    app.rescan(false);
                }
                Ok(Err(e)) => app.toast(&plain(&e)),
                Err(_) => app.toast("That file could not be added"),
            }
        }));
    }

    fn choose_image(self: &Rc<Self>, how: Use) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images"));
        filter.add_pixbuf_formats();
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder().title("Choose an image").filters(&filters).build();
        dialog.open(Some(&self.window), gio::Cancellable::NONE, glib::clone!(#[strong(rename_to = app)] self, move |file| {
            if let Some(path) = file.ok().and_then(|f| f.path()) {
                app.take(Some(Dropped::Files(vec![path])), how);
            }
        }));
    }

    // ---- library -------------------------------------------------------------------------

    /// `announce` names files that were not there before.
    pub fn rescan(self: &Rc<Self>, announce: bool) {
        let roots = self.engine.settings.lock().unwrap().model_roots();
        let scan = self.engine.rt.spawn_blocking(move || Library::scan(&roots));
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            if let Ok(lib) = scan.await {
                let old = app.lib.replace(lib);
                if announce {
                    let lib = app.lib.borrow();
                    let new: Vec<&str> = lib.entries.iter().filter(|e| old.entries.iter().all(|o| o.path != e.path)).map(|e| e.title()).collect();
                    match new[..] {
                        [] => {}
                        [name] => app.toast(&format!("Found {name}")),
                        [name, ..] => app.toast(&format!("Found {name} and {} more", new.len() - 1)),
                    }
                }
                app.models.refresh(&app.lib.borrow());
                app.models.show_library(&app.lib.borrow());
                // Only the file lists: refilling everything would take the focus from a box being typed in.
                let was = app.loading.replace(true);
                app.fill_files(&app.draft());
                app.loading.set(was);
                app.after_edit();
            }
        }));
    }

    /// Notices model files added, replaced or removed outside bloom.
    fn watch_library(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let (mut known, mut last) = (None, None);
            loop {
                let Some(me) = app.upgrade() else { return };
                let roots = me.engine.settings.lock().unwrap().model_roots();
                let look = me.engine.rt.spawn_blocking(move || library::snapshot(&roots));
                drop(me);
                let now = look.await.ok();
                let Some(me) = app.upgrade() else { return };
                if known.is_none() {
                    known = now.clone();
                }
                // Two looks alike, so a file still being copied in does not cause a scan every time.
                if now == last && now != known {
                    known = now.clone();
                    me.rescan(true);
                }
                last = now;
                drop(me);
                glib::timeout_future(Duration::from_millis(1500)).await;
            }
        });
    }

    fn fill_files(&self, r: &Recipe) {
        let lib = self.lib.borrow();
        let set = |d: &gtk::DropDown, mut names: Vec<String>, chosen: &str| {
            let at = names.iter().position(|n| n == chosen).or_else(|| names.iter().position(|n| n.rsplit('/').next() == Some(chosen))).unwrap_or_else(|| {
                // A file that is gone stays listed after the default, so the choice is still visible.
                let at = names.len().min(1);
                names.insert(at, chosen.to_owned());
                at
            });
            let old = d.model().and_downcast::<gtk::StringList>();
            let same = old.is_some_and(|m| m.n_items() as usize == names.len() && names.iter().enumerate().all(|(n, s)| m.string(n as u32).as_deref() == Some(s)));
            if !same {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                d.set_model(Some(&gtk::StringList::new(&names)));
            }
            d.set_selected(at as u32);
        };
        let ours = r.mode.model();
        self.bench.model_notes.replace(lib.files(Folder::Models, ours).iter().filter_map(|e| Some((e.name.clone(), e.made_for(ours)?))).collect());
        set(&self.bench.model, lib.files(Folder::Models, ours).iter().map(|e| e.name.clone()).collect(), &r.model);
        for (d, folder, chosen) in [(&self.bench.text_encoder, Folder::TextEncoders, &r.text_encoder), (&self.bench.vae, Folder::Vae, &r.vae)] {
            let names = lib.choices(folder, r.mode.model());
            let now = chosen.clone().unwrap_or_else(|| names[0].clone());
            set(d, names, &now);
        }
    }

    /// Shows one of bloom's folders in the file manager, making it first if need be.
    fn open_folder(self: &Rc<Self>, folder: Folder) {
        self.open_dir(&crate::paths::models().join(folder.dirs()[0]));
    }

    fn open_dir(self: &Rc<Self>, dir: &Path) {
        let made = std::fs::create_dir_all(dir).map_err(|e| e.to_string());
        let context = WidgetExt::display(&self.window).app_launch_context();
        let opened = made.and_then(|()| gio::AppInfo::launch_default_for_uri(&gio::File::for_path(dir).uri(), Some(&context)).map_err(|e| e.to_string()));
        if let Err(e) = opened {
            self.toast(&format!("{} can't be opened: {e}", dir.display()));
        }
    }

    fn fill_loras(self: &Rc<Self>, r: &Recipe) {
        let list = &self.bench.loras;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        for (n, l) in r.loras.iter().enumerate() {
            let title = l.name.rsplit('/').next().unwrap_or(&l.name).trim_end_matches(".safetensors");
            let on = gtk::CheckButton::builder().active(l.on).tooltip_text("Use this LoRA").build();
            on.update_property(&[gtk::accessible::Property::Label(title)]);
            let name = gtk::Label::builder().label(title).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).tooltip_text(&l.name).build();
            let strength = gtk::SpinButton::with_range(-2.0, 2.0, 0.05);
            strength.set_digits(2);
            strength.set_value(l.strength);
            strength.set_tooltip_text(Some("Strength"));
            let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove").css_classes(["quiet"]).build();
            on.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |c| app.edit(|r| r.loras[n].on = c.is_active())));
            strength.connect_value_changed(glib::clone!(#[strong(rename_to = app)] self, move |s| app.edit(|r| r.loras[n].strength = s.value())));
            remove.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| app.set_draft(|r| drop_at(&mut r.loras, n))));
            let row = gtk::Box::builder().spacing(8).build();
            row.append(&on);
            row.append(&name);
            row.append(&strength);
            row.append(&remove);
            list.append(&row);
        }
    }

    /// Every LoRA not on the bench yet, those that fit first, with a word on the ones that need care.
    fn fill_lora_menu(self: &Rc<Self>, list: &gtk::ListBox) {
        list.remove_all();
        let (r, lib) = (self.draft(), self.lib.borrow());
        let ours = r.mode.model();
        for e in lib.files(Folder::Loras, ours).into_iter().filter(|e| r.loras.iter().all(|l| l.name != e.name)) {
            let label = gtk::Label::builder().label(e.title()).xalign(0.0).build();
            let row = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(4).margin_bottom(4).build();
            row.append(&label);
            let loaded = [r.turbo_lora(), r.task_lora()].into_iter().flatten().any(|own| e.file_name().starts_with(own));
            let note = if loaded { Some("Already in use here, adding it doubles it".to_owned()) } else { e.made_for(ours) };
            if let Some(note) = note {
                row.append(&gtk::Label::builder().label(note).xalign(0.0).css_classes(["note"]).build());
            }
            let item = gtk::ListBoxRow::builder().child(&row).name(&e.name).build();
            list.append(&item);
        }
    }

    // ---- session -------------------------------------------------------------------------

    fn save_session(self: &Rc<Self>) {
        let saved = {
            let mut s = self.engine.settings.lock().unwrap();
            s.drafts = self.drafts.borrow().clone();
            s.mode = self.mode.get() as usize;
            s.save()
        };
        if let Err(e) = saved {
            self.toast(&format!("Settings could not be saved: {}", plain(&e)));
        }
    }

    /// Saves a moment from now, so a crash costs no more than the last few words.
    fn save_soon(self: &Rc<Self>) {
        if !self.saving.replace(true) {
            glib::timeout_add_local_once(Duration::from_secs(2), glib::clone!(#[strong(rename_to = app)] self, move || {
                app.saving.set(false);
                app.save_session();
            }));
        }
    }

    /// Remembers whether the open model has its own Turbo, on every bench that uses it.
    fn bypass_turbo(self: &Rc<Self>, on: bool) {
        if self.loading.get() {
            return;
        }
        let model = self.draft().model;
        {
            let known = &mut self.engine.settings.lock().unwrap().turbo_models;
            known.retain(|m| *m != model);
            if on {
                known.push(model.clone());
            }
        }
        self.drafts.borrow_mut().iter_mut().filter(|r| r.model == model).for_each(|r| r.own_turbo = on);
        self.edit(|_| ());
    }

    // ---- wiring --------------------------------------------------------------------------

    fn wire_header(self: &Rc<Self>) {
        for (b, model) in self.tabs.iter().zip(Model::ALL) {
            b.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
                app.save_session();
                app.open_model(model);
            }));
        }
        self.history.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| {
            app.strip.root.set_visible(b.is_active());
            app.engine.settings.lock().unwrap().history = b.is_active();
            app.save_session();
        }));
        // The strip is not on the Models page.
        self.models_button.bind_property("active", &self.history, "sensitive").invert_boolean().sync_create().build();
        self.models_button.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| {
            app.pages.set_visible_child_name(if b.is_active() { "models" } else { "work" });
        }));
        self.gpu.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.engine.free_vram();
            app.toast("Freeing GPU memory. The next image loads its models again");
        }));
        if let Ok(nvml) = nvml_wrapper::Nvml::init() {
            let show = glib::clone!(#[weak(rename_to = gpu)] self.gpu, #[upgrade_or] glib::ControlFlow::Break, move || {
                if let Ok(m) = nvml.device_by_index(0).and_then(|d| d.memory_info()) {
                    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
                    gpu.set_label(&format!("GPU {:.1} of {:.0} GB", gb(m.used), gb(m.total)));
                    gpu.set_visible(true);
                }
                glib::ControlFlow::Continue
            });
            show();
            glib::timeout_add_seconds_local(2, show);
        }

        let part = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_top(8).margin_bottom(8).margin_start(8).margin_end(8).build();
        let label = |t: &str| gtk::Label::builder().label(t).xalign(0.0).css_classes(["field-name"]).build();
        let folder = gtk::Button::builder().build();
        let args = gtk::Entry::builder().placeholder_text("None").width_chars(36).build();
        part.append(&label("Images are saved in"));
        part.append(&folder);
        let fonts = installed_fonts(&self.window);
        let names: Vec<&str> = std::iter::once("Same as the desktop").chain(fonts.iter().copied()).collect();
        let font = gtk::DropDown::from_strings(&names);
        font.update_property(&[gtk::accessible::Property::Label("Font")]);
        let show = glib::clone!(#[strong(rename_to = app)] self, #[weak] folder, #[weak] args, #[weak] font, #[strong] fonts, move || {
            let s = app.engine.settings.lock().unwrap().clone();
            folder.set_label(&s.outputs.display().to_string());
            args.set_text(&s.comfy_args);
            font.set_selected(fonts.iter().position(|f| *f == s.font).map_or(0, |n| n as u32 + 1));
        });
        font.connect_selected_notify(glib::clone!(#[strong(rename_to = app)] self, move |d| {
            let name = d.selected().checked_sub(1).and_then(|n| fonts.get(n as usize)).copied().unwrap_or_default();
            use_font(name);
            app.engine.settings.lock().unwrap().font = name.into();
        }));
        part.append(&label("Font"));
        part.append(&font);
        part.append(&label("Extra ComfyUI arguments, used from the next image"));
        part.append(&args);
        part.append(&label("Reset"));
        let resets = gtk::Box::builder().spacing(6).homogeneous(true).build();
        for (name, about, all) in [
            ("Partial reset", "Clears your images. Settings, prompts and model choices stay", false),
            ("Factory reset", "Clears your images, settings, prompts and model choices. Downloaded models stay", true),
        ] {
            let b = gtk::Button::builder().label(name).tooltip_text(about).build();
            b.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
                app.settings_menu.popdown();
                app.ask_reset(all);
            }));
            resets.append(&b);
        }
        part.append(&resets);
        part.append(&gtk::Label::builder().label(concat!("bloom ", env!("CARGO_PKG_VERSION"))).xalign(0.0).css_classes(["note"]).build());
        let menu = gtk::Popover::builder().child(&part).build();
        menu.connect_show(move |_| show());
        self.settings_menu.set_popover(Some(&menu));
        // Taken on close: a change restarts ComfyUI, so half-typed arguments must never reach a queued image.
        menu.connect_closed(glib::clone!(#[strong(rename_to = app)] self, #[weak] args, move |_| {
            app.engine.settings.lock().unwrap().comfy_args = args.text().trim().into();
            app.save_session();
        }));
        folder.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |b| {
            let b = b.clone();
            gtk::FileDialog::builder().title("Save images in").build().select_folder(Some(&app.window), gio::Cancellable::NONE, glib::clone!(#[strong] app, move |f| {
                if let Some(path) = f.ok().and_then(|f| f.path()) {
                    b.set_label(&path.display().to_string());
                    app.engine.settings.lock().unwrap().outputs = path;
                    app.save_session();
                    app.load_history();
                }
            }));
        }));
        self.window.connect_close_request(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.save_session();
            glib::Propagation::Proceed
        }));
    }

    fn wire_bench(self: &Rc<Self>) {
        let b = &self.bench;
        macro_rules! on {
            ($widget:expr, $signal:ident, |$app:ident, $w:ident| $body:expr) => {
                $widget.$signal(glib::clone!(#[strong(rename_to = $app)] self, move |$w| { $body; }))
            };
        }
        for buffer in &b.buffers {
            on!(buffer, connect_changed, |app, t| {
                let text = t.text(&t.start_iter(), &t.end_iter(), false);
                app.edit(|r| {
                    r.prompt = text.into();
                    // Undo, redo and pasting move the wording too. Once edited it is still the same change.
                    if let Some(c) = styles::conversion_in(&r.prompt) {
                        r.convert = c.name.into();
                    } else if r.prompt.is_empty() {
                        r.convert.clear();
                    }
                })
            });
        }
        for (b, task) in b.tasks.iter().zip(Task::ALL) {
            on!(b, connect_clicked, |app, _b| {
                app.save_session();
                if let Some(mode) = Mode::of(app.mode().model(), task) {
                    app.open_mode(mode);
                }
            });
        }
        on!(b.convert, connect_selected_notify, |app, d| {
            if !app.loading.get() {
                app.convert((d.selected() as usize).checked_sub(1).map(|n| &CONVERSIONS[n]));
            }
        });
        on!(b.real[0], connect_clicked, |app, _b| app.use_real_lora(false));
        on!(b.real[1], connect_clicked, |app, _b| app.use_real_lora(true));
        on!(b.protect, connect_toggled, |app, t| {
            if t.is_active() {
                app.bench.draw_boxes.set_active(false);
            }
            app.show_page();
        });
        self.paint.connect_changed(glib::clone!(#[weak(rename_to = app)] self, move || app.edit(|r| {
            (r.edit.protect, r.edit.protect_rest) = (app.paint.strokes(), app.paint.rest.is_active());
        })));
        on!(b.hold_still, connect_toggled, |app, c| app.edit(|r| r.edit.hold_still = c.is_active()));
        on!(b.transparent, connect_toggled, |app, c| app.edit(|r| r.transparent = c.is_active()));
        on!(b.old_print, connect_toggled, |app, c| app.edit(|r| r.upscale.old_print = c.is_active()));
        on!(b.extend, connect_toggled, |app, c| if !app.loading.get() {
            let on = c.is_active();
            app.edit(|r| r.edit.extend = on);
            // It needs a shape of its own to extend into, and leaving it goes back to the picture's.
            app.bench.match_source.set_active(!on);
        });
        on!(b.magic, connect_toggled, |app, c| app.edit(|r| r.magic = c.is_active()));
        on!(b.snapback, connect_toggled, |app, c| app.edit(|r| r.snapback = c.is_active()));
        on!(b.background, connect_changed, |app, e| app.edit(|r| r.layout.background = e.text().into()));
        on!(b.upscale_strength, connect_value_changed, |app, s| app.edit(|r| r.upscale.strength = s.value()));
        on!(b.upscale_to, connect_selected_notify, |app, d| app.edit(|r| {
            r.upscale.megapixels = UPSCALES[d.selected() as usize].1;
            r.follow_source();
        }));
        on!(b.negative, connect_changed, |app, e| app.edit(|r| r.negative = e.text().into()));
        on!(b.hold, connect_value_changed, |app, s| app.edit(|r| r.edit.ref_boost = s.value()));
        on!(b.hold_a, connect_value_changed, |app, s| app.edit(|r| r.edit.ref_boost_a = s.value()));
        on!(b.grounding, connect_value_changed, |app, s| app.edit(|r| r.edit.grounding_px = (s.value() / 64.0).round() as u32 * 64));
        on!(b.change, connect_value_changed, |app, s| app.edit(|r| r.change = s.value()));
        on!(b.place, connect_selected_notify, |app, d| app.edit(|r| r.edit.place = d.selected() as usize));
        on!(b.place_a, connect_selected_notify, |app, d| app.edit(|r| r.edit.place_a = d.selected() as usize));
        on!(b.step_count, connect_value_changed, |app, s| app.edit(|r| r.steps = s.value_as_int() as u32));
        on!(b.cfg, connect_value_changed, |app, s| app.edit(|r| r.cfg = s.value()));
        on!(b.sampler, connect_selected_notify, |app, d| app.edit(|r| r.sampler = SAMPLERS[d.selected() as usize].into()));
        on!(b.scheduler, connect_selected_notify, |app, d| app.edit(|r| r.scheduler = SCHEDULERS[d.selected() as usize].into()));
        on!(b.style, connect_selected_notify, |app, d| app.edit(|r| {
            r.style = d.selected().checked_sub(1).and_then(|n| STYLES.get(n as usize)).map_or("", |s| s.0).into();
        }));
        let picked = |d: &gtk::DropDown| d.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string());
        on!(b.model, connect_selected_item_notify, |app, d| {
            if let Some(m) = picked(d) {
                let own_turbo = app.engine.settings.lock().unwrap().turbo_models.contains(&m);
                app.edit(|r| (r.model, r.own_turbo) = (m, own_turbo));
            }
        });
        on!(b.own_turbo, connect_toggled, |app, c| app.bypass_turbo(c.is_active()));
        // The first entry is the mode's own file, kept as "no choice" so it follows what is on disk.
        on!(b.text_encoder, connect_selected_item_notify, |app, d| app.edit(|r| r.text_encoder = picked(d).filter(|_| d.selected() > 0)));
        on!(b.vae, connect_selected_item_notify, |app, d| app.edit(|r| r.vae = picked(d).filter(|_| d.selected() > 0)));
        for (button, lora) in b.adapters.iter().zip(EditLora::ALL) {
            on!(button, connect_clicked, |app, _b| app.set_draft(|r| {
                r.edit.lora = lora;
                r.edit.ref_boost = lora.ref_boost();
            }));
        }

        let resize = glib::clone!(#[strong(rename_to = app)] self, move || {
            if !app.loading.get() {
                let (w, h) = size_for(SHAPES[app.bench.shape.selected() as usize].1, AREAS[app.bench.area.selected() as usize].1);
                app.set_size(w, h);
            }
        });
        b.shape.connect_selected_notify(glib::clone!(#[strong] resize, move |_| resize()));
        b.area.connect_selected_notify(move |_| resize());
        on!(b.flip, connect_clicked, |app, _b| {
            let r = app.draft();
            app.set_size(r.height, r.width)
        });
        on!(b.match_source, connect_toggled, |app, c| {
            let on = c.is_active();
            app.edit(|r| {
                let was = (r.width, r.height);
                r.edit.match_source = on;
                r.edit.extend &= !on;
                r.follow_source();
                r.layout.rescale(was, (r.width, r.height));
            });
            let r = app.draft();
            app.canvas.load(&r.layout, (r.width, r.height));
        });

        on!(b.seed, connect_changed, |app, e| {
            // Typing a seed means wanting that seed.
            let seed = e.text().trim().parse::<u64>();
            app.bench.keep_seed.set_active(seed.is_ok());
            app.edit(|r| r.seed = seed.unwrap_or(0))
        });
        on!(b.keep_seed, connect_toggled, |app, t| {
            if t.is_active() && app.bench.seed.text().is_empty() {
                let last = app.shown.borrow().as_ref().and_then(|s| s.1.as_ref().map(|r| r.seed));
                app.bench.seed.set_text(&last.unwrap_or_else(random_seed).to_string());
            }
        });

        for (n, slot) in b.pictures.iter().enumerate() {
            self.wire_slot(slot, Use::Source(n));
        }
        self.wire_slot(&b.start, Use::Start);

        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        let search = gtk::SearchEntry::builder().placeholder_text("Find a LoRA").build();
        list.set_placeholder(Some(&gtk::Label::builder().label("No LoRAs found. Get some from Models, or drop a file here").wrap(true).max_width_chars(30).css_classes(["note"]).build()));
        list.set_filter_func(glib::clone!(#[weak] search, #[upgrade_or] true, move |row| row.widget_name().to_lowercase().contains(&search.text().to_lowercase())));
        search.connect_search_changed(glib::clone!(#[weak] list, move |_| list.invalidate_filter()));
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(320).min_content_width(300).build();
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 8);
        inside.append(&search);
        inside.append(&scroll);
        let menu = gtk::Popover::builder().child(&inside).build();
        menu.connect_show(glib::clone!(#[strong(rename_to = app)] self, #[weak] list, #[weak] search, move |_| {
            search.set_text("");
            app.fill_lora_menu(&list);
        }));
        list.connect_row_activated(glib::clone!(#[strong(rename_to = app)] self, #[weak] menu, move |_, row| {
            let name = row.widget_name().to_string();
            menu.popdown();
            app.set_draft(|r| r.loras.push(LoraUse { name, strength: 1.0, on: true }));
        }));
        b.add_lora.set_popover(Some(&menu));

        on!(b.generate, connect_clicked, |app, _b| app.press());
        on!(b.stop, connect_clicked, |app, _b| app.stop_all());
    }

    fn wire_slot(self: &Rc<Self>, slot: &Slot, how: Use) {
        slot.button.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| app.choose_image(how)));
        slot.button.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, how))));
        slot.clear.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            let n = if let Use::Source(n) = how { n } else { 0 };
            app.set_draft(|r| change_sources(r, |all| {
                if let Some(s) = all.get_mut(n) {
                    *s = Source::default();
                }
            }));
        }));
    }

    fn wire_booth(self: &Rc<Self>) {
        self.star.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| {
            if app.loading.get() {
                return;
            }
            let Some(path) = app.shown_path() else { return };
            app.loading.set(true);
            app.engine.settings.lock().unwrap().favourites = app.strip.star(&path, b.is_active());
            app.strip.select(&path);
            app.loading.set(false);
            app.save_session();
        }));
        self.compare.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| app.viewer.compare(b.is_active())));
        // Dragging the image takes it to another app, unless the drag is panning or comparing.
        self.viewer.add_controller(strip::drag_out(glib::clone!(#[strong(rename_to = app)] self, move || {
            if app.viewer.is_zoomed() || app.viewer.is_comparing() { None } else { app.shown_path() }
        })));
        self.strip.selection.connect_selected_item_notify(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            if !app.loading.get() && let Some(p) = app.strip.selected() {
                app.follow.set(app.running.get().is_none());
                app.show(&p);
            }
        }));
        for w in [self.viewer.upcast_ref::<gtk::Widget>(), self.strip.list.upcast_ref()] {
            let menu = gtk::PopoverMenu::from_model(Some(&image_menu()));
            menu.set_parent(w);
            menu.set_has_arrow(false);
            menu.set_halign(gtk::Align::Start);
            let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
            click.connect_pressed(glib::clone!(#[strong(rename_to = app)] self, #[weak] menu, move |_, _, x, y| {
                if app.shown.borrow().is_some() {
                    menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    menu.popup();
                }
            }));
            w.add_controller(click);
        }
        self.trouble.again.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.trouble.root.set_reveal_child(false);
            if let Some(r) = app.failed.take() {
                app.enqueue(r);
            }
        }));

        let add = |name: &str, f: fn(&Rc<App>)| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(glib::clone!(#[strong(rename_to = app)] self, move |_, _| f(&app)));
            self.window.add_action(&a);
        };
        add("generate", |app| app.press());
        add("reuse", |app| {
            if let Some(r) = app.shown_recipe() {
                app.reuse(r);
            }
        });
        add("vary", |app| {
            if let Some(mut r) = app.shown_recipe() {
                r.seed = random_seed();
                app.follow.set(true);
                app.enqueue(r);
            }
        });
        fn give(app: &Rc<App>, how: Use) {
            if let Some(p) = app.shown_path() {
                app.take(Some(Dropped::Files(vec![p])), how);
            }
        }
        add("edit", |app| give(app, Use::Edit(0)));
        add("second", |app| give(app, Use::Edit(1)));
        add("upscale", |app| give(app, Use::Upscale));
        add("start", |app| give(app, Use::Start));
        add("trace", |app| give(app, Use::Trace));
        add("copy", |app| {
            if let (Some(t), Some(_)) = (app.viewer.image(), app.shown_path()) {
                app.window.clipboard().set_texture(&t);
                app.toast("Copied");
            }
        });
        add("reveal", |app| {
            if let Some(p) = app.shown_path() {
                let open = gtk::FileLauncher::new(Some(&gio::File::for_path(p)));
                open.open_containing_folder(Some(&app.window), gio::Cancellable::NONE, |_| ());
            }
        });
        add("outputs", |app| {
            let dir = app.engine.settings.lock().unwrap().outputs.clone();
            app.open_dir(&dir);
        });
        add("trash", |app| app.trash());
        let folder = gio::SimpleAction::new("folder", Some(glib::VariantTy::INT32));
        folder.connect_activate(glib::clone!(#[strong(rename_to = app)] self, move |_, n| {
            if let Some(f) = n.and_then(|v| v.get::<i32>()).and_then(|n| Folder::ALL.get(n as usize)) {
                app.open_folder(*f);
            }
        }));
        self.window.add_action(&folder);
        let rerun = gio::SimpleAction::new("rerun", Some(glib::VariantTy::INT32));
        rerun.connect_activate(glib::clone!(#[strong(rename_to = app)] self, move |_, n| {
            let steps = n.and_then(|v| v.get::<i32>()).unwrap_or(8) as u32;
            let Some(mut r) = app.shown_recipe() else { return };
            // The same seed and prompt, on the nearest thing this model has to the asked-for length.
            let speed = speeds(r.mode).iter().min_by_key(|s| s.steps.abs_diff(steps)).unwrap();
            r.set_speed(speed);
            app.follow.set(true);
            app.enqueue(r);
        }));
        self.window.add_action(&rerun);
    }

    fn wire_drops(self: &Rc<Self>) {
        for (label, how) in [("Edit it", Use::Edit(0)), ("Start from it", Use::Start), ("Trace boxes over it", Use::Trace), ("Reuse its settings", Use::Reuse)] {
            let zone = gtk::Label::builder().label(label).css_classes(["zone"]).build();
            zone.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, how))));
            self.zones.append(&zone);
        }
        // Anywhere else: model files join the library, images go where this bench wants them.
        self.window.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, Use::Auto))));
        // The choices appear only while something is being dragged over the window.
        let over = gtk::DropControllerMotion::new();
        over.connect_contains_pointer_notify(glib::clone!(#[strong(rename_to = app)] self, move |c| {
            let useful = c.drop().is_some_and(|d| drop::holds_image(&d.formats()));
            app.zones.set_visible(c.contains_pointer() && useful);
        }));
        self.window.add_controller(over);
    }

    fn wire_keys(self: &Rc<Self>, gtk_app: &gtk::Application) {
        gtk_app.set_accels_for_action("win.generate", &["<Ctrl>Return", "<Ctrl>KP_Enter"]);
        // A shortcut rather than a key, so it also works with Caps Lock on or a layout that has no V.
        let paste = gtk::ShortcutController::new();
        paste.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = self.clone();
        paste.add_shortcut(gtk::Shortcut::new(gtk::ShortcutTrigger::parse_string("<Control>v|<Shift>Insert|Paste"), Some(gtk::CallbackAction::new(move |_, _| app.paste()))));
        self.window.add_controller(paste);
        let digits = gtk::EventControllerKey::new();
        digits.set_propagation_phase(gtk::PropagationPhase::Capture);
        digits.connect_key_pressed(glib::clone!(#[strong(rename_to = app)] self, move |_, key, _, mods| {
            let digit = key.to_unicode().and_then(|c| c.to_digit(10)).and_then(|d| (d as usize).checked_sub(1));
            match key {
                _ if mods.contains(gdk::ModifierType::CONTROL_MASK) => {
                    let Some(model) = digit.and_then(|n| Model::ALL.get(n)) else { return glib::Propagation::Proceed };
                    app.open_model(*model);
                }
                _ if mods.contains(gdk::ModifierType::ALT_MASK) => {
                    let task = digit.and_then(|n| Task::ALL.get(n));
                    let Some(mode) = task.and_then(|t| Mode::of(app.mode().model(), *t)) else { return glib::Propagation::Proceed };
                    app.open_mode(mode);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }));
        self.window.add_controller(digits);
        // Clicking anywhere else leaves a text field, so the next Ctrl+V is for images.
        let away = gtk::GestureClick::new();
        away.set_propagation_phase(gtk::PropagationPhase::Capture);
        away.connect_pressed(glib::clone!(#[strong(rename_to = app)] self, move |_, _, x, y| app.click_away(x, y)));
        self.window.add_controller(away);

        // Bubble phase: text fields, popovers and the box canvas get these keys first.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(#[strong(rename_to = app)] self, move |_, key, _, mods| {
            let focus = gtk::prelude::GtkWindowExt::focus(&app.window);
            // With nothing focused, after a click on empty space, the box canvas still gets its keys.
            if focus.is_none() && app.canvas.area.is_mapped() && key != gdk::Key::Tab && app.canvas.key(key, mods) == glib::Propagation::Stop {
                return glib::Propagation::Stop;
            }
            let on_image = focus.is_some_and(|f| f.is_ancestor(&app.strip.list) || f == *app.strip.list.upcast_ref::<gtk::Widget>() || f == *app.viewer.upcast_ref::<gtk::Widget>());
            match key {
                gdk::Key::Escape if app.running.get().is_some() => app.stop_all(),
                gdk::Key::Left if on_image => app.strip.step(-1),
                gdk::Key::Right if on_image => app.strip.step(1),
                gdk::Key::Delete if on_image => app.trash(),
                gdk::Key::f if on_image && app.shown_path().is_some() => app.star.set_active(!app.star.is_active()),
                gdk::Key::c if on_image && mods.contains(gdk::ModifierType::CONTROL_MASK) => {
                    let _ = WidgetExt::activate_action(&app.window, "win.copy", None);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }));
        self.window.add_controller(keys);
    }

    /// Whether a text or number field has the keyboard.
    fn typing(&self) -> bool {
        gtk::prelude::GtkWindowExt::focus(&self.window).is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>())
    }

    fn click_away(&self, x: f64, y: f64) {
        let on_text = |w: gtk::Widget| {
            w.is::<gtk::Text>() || w.is::<gtk::TextView>() || w.ancestor(gtk::Text::static_type()).is_some() || w.ancestor(gtk::TextView::static_type()).is_some()
        };
        if self.typing() && !self.window.pick(x, y, gtk::PickFlags::DEFAULT).is_some_and(on_text) {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        }
    }

    /// Pastes an image into the first empty slot, however it was copied. A field with the keyboard keeps its own paste.
    fn paste(self: &Rc<Self>) -> glib::Propagation {
        let clip = self.window.clipboard();
        if self.typing() {
            if drop::holds_image(&clip.formats()) && !clip.formats().union_deserialize_types().contains_type(glib::Type::STRING) {
                self.toast("Click outside the text box, then paste to use that image");
            }
            return glib::Propagation::Proceed;
        }
        let how = if self.mode.get().task() == Task::Create { Use::Start } else { Use::Auto };
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            match Offer::Copied(clip).read().await {
                None => app.toast("There is no image to paste"),
                what => app.take(what, how),
            }
        }));
        glib::Propagation::Stop
    }

    fn models_state(&self) {
        let ready = worker::is_set_up();
        self.models.set_up.set_visible(!ready);
        self.models.set_up.set_sensitive(!self.setting_up.get());
        if ready {
            self.models.setup_note.set_label("Ready, with the legacy and 2.0 edit nodes side by side.");
        }
    }

    fn wire_models(self: &Rc<Self>) {
        let m = &self.models;
        self.models_state();
        m.set_up.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.setting_up.set(true);
            app.engine.set_up();
            app.models_state();
            app.offer();
        }));
        m.add_file.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            let dialog = gtk::FileDialog::builder().title("Add a model file").filters(&models::safetensors_filter()).build();
            dialog.open_multiple(Some(&app.window), gio::Cancellable::NONE, glib::clone!(#[strong] app, move |files| {
                let Ok(files) = files else { return };
                let paths = files.iter::<gio::File>().flatten().filter_map(|f| f.path()).collect();
                app.take(Some(Dropped::Files(paths)), Use::Auto);
            }));
        }));
        m.add_folder.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            let dialog = gtk::FileDialog::builder().title("Choose a ComfyUI models folder").build();
            dialog.select_folder(Some(&app.window), gio::Cancellable::NONE, glib::clone!(#[strong] app, move |f| {
                let Some(path) = f.ok().and_then(|f| f.path()) else { return };
                let known = ["diffusion_models", "unet", "loras", "text_encoders", "clip", "vae"].iter().any(|d| path.join(d).is_dir());
                if !known {
                    app.toast("That folder has no loras, vae or diffusion_models folder inside");
                    return;
                }
                {
                    let mut s = app.engine.settings.lock().unwrap();
                    if !s.extra_models.contains(&path) {
                        s.extra_models.push(path);
                    }
                }
                app.folders_changed();
            }));
        }));
        self.show_folders();
    }

    fn folders_changed(self: &Rc<Self>) {
        self.save_session();
        self.show_folders();
        self.rescan(false);
    }

    fn show_folders(self: &Rc<Self>) {
        let paths = self.engine.settings.lock().unwrap().extra_models.clone();
        self.models.show_folders(&paths, glib::clone!(#[strong(rename_to = app)] self, move |n| {
            drop_at(&mut app.engine.settings.lock().unwrap().extra_models, n);
            app.folders_changed();
        }));
    }
}

fn drop_at<T>(list: &mut Vec<T>, n: usize) {
    if n < list.len() {
        list.remove(n);
    }
}

/// Puts a picture in a slot. The others stay where they are.
fn put_source(r: &mut Recipe, n: usize, source: Source) {
    let most = r.mode.pictures();
    change_sources(r, |all| {
        all.resize(all.len().max(n + 1).min(most), Source::default());
        all[n.min(most - 1)] = source;
    });
}

/// Changes a draft's pictures and what follows from them. What was marked or painted on the first one goes when it does.
fn change_sources(r: &mut Recipe, f: impl FnOnce(&mut Vec<Source>)) {
    let first = r.source(0).cloned();
    f(&mut r.sources);
    while r.sources.last().is_some_and(Source::is_empty) {
        r.sources.pop();
    }
    if r.mode.edits() && r.source(0) != first.as_ref() {
        r.layout.items.clear();
        r.edit.protect.clear();
    }
    r.follow_source();
}

fn count(images: usize) -> String {
    if images == 1 { "1 image".into() } else { format!("{images} images") }
}

fn is_real(l: &LoraUse) -> bool {
    let file = l.name.rsplit('/').next();
    Model::ALL.into_iter().filter_map(styles::real_lora).any(|(name, _)| file == Some(name))
}

/// Short enough to read out or type back.
fn random_seed() -> u64 {
    glib::random_int() as u64
}

fn image_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let section = |items: &[(&str, &str)]| {
        let s = gio::Menu::new();
        items.iter().for_each(|(label, action)| s.append(Some(label), Some(action)));
        s
    };
    let again = section(&[("Reuse settings", "win.reuse"), ("Vary with a new seed", "win.vary")]);
    let rerun = gio::Menu::new();
    for steps in [4, 8, 25, 52] {
        rerun.append(Some(&format!("About {steps} steps")), Some(&format!("win.rerun({steps})")));
    }
    again.append_submenu(Some("Same seed, other steps"), &rerun);
    menu.append_section(None, &again);
    menu.append_section(None, &section(&[
        ("Edit this image", "win.edit"),
        ("Use as second reference", "win.second"),
        ("Upscale this image", "win.upscale"),
        ("Start from it", "win.start"),
        ("Trace boxes over it", "win.trace"),
    ]));
    menu.append_section(None, &section(&[("Copy image", "win.copy"), ("Show in folder", "win.reveal"), ("Move to trash", "win.trash")]));
    menu
}

fn trouble_bar() -> Trouble {
    let title = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["row-title"]).build();
    let detail = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).selectable(true).build();
    let trace = gtk::Label::builder().xalign(0.0).yalign(0.0).selectable(true).css_classes(["code"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&trace).min_content_height(160).build();
    let more = gtk::Expander::builder().label("What ComfyUI said").child(&scroll).build();
    let again = gtk::Button::with_label("Try again");
    let close = gtk::Button::with_label("Dismiss");
    let buttons = gtk::Box::builder().spacing(8).valign(gtk::Align::Start).build();
    buttons.append(&again);
    buttons.append(&close);
    let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(true).build();
    words.append(&title);
    words.append(&detail);
    words.append(&more);
    let bar = gtk::Box::builder().spacing(16).css_classes(["problem"]).build();
    bar.append(&words);
    bar.append(&buttons);
    let root = gtk::Revealer::builder().child(&bar).build();
    close.connect_clicked(glib::clone!(#[weak] root, move |_| root.set_reveal_child(false)));
    Trouble { root, title, detail, more, again }
}

#[cfg(test)]
mod tests;
