pub mod bench;
pub mod canvas;
pub mod drop;
pub mod flower;
pub mod models;
pub mod strip;
pub mod viewer;

mod boxes;

use crate::catalogue::{self, File};
use crate::engine::{Download, Engine, Event, Problem, plain};
use crate::library::{self, Family, Folder, Library};
use crate::paths::Settings;
use crate::recipe::{EditLora, EditNodes, LoraUse, Mode, Recipe, Source, size_for, size_like, speeds};
use crate::styles::{self, STYLES};
use crate::{hf, png_meta, worker};
use bench::{AREAS, Bench, SAMPLERS, SCHEDULERS, SHAPES, Slot};
use canvas::Canvas;
use drop::Dropped;
use flower::Flower;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use models::Models;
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
    Source(usize),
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
    pub strip: Strip,
    pub models: Rc<Models>,
    engine: Arc<Engine>,
    pages: gtk::Stack,
    booth: gtk::Stack,
    viewer: Viewer,
    modes: Vec<gtk::ToggleButton>,
    models_button: gtk::ToggleButton,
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
}

impl App {
    pub fn new(gtk_app: &gtk::Application, settings: Settings) -> Rc<App> {
        let mut drafts: Vec<Recipe> = Mode::ALL.map(Recipe::new).into();
        for saved in &settings.drafts {
            drafts[saved.mode as usize] = saved.clone();
        }
        let mode = Mode::ALL[settings.mode.min(2)];
        use_font(&settings.font);
        let (engine, events) = Engine::start(settings);

        // Header: modes on the left, models and machine on the right.
        let switch = gtk::Box::builder().css_classes(["modes"]).build();
        let mut modes: Vec<gtk::ToggleButton> = vec![];
        for label in ["Krea 2", "MOSS", "Edit"] {
            let b = gtk::ToggleButton::with_label(label);
            b.set_group(modes.first());
            switch.append(&b);
            modes.push(b);
        }
        let gpu = gtk::Button::builder().css_classes(["quiet"]).tooltip_text("Click to free the models bloom has in GPU memory").visible(false).build();
        let models_button = gtk::ToggleButton::with_label("Models");
        let settings_menu = gtk::MenuButton::builder().icon_name("emblem-system-symbolic").tooltip_text("Settings").build();
        let header = gtk::HeaderBar::builder().title_widget(&gtk::Label::new(None)).build();
        header.pack_start(&switch);
        header.pack_end(&settings_menu);
        header.pack_end(&models_button);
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
        let facts = gtk::Label::builder().hexpand(true).xalign(1.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["note"]).build();
        let actions_bar = gtk::Box::builder().spacing(6).margin_start(8).margin_end(8).margin_bottom(4).build();
        for (label, action) in [("Reuse settings", "win.reuse"), ("Vary", "win.vary"), ("Edit", "win.edit")] {
            actions_bar.append(&gtk::Button::builder().label(label).action_name(action).build());
        }
        actions_bar.append(&compare);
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
        right.append(&strip.root);

        let bench = Bench::new();
        let work = gtk::Paned::builder().start_child(&bench.root).end_child(&right).resize_start_child(false).shrink_start_child(false).shrink_end_child(false).position(340).build();
        let models = Models::new(&engine);
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
        pages.add_named(&work, Some("work"));
        pages.add_named(&models.root, Some("models"));

        let window = gtk::ApplicationWindow::builder().application(gtk_app).title("bloom").default_width(1280).default_height(800).titlebar(&header).child(&pages).build();

        let app = Rc::new(App {
            window, bench, canvas, strip, models, engine, pages, booth, viewer, modes, models_button, gpu, empty, empty_note, zones,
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
        });
        app.wire_header();
        app.wire_bench();
        app.wire_boxes();
        app.wire_booth();
        app.wire_drops();
        app.wire_keys(gtk_app);
        app.wire_models();
        app.modes[mode as usize].set_active(true);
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
    }

