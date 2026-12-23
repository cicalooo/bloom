//! Every image bloom has made, newest first. The files are the history; there is no database.
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::Engine;

const THUMB: i32 = 76;

pub struct Strip {
    pub root: gtk::ScrolledWindow,
    pub list: gtk::ListView,
    pub selection: gtk::SingleSelection,
    store: gio::ListStore,
}

impl Strip {
    pub fn new(engine: &Arc<Engine>) -> Strip {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::builder().model(&store).autoselect(false).can_unselect(true).build();
        selection.set_selected(gtk::INVALID_LIST_POSITION);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let picture = gtk::Picture::builder().height_request(THUMB).width_request(THUMB / 2).can_shrink(true).build();
            picture.add_controller(drag_out(glib::clone!(#[weak] item, #[upgrade_or] None, move || path_of(item.item()))));
            item.set_child(Some(&picture));
        });
        let e = engine.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(path) = path_of(item.item()) else { return };
            let picture = item.child().and_downcast::<gtk::Picture>().unwrap();
            picture.set_paintable(gdk::Paintable::NONE);
            picture.set_alternative_text(path.file_stem().and_then(|s| s.to_str()));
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
        let root = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .min_content_height(THUMB + 16)
            .css_classes(["booth"])
            .build();
        // A plain wheel should move a horizontal strip.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll(glib::clone!(#[weak] root, #[upgrade_or] glib::Propagation::Proceed, move |_, _, dy| {
            let a = root.hadjustment();
            a.set_value(a.value() + dy * THUMB as f64);
            glib::Propagation::Stop
        }));
        root.add_controller(wheel);
        Strip { root, list, selection, store }
    }

    pub fn fill(&self, paths: Vec<PathBuf>) {
        let items: Vec<_> = paths.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &items);
        self.selection.set_selected(gtk::INVALID_LIST_POSITION);
    }

    pub fn add(&self, path: PathBuf) {
        self.store.insert(0, &glib::BoxedAnyObject::new(path));
    }

    pub fn selected(&self) -> Option<PathBuf> {
        path_of(self.selection.selected_item())
    }

    pub fn select(&self, path: &Path) {
        let at = (0..self.store.n_items()).find(|&n| path_of(self.store.item(n)).as_deref() == Some(path));
        if let Some(n) = at {
            self.selection.set_selected(n);
            self.list.scroll_to(n, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn remove(&self, path: &Path) {
        if let Some(n) = (0..self.store.n_items()).find(|&n| path_of(self.store.item(n)).as_deref() == Some(path)) {
            self.store.remove(n);
        }
    }

    pub fn step(&self, by: i32) {
        let n = self.store.n_items() as i32;
        if n > 0 {
            let now = self.selection.selected();
            let next = if now == gtk::INVALID_LIST_POSITION { 0 } else { (now as i32 + by).clamp(0, n - 1) } as u32;
            self.selection.set_selected(next);
            self.list.scroll_to(next, gtk::ListScrollFlags::NONE, None);
        }
    }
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
