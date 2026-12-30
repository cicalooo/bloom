//! The real window on a real compositor, checked by structure rather than by eye.
//! Run with: scripts/ui-test
use super::*;
use crate::layout::{Item, Label, Rect};

fn settle(ms: u64) {
    let until = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < until {
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(4));
    }
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    for _ in 0..900 {
        if f() {
            return;
        }
        settle(10);
    }
    panic!("never happened: {what}");
}

/// Every mapped widget as a line of text, and complaints about any that are squashed or cut off.
fn inspect(w: &gtk::Widget, root: &gtk::Widget, depth: usize, dump: &mut String, wrong: &mut Vec<String>) {
    if !w.is_mapped() {
        return;
    }
    let b = w.compute_bounds(root).unwrap();
    let text = match (w.downcast_ref::<gtk::Label>(), w.downcast_ref::<gtk::Button>().and_then(|b| b.label())) {
        (Some(l), _) => l.label().to_string(),
        (_, Some(l)) => l.to_string(),
        _ => String::new(),
    };
    let kind = w.type_().name().trim_start_matches("Gtk");
    if !text.is_empty() || w.is_focusable() || depth < 5 {
        dump.push_str(&format!("{:depth$}{kind} {:.0},{:.0} {:.0}×{:.0} {text}\n", "", b.x(), b.y(), b.width(), b.height()));
    }
    let (min, ..) = w.measure(gtk::Orientation::Horizontal, -1);
    let margins = w.margin_start() + w.margin_end();
    // The insides of sliders and expanders are placed with CSS margins, which bounds leave out.
    let inner = ["Gizmo", "BuiltinIcon"].contains(&kind) || w.parent().is_some_and(|p| p.is::<gtk::Scale>());
    if !inner && (b.width().ceil() as i32) + 1 < min - margins {
        wrong.push(format!("{kind} \"{text}\" is {} wide but needs {}", b.width(), min - margins));
    }
    if let Some(l) = w.downcast_ref::<gtk::Label>()
        && l.is_ellipsized()
        && l.layout().is_ellipsized()
    {
        wrong.push(format!("\"{text}\" is cut short"));
    }
    if b.x() + b.width() > root.width() as f32 + 1.0 {
        wrong.push(format!("{kind} \"{text}\" runs past the right edge"));
    }
    let mut c = w.first_child();
    while let Some(child) = c {
        inspect(&child, root, depth + 1, dump, wrong);
        c = child.next_sibling();
    }
}

trait Cut {
    fn is_ellipsized(&self) -> bool;
}
impl Cut for gtk::Label {
    /// Labels that are meant to shorten, such as file names, are fine.
    fn is_ellipsized(&self) -> bool {
        self.ellipsize() == gtk::pango::EllipsizeMode::None
    }
}

/// A layer only this model has, and how wide it is.
fn layer(m: Model) -> (&'static str, u32) {
    match m {
        Model::Krea => ("txtfusion.projector.weight", 0),
        Model::Moss => ("shared_block_modulation.weight", 0),
        Model::Ideogram => ("ref_latent_proj.weight", 0),
        Model::Flux2 => ("single_blocks.0.linear1.weight", 6144),
        Model::Klein => ("single_blocks.0.linear1.weight", 4096),
        Model::Qwen => ("transformer_blocks.0.img_mlp.gate_up.weight", 4096),
    }
}

fn safetensors(path: &Path, key: &str) {
    tensors(path, (key, 0));
}

fn tensors(path: &Path, (key, width): (&str, u32)) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let json = format!("{{\"{key}\":{{\"shape\":[1,{width}]}}}}");
    std::fs::write(path, [&(json.len() as u64).to_le_bytes()[..], json.as_bytes()].concat()).unwrap();
}

fn picture(path: &Path, w: i32, h: i32) {
    let p = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, w, h).unwrap();
    p.fill(0x88aa66ff);
    p.savev(path, "png", &[]).unwrap();
}

fn every(w: &gtk::Widget, f: &mut impl FnMut(&gtk::Widget)) {
    f(w);
    let mut c = w.first_child();
    while let Some(child) = c {
        every(&child, f);
        c = child.next_sibling();
    }
}

/// The window buttons can be seen, and the title bar is no taller than a usual one.
fn check_title_bar(app: &App) {
    let bar = app.window.titlebar().unwrap();
    let mut seen = 0;
    every(&bar, &mut |w| {
        if w.is::<gtk::Image>() && w.ancestor(gtk::WindowControls::static_type()).is_some() && w.is_mapped() {
            seen += 1;
            assert!(w.color().alpha() > 0.9 && w.color().red() > 0.7, "a window button is drawn in {}", w.color());
            assert!(w.width() >= 14 && w.height() >= 14, "a window button is {}×{}", w.width(), w.height());
        }
    });
    assert_eq!(seen, 3, "window buttons");
    let mut parts = String::new();
    every(&bar, &mut |w| {
        let need = w.measure(gtk::Orientation::Vertical, -1).0;
        if need > 24 {
            parts.push_str(&format!("\n  {} {:?} needs {need}", w.css_name(), w.css_classes()));
        }
    });
    assert!(bar.height() <= 32, "the title bar is {} high{parts}", bar.height());
}

/// Sends a key to the shortcuts that work everywhere in the window.
fn press(app: &App, key: gdk::Key, mods: gdk::ModifierType) {
    let all = app.window.observe_controllers();
    let keys = (0..all.n_items()).filter_map(|n| all.item(n).and_downcast::<gtk::EventControllerKey>()).find(|c| c.propagation_phase() == gtk::PropagationPhase::Capture);
    keys.unwrap().emit_by_name::<bool>("key-pressed", &[&glib::translate::IntoGlib::into_glib(key), &0u32, &mods]);
}

