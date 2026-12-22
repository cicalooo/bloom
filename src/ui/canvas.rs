//! Drawing MOSS layout boxes over a blank canvas, a traced image or the last result.
use crate::layout::{Item, Layout, MIN_SIDE, Rect};
use gtk::cairo::Context;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const COLOURS: [(f64, f64, f64); 8] = [
    (1.0, 0.42, 0.32),
    (0.42, 0.61, 1.0),
    (1.0, 0.65, 0.24),
    (0.44, 0.81, 0.49),
    (0.65, 0.55, 1.0),
    (0.37, 0.83, 0.88),
    (1.0, 0.88, 0.4),
    (1.0, 0.62, 0.69),
];

pub fn colour(n: usize) -> (f64, f64, f64) {
    COLOURS[n % COLOURS.len()]
}

const GRID: i32 = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Edges {
    left: bool,
    top: bool,
    right: bool,
    bottom: bool,
}

#[derive(Clone, Copy)]
enum Drag {
    New(i32, i32),
    Move(Rect),
    Resize(Rect, Edges),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    /// Boxes moved or changed size.
    Moved,
    /// Boxes were added, removed or reordered.
    List,
    /// A box was just drawn and wants its caption.
    Drawn,
    Selected,
}

#[derive(Default)]
struct State {
    layout: Layout,
    size: (u32, u32),
    selected: Option<usize>,
    undo: Vec<Layout>,
    redo: Vec<Layout>,
    drag: Option<Drag>,
}

pub struct Canvas {
    pub root: gtk::Box,
    pub backdrop: gtk::Picture,
    pub fade: gtk::Scale,
    pub area: gtk::DrawingArea,
    frame: gtk::AspectFrame,
    readout: gtk::Label,
    state: RefCell<State>,
    changed: RefCell<Option<Box<dyn Fn(Change)>>>,
    free: Cell<bool>,
}

impl Canvas {
    pub fn new() -> Rc<Canvas> {
        let backdrop = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let area = gtk::DrawingArea::builder().focusable(true).css_classes(["boxes"]).build();
        area.update_property(&[gtk::accessible::Property::Label("Box canvas. Drag to draw a box, arrows move it, Delete removes it")]);
        let stack = gtk::Overlay::builder().child(&backdrop).build();
        stack.add_overlay(&area);
        stack.add_css_class("prompt");
        let frame = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).child(&stack).vexpand(true).hexpand(true).build();
        frame.set_margin_top(16);
        frame.set_margin_start(16);
        frame.set_margin_end(16);

