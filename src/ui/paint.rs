//! Painting over the parts of a picture that an edit must leave alone.
use crate::mask::{Stroke, WHOLE, trace};
use gtk::cairo::{Context, Error, Operator};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

const TINT: (f64, f64, f64) = (1.0, 0.42, 0.32);

pub struct Paint {
    pub root: gtk::Box,
    pub area: gtk::DrawingArea,
    /// Protect everything but the painted parts.
    pub rest: gtk::CheckButton,
    pub erase: gtk::ToggleButton,
    pub undo: gtk::Button,
    pub clear: gtk::Button,
    brush: gtk::Scale,
    picture: gtk::Picture,
    frame: gtk::AspectFrame,
    strokes: RefCell<Vec<Stroke>>,
    /// Whether the last stroke is still being drawn.
    drawing: Cell<bool>,
    pointer: Cell<Option<(f64, f64)>>,
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

impl Paint {
    pub fn new() -> Rc<Paint> {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let area = gtk::DrawingArea::builder().focusable(true).css_classes(["boxes"]).build();
        area.update_property(&[gtk::accessible::Property::Label("Picture to paint on. Drag over the parts to protect")]);
        let stack = gtk::Overlay::builder().child(&picture).css_classes(["prompt"]).build();
        stack.add_overlay(&area);
        let frame = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).child(&stack).vexpand(true).hexpand(true).margin_top(8).margin_start(8).margin_end(8).build();