/// The list of waiting images, comparison sheets, and finding images again.
fn queue_and_grids(app: &Rc<App>, home: &Path, made: &Path) {
    let b = &app.bench;
    // A ComfyUI that never answers keeps the first job busy, so the others wait.
    let python = home.join("install/venv/bin/python");
    std::fs::create_dir_all(home.join("install/base")).unwrap();
    std::fs::write(&python, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&python, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    app.open_mode(Mode::Krea);
    app.set_draft(|r| *r = Recipe { prompt: "from the file".into(), seed: 100, loras: vec![LoraUse { name: "my_style.safetensors".into(), strength: 0.8, on: true }], ..Recipe::new(Mode::Krea) });
    b.seed.set_text("100");
    b.count.set_value(4.0);
    b.generate.emit_clicked();
    let seeds = || app.engine.queued().iter().map(|(_, r)| r.seed).collect::<Vec<_>>();
    wait_for("three wait", || app.running.get().is_some() && seeds() == [101, 102, 103]);
    assert!(b.queue.is_visible() && b.queue.label().as_deref() == Some("3 waiting"));
    let press = |row: i32, which: usize| {
        let mut buttons = vec![];
        every(b.queue_list.row_at_index(row).unwrap().upcast_ref(), &mut |w| buttons.extend(w.downcast_ref::<gtk::Button>().cloned()));
        assert!(buttons[which].is_sensitive());
        buttons[which].emit_clicked();
    };
    press(2, 0);
    assert_eq!(seeds(), [101, 103, 102]);
    press(0, 1);
    assert_eq!(seeds(), [103, 101, 102]);
    press(1, 2);
    assert_eq!((seeds(), b.queue.label().as_deref()), (vec![103, 102], Some("2 waiting")));
    b.stop.emit_clicked();
    wait_for("everything stops", || app.running.get().is_none());
    assert!(!b.queue.is_visible() && seeds().is_empty());
    b.count.set_value(1.0);

    // The menu offers what is here, and says how many images that makes.
    let kinds = app.grid_kinds();
    let names: Vec<&str> = kinds.iter().map(|k| k.0.as_str()).collect();
    assert_eq!(names, ["Steps", "Model files", "my_style", "Models"]);
    let labels = |n: usize| kinds[n].1.iter().map(|c| c.label.as_str()).collect::<Vec<_>>();
    assert_eq!((labels(0), labels(1).len()), (vec!["2 steps", "4 steps", "8 steps", "52 steps"], 3));
    // Ideogram still lacks the file that writes its prompts, so it is not offered.
    assert_eq!(labels(3), ["Krea 2, 8 steps", "MOSS, 8 steps", "Flux 2, 8 steps", "Klein, 4 steps", "Qwen, 8 steps"]);
    b.grid.popup();
    settle(300);
    let mut go = None;
    every(b.grid.popover().unwrap().upcast_ref(), &mut |w| go = go.take().or_else(|| w.downcast_ref::<gtk::Button>().filter(|b| b.has_css_class("generate")).cloned()));
    assert_eq!(go.as_ref().unwrap().label().as_deref(), Some("Make 4 images"));
    b.grid.popdown();

    // Two by two, of which one is taken out before it starts.
    let images = app.strip.selection.n_items();
    app.make_grid(&kinds[0].1[..2], &kinds[2].1[2..4]);
    wait_for("the rest wait", || app.engine.waiting() == 3 && app.running.get().is_some());
    let ids: Vec<u64> = std::iter::once(app.running.get().unwrap()).chain(app.engine.queued().into_iter().map(|q| q.0)).collect();
    let same: Vec<_> = app.engine.queued().iter().map(|(_, r)| (r.steps, r.loras[0].strength, r.seed)).collect();
    assert_eq!(same, [(4, 0.5, 100), (2, 0.75, 100), (4, 0.75, 100)]);
    press(0, 2);
    for id in [ids[0], ids[2], ids[3]] {
        app.settle_grid(id, Some(made.into()));
    }
    let newest = || app.strip.selection.item(0).and_downcast::<glib::BoxedAnyObject>().map(|p| p.borrow::<PathBuf>().clone());
    wait_for("the sheet", || newest().is_some_and(|p| p.to_string_lossy().ends_with("-grid.png")));
    let sheet = newest().unwrap();
    assert!(png_meta::read(&sheet).is_some_and(|r| r.prompt == "from the file") && app.grids.borrow().is_empty());
    wait_for("it is shown", || app.shown_path() == Some(sheet.clone()));
    // Stopping drops a comparison that is only half made.
    app.make_grid(&kinds[0].1[..2], &[]);
    b.stop.emit_clicked();
    assert!(app.grids.borrow().is_empty());
    wait_for("everything stops again", || app.running.get().is_none());
    std::fs::write(&python, "").unwrap();
    std::fs::set_permissions(&python, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();

    // Images are found by their settings, and favourites are kept.
    let shown = || app.strip.selection.n_items();
    assert_eq!(shown(), images + 1);
    app.strip.search.set_text("GRID from");
    wait_for("the sheet alone", || shown() == 1);
    app.strip.search.set_text("no such words");
    wait_for("nothing", || shown() == 0);
    assert_eq!(app.shown_path(), Some(sheet.clone()), "a search does not close the open image");
    app.strip.search.set_text("");
    wait_for("all of them", || shown() == images + 1);
    app.star.set_active(true);
    assert_eq!((Settings::load().favourites, app.strip.selected()), (vec![sheet.clone()], Some(sheet.clone())));
    app.strip.only_starred.set_active(true);
    assert_eq!(shown(), 1);
    app.star.set_active(false);
    assert!(shown() == 0 && Settings::load().favourites.is_empty());
    app.strip.only_starred.set_active(false);
    std::fs::remove_file(&sheet).unwrap();
    app.strip.remove(&sheet);
    app.show(made);
    wait_for("the earlier image", || app.shown_path().as_deref() == Some(made));
}

/// Painting over what an edit must leave alone.
fn painting(app: &Rc<App>, home: &Path) {
    let b = &app.bench;
    let small = home.join("small.png");
    let page = || app.booth.visible_child_name().unwrap().to_string();
    let drafts = app.drafts.borrow().clone();
    app.open_mode(Mode::KleinEdit);
    app.set_draft(|r| *r = Recipe::new(Mode::KleinEdit));
    assert!(b.protect.is_visible() && !b.protect.is_sensitive(), "there is nothing to paint on");
    app.take(Some(Dropped::Files(vec![small.clone()])), Use::Auto);
    wait_for("the picture", || app.draft().source(0).is_some());
    b.protect.set_active(true);
    settle(200);
    assert_eq!(page(), "paint");
    let (w, h) = (app.paint.area.width() as f64, app.paint.area.height() as f64);
    assert!((w / h - 800.0 / 592.0).abs() < 0.02, "the picture's own shape, not {w}×{h}");
    let need = app.paint.root.measure(gtk::Orientation::Horizontal, -1).0;
    assert!(need <= 640, "the painting tools need {need} px");
    app.paint.begin(w * 0.25, h * 0.5);
    app.paint.go_to(w * 0.25 + 0.2, h * 0.5);
    app.paint.go_to(w * 0.5, h * 0.5);
    assert!(!app.draft().protects(), "not before the stroke is done");
    app.paint.finish();
    let r = app.draft();
    assert!(r.protects() && b.protect.label().unwrap().ends_with("in use"));
    let points = &r.edit.protect[0].points;
    assert!(points.len() == 2 && (points[0].0 - 2500).abs() < 20 && (points[1].0 - 5000).abs() < 20, "{points:?}");
    app.paint.erase.set_active(true);
    app.paint.begin(w * 0.4, h * 0.5);
    app.paint.finish();
    assert!(app.draft().edit.protect[1].erase);
    // What is tinted is what stays, whichever way round.
    let tint = |x: f64| {
        let mut s = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 200, 100).unwrap();
        app.paint.draw(&gtk::cairo::Context::new(&s).unwrap(), (200.0, 100.0)).unwrap();
        let stride = s.stride() as usize;
        s.data().unwrap()[50 * stride + (x * 200.0) as usize * 4 + 3] > 0
    };
    assert_eq!([0.3, 0.4, 0.8].map(tint), [true, false, false]);
    app.paint.rest.set_active(true);
    assert_eq!([0.3, 0.4, 0.8].map(tint), [false, true, true]);
    assert!(app.draft().edit.protect_rest);
    app.paint.undo.emit_clicked();
    assert_eq!(app.draft().edit.protect.len(), 1);
    // It goes with the picture it was painted on, and needs a result of that shape.
    b.match_source.set_active(false);
    assert!(!b.protect.is_sensitive() && page() != "paint" && !app.draft().protects());
    b.match_source.set_active(true);
    assert!(app.draft().protects());
    b.pictures[0].clear.emit_clicked();
    assert!(app.draft().edit.protect.is_empty() && !b.protect.is_sensitive());

    // Qwen has two canvases for one picture, and shows one at a time.
    app.open_mode(Mode::QwenEdit);
    app.set_draft(|r| *r = Recipe::new(Mode::QwenEdit));
    app.take(Some(Dropped::Files(vec![small])), Use::Auto);
    wait_for("the picture", || app.draft().source(0).is_some());
    b.protect.set_active(true);
    b.draw_boxes.set_active(true);
    assert!(page() == "boxes" && !b.protect.is_active());
    b.protect.set_active(true);
    assert!(page() == "paint" && !b.draw_boxes.is_active());
    b.transparent.set_active(true);
    assert!(!b.protect.is_active() && !b.protect.is_sensitive(), "a transparent result has nothing behind it");
    app.open_mode(Mode::Klein);
    assert!(!b.protect.is_visible());
    app.drafts.replace(drafts);
    app.open_mode(Mode::Krea);
}

/// The history switch, the images folder, and what each reset clears and keeps.
fn history_and_resets(app: &Rc<App>, home: &Path) {
    let out = home.join("cleared");
    let day = out.join("2026-01-02");
    let put = |name: &str, bloom: bool| {
        let path = day.join(name);
        std::fs::create_dir_all(&day).unwrap();
        picture(&path, 64, 48);
        if bloom {
            let png = png_meta::embed(&std::fs::read(&path).unwrap(), &Recipe::new(Mode::Krea)).unwrap();
            std::fs::write(&path, png).unwrap();
        }
        path
    };
    let reset = |all: bool| {
        let app = app.clone();
        let images = strip::made(&out);
        glib::MainContext::default().block_on(async move { app.reset(images, all).await });
    };
    app.models_button.set_active(false);
    app.engine.settings.lock().unwrap().outputs = out.clone();

    app.history.set_active(false);
    assert!(!app.strip.root.is_visible() && !Settings::load().history);
    app.history.set_active(true);
    assert!(app.strip.root.is_visible() && Settings::load().history);
    app.models_button.set_active(true);
    assert!(!app.history.is_sensitive());
    app.models_button.set_active(false);
    let _ = std::fs::remove_file(home.join("opened"));
    WidgetExt::activate_action(&app.window, "win.outputs", None).unwrap();
    wait_for("the images folder opens", || std::fs::read_to_string(home.join("opened")).is_ok_and(|s| s.trim().ends_with("/cleared")));

    // Partial: bloom's images go, someone else's picture and every setting stay.
    let (mine, theirs) = (put("10-00-00-1.png", true), put("holiday.png", false));
    let kept = home.join("small.png");
    app.load_history();
    wait_for("the history", || app.strip.selection.n_items() == 2);
    app.engine.settings.lock().unwrap().comfy_args = "--lowvram".into();
    app.open_mode(Mode::KleinEdit);
    let source = |p: &Path| Source { path: p.into(), width: 64, height: 48 };
    app.set_draft(|r| {
        *r = Recipe { prompt: "keep me".into(), ..Recipe::new(Mode::KleinEdit) };
        r.sources = vec![source(&mine), source(&kept)];
    });
    let answer = |all: bool, button: &str| {
        app.ask_reset(all);
        let find = || {
            let mut found = None;
            for w in gtk::Window::list_toplevels().into_iter().filter(|w| *w != *app.window.upcast_ref::<gtk::Widget>() && w.is_visible()) {
                every(&w, &mut |w| found = found.take().or_else(|| w.downcast_ref::<gtk::Button>().filter(|b| b.label().as_deref() == Some(button)).cloned()));
            }
            found
        };
        wait_for("the question", || find().is_some());
        find().unwrap().emit_clicked();
        wait_for("the question closes", || find().is_none());
    };
    answer(false, "Cancel");
    settle(200);
    assert!(mine.exists() && theirs.exists(), "Cancel cleared something");
    answer(false, "Partial reset");
    wait_for("the image is cleared", || !mine.exists() && app.toast_text.label().starts_with("Moved"));
    assert!(theirs.exists());
    let trashed = home.join("XDG_DATA_HOME/Trash/files/10-00-00-1.png");
    assert!(trashed.exists(), "cleared images can be brought back");
    assert_eq!((app.mode(), app.draft().prompt.as_str()), (Mode::KleinEdit, "keep me"));
    assert_eq!(app.draft().sources, [Source::default(), source(&kept)], "a cleared picture leaves the prompt that used it, and the other keeps its slot");
    assert_eq!((Settings::load().comfy_args.as_str(), Settings::load().outputs), ("--lowvram", out.clone()));
    assert_eq!(app.toast_text.label(), "Moved 1 image to the trash");

    // Factory: everything back to the start, except model files.
    std::fs::remove_file(&theirs).unwrap();
    put("11-00-00-2.png", true);
    app.engine.settings.lock().unwrap().extra_models.push(home.join("elsewhere"));
    app.history.set_active(false);
    let models = app.lib.borrow().entries.len();
    let copies = home.join("install/inputs");
    assert!(models > 0 && copies.read_dir().unwrap().next().is_some());
    let sent = worker::uploads().join("bloom-0.png");
    std::fs::create_dir_all(sent.parent().unwrap()).unwrap();
    std::fs::write(&sent, "x").unwrap();
    reset(true);
    wait_for("the library again", || app.lib.borrow().entries.len() == models);
    assert!(!day.exists() && !copies.exists(), "empty folders go too");
    assert!(sent.starts_with(home) && !sent.exists() && sent.parent().unwrap().exists(), "what ComfyUI was sent is cleared, its folder stays");
    let s = Settings::load();
    assert_eq!((s.comfy_args.as_str(), s.extra_models.len(), s.history, s.mode), ("", 0, true, 0));
    assert_eq!(s.outputs, Settings::default().outputs);
    assert!(Mode::ALL.iter().zip(&s.drafts).all(|(m, d)| *d == Recipe::new(*m)), "every bench starts over");
    assert!(app.mode() == Mode::Krea && app.strip.root.is_visible() && app.bench.text(Mode::Krea).is_empty());
    app.open_mode(Mode::KleinEdit);
    assert!(app.bench.text(Mode::KleinEdit).is_empty());

    // Settings shows what is true now, not what it showed before.
    app.settings_menu.popup();
    settle(200);
    let mut said = vec![];
    every(app.settings_menu.popover().unwrap().upcast_ref(), &mut |w| {
        said.extend(w.downcast_ref::<gtk::Button>().and_then(|b| b.label()).map(String::from));
        said.extend(w.downcast_ref::<gtk::Label>().map(|l| l.label().into()));
    });
    app.settings_menu.popdown();
    settle(100);
    assert!(said.contains(&s.outputs.display().to_string()) && said.contains(&"Partial reset".into()) && said.contains(&"Factory reset".into()), "{said:?}");
    assert!(said.contains(&format!("bloom {}", env!("CARGO_PKG_VERSION"))), "{said:?}");
}

/// The model and mode rows, and what is particular to the newer models.
fn models_and_modes(app: &Rc<App>, home: &Path) {
    let (ctrl, alt) = (gdk::ModifierType::CONTROL_MASK, gdk::ModifierType::ALT_MASK);
    let b = &app.bench;
    let small = home.join("small.png");
    let drop = |files: Vec<PathBuf>, how| app.take(Some(Dropped::Files(files)), how);
    let sources = |n: usize| wait_for("the images", || app.draft().sources.len() == n);
    for m in Mode::ALL {
        app.open_mode(m);
        app.set_draft(|r| *r = Recipe::new(m));
        b.draw_boxes.set_active(false);
    }

    // An empty bench takes the prompt and picture along; one in use keeps its own.
    app.open_mode(Mode::Krea);
    b.buffers[Mode::Krea as usize].set_text("an old boat");
    drop(vec![small.clone()], Use::Auto);
    sources(1);
    press(app, gdk::Key::_3, ctrl);
    assert_eq!((app.mode(), app.draft().prompt.as_str(), app.draft().sources.len()), (Mode::Ideogram, "an old boat", 1));
    b.buffers[Mode::Ideogram as usize].set_text("a new boat");
    app.tabs[Model::Krea as usize].emit_clicked();
    assert_eq!((app.mode(), app.draft().prompt.as_str()), (Mode::Krea, "an old boat"));

    // The mode row offers what the model can do, and switching model keeps the mode where it can.
    let offered = || b.tasks.iter().filter(|t| t.is_visible()).count();
    assert_eq!((offered(), b.task_row.is_visible()), (2, true));
    press(app, gdk::Key::_3, alt);
    assert_eq!(app.mode(), Mode::Krea, "Krea 2 has no Upscale");
    press(app, gdk::Key::_2, alt);
    assert!(app.mode() == Mode::Edit && b.tasks[1].is_active() && b.adapter_part.is_visible());
    press(app, gdk::Key::_5, ctrl);
    assert!(app.mode() == Mode::KleinEdit && !b.adapter_part.is_visible() && b.convert_row.is_visible());
    press(app, gdk::Key::_2, ctrl);
    assert!(app.mode() == Mode::Moss && !b.task_row.is_visible());

    // Every mode can run with its files here, and blocks only on what it lacks.
    for name in [crate::recipe::MAGIC_LORA, crate::recipe::UPSCALE_LORA, crate::recipe::RESTORE_LORA, "krea2_identity_edit_v1_2.safetensors"] {
        safetensors(&home.join("install/models/loras").join(name), "x.lora_A");
    }
    app.rescan(false);
    wait_for("the task LoRAs", || app.lib.borrow().find(Folder::Loras, "krea2_identity_edit_v1_2.safetensors").is_some());
    for m in Mode::ALL {
        app.open_mode(m);
        app.set_draft(|r| *r = Recipe::new(m));
        assert!(matches!(app.next(), Next::Blocked(_)), "{m:?}: {:?}", app.next());
        let row = |n| b.tuning.child_at(1, n).unwrap().is_visible();
        assert_eq!((row(1), row(3)), (m.model() != Model::Ideogram, matches!(m.model(), Model::Krea | Model::Moss)), "{m:?}");
        assert_eq!(b.steps_part.is_visible(), m != Mode::IdeogramUpscale);
    }
    app.open_mode(Mode::Klein);
    app.set_draft(|r| r.set_speed(&speeds(Mode::Klein)[1]));
    assert!(WidgetExt::is_visible(&b.negative));
    app.open_mode(Mode::Flux2);
    assert!(app.draft().cfg > 1.0 && !WidgetExt::is_visible(&b.negative), "Flux 2's number is guidance");

    // Drops go where the bench wants them.
    drop(vec![small.clone()], Use::Auto);
    sources(1);
    assert_eq!(app.mode(), Mode::Flux2);
    press(app, gdk::Key::_2, alt);
    drop(vec![small.clone(), small.clone()], Use::Auto);
    sources(2);
    assert_eq!((app.mode(), app.draft().width, app.draft().height), (Mode::Flux2Edit, 800, 592));

    // A finished picture goes to the open model's Edit, or to Krea 2's from MOSS, and to Upscale.
    let act = |name: &str| WidgetExt::activate_action(&app.window, name, None).unwrap();
    act("win.edit");
    settle(200);
    assert_eq!(app.mode(), Mode::Flux2Edit);
    app.open_mode(Mode::Moss);
    act("win.edit");
    wait_for("Krea 2's Edit", || app.mode() == Mode::Edit);
    act("win.upscale");
    wait_for("Upscale", || app.mode() == Mode::IdeogramUpscale && app.draft().sources.len() == 1);
    assert_eq!((app.next(), b.generate_label.label().as_str()), (Next::Generate, "Upscale"));
    drop(vec![small.clone()], Use::Auto);
    wait_for("the other picture", || app.draft().sources[0].width == 800);
    let four = app.draft().width;
    b.upscale_to.set_selected(1);
    assert!(app.draft().width > four && app.draft().upscale.megapixels == 8.0);
    assert!(b.upscale_note.label().starts_with("800 × 600 becomes ") && !b.words.is_visible() && !b.pictures[1].root.is_visible());
    act("win.edit");
    wait_for("Ideogram's Edit", || app.mode() == Mode::IdeogramEdit);
    assert!(app.draft().snaps_back() && app.draft().writes_caption() && b.magic.is_visible());
    b.match_source.set_active(false);
    assert!(!app.draft().snaps_back() && !b.snapback.is_sensitive());
    b.match_source.set_active(true);

    let real = styles::real_lora(Model::Klein).unwrap().0;
    // Convert writes into the prompt, one Ctrl+Z takes it back, and the wording always goes first.
    app.open_mode(Mode::KleinEdit);
    app.set_draft(|r| *r = Recipe::new(Mode::KleinEdit));
    drop(vec![small.clone()], Use::Auto);
    sources(1);
    let words = &b.buffers[Mode::KleinEdit as usize];
    words.set_text("Keep the red scarf.");
    b.convert.set_selected(1);
    assert_eq!(app.draft().prompt, styles::convert("Keep the red scarf.", CONVERSIONS[0].text));
    assert_eq!(b.text(Mode::KleinEdit), app.draft().prompt);
    words.undo();
    assert_eq!((app.draft().prompt.as_str(), b.convert.selected()), ("Keep the red scarf.", 0));
    words.redo();
    assert!(b.real_row.is_visible() && b.real[0].is_active() && app.draft().loras.is_empty() && app.next() == Next::Generate);
    b.real[1].emit_clicked();
    assert!(matches!(app.next(), Next::Download(f) if f.len() == 1 && f[0].name() == real), "offered once it is chosen");
    b.real[0].emit_clicked();
    assert!(app.draft().loras.is_empty() && app.next() == Next::Generate);
    tensors(&home.join("install/models/loras/klein").join(real), ("diffusion_model.double_blocks.0.img_attn.qkv.lora_A.weight", 4096));
    app.rescan(false);
    wait_for("the LoRA", || app.lib.borrow().find(Folder::Loras, real).is_some());
    b.convert.set_selected(2);
    assert!(b.real[0].is_active() && app.draft().loras.is_empty(), "having the LoRA does not turn it on");
    b.real[1].emit_clicked();
    let used = app.draft().loras;
    assert_eq!((used.len(), used[0].name.as_str(), used[0].strength, app.next()), (1, format!("klein/{real}").as_str(), 1.0, Next::Generate));
    b.convert.set_selected(4);
    assert!(app.draft().loras.is_empty() && !b.real_row.is_visible());
    words.set_text("");
    assert_eq!(b.convert.selected(), 0);

    // Ideogram's boxes: its own background line, no caption writer, and there and back to MOSS.
    app.open_mode(Mode::Ideogram);
    app.set_draft(|r| *r = Recipe::new(Mode::Ideogram));
    assert!(b.magic.is_sensitive() && !WidgetExt::is_visible(&b.background));
    let boxed = r#"{"high_level_description":"a boat","compositional_deconstruction":{"background":"fog","elements":[{"type":"obj","bbox":[100,200,500,600],"desc":"a hull"}]}}"#;
    app.read_layout(boxed).unwrap();
    assert!(!b.magic.is_sensitive() && WidgetExt::is_visible(&b.background) && b.background.text() == "fog" && !app.draft().writes_caption());
    b.background.set_text("thick fog");
    app.canvas.select(Some(0));
    app.canvas.key(gdk::Key::Right, gdk::ModifierType::empty());
    assert_eq!(app.draft().layout.background, "thick fog", "moving a box must not bring the old background back");
    assert!(app.draft().model_prompt().contains("thick fog"));
    let moved = app.draft().layout.items;
    act("win.boxes-send");
    assert!(app.mode() == Mode::Moss && app.draft().layout.items == moved && app.draft().prompt == "a boat" && !WidgetExt::is_visible(&b.background));
    assert_eq!(app.booth.visible_child_name().as_deref(), Some("boxes"));
    act("win.boxes-send");
    assert!(app.mode() == Mode::Ideogram && app.draft().layout.items == moved);
    drop(vec![small.clone()], Use::Auto);
    settle(200);
    assert!(app.draft().sources.is_empty(), "with boxes on show, a drop is for tracing");
    b.draw_boxes.set_active(false);
    drop(vec![small], Use::Auto);
    sources(1);

    qwen(app, home);

    app.running.set(Some(9));
    app.on_event(Event::Writing { id: 9, on: true });
    assert_eq!(b.status.label(), "Writing the prompt");
    app.running.set(None);
}

/// What only Qwen has: more pictures, cut-outs, new space around a picture, areas marked on it, and restoring.
fn qwen(app: &Rc<App>, home: &Path) {
    let b = &app.bench;
    let small = home.join("small.png");
    let drop = |files: Vec<PathBuf>, how| app.take(Some(Dropped::Files(files)), how);
    let sources = |n: usize| wait_for("the images", || app.draft().sources.len() == n);
    let slots = || b.pictures.iter().filter(|s| s.root.is_visible()).count();
    press(app, gdk::Key::_6, gdk::ModifierType::CONTROL_MASK);
    assert_eq!(app.mode().model(), Model::Qwen);

    app.open_mode(Mode::QwenEdit);
    app.set_draft(|r| *r = Recipe::new(Mode::QwenEdit));
    assert!(slots() == 2 && !b.boxes_part.is_visible() && b.hold_still.is_visible());
    drop(vec![small.clone(); 4], Use::Auto);
    sources(4);
    assert_eq!(slots(), 5, "the next empty slot appears");
    drop(vec![small.clone(); 9], Use::Auto);
    sources(10);
    settle(200);
    assert_eq!((slots(), app.draft().sources.len()), (10, 10));
    app.open_mode(Mode::KleinEdit);
    app.set_draft(|r| *r = Recipe::new(Mode::KleinEdit));
    app.open_mode(Mode::QwenEdit);
    app.open_model(Model::Klein);
    assert_eq!((app.mode(), app.draft().sources.len(), slots()), (Mode::KleinEdit, 2, 2), "Klein takes two");

    app.open_mode(Mode::QwenEdit);
    assert!(matches!(app.next(), Next::Blocked(_)));
    b.transparent.set_active(true);
    assert_eq!(app.next(), Next::Generate, "cutting out needs no prompt");

    // Extend takes over from Same size, asks for its LoRA, then for room.
    b.extend.set_active(true);
    let r = app.draft();
    assert!(r.extends() && b.extend.is_active() && !b.match_source.is_active() && !b.transparent.is_sensitive() && !b.boxes_part.is_visible());
    let lora = crate::recipe::EXTEND_TURBO;
    assert!(matches!(app.next(), Next::Download(f) if f.len() == 1 && f[0].name() == lora));
    safetensors(&home.join("install/models/loras").join(lora), "x.lora_A");
    app.rescan(false);
    wait_for("the LoRA", || app.lib.borrow().find(Folder::Loras, lora).is_some());
    app.set_draft(|_| {});
    assert!(matches!(app.next(), Next::Blocked(why) if why.contains("make room")), "{:?}", app.next());
    b.area.set_selected(1);
    b.shape.set_selected(9);
    let r = app.draft();
    assert_eq!((r.width, r.height, r.inset(), app.next()), (1344, 768, Some((800, 600)), Next::Generate));
    assert!(b.extend_note.is_visible() && b.extend_note.label().contains("800 × 600, 47%"), "{}", b.extend_note.label());
    b.match_source.set_active(true);
    let r = app.draft();
    assert_eq!((r.edit.extend, b.extend.is_active(), r.width, r.height), (false, false, 800, 576));

    // Areas are drawn on the picture, each with its own words, and leave with it.
    b.draw_boxes.set_active(true);
    assert!(app.canvas.marks() && app.booth.visible_child_name().as_deref() == Some("boxes") && !app.canvas.fade.is_mapped());
    let area = |caption: &str, x0| Item { caption: caption.into(), rect: Rect { x0, y0: 64, x1: x0 + 128, y1: 256 }, ..Item::default() };
    app.canvas.change(canvas::Change::List, |l| l.items = vec![area("a red hat", 64), area("", 320)]);
    assert!(matches!(app.next(), Next::Blocked(why) if why.contains("each area")), "{:?}", app.next());
    app.canvas.write(1, |i| i.caption = "no glasses".into());
    app.canvas.select(Some(1));
    app.canvas.key(gdk::Key::_3, gdk::ModifierType::empty());
    let r = app.draft();
    assert_eq!((app.next(), r.layout.items[1].label), (Next::Generate, Label::Object), "areas have no type");
    assert!(r.model_prompt().contains("outlined in red: a red hat. In the area outlined in blue: no glasses."), "{}", r.model_prompt());
    settle(100);
    assert!(b.boxes.row_at_index(1).is_some());
    every(b.boxes.upcast_ref(), &mut |w| assert!(!(w.is::<gtk::DropDown>() && w.is_mapped()), "areas have no type to pick"));
    drop(vec![home.join("raw.png")], Use::Source(0));
    wait_for("the other picture", || app.draft().sources[0].width == 512);
    assert!(app.draft().layout.items.is_empty() && app.draft().sources.len() == 10);
    b.draw_boxes.set_active(false);

    // The second way to a photo is Qwen's own LoRA, at its author's strength.
    b.convert.set_selected(1);
    assert!(b.real_row.is_visible() && app.draft().loras.is_empty());
    b.real[1].emit_clicked();
    assert_eq!((app.draft().loras[0].name.as_str(), app.draft().loras[0].strength), styles::real_lora(Model::Qwen).unwrap());
    b.real[0].emit_clicked();

    WidgetExt::activate_action(&app.window, "win.upscale", None).unwrap();
    wait_for("Qwen's own Upscale", || app.mode() == Mode::QwenUpscale && app.draft().sources.len() == 1);
    let r = app.draft();
    assert!(b.old_print.is_visible() && !b.upscale_to.is_mapped() && r.width.is_multiple_of(32) && r.width * r.height > 1_900_000);
    b.old_print.set_active(true);
    assert!(app.draft().model_prompt().starts_with("Restore the old photo") && app.next() == Next::Generate);

    // A see-through image shows a checkerboard, on both sides of the compare line.
    let clear = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 400, 400).unwrap();
    clear.fill(0);
    clear.savev(home.join("clear.png"), "png", &[]).unwrap();
    let clear = gdk::Texture::from_filename(home.join("clear.png")).unwrap();
    app.display(Some(clear.clone()), Some(clear));
    app.viewer.compare(true);
    settle(200);
    let (w, h) = (app.viewer.width(), app.viewer.height());
    let shot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&app.viewer)).snapshot(&shot, w as f64, h as f64);
    let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, w, h).unwrap();
    shot.to_node().unwrap().draw(&gtk::cairo::Context::new(&surface).unwrap());
    let stride = surface.stride() as usize;
    let pixels = surface.data().unwrap();
    for quarter in [w / 2 - 60, w / 2 + 40] {
        let greys: std::collections::BTreeSet<u8> = (0..32).map(|n| pixels[(h / 2) as usize * stride + (quarter + n) as usize * 4]).collect();
        assert!(greys.contains(&51) && greys.contains(&71), "{greys:?}");
    }
    std::mem::drop(pixels);
    app.display(None, None);
}