        let readout = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["note"]).build();
        let fade = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        fade.set_value(0.7);
        fade.set_width_request(140);
        fade.set_tooltip_text(Some("How strongly the picture behind the boxes shows"));
        fade.update_property(&[gtk::accessible::Property::Label("Backdrop strength")]);
        backdrop.set_opacity(0.7);
        fade.connect_value_changed(glib::clone!(#[weak] backdrop, move |s| backdrop.set_opacity(s.value())));
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        foot.set_margin_start(20);
        foot.set_margin_end(20);
        foot.set_margin_bottom(8);
        foot.append(&readout);
        foot.append(&gtk::Label::builder().label("Backdrop").css_classes(["field-name"]).build());
        foot.append(&fade);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.append(&frame);
        root.append(&foot);

        let me = Rc::new(Canvas {
            root,
            backdrop,
            fade,
            area,
            frame,
            readout,
            state: RefCell::new(State { size: (1024, 1024), ..State::default() }),
            changed: RefCell::default(),
            free: Cell::new(false),
        });
        me.wire();
        me.tell_position();
        me
    }

    pub fn connect_changed(&self, f: impl Fn(Change) + 'static) {
        self.changed.replace(Some(Box::new(f)));
    }

    fn say(&self, c: Change) {
        self.tell_position();
        self.area.queue_draw();
        if let Some(f) = self.changed.borrow().as_ref() {
            f(c);
        }
    }

    /// Shows a layout from outside: another draft, a reused image, pasted JSON.
    pub fn load(&self, layout: &Layout, size: (u32, u32)) {
        {
            let mut s = self.state.borrow_mut();
            if s.layout == *layout && s.size == size {
                return;
            }
            s.layout = layout.clone();
            s.size = size;
            s.selected = s.selected.filter(|&n| n < layout.items.len());
        }
        self.frame.set_ratio(size.0 as f32 / size.1 as f32);
        self.tell_position();
        self.area.queue_draw();
    }

    pub fn layout(&self) -> Layout {
        self.state.borrow().layout.clone()
    }

    pub fn selected(&self) -> Option<usize> {
        self.state.borrow().selected
    }

    pub fn select(&self, n: Option<usize>) {
        if self.selected() != n {
            self.state.borrow_mut().selected = n;
            self.say(Change::Selected);
        }
    }

    /// Changes the boxes as one undoable step.
    pub fn change(&self, what: Change, f: impl FnOnce(&mut Layout)) {
        self.remember();
        f(&mut self.state.borrow_mut().layout);
        {
            let mut s = self.state.borrow_mut();
            let len = s.layout.items.len();
            s.selected = s.selected.filter(|&n| n < len);
        }
        self.say(what);
    }

    /// Edits text in place; typing is undone in the text field, not here.
    pub fn write(&self, n: usize, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.state.borrow_mut().layout.items.get_mut(n) {
            f(item);
        }
        self.say(Change::Moved);
    }

    /// Marks the boxes as they are now as a point Ctrl+Z returns to.
    pub fn remember(&self) {
        let mut s = self.state.borrow_mut();
        let now = s.layout.clone();
        if s.undo.last() != Some(&now) {
            s.undo.push(now);
            if s.undo.len() > 200 {
                s.undo.remove(0);
            }
        }
        s.redo.clear();
    }

    fn step(&self, back: bool) {
        {
            let mut s = self.state.borrow_mut();
            let State { layout, undo, redo, selected, .. } = &mut *s;
            let (from, to) = if back { (undo, redo) } else { (redo, undo) };
            let Some(next) = from.pop() else { return };
            to.push(std::mem::replace(layout, next));
            *selected = selected.filter(|&n| n < layout.items.len());
        }
        self.say(Change::List);
    }

    fn remove_selected(&self) {
        if let Some(n) = self.selected() {
            self.change(Change::List, |l| drop(l.items.remove(n)));
        }
    }

    fn duplicate_selected(&self) {
        let Some(n) = self.selected() else { return };
        let (w, h) = self.size();
        self.change(Change::List, |l| {
            let mut copy = l.items[n].clone();
            copy.rect = copy.rect.shifted(GRID, GRID, w, h);
            l.items.insert(n + 1, copy);
        });
        self.select(Some(n + 1));
    }

    fn size(&self) -> (i32, i32) {
        let (w, h) = self.state.borrow().size;
        (w as i32, h as i32)
    }

    fn tell_position(&self) {
        let s = self.state.borrow();
        let text = match s.selected.and_then(|n| s.layout.items.get(n)) {
            Some(i) => {
                let (r, cx, cy) = (i.rect, s.size.0 as i32 / 2, s.size.1 as i32 / 2);
                format!(
                    "Left {}, top {}, {} × {}. MOSS reads [{}, {}, {}, {}]",
                    r.x0, r.y0, r.width(), r.height(), r.y0 - cy, r.x0 - cx, r.y1 - cy, r.x1 - cx
                )
            }
            None if s.layout.items.is_empty() => "Drag to draw a box".into(),
            None => "Click a box to change it, or drag to draw another".into(),
        };
        self.readout.set_label(&text);
    }

    fn scale(&self) -> f64 {
        self.area.width().max(1) as f64 / self.size().0.max(1) as f64
    }

    fn wire(self: &Rc<Self>) {
        let me = self;
        me.area.set_draw_func(glib::clone!(#[weak] me, move |area, cr, _, _| {
            let _ = me.draw(area, cr);
        }));

        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(#[weak] me, move |_, x, y| me.begin(x, y)));
        drag.connect_drag_update(glib::clone!(#[weak] me, move |g, dx, dy| {
            me.free.set(g.current_event_state().contains(gdk::ModifierType::ALT_MASK));
            me.drag_by(dx, dy);
        }));
        drag.connect_drag_end(glib::clone!(#[weak] me, move |_, _, _| me.finish()));
        me.area.add_controller(drag);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak] me, move |_, x, y| {
            let cursor = match me.under(x, y) {
                Drag::New(..) => "crosshair",
                Drag::Move(_) => "move",
                Drag::Resize(_, e) => match (e.left, e.top, e.right, e.bottom) {
                    (true, true, ..) | (_, _, true, true) => "nwse-resize",
                    (_, true, true, _) | (true, _, _, true) => "nesw-resize",
                    (true, ..) | (_, _, true, _) => "ew-resize",
                    _ => "ns-resize",
                },
            };
            me.area.set_cursor_from_name(Some(cursor));
        }));
        me.area.add_controller(motion);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(#[weak] me, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, mods| me.key(key, mods)));
        me.area.add_controller(keys);
    }

    fn key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let far = if shift { GRID } else { 1 };
        let (w, h) = self.size();
        let nudge = |dx, dy| {
            if let Some(n) = self.selected().filter(|&n| !self.state.borrow().layout.items[n].locked) {
                self.change(Change::Moved, |l| l.items[n].rect = l.items[n].rect.shifted(dx, dy, w, h));
            }
        };
        match key {
            gdk::Key::Left => nudge(-far, 0),
            gdk::Key::Right => nudge(far, 0),
            gdk::Key::Up => nudge(0, -far),
            gdk::Key::Down => nudge(0, far),
            gdk::Key::Delete | gdk::Key::BackSpace => self.remove_selected(),
            gdk::Key::d if ctrl => self.duplicate_selected(),
            gdk::Key::z if ctrl => self.step(true),
            gdk::Key::Z | gdk::Key::y if ctrl => self.step(false),
            gdk::Key::Escape if self.selected().is_some() => self.select(None),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    /// What a press at this point would do. The chosen box wins, then the topmost.
    fn under(&self, x: f64, y: f64) -> Drag {
        let scale = self.scale();
        let (px, py) = ((x / scale) as i32, (y / scale) as i32);
        let s = self.state.borrow();
        let reach = (9.0 / scale).ceil() as i32;
        if let Some(i) = s.selected.and_then(|n| s.layout.items.get(n)).filter(|i| !i.hidden && !i.locked)
            && let Some(edges) = grab(i.rect, px, py, reach)
        {
            return Drag::Resize(i.rect, edges);
        }
        match self.hit(&s, px, py) {
            Some(n) => Drag::Move(s.layout.items[n].rect),
            None => Drag::New(px, py),
        }
    }

    fn hit(&self, s: &State, x: i32, y: i32) -> Option<usize> {
        let open = |n: &usize| !s.layout.items[*n].hidden && !s.layout.items[*n].locked && s.layout.items[*n].rect.contains(x, y);
        s.selected.filter(|n| open(n)).or_else(|| (0..s.layout.items.len()).rev().find(open))
    }

    fn begin(&self, x: f64, y: f64) {
        self.area.grab_focus();
        self.remember();
        let drag = self.under(x, y);
        let scale = self.scale();
        let hit = self.hit(&self.state.borrow(), (x / scale) as i32, (y / scale) as i32);
        self.state.borrow_mut().drag = Some(drag);
        match drag {
            Drag::New(..) => self.select(None),
            Drag::Move(_) => self.select(hit),
            Drag::Resize(..) => {}
        }
    }

    fn drag_by(&self, dx: f64, dy: f64) {
        let scale = self.scale();
        let (dx, dy) = ((dx / scale) as i32, (dy / scale) as i32);
        let (w, h) = self.size();
        let Some(drag) = self.state.borrow().drag else { return };
        let (xs, ys) = self.guides();
        let near = (6.0 / scale) as i32;
        let grid = if self.free.get() { 1 } else { GRID };
        let sx = |v| snap(v, &xs, near, grid);
        let sy = |v| snap(v, &ys, near, grid);
        let rect = match drag {
            Drag::New(x, y) => {
                if dx.abs() < 4 && dy.abs() < 4 {
                    return;
                }
                Rect { x0: sx(x), y0: sy(y), x1: sx(x + dx), y1: sy(y + dy) }.within(w, h)
            }
            Drag::Move(r) => r.shifted(sx(r.x0 + dx) - r.x0, sy(r.y0 + dy) - r.y0, w, h),
            Drag::Resize(mut r, e) => {
                if e.left {
                    r.x0 = sx(r.x0 + dx).min(r.x1 - MIN_SIDE);
                }
                if e.right {
                    r.x1 = sx(r.x1 + dx).max(r.x0 + MIN_SIDE);
                }
                if e.top {
                    r.y0 = sy(r.y0 + dy).min(r.y1 - MIN_SIDE);
                }
                if e.bottom {
                    r.y1 = sy(r.y1 + dy).max(r.y0 + MIN_SIDE);
                }
                r.within(w, h)
            }
        };
        {
            let mut s = self.state.borrow_mut();
            match (drag, s.selected) {
                (Drag::New(..), None) => {
                    s.layout.items.push(Item { rect, ..Item::default() });
                    s.selected = Some(s.layout.items.len() - 1);
                }
                (_, Some(n)) => s.layout.items[n].rect = rect,
                _ => return,
            }
        }
        self.tell_position();
        self.area.queue_draw();
    }

    fn finish(&self) {
        let drag = self.state.borrow_mut().drag.take();
        let drew = matches!(drag, Some(Drag::New(..))) && self.selected().is_some();
        self.say(if drew { Change::Drawn } else { Change::Moved });
    }

    /// Lines worth snapping to: the canvas edges and middle, and every other box's edges.
    fn guides(&self) -> (Vec<i32>, Vec<i32>) {
        let s = self.state.borrow();
        let (w, h) = (s.size.0 as i32, s.size.1 as i32);
        let (mut xs, mut ys) = (vec![0, w / 2, w], vec![0, h / 2, h]);
        for (n, i) in s.layout.items.iter().enumerate() {
            if Some(n) != s.selected && !i.hidden {
                xs.extend([i.rect.x0, i.rect.x1]);
                ys.extend([i.rect.y0, i.rect.y1]);
            }
        }
        (xs, ys)
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) -> Result<(), gtk::cairo::Error> {
        let scale = self.scale();
        let s = self.state.borrow();
        for (n, item) in s.layout.items.iter().enumerate().filter(|(_, i)| !i.hidden) {
            let chosen = s.selected == Some(n);
            let (r, g, b) = colour(n);
            let (x, y) = (item.rect.x0 as f64 * scale, item.rect.y0 as f64 * scale);
            let (w, h) = (item.rect.width() as f64 * scale, item.rect.height() as f64 * scale);
            cr.rectangle(x, y, w, h);
            cr.set_source_rgba(r, g, b, if chosen { 0.3 } else { 0.16 });
            cr.fill()?;
            cr.rectangle(x + 1.0, y + 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0));
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(if chosen { 3.0 } else { 2.0 });
            cr.set_dash(if item.locked { &[6.0, 4.0] } else { &[] }, 0.0);
            cr.stroke()?;
            cr.set_dash(&[], 0.0);

            let words = if item.text.is_empty() { &item.caption } else { &item.text };
            if !words.is_empty() && w > 40.0 && h > 24.0 {
                let text = area.create_pango_layout(Some(words));
                text.set_width(((w - 12.0) * gtk::pango::SCALE as f64) as i32);
                text.set_height(((h - 8.0) * gtk::pango::SCALE as f64) as i32);
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.set_wrap(gtk::pango::WrapMode::WordChar);
                let (tw, th) = text.pixel_size();
                cr.rectangle(x + 2.0, y + 2.0, tw as f64 + 10.0, th as f64 + 4.0);
                cr.set_source_rgba(0.12, 0.12, 0.12, 0.72);
                cr.fill()?;
                cr.move_to(x + 7.0, y + 4.0);
                cr.set_source_rgb(0.96, 0.96, 0.96);
                pangocairo::functions::show_layout(cr, &text);
            }
            if chosen && !item.locked {
                for (hx, hy) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
                    cr.rectangle(x + w * hx - 4.5, y + h * hy - 4.5, 9.0, 9.0);
                    cr.set_source_rgb(0.96, 0.96, 0.96);
                    cr.fill_preserve()?;
                    cr.set_source_rgb(0.16, 0.16, 0.16);
                    cr.set_line_width(1.0);
                    cr.stroke()?;
                }
            }
        }
        Ok(())
    }
}

