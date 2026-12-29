//! The image view: zoom at the pointer, pan, and a draggable before/after line.
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
pub struct Inner {
    image: RefCell<Option<gdk::Texture>>,
    before: RefCell<Option<gdk::Texture>>,
    /// Screen pixels per image pixel; 0 fits the image to the view.
    zoom: Cell<f64>,
    pan: Cell<(f64, f64)>,
    pointer: Cell<(f64, f64)>,
    /// Where the before/after line sits, 0 to 1, while comparing.
    split: Cell<Option<f64>>,
}

#[glib::object_subclass]
impl ObjectSubclass for Inner {
    const NAME: &'static str = "BloomViewer";
    type Type = Viewer;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Inner {
    fn constructed(&self) {
        self.parent_constructed();
        let me = self.obj();
        me.set_hexpand(true);
        me.set_vexpand(true);
        me.set_overflow(gtk::Overflow::Hidden);
        me.set_focusable(true);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak] me, move |_, x, y| me.imp().pointer.set((x, y))));
        me.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(glib::clone!(#[weak] me, #[upgrade_or] glib::Propagation::Proceed, move |_, _, dy| {
            me.zoom_by(1.2f64.powf(-dy));
            glib::Propagation::Stop
        }));
        me.add_controller(scroll);

        let click = gtk::GestureClick::new();
        click.connect_pressed(glib::clone!(#[weak] me, move |_, count, _, _| {
            me.grab_focus();
            if count == 2 && !me.is_comparing() {
                me.toggle_actual_size();
            }
        }));
        me.add_controller(click);

        let drag = gtk::GestureDrag::new();
        let last = Rc::new(Cell::new((0.0, 0.0)));
        drag.connect_drag_begin(glib::clone!(#[weak] me, #[strong] last, move |_, x, _| {
            last.set((0.0, 0.0));
            if me.is_comparing() {
                me.move_split(x);
            }
        }));
        drag.connect_drag_update(glib::clone!(#[weak] me, move |g, dx, dy| {
            if me.is_comparing() {
                me.move_split(g.start_point().map_or(0.0, |p| p.0) + dx);
            } else if me.is_zoomed() {
                let (was_x, was_y) = last.replace((dx, dy));
                let (x, y) = me.imp().pan.get();
                me.imp().pan.set((x + dx - was_x, y + dy - was_y));
                me.settle();
            }
        }));
        me.add_controller(drag);
    }
}

impl WidgetImpl for Inner {
    fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
        (120, 120, -1, -1)
    }

    fn size_allocate(&self, w: i32, h: i32, baseline: i32) {
        self.parent_size_allocate(w, h, baseline);
        self.obj().settle();
    }

    fn snapshot(&self, s: &gtk::Snapshot) {
        let me = self.obj();
        let Some(image) = self.image.borrow().clone() else { return };
        let (x, y, scale) = me.placement(&image);
        let size = (image.width() as f64 * scale, image.height() as f64 * scale);
        let rect = graphene::Rect::new(x as f32, y as f32, size.0 as f32, size.1 as f32);
        let filter = if scale >= 3.0 { gsk::ScalingFilter::Nearest } else { gsk::ScalingFilter::Trilinear };
        checkerboard(s, &rect);
        s.append_scaled_texture(&image, filter, &rect);
        if let (Some(split), Some(before)) = (self.split.get(), self.before.borrow().as_ref()) {
            let at = x + size.0 * split;
            s.push_clip(&graphene::Rect::new(x as f32, y as f32, (at - x) as f32, size.1 as f32));
            checkerboard(s, &rect);
            s.append_scaled_texture(before, filter, &rect);
            s.pop();
            let line = graphene::Rect::new(at as f32 - 1.5, y as f32, 3.0, size.1 as f32);
            s.append_color(&me.color(), &line);
        }
    }
}

/// Goes under every image, and shows only through transparent ones.
fn checkerboard(s: &gtk::Snapshot, area: &graphene::Rect) {
    const CELL: f32 = 8.0;
    let at = |col: f32, row: f32, side: f32| graphene::Rect::new(area.x() + col * CELL, area.y() + row * CELL, side * CELL, side * CELL);
    let grey = |v: f32| gdk::RGBA::new(v, v, v, 1.0);
    s.push_repeat(area, Some(&at(0.0, 0.0, 2.0)));
    s.append_color(&grey(0.2), &at(0.0, 0.0, 2.0));
    s.append_color(&grey(0.28), &at(0.0, 0.0, 1.0));
    s.append_color(&grey(0.28), &at(1.0, 1.0, 1.0));
    s.pop();
}