#[test]
#[ignore = "needs a display, run scripts/ui-test"]
fn the_whole_window() {
    let home = std::env::temp_dir().join(format!("bloom-ui-{}", std::process::id()));
    std::fs::create_dir_all(home.join("install")).unwrap();
    // SAFETY: nothing else is running in this process yet.
    unsafe {
        std::env::set_var("BLOOM_HOME", home.join("install"));
        std::env::remove_var("XDG_CURRENT_DESKTOP");
        // A factory reset goes back to the default Pictures folder, which must not be the real one.
        std::env::set_var("HOME", &home);
        for k in ["XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME"] {
            std::env::set_var(k, home.join(k));
        }
    }
    // Stands in for the file manager, so opening a folder can be checked without one appearing.
    std::fs::write(home.join("files.sh"), format!("echo \"$1\" > '{}'\n", home.join("opened").display())).unwrap();
    let apps = home.join("XDG_DATA_HOME/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::create_dir_all(home.join("XDG_CONFIG_HOME")).unwrap();
    std::fs::write(apps.join("files.desktop"), format!("[Desktop Entry]\nType=Application\nName=Files\nExec=/bin/sh {} %u\nMimeType=inode/directory;\n", home.join("files.sh").display())).unwrap();
    std::fs::write(home.join("XDG_CONFIG_HOME/mimeapps.list"), "[Default Applications]\ninode/directory=files.desktop\n").unwrap();
    std::fs::write(home.join("XDG_CONFIG_HOME/user-dirs.dirs"), "XDG_PICTURES_DIR=\"$HOME/Pictures\"\n").unwrap();
    assert!(Settings::default().outputs.starts_with(&home), "the tests would reach real pictures in {}", Settings::default().outputs.display());
    gtk::init().unwrap();
    let css: Rc<RefCell<Vec<String>>> = Rc::default();
    load_look(glib::clone!(#[strong] css, move |e| css.borrow_mut().push(e)));
    assert!(css.borrow().is_empty(), "{:?}", css.borrow());

    let gtk_app = gtk::Application::builder().application_id("io.github.cicalooo.bloom.test").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    gtk_app.register(gio::Cancellable::NONE).unwrap();
    let app = App::new(&gtk_app, Settings { outputs: home.join("out"), ..Settings::default() });
    app.window.present();
    settle(400);
    // Whatever is installed is offered, and picking one changes the window at once.
    let family = |w: &gtk::Widget| w.pango_context().font_description().and_then(|d| d.family().map(|f| f.to_string())).unwrap_or_default();
    let (desktop, fonts) = (family(app.bench.prompt.upcast_ref()), installed_fonts(&app.window));
    for name in &fonts {
        use_font(name);
        settle(50);
        assert!(family(app.bench.prompt.upcast_ref()).starts_with(name), "{} is not {name}", family(app.bench.prompt.upcast_ref()));
    }
    use_font("\"; } * { color: red");
    settle(50);
    assert_eq!(family(app.bench.prompt.upcast_ref()), desktop);
    println!("desktop font {desktop}, offered {fonts:?}");
    // The Font list in Settings does the same, and is remembered once Settings closes.
    let menu = app.settings_menu.popover().unwrap();
    let mut list = None;
    every(menu.upcast_ref(), &mut |w| {
        if let Some(d) = w.downcast_ref::<gtk::DropDown>() {
            if d.model().and_downcast::<gtk::StringList>().is_some_and(|m| m.string(0).as_deref() == Some("Same as the desktop")) {
                list = Some(d.clone());
            }
        }
    });
    let list = list.expect("a font list in Settings");
    for (at, name) in [(1, fonts[0]), (0, "")] {
        app.settings_menu.popup();
        settle(200);
        list.set_selected(at);
        settle(50);
        assert!(family(app.bench.prompt.upcast_ref()).starts_with(if at == 0 { &desktop } else { name }));
        app.settings_menu.popdown();
        settle(300);
        assert_eq!(Settings::load().font, name);
    }

    // The main button walks through setup, then downloads, then a prompt, then Generate.
    assert_eq!(app.next(), Next::SetUp);
    std::fs::create_dir_all(home.join("install/venv/bin")).unwrap();
    std::fs::write(home.join("install/venv/bin/python"), "").unwrap();
    let (file, done) = worker::stamp();
    assert!(file.starts_with(&home));
    std::fs::write(file, done).unwrap();
    assert!(matches!(app.next(), Next::Download(f) if f.len() == 3));
    app.on_event(Event::Download { file: "krea2_turbo_int8_convrot.safetensors".into(), state: Download::Progress(5, 10) });
    assert!(matches!(app.next(), Next::Downloading(5, _)));
    app.on_event(Event::Download { file: "krea2_turbo_int8_convrot.safetensors".into(), state: Download::Failed("No network".into()) });
    assert_eq!(app.bench.status.label(), "No network");
    let models = home.join("install/models");
    for mode in Mode::ALL {
        for s in speeds(mode) {
            tensors(&models.join("diffusion_models").join(s.model), layer(mode.model()));
            if let Some(l) = s.lora {
                safetensors(&models.join("loras").join(l), "x.lora_A");
            }
        }
        safetensors(&models.join("text_encoders").join(mode.model().text_encoder()), "model.layers.0");
        safetensors(&models.join("vae").join(mode.model().vae()), "decoder.");
    }
    app.rescan(false);
    wait_for("the library is read", || matches!(app.next(), Next::Blocked(_)));
    app.bench.buffers[0].set_text("tulips in rain");
    assert_eq!((app.next(), app.draft().prompt.as_str()), (Next::Generate, "tulips in rain"));
    wait_for("typing is saved by itself", || Settings::load().drafts.first().is_some_and(|r| r.prompt == "tulips in rain"));

    // A dropped LoRA is filed, listed and usable.
    let lora = home.join("my_style.safetensors");
    safetensors(&lora, "diffusion_model.blocks.0.attn.gate.lora_down.weight");
    app.take(Some(Dropped::Files(vec![lora])), Use::Auto);
    wait_for("the LoRA is in the library", || app.lib.borrow().find(Folder::Loras, "my_style.safetensors").is_some());
    let list = gtk::ListBox::new();
    app.fill_lora_menu(&list);
    assert_eq!(list.row_at_index(0).unwrap().widget_name(), "my_style.safetensors");
    let count = |folder| app.lib.borrow().entries.iter().filter(|e| e.folder == folder).count();
    assert_eq!(list.observe_children().n_items() as usize, count(Folder::Loras), "a LoRA is missing from the list");
    app.set_draft(|r| r.loras.push(LoraUse { name: "my_style.safetensors".into(), strength: 0.8, on: true }));
    assert_eq!(app.next(), Next::Generate);

    // Files copied in by hand turn up on their own, once whole, and can be picked for each part.
    let vae = models.join("vae/mine.safetensors");
    std::fs::write(&vae, [&40u64.to_le_bytes()[..], b"{\"decoder.x\":{\"data_offsets\":[0,4096]}}  "].concat()).unwrap();
    settle(4000);
    assert!(app.lib.borrow().find(Folder::Vae, "mine.safetensors").is_none(), "a half-copied file was offered");
    std::fs::write(&vae, [&40u64.to_le_bytes()[..], b"{\"decoder.x\":{\"data_offsets\":[0,4096]}}  ", &[0; 4096]].concat()).unwrap();
    safetensors(&models.join("diffusion_models/mine_too/krea_tune.safetensors"), "txtfusion.projector.weight");
    wait_for("the copied files", || app.lib.borrow().find(Folder::Vae, "mine.safetensors").is_some());
    assert!(app.toast_text.label().starts_with("Found krea_tune and 1 more"), "{}", app.toast_text.label());
    let pick = |d: &gtk::DropDown, name: &str| {
        let m = d.model().and_downcast::<gtk::StringList>().unwrap();
        let at = (0..m.n_items()).find(|n| m.string(*n).unwrap() == name).unwrap_or_else(|| panic!("{name} is not listed"));
        d.set_selected(at);
    };
    // Every model is listed whatever it was made for, and typing narrows the list by file name.
    let (mut found, mut entry) = (None, None);
    every(app.bench.model.upcast_ref(), &mut |w| {
        found = found.take().or_else(|| w.downcast_ref::<gtk::ListView>().cloned());
        entry = entry.take().or_else(|| w.downcast_ref::<gtk::SearchEntry>().cloned());
    });
    let (found, entry) = (found.unwrap().model().unwrap(), entry.expect("a search box in the model list"));
    assert_eq!(found.n_items() as usize, count(Folder::Models));
    entry.set_text("TUNE");
    wait_for("the list to narrow", || found.n_items() == 1);
    entry.set_text("");
    wait_for("the whole list again", || found.n_items() as usize == count(Folder::Models));
    pick(&app.bench.vae, "mine.safetensors");
    pick(&app.bench.model, "mine_too/krea_tune.safetensors");
    app.bench.steps.first_child().and_downcast::<gtk::ToggleButton>().unwrap().emit_clicked();
    let r = app.draft();
    assert_eq!((r.vae.as_deref(), r.model.as_str(), r.steps), (Some("mine.safetensors"), "mine_too/krea_tune.safetensors", 2));
    assert_eq!((app.lib.borrow().resolve(&r).unwrap().vae.as_str(), app.next()), ("mine.safetensors", Next::Generate));
    // A model with its own Turbo can leave bloom's out. bloom's own models cannot.
    let (bypass, loads) = (&app.bench.own_turbo, || app.lib.borrow().resolve(&app.draft()).unwrap().speed_lora.is_some());
    assert!(bypass.is_visible() && bypass.is_sensitive() && !bypass.is_active() && loads());
    bypass.set_active(true);
    assert!(!loads() && app.draft().speed() == Some(0) && app.bench.steps_note.label().contains("your own model"));
    pick(&app.bench.model, "krea2_turbo_int8_convrot.safetensors");
    assert!(loads() && !bypass.is_sensitive() && !bypass.is_active());
    pick(&app.bench.model, "mine_too/krea_tune.safetensors");
    assert!(bypass.is_active() && !loads(), "remembered for that model");
    assert_eq!(app.engine.settings.lock().unwrap().turbo_models, ["mine_too/krea_tune.safetensors"]);
    // A model made for something else can be picked, and says so.
    let klein = speeds(Mode::Klein)[0].model;
    assert_eq!(app.bench.model_notes.borrow().get(klein).map(String::as_str), Some("Made for Klein"));
    assert!(!app.bench.model_warning.is_visible() && !app.bench.model_notes.borrow().contains_key("mine_too/krea_tune.safetensors"));
    pick(&app.bench.model, klein);
    assert!(app.bench.model_warning.is_visible() && app.bench.model_warning.label().starts_with("Made for Klein"));
    pick(&app.bench.model, "krea2_turbo_int8_convrot.safetensors");
    assert!(!app.bench.model_warning.is_visible());
    app.set_draft(|r| r.set_speed(&speeds(Mode::Krea)[2]));
    assert!(!bypass.is_visible(), "no LoRA to leave out");
    app.bench.vae.set_selected(0);
    assert_eq!(app.draft().vae, None);
    app.set_draft(|r| *r = Recipe { prompt: r.prompt.clone(), loras: r.loras.clone(), ..Recipe::new(Mode::Krea) });
    WidgetExt::activate_action(&app.window, "win.folder", Some(&3i32.to_variant())).unwrap();
    wait_for("the LoRA folder opens", || std::fs::read_to_string(home.join("opened")).is_ok_and(|s| s.trim().ends_with("/install/models/loras")));

    // Drops land where each bench wants them. Big photos shrink; two at once fill both slots.
    let (big, small) = (home.join("big.png"), home.join("small.png"));
    picture(&big, 4000, 3000);
    picture(&small, 800, 600);
    app.take(Some(Dropped::Files(vec![small.clone()])), Use::Auto);
    wait_for("a start image", || app.draft().sources.len() == 1);
    app.open_mode(Mode::Edit);
    assert_eq!(app.draft().edit.lora, EditLora::Identity12);
    app.take(Some(Dropped::Files(vec![big.clone(), small.clone()])), Use::Auto);
    wait_for("both edit images", || app.draft().sources.len() == 2);
    let r = app.draft();
    assert!(r.sources[0].width * r.sources[0].height <= 2 * 1024 * 1024 && r.sources[0].path.starts_with(home.join("install/inputs")));
    assert_eq!((r.width, r.height), size_like(&r.sources[0]));
    assert!(matches!(app.next(), Next::Download(f) if f[0].name() == "krea2_identity_edit_v1_2.safetensors"));
    app.bench.adapters[1].emit_clicked();
    assert_eq!((app.draft().edit.lora, app.draft().edit.ref_boost), (EditLora::Identity2, 2.0));
    app.take(None, Use::Auto);
    assert!(app.toast_text.label().contains("Save that image first"));

    // What file managers and browsers put on offer, and plain text, which shows no drop choices.
    let offer = |mime: &str| drop::holds_image(&gdk::ContentFormats::new(&[mime]));
    assert!(["text/uri-list", "x-special/gnome-copied-files", "image/png", "image/anything", "text/x-moz-url"].into_iter().all(offer));
    assert!(!offer("text/plain") && !offer("text/html"));

    // A paste is for the slots wherever the keyboard is, except in a text or number field.
    app.open_mode(Mode::Krea);
    app.set_draft(|r| r.sources.clear());
    let clip = |parts: &[gdk::ContentProvider]| app.window.clipboard().set_content(Some(&gdk::ContentProvider::new_union(parts))).unwrap();
    let raw = |mime: &str, bytes: Vec<u8>| gdk::ContentProvider::for_bytes(mime, &glib::Bytes::from_owned(bytes));
    app.window.clipboard().set_texture(&gdk::Texture::from_filename(&small).unwrap());
    settle(100);
    for field in [app.bench.prompt.upcast_ref::<gtk::Widget>(), app.bench.seed.upcast_ref(), app.bench.count.upcast_ref()] {
        field.grab_focus();
        assert!(app.typing());
        assert_eq!(app.paste(), glib::Propagation::Proceed);
    }
    settle(200);
    assert!(app.toast_text.label().contains("outside the text box") && app.draft().sources.is_empty());
    settle(300);
    let at = |w: &gtk::Widget| {
        let b = w.compute_bounds(&app.window).unwrap();
        ((b.x() + b.width() / 2.0) as f64, (b.y() + b.height() / 2.0) as f64)
    };
    let (prompt, booth) = (at(app.bench.prompt.upcast_ref()), at(app.booth.upcast_ref()));
    app.click_away(prompt.0, prompt.1);
    assert!(app.typing(), "clicking in the prompt must not leave it");
    app.click_away(booth.0, booth.1);
    assert!(!app.typing());
    assert_eq!(app.paste(), glib::Propagation::Stop);
    wait_for("the pasted image", || app.draft().sources.len() == 1);
    app.window.clipboard().set_text("words");
    app.paste();
    wait_for("the answer", || app.toast_text.label().contains("no image to paste"));
    let drag = strip::drag_out(move || Some(small.clone()));
    let offered = drag.emit_by_name::<Option<gdk::ContentProvider>>("prepare", &[&0.0f64, &0.0f64]).unwrap().formats().union_serialize_mime_types();
    assert!(offered.contain_mime_type("text/uri-list"));

    // Every slot fills in order, in every mode, and a picture taken out leaves its slot for the next one.
    let sized = |w: i32| {
        let path = home.join(format!("sized-{w}.png"));
        picture(&path, w, 300);
        path
    };
    let copy = |paths: &[PathBuf]| {
        let list: String = paths.iter().map(|p| format!("\n{}", gio::File::for_path(p).uri())).collect();
        clip(&[raw("x-special/gnome-copied-files", format!("copy{list}").into()), raw("text/plain;charset=utf-8", "the names".into())]);
    };
    let widths = || app.draft().sources.iter().map(|s| s.width).collect::<Vec<_>>();
    let drafts = app.drafts.borrow().clone();
    for mode in Mode::ALL {
        app.open_mode(mode);
        app.set_draft(|r| *r = Recipe::new(mode));
        app.bench.draw_boxes.set_active(mode.has_boxes());
        for n in 0..mode.pictures() {
            copy(&[sized(300 + n as i32)]);
            assert_eq!(app.paste(), glib::Propagation::Stop);
            wait_for("the pasted image", || widths().len() == n + 1);
        }
        assert_eq!((app.mode(), widths()), (mode, (300..300 + mode.pictures() as u32).collect()));
    }
    app.open_mode(Mode::QwenEdit);
    app.bench.pictures[0].clear.emit_clicked();
    app.bench.pictures[3].clear.emit_clicked();
    assert_eq!(widths(), [0, 301, 302, 0, 304, 305, 306, 307, 308, 309]);
    assert!(app.bench.pictures[0].root.is_visible() && !app.bench.pictures[0].clear.is_visible() && app.bench.pictures[1].clear.is_visible());
    copy(&[sized(400), sized(401), sized(402)]);
    app.paste();
    wait_for("both open slots", || widths() == [400, 301, 302, 401, 304, 305, 306, 307, 308, 309]);
    app.bench.pictures[9].clear.emit_clicked();
    app.bench.pictures[8].clear.emit_clicked();
    assert_eq!(widths().len(), 8, "nothing is held open after the last picture");
    app.drafts.replace(drafts);
    app.open_mode(Mode::Krea);

    // Boxes: trace, JSON both ways, hidden boxes kept, canvas and list in step.
    app.take(Some(Dropped::Files(vec![big])), Use::Trace);
    wait_for("the box canvas", || app.booth.visible_child_name().as_deref() == Some("boxes") && app.canvas.backdrop.paintable().is_some());
    assert_eq!(app.mode(), Mode::Moss);
    let hidden = Item { hidden: true, caption: "kept".into(), rect: Rect { x0: 0, y0: 0, x1: 64, y1: 64 }, ..Item::default() };
    app.canvas.change(canvas::Change::List, |l| l.items.push(hidden));
    app.read_layout(r#"{"width":1280,"height":720,"summary":{"caption":"a poster"},"items":[{"label":"text","caption":"white","text":"HI","bbox":[-100,-200,100,200]}],"bbox_format":"yxyx","bbox_coord_space":"abs_centralized"}"#).unwrap();
    let r = app.draft();
    assert_eq!((r.width, r.height, r.prompt.as_str(), r.layout.items.len()), (1280, 720, "a poster", 2));
    assert_eq!(r.layout.items[0].rect, Rect { x0: 440, y0: 260, x1: 840, y1: 460 });
    assert!(app.bench.boxes.row_at_index(1).is_some() && app.bench.boxes.row_at_index(2).is_none());
    assert!(r.model_prompt().contains("\"text\":\"HI\"") && !r.model_prompt().contains("kept"));
    app.bench.flip.emit_clicked();
    let r = app.draft();
    assert_eq!((r.width, r.height, app.canvas.layout()), (720, 1280, r.layout));

    // Changing a box's type keeps that box chosen, and the keyboard on it.
    let kept = app.canvas.layout();
    let rect = |n: i32| Rect { x0: 64 * n, y0: 64 * n, x1: 64 * n + 320, y1: 64 * n + 320 };
    app.canvas.change(canvas::Change::List, |l| l.items = (0..3).map(|n| Item { caption: format!("box {n}"), rect: rect(n), ..Item::default() }).collect());
    app.canvas.select(Some(2));
    settle(100);
    let row = |n: i32| app.bench.boxes.row_at_index(n).unwrap();
    let kind_of = |n: i32| {
        let mut found = None;
        every(row(n).upcast_ref(), &mut |w| found = found.take().or(w.downcast_ref::<gtk::DropDown>().cloned()));
        found.unwrap()
    };
    for (to, label) in [(2, Label::Text), (1, Label::Character), (0, Label::Object)] {
        kind_of(2).grab_focus();
        kind_of(2).set_selected(to);
        settle(300);
        assert_eq!((app.canvas.selected(), app.canvas.layout().items[2].label), (Some(2), label));
        assert!(row(2).child().unwrap().has_css_class("chosen") && !row(0).child().unwrap().has_css_class("chosen"));
        assert!(gtk::prelude::GtkWindowExt::focus(&app.window).is_some_and(|f| f.is_ancestor(&row(2))), "the keyboard left the box");
    }
    // The same goes for removing and reordering boxes from the list.
    app.canvas.remove(0);
    assert_eq!((app.canvas.selected(), app.canvas.layout().items[1].caption.as_str()), (Some(1), "box 2"));
    app.canvas.reorder(1, 0);
    assert_eq!((app.canvas.selected(), app.canvas.layout().items[0].caption.as_str()), (Some(0), "box 2"));

    // Drags: move, draw over, move from anywhere, cancel, and reach the box underneath.
    let (none, ctrl, shift) = (gdk::ModifierType::empty(), gdk::ModifierType::CONTROL_MASK, gdk::ModifierType::SHIFT_MASK);
    let c = &app.canvas;
    let start = |chosen| {
        c.change(canvas::Change::List, |l| l.items = (0..3).map(|n| Item { rect: rect(n), ..Item::default() }).collect());
        c.select(chosen);
        c.area.grab_focus();
        settle(50);
    };
    let scale = c.area.width() as f64 / 720.0;
    let press = |x: i32, y: i32, mods| c.begin(x as f64 * scale + 0.1, y as f64 * scale + 0.1, mods);
    let drag = |from: (i32, i32), by: (i32, i32), mods| {
        press(from.0, from.1, mods);
        c.drag_by(by.0 as f64 * scale + 0.1, by.1 as f64 * scale + 0.1);
        c.finish();
        settle(50);
    };
    let count = || c.layout().items.len();
    start(None);
    drag((30, 30), (160, 0), none);
    assert_eq!((count(), c.selected(), c.layout().items[0].rect.x0), (3, Some(0), 160));
    c.key(gdk::Key::z, ctrl);
    assert_eq!((c.layout().items[0].rect, c.selected()), (rect(0), None), "undo brings back the box and the choice");
    drag((150, 150), (160, 160), shift);
    assert_eq!((count(), c.selected(), app.typing()), (4, Some(3), true), "Shift draws over a box, then asks for its caption");
    let field = boxes::find(row(3).upcast_ref(), &|w| w.is::<gtk::Entry>()).and_downcast::<gtk::Entry>().unwrap();
    field.emit_activate();
    assert!(c.area.has_focus(), "Enter goes back to the canvas");
    c.key(gdk::Key::D, gdk::ModifierType::LOCK_MASK);
    drag((150, 150), (200, 200), none);
    assert_eq!((count(), c.draw_tool.is_active()), (5, true), "Draw stays on for the next box");
    c.key(gdk::Key::Escape, none);
    assert_eq!((c.draw_tool.is_active(), c.selected()), (false, Some(4)));

    start(Some(0));
    drag((600, 1000), (0, 320), ctrl);
    assert_eq!((count(), c.layout().items[0].rect.y0), (3, 320), "Ctrl moves the chosen box from anywhere");
    start(None);
    press(30, 30, none);
    c.drag_by(90.0, 90.0);
    assert_ne!(c.layout().items[0].rect, rect(0));
    c.key(gdk::Key::Escape, none);
    c.finish();
    assert_eq!((c.layout().items[0].rect, c.selected()), (rect(0), None), "Esc cancels a drag");
    let picked: Vec<_> = (0..4).map(|_| { drag((200, 200), (0, 0), none); c.selected().unwrap() }).collect();
    assert_eq!(picked, [2, 1, 0, 2], "clicking again reaches the box underneath");

    // Keys.
    start(None);
    let tabs: Vec<_> = (0..4).map(|_| (c.key(gdk::Key::Tab, none) == glib::Propagation::Stop, c.selected().unwrap())).collect();
    assert_eq!(tabs, [(true, 0), (true, 1), (true, 2), (false, 2)], "Tab goes through the boxes, then on");
    c.key(gdk::Key::ISO_Left_Tab, shift);
    c.key(gdk::Key::_3, none);
    c.key(gdk::Key::Right, ctrl | shift);
    c.key(gdk::Key::Down, none);
    c.key(gdk::Key::l, none);
    c.key(gdk::Key::Down, shift);
    let i = c.layout().items[1].clone();
    assert_eq!((i.label, i.locked, i.rect), (Label::Text, true, Rect { y0: 65, y1: 385, x1: 400, ..rect(1) }));
    c.key(gdk::Key::h, none);
    assert!(c.layout().items[1].hidden);
    c.key(gdk::Key::Return, none);
    settle(50);
    assert!(gtk::prelude::GtkWindowExt::focus(&app.window).is_some_and(|f| f.is::<gtk::TextView>() && f.is_ancestor(&row(1))), "Enter opens the words of a text box");
    c.area.grab_focus();
    c.key(gdk::Key::Delete, none);
    assert_eq!((count(), c.selected()), (2, None));
    // With nothing focused, the window passes keys on to the canvas.
    gtk::prelude::GtkWindowExt::set_focus(&app.window, gtk::Widget::NONE);
    for k in app.window.observe_controllers().iter::<glib::Object>().filter_map(|k| k.ok()?.downcast::<gtk::EventControllerKey>().ok()) {
        if k.propagation_phase() == gtk::PropagationPhase::Bubble && !c.draw_tool.is_active() {
            k.emit_by_name::<bool>("key-pressed", &[&glib::translate::IntoGlib::into_glib(gdk::Key::d), &0u32, &none]);
        }
    }
    assert!(c.draw_tool.is_active());
    c.key(gdk::Key::m, none);

    // Boxes are shaded inwards from their edges, and named along the inside: the top, or the left if narrow.
    c.change(canvas::Change::List, |l| l.items = [Rect { x0: 64, y0: 64, x1: 384, y1: 384 }, Rect { x0: 500, y0: 64, x1: 564, y1: 664 }].map(|rect| Item { rect, caption: "a <b> & c".into(), ..Item::default() }).into());
    c.select(None);
    let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, c.area.width(), c.area.height()).unwrap();
    c.draw(&c.area, &gtk::cairo::Context::new(&surface).unwrap()).unwrap();
    let stride = surface.stride() as usize;
    let pixels = surface.data().unwrap();
    let alpha = |x: f64, y: f64| pixels[y as usize * stride + x as usize * 4 + 3];
    let (left, top, right, bottom) = (64.0 * scale, 64.0 * scale, 384.0 * scale, 384.0 * scale);
    let (inside, edge, name) = (alpha((left + right) / 2.0, (top + bottom) / 2.0), alpha((left + right) / 2.0, bottom - 5.0), alpha(right - 6.0, top + 7.0));
    assert!(inside > 0 && edge > inside * 2 && name > 220, "inside {inside}, edge {edge}, name {name}");
    let (narrow, beside) = (alpha(500.0 * scale + 6.0, 364.0 * scale), alpha(564.0 * scale - 8.0, 364.0 * scale));
    assert!(narrow > 220 && beside < 160, "name {narrow}, beside it {beside}");
    drop(pixels);
    let need = c.root.measure(gtk::Orientation::Horizontal, -1).0;
    assert!(need <= 640, "the canvas tools need {need} px");
    c.change(canvas::Change::List, |l| *l = kept);

    // Unchosen boxes take one line; the chosen one opens.
    app.canvas.select(Some(0));
    settle(200);
    let heights: Vec<i32> = (0..2).map(|n| app.bench.boxes.row_at_index(n).unwrap().height()).collect();
    assert!(heights[1] <= 36 && heights[0] > heights[1] && heights[0] <= 72, "{heights:?}");

    // A style reaches the caption MOSS reads, and pressing Generate leaves the box canvas.
    app.bench.style.set_selected(1);
    assert_eq!(app.draft().style, STYLES[0].0);
    assert!(app.draft().model_prompt().contains(STYLES[0].1));
    assert!(app.bench.draw_boxes.is_active());
    assert_eq!(app.next(), Next::Generate);
    app.press();
    assert!(!app.bench.draw_boxes.is_active());
    assert_ne!(app.booth.visible_child_name().as_deref(), Some("boxes"));
    // The stand-in Python cannot start, so this job ends here without touching a model.
    wait_for("the job gives up", || app.trouble.root.reveals_child() && app.running.get().is_none());

    // A job, from start to finished image, then reuse; then one that fails.
    let made = home.join("out/2026-12-22/20-00-00-7.png");
    let raw = home.join("raw.png");
    picture(&raw, 512, 512);
    let recipe = Recipe { prompt: "from the file".into(), seed: 7, ..Recipe::new(Mode::Krea) };
    std::fs::create_dir_all(made.parent().unwrap()).unwrap();
    std::fs::write(&made, png_meta::embed(&std::fs::read(&raw).unwrap(), &recipe).unwrap()).unwrap();
    app.on_event(Event::Started { id: 1, recipe: Box::new(recipe.clone()) });
    app.on_event(Event::Step { id: 1, step: 3 });
    assert_eq!(app.bench.status.label(), "Step 3 of 8");
    app.on_event(Event::Preview { id: 1, image: std::fs::read(&raw).unwrap() });
    assert!(app.viewer.image().is_some() && app.bench.stop.is_visible());
    app.on_event(Event::Done { id: 1, path: made.clone() });
    app.on_event(Event::Idle);
    wait_for("the finished image", || app.shown_path().as_deref() == Some(made.as_path()));
    assert!(!app.bench.stop.is_visible() && app.strip.selected().as_deref() == Some(made.as_path()));
    WidgetExt::activate_action(&app.window, "win.reuse", None).unwrap();
    assert_eq!((app.mode(), app.draft().prompt.as_str(), app.bench.seed.text().as_str()), (Mode::Krea, "from the file", "7"));
    assert!(app.bench.keep_seed.is_active());
    app.on_event(Event::Started { id: 2, recipe: Box::new(recipe.clone()) });
    app.on_event(Event::Failed { id: 2, recipe: Box::new(Recipe { seed: 70, ..recipe.clone() }), problem: Problem { title: "The GPU ran out of memory".into(), detail: "Pick a smaller size\n\ntrace".into() } });
    // The rest of the batch goes on, and Try again still means the one that failed.
    app.on_event(Event::Started { id: 3, recipe: Box::new(recipe) });
    app.on_event(Event::Done { id: 3, path: made.clone() });
    app.on_event(Event::Idle);
    assert!(app.trouble.root.reveals_child() && app.trouble.again.is_visible());
    assert_eq!(app.failed.borrow().as_ref().map(|r| r.seed), Some(70));
    app.strip.remove(&made);

    // The JSON window leaves text alone that can't be read yet, and follows the boxes again once it can.
    let drafts = app.drafts.borrow().clone();
    app.open_mode(Mode::Moss);
    WidgetExt::activate_action(&app.window, "win.boxes-json", None).unwrap();
    let json = gtk::Window::list_toplevels().into_iter().filter_map(|w| w.downcast::<gtk::Window>().ok()).find(|w| w.title().as_deref() == Some("Layout JSON")).unwrap();
    let view = boxes::find(json.upcast_ref(), &|w| w.is::<gtk::TextView>()).and_downcast::<gtk::TextView>().unwrap();
    let says = || { let b = view.buffer(); b.text(&b.start_iter(), &b.end_iter(), false) };
    view.buffer().set_text("{ \"width\": 1");
    json.notify("is-active");
    assert_eq!(says(), "{ \"width\": 1");
    view.buffer().set_text(r#"{"width":1,"items":[{"bbox":[0,0,50,50],"caption":"tiny"}]}"#);
    assert_eq!((app.draft().width, app.draft().layout.items[0].caption.as_str()), (256, "tiny"));
    json.notify("is-active");
    assert!(says().contains("abs_centralized"));
    json.close();
    app.drafts.replace(drafts);
    app.open_mode(Mode::Krea);

    queue_and_grids(&app, &home, &made);
    painting(&app, &home);
    models_and_modes(&app, &home);

    // Small targets: an empty image slot is one line, and the drop choices are a slim row.
    app.open_mode(Mode::Moss);
    app.zones.set_visible(true);
    settle(200);
    assert!(app.bench.start.button.height() <= 32, "start slot is {} high", app.bench.start.button.height());
    assert!(app.zones.height() <= 48 && app.zones.width() < app.booth.width(), "drop row is {}×{}", app.zones.width(), app.zones.height());
    app.zones.set_visible(false);

    // The desktop's theme gets its say below bloom's own stylesheet, so check on KDE's and on GTK's.
    let settings = gtk::Settings::default().unwrap();
    settings.set_gtk_decoration_layout(Some("icon:minimize,maximize,close"));
    settings.set_gtk_icon_theme_name(Some("breeze-dark"));
    for theme in ["Default", "Breeze"] {
        settings.set_gtk_theme_name(Some(theme));
        settle(300);
        println!("theme {theme}: title bar {} high", app.window.titlebar().unwrap().height());
        check_title_bar(&app);
    }

    // Every page, in every font, at the default size and at a small laptop's.
    let mut dump = String::new();
    let mut wrong = vec![];
    for (font, (w, h)) in std::iter::once("").chain(fonts).flat_map(|f| [(1280, 800), (1000, 640)].map(|s| (f, s))) {
        use_font(font);
        let was = wrong.len();
        app.window.set_default_size(w, h);
        for page in 0..=Mode::ALL.len() {
            match Mode::ALL.get(page) {
                Some(m) => app.open_mode(*m),
                None => app.models_button.set_active(true),
            }
            settle(60);
            dump.push_str(&format!("==== {w}×{h} page {page} {font}, window is {}×{}\n", app.window.width(), app.window.height()));
            inspect(app.window.upcast_ref(), app.window.upcast_ref(), 0, &mut dump, &mut wrong);
        }
        assert!(app.bench.root.width() <= 360, "the bench is {} wide in {font}", app.bench.root.width());
        wrong[was..].iter_mut().for_each(|w| w.push_str(&format!(" ({font} {width}×{height})", width = app.window.width(), height = app.window.height())));
        check_title_bar(&app);
    }
    history_and_resets(&app, &home);
    if let Ok(file) = std::env::var("BLOOM_UI_DUMP") {
        std::fs::write(file, dump).unwrap();
    }
    std::fs::remove_dir_all(&home).unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