        let brush = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 40.0, 1.0);
        brush.set_value(8.0);
        brush.set_width_request(110);
        brush.set_tooltip_text(Some("How wide the brush is"));
        brush.update_property(&[gtk::accessible::Property::Label("Brush size")]);
        let erase = gtk::ToggleButton::builder().label("Erase").tooltip_text("Rub out what you painted").build();
        let undo = gtk::Button::builder().label("Undo").tooltip_text("Take back the last stroke (Ctrl+Z)").build();
        let clear = gtk::Button::builder().label("Clear").tooltip_text("Start over, with nothing protected").build();
        let rest = gtk::CheckButton::builder().label("Protect the rest instead").tooltip_text("What you paint may change, and everything else comes back as it was").build();
        let foot = gtk::Box::builder().spacing(8).margin_start(12).margin_end(12).margin_bottom(4).build();
        foot.append(&gtk::Label::builder().label("Brush").css_classes(["field-name"]).build());
        foot.append(&brush);
        foot.append(&erase);
        foot.append(&undo);
        foot.append(&clear);
        foot.append(&rest);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&frame);
        root.append(&foot);

        let me = Rc::new(Paint {
            root, area, rest, erase, undo, clear, brush, picture, frame,
            strokes: RefCell::default(),
            drawing: Cell::new(false),
            pointer: Cell::new(None),
            changed: RefCell::default(),
        });
        me.wire();
        me
    }

    fn wire(self: &Rc<Self>) {
        let me = self;
        me.area.set_draw_func(glib::clone!(#[weak] me, move |_, cr, w, h| {
            let _ = me.draw(cr, (w as f64, h as f64));
        }));
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(#[weak] me, move |_, x, y| {
            me.area.grab_focus();
            me.begin(x, y);
        }));
        drag.connect_drag_update(glib::clone!(#[weak] me, move |g, dx, dy| {
            if let Some((x, y)) = g.start_point() {
                me.go_to(x + dx, y + dy);
            }
        }));
        drag.connect_drag_end(glib::clone!(#[weak] me, move |_, _, _| me.finish()));
        me.area.add_controller(drag);
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak] me, move |_, x, y| {
            me.pointer.set(Some((x, y)));
            me.area.queue_draw();
        }));
        motion.connect_leave(glib::clone!(#[weak] me, move |_| {
            me.pointer.set(None);
            me.area.queue_draw();
        }));
        me.area.add_controller(motion);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(#[weak] me, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, mods| {
            if key.to_lower() == gdk::Key::z && mods.contains(gdk::ModifierType::CONTROL_MASK) {
                me.take_back();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }));
        me.area.add_controller(keys);
        me.undo.connect_clicked(glib::clone!(#[weak] me, move |_| me.take_back()));
        me.clear.connect_clicked(glib::clone!(#[weak] me, move |_| {
            me.strokes.borrow_mut().clear();
            me.say();
        }));
        me.rest.connect_toggled(glib::clone!(#[weak] me, move |_| me.say()));
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.changed.replace(Some(Box::new(f)));
    }

    fn say(&self) {
        let any = !self.strokes.borrow().is_empty();
        self.undo.set_sensitive(any);
        self.clear.set_sensitive(any);
        // There has to be something to rub out.
        self.erase.set_sensitive(any);
        if !any {
            self.erase.set_active(false);
        }
        self.area.queue_draw();
        if let Some(f) = self.changed.borrow().as_ref() {
            f();
        }
    }

    /// Shows a picture and what is painted on it.
    pub fn load(&self, picture: Option<&Path>, strokes: &[Stroke], rest: bool, (w, h): (u32, u32)) {
        if self.picture.file().and_then(|f| f.path()).as_deref() != picture {
            self.picture.set_filename(picture);
        }
        self.frame.set_ratio(w as f32 / h.max(1) as f32);
        self.strokes.replace(strokes.to_vec());
        self.drawing.set(false);
        self.rest.set_active(rest);
        self.say();
    }

    pub fn strokes(&self) -> Vec<Stroke> {
        self.strokes.borrow().clone()
    }

    fn place(&self, x: f64, y: f64) -> (i32, i32) {
        let part = |v: f64, side: i32| (v / side.max(1) as f64 * WHOLE).round().clamp(0.0, WHOLE) as i32;
        (part(x, self.area.width()), part(y, self.area.height()))
    }

    pub(super) fn begin(&self, x: f64, y: f64) {
        let size = (self.brush.value() / 100.0 * WHOLE) as i32;
        self.strokes.borrow_mut().push(Stroke { erase: self.erase.is_active(), size, points: vec![self.place(x, y)] });
        self.drawing.set(true);
        self.area.queue_draw();
    }

    pub(super) fn go_to(&self, x: f64, y: f64) {
        self.pointer.set(Some((x, y)));
        if self.drawing.get()
            && let Some(s) = self.strokes.borrow_mut().last_mut()
        {
            let (x, y) = self.place(x, y);
            // Points closer than this add nothing but length to the saved settings.
            if s.points.last().is_none_or(|p| (p.0 - x).abs() + (p.1 - y).abs() > 30) {
                s.points.push((x, y));
            }
        }
        self.area.queue_draw();
    }

    pub(super) fn finish(&self) {
        if self.drawing.replace(false) {
            self.say();
        }
    }

    fn take_back(&self) {
        if !self.drawing.get() && self.strokes.borrow_mut().pop().is_some() {
            self.say();
        }
    }

    pub(super) fn draw(&self, cr: &Context, (w, h): (f64, f64)) -> Result<(), Error> {
        let strokes = self.strokes.borrow();
        if !strokes.is_empty() {
            cr.push_group();
            trace(cr, &strokes, (w, h), TINT)?;
            let painted = cr.pop_group()?;
            cr.push_group();
            if self.rest.is_active() {
                cr.set_source_rgb(TINT.0, TINT.1, TINT.2);
                cr.paint()?;
                cr.set_operator(Operator::DestOut);
            }
            cr.set_source(&painted)?;
            cr.paint()?;
            cr.set_operator(Operator::Over);
            cr.pop_group_to_source()?;
            cr.paint_with_alpha(0.5)?;
        }
        if let Some((x, y)) = self.pointer.get() {
            cr.arc(x, y, self.brush.value() / 200.0 * w, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(0.96, 0.96, 0.96, 0.9);
            cr.set_line_width(1.5);
            cr.stroke()?;
        }
        Ok(())
    }
}