/// Which edges a press this close to a box takes hold of.
fn grab(r: Rect, x: i32, y: i32, reach: i32) -> Option<Edges> {
    let near = |a: i32, b: i32| (a - b).abs() <= reach;
    if x < r.x0 - reach || x > r.x1 + reach || y < r.y0 - reach || y > r.y1 + reach {
        return None;
    }
    let e = Edges {
        left: near(x, r.x0) && !(near(x, r.x1) && x > r.x0),
        right: near(x, r.x1) && x > r.x0,
        top: near(y, r.y0) && !(near(y, r.y1) && y > r.y0),
        bottom: near(y, r.y1) && y > r.y0,
    };
    (e.left || e.right || e.top || e.bottom).then_some(e)
}

/// The nearest guide if one is close, else the nearest grid line.
fn snap(v: i32, guides: &[i32], near: i32, grid: i32) -> i32 {
    if grid == 1 {
        return v;
    }
    match guides.iter().min_by_key(|&&g| (g - v).abs()) {
        Some(&g) if (g - v).abs() <= near => g,
        _ => (v + grid / 2).div_euclid(grid) * grid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping_prefers_guides_then_grid() {
        assert_eq!(snap(101, &[103], 6, 16), 103);
        assert_eq!(snap(101, &[150], 6, 16), 96);
        assert_eq!(snap(101, &[103], 6, 1), 101);
        assert_eq!(snap(-5, &[], 6, 16), 0);
    }

    #[test]
    fn edges_and_corners() {
        let r = Rect { x0: 100, y0: 100, x1: 300, y1: 200 };
        let e = grab(r, 102, 98, 5).unwrap();
        assert!(e.left && e.top && !e.right && !e.bottom);
        let e = grab(r, 200, 201, 5).unwrap();
        assert!(e.bottom && !e.left && !e.right && !e.top);
        assert_eq!(grab(r, 200, 150, 5), None);
        assert_eq!(grab(r, 400, 150, 5), None);
        // A box smaller than the reach still resizes from one side at a time.
        let e = grab(Rect { x0: 0, y0: 0, x1: 4, y1: 4 }, 4, 0, 9).unwrap();
        assert!(e.right && !e.left && e.top && !e.bottom);
    }
}
