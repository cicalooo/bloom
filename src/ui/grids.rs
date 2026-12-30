//! The comparison menu, and putting a sheet together once its images are made.
use super::{App, Next, count, random_seed};
use crate::engine::plain;
use crate::grid::{self, Change, What};
use crate::library::Folder;
use crate::recipe::{Mode, Model, Recipe, speeds};
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// A comparison whose images are being made.
pub(super) struct Grid {
    across: Vec<String>,
    down: Vec<String>,
    base: Recipe,
    /// The job for each image, and once that has ended, the image if there is one.
    cells: Vec<(u64, Option<Option<PathBuf>>)>,
}

/// More than this is hard to look at, and a long wait if it was not meant.
const MOST: usize = 64;

/// A kind of thing to compare, with everything there is of it.
type Kind = (String, Vec<Change>);

/// One direction of the sheet: what changes, and which of those to make.
struct Side {
    root: gtk::Box,
    kind: gtk::DropDown,
    list: gtk::Box,
    checks: RefCell<Vec<(gtk::CheckButton, Change)>>,
}

impl Side {
    fn chosen(&self) -> Vec<Change> {
        self.checks.borrow().iter().filter(|(c, _)| c.is_active()).map(|(_, change)| change.clone()).collect()
    }
}

impl App {
    pub(super) fn wire_grids(self: &Rc<Self>) {
        let holder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).width_request(300).build();
        let menu = gtk::Popover::builder().child(&holder).build();
        menu.connect_show(glib::clone!(#[strong(rename_to = app)] self, #[weak] holder, move |_| app.fill_grid_menu(&holder)));
        self.bench.grid.set_popover(Some(&menu));
    }

    /// What can be compared from the open bench with the files that are here.
    pub(super) fn grid_kinds(&self) -> Vec<Kind> {
        let (r, lib) = (self.draft(), self.lib.borrow());
        let ready = |r: &Recipe| lib.resolve(r).is_ok();
        let steps = speeds(r.mode).iter().enumerate().filter(|(_, s)| {
            let mut r = r.clone();
            r.set_speed(s);
            ready(&r)
        });
        let steps = steps.map(|(n, s)| Change { label: format!("{} steps", s.steps), what: What::Steps(n) }).collect();
        let turbo = &self.engine.settings.lock().unwrap().turbo_models;
        let files = lib.files(Folder::Models, r.mode.model()).into_iter().filter(|e| e.family == Some(r.mode.model()));
        let files = files.map(|e| Change { label: e.title().into(), what: What::File { name: e.name.clone(), own_turbo: turbo.contains(&e.name) } }).collect();
        let mut kinds: Vec<Kind> = vec![("Steps".into(), steps), ("Model files".into(), files)];
        for l in &r.loras {
            let title = l.name.rsplit('/').next().unwrap_or(&l.name).trim_end_matches(".safetensors");
            let values = [0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5].map(|value| Change { label: format!("Strength {value}"), what: What::Strength { lora: l.name.clone(), value } });
            kinds.push((title.into(), values.into()));
        }
        let drafts = self.drafts.borrow();
        let benches = Model::ALL.into_iter().filter_map(|m| Mode::of(m, r.mode.task())).filter_map(|mode| {
            let bench = &drafts[mode as usize];
            let change = Change { label: format!("{}, {} steps", mode.model().title(), bench.steps), what: What::Bench(Box::new(bench.clone())) };
            let there = grid::cells(&r, std::slice::from_ref(&change), &[]).remove(0);
            (ready(&there) && there.blocker().is_none()).then_some(change)
        });
        kinds.push(("Models".into(), benches.collect()));
        kinds.retain(|k| k.1.len() > 1);
        kinds
    }

    fn fill_grid_menu(self: &Rc<Self>, holder: &gtk::Box) {
        while let Some(c) = holder.first_child() {
            holder.remove(&c);
        }
        let note = |t: &str| gtk::Label::builder().label(t).xalign(0.0).wrap(true).max_width_chars(38).css_classes(["note"]).build();
        let kinds = Rc::new(self.grid_kinds());
        let problem = match self.next() {
            Next::Generate if kinds.is_empty() => Some("There is nothing to compare yet. Download another model or step adapter, or add a LoRA"),
            Next::Generate => None,
            Next::Blocked(why) => Some(why),
            _ => Some("Get this ready to generate first"),
        };
        if let Some(why) = problem {
            holder.append(&note(why));
            return;
        }
        holder.append(&note("Makes the same prompt with the same seed in several ways, and one sheet with all of them"));
        let side = |title: &str, open: &[&str]| {
            let names: Vec<&str> = open.iter().copied().chain(kinds.iter().map(|k| k.0.as_str())).collect();
            let kind = gtk::DropDown::builder().model(&gtk::StringList::new(&names)).hexpand(true).build();
            kind.update_property(&[gtk::accessible::Property::Label(title)]);
            let line = gtk::Box::builder().spacing(8).build();
            line.append(&gtk::Label::builder().label(title).width_chars(6).xalign(0.0).css_classes(["field-name"]).build());
            line.append(&kind);
            let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(190).build();
            let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
            root.append(&line);
            root.append(&scroll);
            Rc::new(Side { root, kind, list, checks: RefCell::default() })
        };
        let (across, down) = (side("Across", &[]), side("Down", &["Nothing"]));
        let go = gtk::Button::builder().css_classes(["generate"]).build();
        holder.append(&across.root);
        holder.append(&down.root);
        holder.append(&go);

        // Another model has its own steps and files, so nothing else can change along with it.
        let alone = glib::clone!(#[strong] across, #[strong] kinds, move || kinds.get(across.kind.selected() as usize).is_some_and(|k| matches!(k.1[0].what, What::Bench(_))));
        let picked = glib::clone!(#[strong] across, #[strong] down, #[strong] alone, move || (across.chosen(), if alone() { vec![] } else { down.chosen() }));
        let tell = Rc::new(glib::clone!(#[strong] across, #[strong] down, #[strong] alone, #[strong] picked, #[weak] go, move || {
            down.root.set_visible(!alone());
            let same = !alone() && down.kind.selected() == across.kind.selected() + 1;
            let (a, d) = picked();
            let images = a.len() * d.len().max(1);
            // A direction with nothing ticked would quietly leave it out.
            let empty = a.is_empty() || (!alone() && down.kind.selected() > 0 && d.is_empty());
            go.set_sensitive(!same && !empty && (2..=MOST).contains(&images));
            go.set_label(&match () {
                _ if same => "Choose two different things".into(),
                _ if empty || images < 2 => "Tick at least two images' worth".into(),
                _ if images > MOST => format!("{images} is too many, {MOST} at most"),
                _ => format!("Make {}", count(images)),
            });
        }));
        for (s, skip) in [(&across, 0), (&down, 1)] {
            let fill = glib::clone!(#[strong] s, #[strong] kinds, #[strong] tell, move || {
                while let Some(c) = s.list.first_child() {
                    s.list.remove(&c);
                }
                let all = (s.kind.selected() as usize).checked_sub(skip).and_then(|n| kinds.get(n)).map_or(&[][..], |k| &k.1);
                // Few enough to want them all, or a long list to choose from.
                let checks = all.iter().map(|change| {
                    let c = gtk::CheckButton::builder().active(all.len() <= 4).build();
                    c.set_child(Some(&gtk::Label::builder().label(&change.label).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).tooltip_text(&change.label).build()));
                    c.connect_toggled(glib::clone!(#[strong] tell, move |_| tell()));
                    s.list.append(&c);
                    (c, change.clone())
                });
                s.checks.replace(checks.collect());
                tell();
            });
            fill();
            s.kind.connect_selected_notify(move |_| fill());
        }
        go.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            let (a, d) = picked();
            app.bench.grid.popdown();
            app.make_grid(&a, &d);
        }));
    }

    pub(super) fn make_grid(self: &Rc<Self>, across: &[Change], down: &[Change]) {
        let mut base = self.draft();
        if !self.bench.keep_seed.is_active() {
            base.seed = random_seed();
        }
        self.bench.draw_boxes.set_active(false);
        self.bench.protect.set_active(false);
        let cells = grid::cells(&base, across, down).into_iter().map(|r| (self.enqueue(r), None)).collect();
        let names = |all: &[Change]| all.iter().map(|c| c.label.clone()).collect();
        self.grids.borrow_mut().push(Grid { across: names(across), down: names(down), base, cells });
        self.follow.set(true);
        self.save_session();
    }

    /// Notes how a job ended, and draws the sheet it was for once that has all it is going to get.
    pub(super) fn settle_grid(self: &Rc<Self>, id: u64, image: Option<PathBuf>) {
        let done = {
            let mut grids = self.grids.borrow_mut();
            let Some(at) = grids.iter().position(|g| g.cells.iter().any(|c| c.0 == id)) else { return };
            grids[at].cells.iter_mut().filter(|c| c.0 == id).for_each(|c| c.1 = Some(image.clone()));
            if grids[at].cells.iter().any(|c| c.1.is_none()) {
                return;
            }
            grids.remove(at)
        };
        let made: Vec<Option<PathBuf>> = done.cells.into_iter().map(|c| c.1.flatten()).collect();
        if made.iter().flatten().count() < 2 {
            return;
        }
        let outputs = self.engine.settings.lock().unwrap().outputs.clone();
        let job = self.engine.rt.spawn_blocking(move || grid::save(&outputs, &done.across, &done.down, &made, &done.base));
        glib::spawn_future_local(glib::clone!(#[strong(rename_to = app)] self, async move {
            match job.await {
                Ok(Ok(path)) => {
                    app.strip.add(path.clone());
                    if app.follow.get() {
                        app.show(&path);
                    }
                    app.toast("The comparison is ready. Its images are in your history too");
                }
                Ok(Err(e)) => app.toast(&plain(&e)),
                Err(_) => app.toast("The comparison could not be put together. Its images are in your history"),
            }
        }));
    }

    /// Stops the running image and everything behind it. A comparison without the rest of its images is dropped.
    pub(super) fn stop_all(&self) {
        self.grids.borrow_mut().clear();
        self.engine.cancel_all();
    }
}