    /// Changes the open draft from anywhere else, and fills the controls to match.
    pub fn set_draft(self: &Rc<Self>, f: impl FnOnce(&mut Recipe)) {
        f(&mut self.drafts.borrow_mut()[self.mode.get() as usize]);
        self.fill();
    }

    pub fn open_mode(self: &Rc<Self>, mode: Mode) {
        self.mode.set(mode);
        self.modes[mode as usize].set_active(true);
        self.models_button.set_active(false);
        self.bench.show_steps(mode, glib::clone!(#[strong(rename_to = app)] self, move |n| {
            app.set_draft(|r| r.set_speed(&speeds(r.mode)[n]));
        }));
        let b = &self.bench;
        b.prompt.set_buffer(Some(&b.buffers[mode as usize]));
        b.prompt_hint.set_label(match mode {
            Mode::Krea => "Describe the image. Krea 2 likes detail: subject, setting, light, lens, style",
            Mode::Moss => "Describe the whole picture. Put words you want written in quotes",
            Mode::Edit => "Say what to change, and what should stay",
        });
        b.edit_part.set_visible(mode == Mode::Edit);
        b.hold_row.set_visible(mode == Mode::Edit);
        b.edit_more.set_visible(mode == Mode::Edit);
        b.match_source.set_visible(mode == Mode::Edit);
        b.boxes_part.set_visible(mode == Mode::Moss);
        b.style_row.set_visible(mode == Mode::Moss);
        b.start_part.set_visible(mode != Mode::Edit);
        self.fill();
        self.show_page();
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

