//! Every image bloom has made, newest first. The files are the history; there is no database.
use crate::engine::Engine;
use crate::png_meta;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const THUMB: i32 = 76;

/// What the search looks for and through.
#[derive(Default)]
struct Finder {
    wanted: Vec<String>,
    /// Everything that can be searched about each image, read from its file the first time it is needed.
    words: HashMap<PathBuf, String>,
    starred: HashSet<PathBuf>,
    only_starred: bool,
}

impl Finder {
    fn shows(&self, path: &Path) -> bool {
        (!self.only_starred || self.starred.contains(path))
            && (self.wanted.is_empty() || self.words.get(path).is_some_and(|words| self.wanted.iter().all(|w| words.contains(w))))
    }
}

pub struct Strip {
    pub root: gtk::Box,
    pub list: gtk::ListView,
    pub selection: gtk::SingleSelection,
    pub search: gtk::SearchEntry,
    pub only_starred: gtk::ToggleButton,
    count: gtk::Label,
    store: gio::ListStore,
    filter: gtk::CustomFilter,
    finder: Rc<RefCell<Finder>>,
    engine: Arc<Engine>,
}

impl Strip {
    pub fn new(engine: &Arc<Engine>) -> Rc<Strip> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let starred = engine.settings.lock().unwrap().favourites.iter().cloned().collect();
        let finder = Rc::new(RefCell::new(Finder { starred, ..Finder::default() }));
        let filter = gtk::CustomFilter::new(glib::clone!(#[strong] finder, move |item| path_of(Some(item.clone())).is_some_and(|p| finder.borrow().shows(&p))));
        let shown = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let selection = gtk::SingleSelection::builder().model(&shown).autoselect(false).can_unselect(true).build();
        selection.set_selected(gtk::INVALID_LIST_POSITION);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let picture = gtk::Picture::builder().height_request(THUMB).width_request(THUMB / 2).can_shrink(true).build();
            picture.add_controller(drag_out(glib::clone!(#[weak] item, #[upgrade_or] None, move || path_of(item.item()))));
            let star = gtk::Image::builder().icon_name("starred-symbolic").halign(gtk::Align::End).valign(gtk::Align::Start).can_target(false).css_classes(["star"]).build();
            let over = gtk::Overlay::builder().child(&picture).build();
            over.add_overlay(&star);
            item.set_child(Some(&over));
        });
        let (e, f) = (engine.clone(), finder.clone());
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(path) = path_of(item.item()) else { return };
            let over = item.child().and_downcast::<gtk::Overlay>().unwrap();
            let picture = over.child().and_downcast::<gtk::Picture>().unwrap();
            let starred = f.borrow().starred.contains(&path);
            over.last_child().unwrap().set_visible(starred);
            picture.set_paintable(gdk::Paintable::NONE);
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            picture.set_alternative_text(Some(&if starred { format!("{name}, favourite") } else { name.into_owned() }));
            // shortcut: thumbnails are decoded each time they scroll in, cache them on disk if big histories stutter
            let job = e.rt.spawn_blocking({
                let path = path.clone();
                move || thumbnail(&path)
            });
            let item = item.downgrade();
            glib::spawn_future_local(async move {
                let Ok(Some(texture)) = job.await else { return };
                // The row may show another image by now.
                if item.upgrade().is_some_and(|i| path_of(i.item()).as_ref() == Some(&path)) {
                    picture.set_width_request(THUMB * texture.width() / texture.height().max(1));
                    picture.set_paintable(Some(&texture));
                }
            });
        });
        let list = gtk::ListView::builder()
            .orientation(gtk::Orientation::Horizontal)
            .model(&selection)
            .factory(&factory)
            .css_classes(["strip"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label("Images you have made, newest first")]);
        let scroll = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .min_content_height(THUMB + 16)
            .css_classes(["booth"])
            .build();
        // A plain wheel should move a horizontal strip.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll(glib::clone!(#[weak] scroll, #[upgrade_or] glib::Propagation::Proceed, move |_, _, dy| {
            let a = scroll.hadjustment();
            a.set_value(a.value() + dy * THUMB as f64);
            glib::Propagation::Stop
        }));
        scroll.add_controller(wheel);

        let search = gtk::SearchEntry::builder().placeholder_text("Search your images").width_chars(24).tooltip_text("Words from the prompt, or a model, LoRA, style, seed or date such as 2026-12-30").build();
        let only_starred = gtk::ToggleButton::builder().icon_name("starred-symbolic").tooltip_text("Show favourites only").css_classes(["quiet"]).build();
        let count = gtk::Label::builder().css_classes(["note"]).build();
        let tools = gtk::Box::builder().spacing(6).margin_start(8).margin_top(2).build();
        tools.append(&search);
        tools.append(&only_starred);
        tools.append(&count);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&tools);
        root.append(&scroll);

        let me = Rc::new(Strip { root, list, selection, search, only_starred, count, store, filter, finder, engine: engine.clone() });
        me.search.connect_search_changed(glib::clone!(#[weak] me, move |s| {
            me.finder.borrow_mut().wanted = s.text().to_lowercase().split_whitespace().map(String::from).collect();
            me.look();
        }));
        me.only_starred.connect_toggled(glib::clone!(#[weak] me, move |b| {
            me.finder.borrow_mut().only_starred = b.is_active();
            me.look();
        }));
        me
    }

    /// Shows what fits the search, after reading any image it has not seen before.
    fn look(self: &Rc<Self>) {
        let unread: Vec<PathBuf> = {
            let f = self.finder.borrow();
            if f.wanted.is_empty() { vec![] } else { self.paths().filter(|p| !f.words.contains_key(p)).collect() }
        };
        if unread.is_empty() {
            return self.sift();
        }
        let job = self.engine.rt.spawn_blocking(move || unread.into_iter().map(|p| { let w = words(&p); (p, w) }).collect::<Vec<_>>());
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = me)] self, async move {
            if let Ok(read) = job.await {
                me.finder.borrow_mut().words.extend(read);
                me.sift();
            }
        }));
    }

    fn sift(&self) {
        self.filter.changed(gtk::FilterChange::Different);
        let sifting = self.only_starred.is_active() || !self.finder.borrow().wanted.is_empty();
        self.count.set_label(&if sifting { format!("{} of {}", self.selection.n_items(), self.store.n_items()) } else { String::new() });
    }

    fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        (0..self.store.n_items()).filter_map(|n| path_of(self.store.item(n)))
    }

    pub fn fill(self: &Rc<Self>, paths: Vec<PathBuf>) {
        let items: Vec<_> = paths.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &items);
        self.selection.set_selected(gtk::INVALID_LIST_POSITION);
        self.look();
    }

    pub fn add(self: &Rc<Self>, path: PathBuf) {
        self.store.insert(0, &glib::BoxedAnyObject::new(path));
        self.look();
    }

    pub fn is_starred(&self, path: &Path) -> bool {
        self.finder.borrow().starred.contains(path)
    }

    /// Makes an image a favourite, or no longer one. Returns all of them, to be saved.
    pub fn star(&self, path: &Path, on: bool) -> Vec<PathBuf> {
        {
            let starred = &mut self.finder.borrow_mut().starred;
            if on { starred.insert(path.into()) } else { starred.remove(path) };
        }
        // Put in again, so its row is drawn with or without the star.
        if let Some(n) = self.paths().position(|p| p == path) {
            self.store.splice(n as u32, 1, &[glib::BoxedAnyObject::new(path.to_owned())]);
        }
        self.sift();
        let mut all: Vec<PathBuf> = self.finder.borrow().starred.iter().cloned().collect();
        all.sort();
        all
    }

    /// Forgets favourites that are no longer on disk. Returns the rest.
    pub fn drop_lost_stars(&self) -> Vec<PathBuf> {
        let starred = &mut self.finder.borrow_mut().starred;
        starred.retain(|p| p.exists());
        starred.iter().cloned().collect()
    }

    pub fn selected(&self) -> Option<PathBuf> {
        path_of(self.selection.selected_item())
    }

    pub fn select(&self, path: &Path) {
        let at = (0..self.selection.n_items()).find(|&n| path_of(self.selection.item(n)).as_deref() == Some(path));
        // One that the search leaves out can still be open, with nothing chosen here.
        self.selection.set_selected(at.unwrap_or(gtk::INVALID_LIST_POSITION));
        if let Some(n) = at {
            self.list.scroll_to(n, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn remove(&self, path: &Path) {
        if let Some(n) = self.paths().position(|p| p == path) {
            self.store.remove(n as u32);
        }
    }

    pub fn step(&self, by: i32) {
        let n = self.selection.n_items() as i32;
        if n > 0 {
            let now = self.selection.selected();
            let next = if now == gtk::INVALID_LIST_POSITION { 0 } else { (now as i32 + by).clamp(0, n - 1) } as u32;
            self.selection.set_selected(next);
            self.list.scroll_to(next, gtk::ListScrollFlags::NONE, None);
        }
    }
}

/// Everything about an image that a search can find, in lower case.
fn words(path: &Path) -> String {
    let mut all: Vec<String> = path.iter().rev().take(2).map(|p| p.to_string_lossy().into_owned()).collect();
    if let Some(r) = png_meta::read(path) {
        all.extend([r.mode.model().title().into(), r.mode.task().title().into(), format!("{} steps", r.steps), r.seed.to_string()]);
        all.extend(r.loras.into_iter().filter(|l| l.on).map(|l| l.name));
        all.extend(r.layout.items.into_iter().flat_map(|i| [i.caption, i.text]));
        all.extend([r.prompt, r.model, r.style]);
    }
    all.join("\n").to_lowercase()
}

fn path_of(item: Option<glib::Object>) -> Option<PathBuf> {
    Some(item?.downcast::<glib::BoxedAnyObject>().ok()?.borrow::<PathBuf>().clone())
}

/// Lets an image be dragged into other apps and onto bloom's own slots, as a file.
pub fn drag_out(path: impl Fn() -> Option<PathBuf> + 'static) -> gtk::DragSource {
    let source = gtk::DragSource::builder().actions(gdk::DragAction::COPY).build();
    source.connect_prepare(move |source, _, _| {
        let path = path()?;
        if let Some(shown) = source.widget().and_downcast::<gtk::Picture>() {
            source.set_icon(shown.paintable().as_ref(), 24, 24);
        }
        let files = gdk::FileList::from_array(&[gio::File::for_path(path)]);
        Some(gdk::ContentProvider::for_value(&files.to_value()))
    });
    source
}

/// Newest first; names start with the date and time, so the order is the name order.
pub fn history(outputs: &Path) -> Vec<PathBuf> {
    let list = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut all: Vec<PathBuf> =
        list(outputs).filter(|d| d.is_dir()).flat_map(|d| list(&d).collect::<Vec<_>>()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all
}

/// The images in there that bloom made. A chosen folder can hold other pictures, and those are not bloom's to clear.
pub fn made(outputs: &Path) -> Vec<PathBuf> {
    history(outputs).into_iter().filter(|p| crate::png_meta::read(p).is_some()).collect()
}

/// Moves files to the trash, and removes the day folders that leaves empty. Returns how many stayed, and why.
pub fn trash(files: &[PathBuf]) -> (usize, Option<String>) {
    let (mut stayed, mut why) = (0, None);
    for f in files {
        if let Err(e) = gio::File::for_path(f).trash(gio::Cancellable::NONE) {
            stayed += 1;
            why = Some(e.to_string());
        }
    }
    let days: std::collections::BTreeSet<_> = files.iter().filter_map(|f| f.parent()).collect();
    // Fails on a folder with anything left in it, which is the point.
    days.into_iter().for_each(|d| _ = std::fs::remove_dir(d));
    (stayed, why)
}

fn thumbnail(path: &Path) -> Option<gdk::Texture> {
    let p = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, -1, THUMB * 2, true).ok()?;
    Some(gdk::Texture::for_pixbuf(&p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{LoraUse, Mode, Recipe};

    #[test]
    fn images_are_found_by_what_made_them() {
        const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\0\0\0\0\x3a\x7e\x9b\x55\0\0\0\nIDAT\x78\x9c\x63\x60\0\0\0\x02\0\x01\x48\xaf\xa4\x71\0\0\0\0IEND\xae\x42\x60\x82";
        let root = std::env::temp_dir().join(format!("bloom-find-{}", std::process::id()));
        let path = root.join("2026-12-30/10-00-00-77.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let lora = |name: &str, on| LoraUse { name: name.into(), strength: 1.0, on };
        let r = Recipe { prompt: "A Red KITE".into(), seed: 77, loras: vec![lora("neon.safetensors", true), lora("unused.safetensors", false)], ..Recipe::new(Mode::Klein) };
        std::fs::write(&path, png_meta::embed(PIXEL, &r).unwrap()).unwrap();
        let mut f = Finder::default();
        assert!(f.shows(&path));
        f.words.insert(path.clone(), words(&path));
        std::fs::remove_dir_all(&root).unwrap();
        let mut finds = |text: &str| {
            f.wanted = text.split_whitespace().map(String::from).collect();
            f.shows(&path)
        };
        assert!(["kite red", "klein", "neon", "2026-12-30", "77", "4 steps", "create kite"].into_iter().all(&mut finds));
        assert!(!["kite blue", "unused", "2026-12-31"].into_iter().any(&mut finds));
        f.wanted.clear();
        f.only_starred = true;
        assert!(!f.shows(&path));
        f.starred.insert(path.clone());
        assert!(f.shows(&path));
    }
}