glib::wrapper! {
    pub struct Viewer(ObjectSubclass<Inner>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Viewer {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Viewer {
    pub fn set_image(&self, image: Option<gdk::Texture>, before: Option<gdk::Texture>) {
        let i = self.imp();
        // A preview is smaller than the result it becomes; keep the view only between equal sizes.
        let same = matches!((&*i.image.borrow(), &image), (Some(a), Some(b)) if (a.width(), a.height()) == (b.width(), b.height()));
        if !same {
            i.zoom.set(0.0);
        }
        i.image.replace(image);
        i.before.replace(before);
        i.split.set(None);
        self.settle();
    }

    pub fn can_compare(&self) -> bool {
        self.imp().before.borrow().is_some()
    }

    pub fn compare(&self, on: bool) {
        self.imp().split.set((on && self.can_compare()).then_some(0.5));
        self.queue_draw();
    }

    pub fn is_comparing(&self) -> bool {
        self.imp().split.get().is_some()
    }

    pub fn is_zoomed(&self) -> bool {
        self.imp().zoom.get() > 0.0
    }

    pub fn image(&self) -> Option<gdk::Texture> {
        self.imp().image.borrow().clone()
    }

    fn move_split(&self, x: f64) {
        let Some(image) = self.image() else { return };
        let (left, _, scale) = self.placement(&image);
        self.imp().split.set(Some(((x - left) / (image.width() as f64 * scale)).clamp(0.0, 1.0)));
        self.queue_draw();
    }

    fn fit(&self, image: &gdk::Texture) -> f64 {
        let (w, h) = ((self.width() - 32).max(1) as f64, (self.height() - 32).max(1) as f64);
        (w / image.width() as f64).min(h / image.height() as f64)
    }

    /// Top-left corner and scale of the image as drawn.
    fn placement(&self, image: &gdk::Texture) -> (f64, f64, f64) {
        let i = self.imp();
        let (scale, pan) = if self.is_zoomed() { (i.zoom.get(), i.pan.get()) } else { (self.fit(image), (0.0, 0.0)) };
        let x = (self.width() as f64 - image.width() as f64 * scale) / 2.0 + pan.0;
        let y = (self.height() as f64 - image.height() as f64 * scale) / 2.0 + pan.1;
        (x, y, scale)
    }

    pub fn zoom_by(&self, factor: f64) {
        let Some(image) = self.image() else { return };
        let i = self.imp();
        let (x, y, scale) = self.placement(&image);
        let next = (scale * factor).min(16.0);
        if next <= self.fit(&image) {
            i.zoom.set(0.0);
        } else {
            // Keep the image point under the pointer where it is.
            let (px, py) = i.pointer.get();
            let (ix, iy) = ((px - x) / scale, (py - y) / scale);
            i.zoom.set(next);
            i.pan.set((
                px - ix * next - (self.width() as f64 - image.width() as f64 * next) / 2.0,
                py - iy * next - (self.height() as f64 - image.height() as f64 * next) / 2.0,
            ));
        }
        self.settle();
    }

    pub fn toggle_actual_size(&self) {
        let Some(image) = self.image() else { return };
        if self.is_zoomed() {
            self.imp().zoom.set(0.0);
            self.settle();
        } else {
            self.zoom_by(1.0 / self.fit(&image) / self.scale_factor() as f64);
        }
    }

    /// Keeps a panned image from leaving the view, then redraws.
    fn settle(&self) {
        if let Some(image) = self.image() {
            let i = self.imp();
            let room = |view: i32, img: i32| ((img as f64 * i.zoom.get() - view as f64) / 2.0).max(0.0);
            let (rx, ry) = (room(self.width(), image.width()), room(self.height(), image.height()));
            let (x, y) = i.pan.get();
            i.pan.set((x.clamp(-rx, rx), y.clamp(-ry, ry)));
        }
        self.queue_draw();
    }
}