        let source = |n: usize| r.sources.get(n).map(|s| s.path.as_path());
        if r.mode == Mode::Edit {
            b.first.show(source(0));
            b.second.show(source(1));
            b.adapters[EditLora::ALL.iter().position(|l| *l == r.edit.lora).unwrap_or(0)].set_active(true);
            b.hold.set_value(r.edit.ref_boost);
            b.hold_a.set_value(r.edit.ref_boost_a);
            b.grounding.set_value(r.edit.grounding_px as f64);
            b.place.set_selected(r.edit.place as u32);
            b.place_a.set_selected(r.edit.place_a as u32);
            b.match_source.set_active(r.edit.match_source);
        } else {
            b.start.show(source(0));
            b.change.set_value(r.change);
        }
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
        b.negative.set_visible(r.cfg > 1.0 && r.mode != Mode::Edit);
        b.style.set_tooltip_text(Some(&styles::text(&r.style).map_or_else(
            || "Adds camera, light and detail to a short prompt".to_owned(),
            |t| format!("Added after your prompt: {t}"),
        )));
        b.choose_steps(r.speed());
        b.steps_note.set_label(r.speed().map_or("Your own settings", |n| speeds(r.mode)[n].about));
        b.size.set_label(&format!("{} × {}", r.width, r.height));
        let near = |all: &[(&str, f64)], v: f64| {
            let off = |x: f64| (x / v).ln().abs();
            all.iter().enumerate().min_by(|a, b| off(a.1.1).total_cmp(&off(b.1.1))).map_or(0, |(n, _)| n) as u32
        };
        b.shape.set_selected(near(&SHAPES, r.width as f64 / r.height as f64));
        b.area.set_selected(near(&AREAS, r.width as f64 * r.height as f64 / (1024.0 * 1024.0)));
        let free = r.mode != Mode::Edit || !r.edit.match_source;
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
            r.layout.rescale((r.width, r.height), (w, h));
            (r.width, r.height) = (w, h);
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
        let (label, on) = match &next {
            Next::SetUp => ("Set up ComfyUI".to_owned(), true),
            Next::SettingUp => ("Setting up ComfyUI".into(), false),
            Next::Download(files) => (format!("Download {}", hf::size(files.iter().map(|f| f.bytes).sum())), true),
            Next::Downloading(..) => ("Pause download".into(), true),
            Next::Missing(_) => ("Generate".into(), false),
            Next::Blocked(_) | Next::Generate => ("Generate".into(), next == Next::Generate),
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
                let keep = self.bench.keep_seed.is_active();
                for n in 0..self.bench.count.value_as_int() as u64 {
                    let mut r = self.draft();
                    r.seed = if keep { r.seed.wrapping_add(n) } else { random_seed() };
                    self.engine.enqueue(r);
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
            Event::Started { id, recipe, .. } => {
                self.running.set(Some(id));
                self.steps.set(recipe.steps);
                b.flower.set(recipe.steps, 0);
                self.empty.set(recipe.steps, 0);
                self.empty_note.set_visible(false);
                b.stop.set_visible(true);
                b.status.set_label("Loading models");
                self.failed.replace(Some(*recipe));
            }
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
            Event::Done { path, .. } => {
                self.made.set(self.made.get() + 1);
                self.failed.replace(None);
                self.strip.add(path.clone());
                if self.follow.get() {
                    self.show(&path);
                }
            }
            Event::Failed { problem, .. } => self.report(problem),
            Event::Cancelled { .. } => {
                self.failed.replace(None);
                self.reshow();
            }
            Event::Idle => {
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
            Event::Step { .. } | Event::Preview { .. } => {}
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
        let boxes = self.mode.get() == Mode::Moss && self.bench.draw_boxes.is_active();
        self.booth.set_visible_child_name(match () {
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
                let source = recipe.as_ref().and_then(|r| r.sources.first());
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
        self.bench.draw_boxes.set_active(mode == Mode::Moss && r.layout.has_boxes());
        self.loading.set(false);
        self.show_page();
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
        let mut rest = None;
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
                // Two images dropped on the first slot fill both.
                if images.len() > 1 && matches!(how, Use::Source(0) | Use::Auto) && self.mode.get() == Mode::Edit {
                    rest = Some(Dropped::Files(vec![images.remove(1)]));
                }
                images.truncate(1);
                Dropped::Files(images)
            }
            image => image,
        };
        let how = match (how, self.mode.get()) {
            (Use::Auto, Mode::Krea) => Use::Start,
            (Use::Auto, Mode::Moss) => Use::Trace,
            (Use::Auto, Mode::Edit) => Use::Source(self.draft().sources.len().min(1)),
            (how, _) => how,
        };
        let load = self.engine.rt.spawn_blocking(move || drop::ingest(&what));
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            match load.await {
                Ok(Ok(source)) => {
                    app.place(source, how);
                    if rest.is_some() {
                        app.take(rest, Use::Source(1));
                    }
                }
                Ok(Err(e)) => app.toast(&plain(&e)),
                Err(_) => app.toast("That image can't be read"),
            }
        }));
    }

    pub fn place(self: &Rc<Self>, source: Source, how: Use) {
        match how {
            Use::Source(n) => {
                self.open_mode(Mode::Edit);
                self.set_draft(|r| {
                    // A second reference with no first is simply the first.
                    let n = n.min(r.sources.len());
                    r.sources.truncate(2);
                    if n < r.sources.len() { r.sources[n] = source } else { r.sources.push(source) }
                    if r.edit.match_source {
                        (r.width, r.height) = size_like(&r.sources[0]);
                    }
                });
            }
            Use::Trace => {
                self.open_mode(Mode::Moss);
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
                if self.mode.get() == Mode::Edit {
                    self.open_mode(Mode::Krea);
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
            let at = names.iter().position(|n| n == chosen || n.rsplit('/').next() == Some(chosen)).unwrap_or_else(|| {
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
        set(&self.bench.model, lib.models(r.mode).map(|e| e.name.clone()).collect(), &r.model);
        for (d, folder, chosen) in [(&self.bench.text_encoder, Folder::TextEncoders, &r.text_encoder), (&self.bench.vae, Folder::Vae, &r.vae)] {
            let names = lib.choices(folder, r.mode);
            let now = chosen.clone().unwrap_or_else(|| names[0].clone());
            set(d, names, &now);
        }
    }

    /// Shows one of bloom's model folders in the file manager, making it first if need be.
    fn open_folder(self: &Rc<Self>, folder: Folder) {
        let dir = crate::paths::models().join(folder.dirs()[0]);
        let made = std::fs::create_dir_all(&dir).map_err(|e| e.to_string());
        let context = WidgetExt::display(&self.window).app_launch_context();
        let opened = made.and_then(|()| gio::AppInfo::launch_default_for_uri(&gio::File::for_path(&dir).uri(), Some(&context)).map_err(|e| e.to_string()));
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

    /// The LoRAs that fit this mode, then any bloom can't place.
    fn fill_lora_menu(self: &Rc<Self>, list: &gtk::ListBox) {
        list.remove_all();
        let (mode, lib) = (self.mode.get(), self.lib.borrow());
        let used: Vec<String> = self.draft().loras.into_iter().map(|l| l.name).collect();
        let fits = |f: Family| lib.style_loras().filter(move |e| if f == Family::Other { e.family == f } else { e.family.fits(mode) });
        let ours = if mode == Mode::Moss { Family::Moss } else { Family::Krea };
        for e in fits(ours).chain(fits(Family::Other)).filter(|e| !used.contains(&e.name)) {
            let label = gtk::Label::builder().label(e.title()).xalign(0.0).build();
            let row = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(4).margin_bottom(4).build();
            row.append(&label);
            if e.family == Family::Other {
                row.append(&gtk::Label::builder().label("May not fit this model").xalign(0.0).css_classes(["note"]).build());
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

    // ---- wiring --------------------------------------------------------------------------

    fn wire_header(self: &Rc<Self>) {
        for (n, b) in self.modes.iter().enumerate() {
            b.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
                app.save_session();
                app.open_mode(Mode::ALL[n]);
            }));
        }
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
        {
            let s = self.engine.settings.lock().unwrap();
            folder.set_label(&s.outputs.display().to_string());
            args.set_text(&s.comfy_args);
        }
        part.append(&label("Images are saved in"));
        part.append(&folder);
        let fonts = installed_fonts(&self.window);
        let names: Vec<&str> = std::iter::once("Same as the desktop").chain(fonts.iter().copied()).collect();
        let font = gtk::DropDown::from_strings(&names);
        font.update_property(&[gtk::accessible::Property::Label("Font")]);
        let now = self.engine.settings.lock().unwrap().font.clone();
        font.set_selected(fonts.iter().position(|f| *f == now).map_or(0, |n| n as u32 + 1));
        font.connect_selected_notify(glib::clone!(#[strong(rename_to = app)] self, move |d| {
            let name = d.selected().checked_sub(1).and_then(|n| fonts.get(n as usize)).copied().unwrap_or_default();
            use_font(name);
            app.engine.settings.lock().unwrap().font = name.into();
        }));
        part.append(&label("Font"));
        part.append(&font);
        part.append(&label("Extra ComfyUI arguments, used from the next image"));
        part.append(&args);
        let menu = gtk::Popover::builder().child(&part).build();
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
                app.edit(|r| r.prompt = text.into())
            });
        }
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
                app.edit(|r| r.model = m);
            }
        });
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
                r.edit.match_source = on;
                if let (true, Some(s)) = (on, r.sources.first()) {
                    (r.width, r.height) = size_like(s);
                }
            })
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

        for (slot, how) in [(&b.first, Use::Source(0)), (&b.second, Use::Source(1)), (&b.start, Use::Start)] {
            self.wire_slot(slot, how);
        }

        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        let search = gtk::SearchEntry::builder().placeholder_text("Find a LoRA").build();
        list.set_placeholder(Some(&gtk::Label::builder().label("No LoRAs for this model yet. Get some from Models, or drop a file here").wrap(true).max_width_chars(30).css_classes(["note"]).build()));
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
        on!(b.stop, connect_clicked, |app, _b| app.engine.cancel_all());
    }

    fn wire_slot(self: &Rc<Self>, slot: &Slot, how: Use) {
        slot.button.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| app.choose_image(how)));
        slot.button.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, how))));
        slot.clear.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            let n = if let Use::Source(n) = how { n } else { 0 };
            app.set_draft(|r| drop_at(&mut r.sources, n));
        }));
    }

    fn wire_booth(self: &Rc<Self>) {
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
                app.engine.enqueue(r);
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
                app.engine.enqueue(r);
            }
        });
        fn give(app: &Rc<App>, how: Use) {
            if let Some(p) = app.shown_path() {
                app.take(Some(Dropped::Files(vec![p])), how);
            }
        }
        add("edit", |app| give(app, Use::Source(0)));
        add("second", |app| give(app, Use::Source(1)));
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
            app.engine.enqueue(r);
        }));
        self.window.add_action(&rerun);
    }

    fn wire_drops(self: &Rc<Self>) {
        for (label, how) in [("Edit it", Use::Source(0)), ("Start from it", Use::Start), ("Trace boxes over it", Use::Trace), ("Reuse its settings", Use::Reuse)] {
            let zone = gtk::Label::builder().label(label).css_classes(["zone"]).build();
            zone.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, how))));
            self.zones.append(&zone);
        }
        // Anywhere else: model files join the library, images go where this bench wants them.
        self.window.add_controller(drop::target(glib::clone!(#[strong(rename_to = app)] self, move |d| app.take(d, Use::Auto))));
        // The choices appear only while something is being dragged over the window.
        let over = gtk::DropControllerMotion::new();
        over.connect_contains_pointer_notify(glib::clone!(#[strong(rename_to = app)] self, move |c| {
            let useful = c.drop().is_some_and(|d| drop::wanted(d.formats()).is_some());
            app.zones.set_visible(c.contains_pointer() && useful);
        }));
        self.window.add_controller(over);
    }

    fn wire_keys(self: &Rc<Self>, gtk_app: &gtk::Application) {
        gtk_app.set_accels_for_action("win.generate", &["<Ctrl>Return", "<Ctrl>KP_Enter"]);
        let paste = gtk::EventControllerKey::new();
        paste.set_propagation_phase(gtk::PropagationPhase::Capture);
        paste.connect_key_pressed(glib::clone!(#[strong(rename_to = app)] self, move |_, key, _, mods| {
            if !mods.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::v => app.paste(),
                gdk::Key::_1 | gdk::Key::_2 | gdk::Key::_3 => {
                    app.open_mode(Mode::ALL[(key.to_unicode().unwrap_or('1') as usize) - '1' as usize]);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        }));
        self.window.add_controller(paste);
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
            let on_image = focus.is_some_and(|f| f.is_ancestor(&app.strip.root) || f == *app.viewer.upcast_ref::<gtk::Widget>());
            match key {
                gdk::Key::Escape if app.running.get().is_some() => app.engine.cancel_all(),
                gdk::Key::Left if on_image => app.strip.step(-1),
                gdk::Key::Right if on_image => app.strip.step(1),
                gdk::Key::Delete if on_image => app.trash(),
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

    /// Pastes an image or copied files, unless a field has the keyboard: then the paste is the field's.
    fn paste(self: &Rc<Self>) -> glib::Propagation {
        let clip = self.window.clipboard();
        let Some(kind) = drop::wanted(clip.formats()) else {
            return glib::Propagation::Proceed;
        };
        if self.typing() {
            if !clip.formats().union_deserialize_types().contains_type(glib::Type::STRING) {
                self.toast("Click outside the text box, then paste to use that image");
            }
            return glib::Propagation::Proceed;
        }
        clip.read_value_async(kind, glib::Priority::DEFAULT, gio::Cancellable::NONE, glib::clone!(#[strong(rename_to = app)] self, move |v| {
            app.take(v.ok().as_ref().and_then(drop::read), Use::Auto);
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
