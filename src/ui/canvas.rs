//! Drawing layout boxes over a blank canvas, a traced image or the last result, and areas over a picture to edit.
use crate::layout::{Item, Label, Layout, MARKS, MIN_SIDE, Rect, ideogram_box};
use crate::recipe::Model;
use gtk::cairo::{Context, LinearGradient};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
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

const GRID: i32 = 16;

const TYPE_KEYS: &str = "1, 2, 3";

/// What the Keys button lists.
const KEYS: [(&str, &str); 14] = [
    ("M", "Move boxes, and draw on empty space"),
    ("D", "Draw, even on top of other boxes"),
    ("Shift+drag", "Draw over a box just this once"),
    ("Ctrl+drag", "Move the chosen box from anywhere"),
    ("Alt+drag", "Ignore snapping"),
    ("Click again", "Choose the box underneath"),
    ("Tab, Shift+Tab", "Next box, previous box"),
    ("Enter", "Write the caption, Enter again to come back"),
    (TYPE_KEYS, "Object, Person, Text"),
    ("Arrows", "Move by 1 px, with Shift by 16"),
    ("Ctrl+arrows", "Resize by 1 px, with Shift by 16"),
    ("L, H, Delete", "Lock, leave out, remove"),
    ("Ctrl+D, Ctrl+Z, Ctrl+Shift+Z", "Duplicate, undo, redo"),
    ("Esc", "Cancel a drag, stop drawing, let go of the box"),
];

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
    /// The chosen box wants its caption: it was just drawn, or Enter was pressed.
    Drawn,
    Selected,
}

/// The boxes and which one was chosen, as undo brings them back.
type Step = (Layout, Option<usize>);

#[derive(Default)]
struct State {
    layout: Layout,
    size: (u32, u32),
    selected: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    drag: Option<Drag>,
    /// How things were when the drag began.
    before: Option<Step>,
    /// Where the chosen box was pressed a second time, to reach the one underneath.
    again: Option<(i32, i32)>,
}

impl State {
    fn keep(&mut self, was: Step) {
        if self.undo.last().is_none_or(|u| u.0 != was.0) {
            self.undo.push(was);
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// The chosen box, if it can be moved.
    fn movable(&self) -> Option<usize> {
        self.selected.filter(|&n| self.layout.items.get(n).is_some_and(|i| !i.hidden && !i.locked))
    }

    /// Boxes under a point that a press can take hold of, topmost first.
    fn stack(&self, x: i32, y: i32) -> Vec<usize> {
        let open = |i: &Item| !i.hidden && !i.locked && i.rect.contains(x, y);
        (0..self.layout.items.len()).rev().filter(|&n| open(&self.layout.items[n])).collect()
    }
}

pub struct Canvas {
    pub root: gtk::Box,
    pub backdrop: gtk::Picture,
    pub fade: gtk::Scale,
    /// The picture areas are marked on, in the backdrop's place.
    picture: gtk::Picture,
    /// The backdrop's strength and its name.
    fader: gtk::Box,
    keys: gtk::Grid,
    pub area: gtk::DrawingArea,
    frame: gtk::AspectFrame,
    readout: gtk::Label,
    move_tool: gtk::ToggleButton,
    pub draw_tool: gtk::ToggleButton,
    pointer: Cell<(f64, f64)>,
    state: RefCell<State>,
    model: Cell<Model>,
    changed: RefCell<Option<Box<dyn Fn(Change)>>>,
    free: Cell<bool>,
}

impl Canvas {
    pub fn new() -> Rc<Canvas> {
        let backdrop = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
        let area = gtk::DrawingArea::builder().focusable(true).css_classes(["boxes"]).build();
        area.update_property(&[gtk::accessible::Property::Label("Box canvas. Drag to draw a box, Tab chooses one, arrows move it, Enter writes its caption, Delete removes it")]);
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).can_shrink(true).visible(false).build();
        let stack = gtk::Overlay::builder().child(&backdrop).build();
        stack.add_overlay(&picture);
        stack.add_overlay(&area);
        stack.add_css_class("prompt");
        let frame = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).child(&stack).vexpand(true).hexpand(true).build();
        frame.set_margin_top(8);
        frame.set_margin_start(8);
        frame.set_margin_end(8);

        let readout = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["note"]).build();
        let fade = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        fade.set_value(0.7);
        fade.set_width_request(110);
        fade.set_tooltip_text(Some("How strongly the picture behind the boxes shows"));
        fade.update_property(&[gtk::accessible::Property::Label("Backdrop strength")]);
        backdrop.set_opacity(0.7);
        fade.connect_value_changed(glib::clone!(#[weak] backdrop, move |s| backdrop.set_opacity(s.value())));
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        foot.set_margin_start(12);
        foot.set_margin_end(12);
        foot.set_margin_bottom(4);
        let move_tool = gtk::ToggleButton::builder().label("Move").active(true).tooltip_text("Drag a box to move it, or empty space to draw one (M)").build();
        let draw_tool = gtk::ToggleButton::builder().label("Draw").group(&move_tool).tooltip_text("Always draw a new box, even on top of another (D, or hold Shift)").build();
        let tools = gtk::Box::builder().css_classes(["linked"]).build();
        tools.append(&move_tool);
        tools.append(&draw_tool);
        let table = gtk::Grid::builder().column_spacing(14).row_spacing(2).margin_top(4).margin_bottom(4).margin_start(6).margin_end(6).build();
        for (n, (key, does)) in KEYS.iter().enumerate() {
            table.attach(&gtk::Label::builder().label(*key).xalign(0.0).build(), 0, n as i32, 1, 1);
            table.attach(&gtk::Label::builder().label(*does).xalign(0.0).css_classes(["note"]).build(), 1, n as i32, 1, 1);
        }
        let keys = gtk::MenuButton::builder().label("Keys").tooltip_text("Every key and drag that works here").popover(&gtk::Popover::builder().child(&table).build()).build();
        foot.append(&tools);
        foot.append(&keys);
        foot.append(&readout);
        let fader = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        fader.append(&gtk::Label::builder().label("Backdrop").css_classes(["field-name"]).build());
        fader.append(&fade);
        foot.append(&fader);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.append(&frame);
        root.append(&foot);

        let me = Rc::new(Canvas {
            root,
            backdrop,
            fade,
            picture,
            fader,
            keys: table,
            area,
            frame,
            readout,
            move_tool,
            draw_tool,
            pointer: Cell::default(),
            state: RefCell::new(State { size: (1024, 1024), ..State::default() }),
            model: Cell::new(Model::Moss),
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

    /// Sets whose boxes these are. Undo stays within one model's layout.
    pub fn open_for(&self, model: Model) {
        if self.model.replace(model) != model {
            let mut s = self.state.borrow_mut();
            s.undo.clear();
            s.redo.clear();
        }
        let marks = self.marks();
        self.picture.set_visible(marks);
        self.backdrop.set_visible(!marks);
        self.fader.set_visible(!marks);
        let types = KEYS.iter().position(|k| k.0 == TYPE_KEYS).unwrap_or(0) as i32;
        (0..2).filter_map(|col| self.keys.child_at(col, types)).for_each(|w| w.set_visible(!marks));
        self.tell_position();
    }

    /// Whether the boxes are areas to change on a picture, rather than a layout.
    pub fn marks(&self) -> bool {
        self.model.get() == Model::Qwen
    }

    /// The picture areas are marked on.
    pub fn mark_on(&self, picture: Option<&Path>) {
        if self.picture.file().and_then(|f| f.path()).as_deref() != picture {
            self.picture.set_filename(picture);
        }
    }

    /// Areas have the colour of the outline Qwen will see.
    pub fn colour(&self, n: usize) -> (f64, f64, f64) {
        if self.marks() {
            let [r, g, b] = MARKS[n % MARKS.len()].1.map(|v| v as f64 / 255.0);
            return (r, g, b);
        }
        COLOURS[n % COLOURS.len()]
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
        self.change_with(what, |l, _| f(l));
    }

    /// Like `change`, for changes that also decide which box is chosen afterwards.
    fn change_with(&self, what: Change, f: impl FnOnce(&mut Layout, &mut Option<usize>)) {
        self.remember();
        {
            let State { layout, selected, .. } = &mut *self.state.borrow_mut();
            f(layout, selected);
        }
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
        let now = (s.layout.clone(), s.selected);
        s.keep(now);
    }

    fn step(&self, back: bool) {
        {
            let mut s = self.state.borrow_mut();
            let State { layout, undo, redo, selected, .. } = &mut *s;
            let (from, to) = if back { (undo, redo) } else { (redo, undo) };
            let Some((next, chosen)) = from.pop() else { return };
            to.push((std::mem::replace(layout, next), *selected));
            *selected = chosen.filter(|&n| n < layout.items.len());
        }
        self.say(Change::List);
    }

    /// Removes a box; whichever other box was chosen stays chosen.
    pub fn remove(&self, n: usize) {
        self.change_with(Change::List, |l, chosen| {
            l.items.remove(n);
            *chosen = chosen.filter(|&c| c != n).map(|c| c - usize::from(c > n));
        });
    }

    /// Moves a box to another place in the order the model reads them, and chooses it.
    pub fn reorder(&self, from: usize, to: usize) {
        self.change_with(Change::List, |l, chosen| {
            if from < l.items.len() {
                let item = l.items.remove(from);
                let to = to.min(l.items.len());
                l.items.insert(to, item);
                *chosen = Some(to);
            }
        });
    }

    fn duplicate_selected(&self) {
        let Some(n) = self.selected() else { return };
        let (w, h) = self.size();
        self.change_with(Change::List, |l, chosen| {
            let mut copy = l.items[n].clone();
            copy.rect = copy.rect.shifted(GRID, GRID, w, h);
            l.items.insert(n + 1, copy);
            *chosen = Some(n + 1);
        });
    }

    fn size(&self) -> (i32, i32) {
        let (w, h) = self.state.borrow().size;
        (w as i32, h as i32)
    }

    fn tell_position(&self) {
        let s = self.state.borrow();
        let text = match s.selected.and_then(|n| s.layout.items.get(n)) {
            Some(i) if self.marks() => {
                let colour = MARKS[s.selected.unwrap_or(0) % MARKS.len()].0;
                format!("Left {}, top {}, {} × {}. Qwen sees it outlined in {colour}", i.rect.x0, i.rect.y0, i.rect.width(), i.rect.height())
            }
            Some(i) => {
                let (r, cx, cy) = (i.rect, s.size.0 as i32 / 2, s.size.1 as i32 / 2);
                format!(
                    "Left {}, top {}, {} × {}. {} reads {:?}",
                    r.x0, r.y0, r.width(), r.height(), self.model.get().title(),
                    match self.model.get() {
                        Model::Ideogram => ideogram_box(&r, s.size.0, s.size.1),
                        _ => [r.y0 - cy, r.x0 - cx, r.y1 - cy, r.x1 - cx],
                    }
                )
            }
            None if s.layout.items.is_empty() => "Drag to draw a box".into(),
            None if self.draw_tool.is_active() => "Drag anywhere to draw a box, even over another".into(),
            None => "Click a box to change it, or drag to draw another".into(),
        };
        self.readout.set_label(&text);
        self.readout.set_tooltip_text(Some(&text));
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
        drag.connect_drag_begin(glib::clone!(#[weak] me, move |g, x, y| me.begin(x, y, g.current_event_state())));
        drag.connect_drag_update(glib::clone!(#[weak] me, move |g, dx, dy| {
            me.free.set(g.current_event_state().contains(gdk::ModifierType::ALT_MASK));
            me.drag_by(dx, dy);
        }));
        drag.connect_drag_end(glib::clone!(#[weak] me, move |_, _, _| me.finish()));
        me.area.add_controller(drag);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[weak] me, move |m, x, y| {
            me.pointer.set((x, y));
            me.show_cursor(m.current_event_state());
        }));
        me.area.add_controller(motion);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(#[weak] me, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, mods| me.key(key, mods)));
        keys.connect_modifiers(glib::clone!(#[weak] me, #[upgrade_or] glib::Propagation::Proceed, move |_, mods| {
            me.show_cursor(mods);
            glib::Propagation::Proceed
        }));
        me.area.add_controller(keys);
        me.draw_tool.connect_toggled(glib::clone!(#[weak] me, move |_| {
            me.area.grab_focus();
            me.show_cursor(gdk::ModifierType::empty());
            me.tell_position();
        }));
    }

    /// Shows what a press where the pointer is would do.
    fn show_cursor(&self, mods: gdk::ModifierType) {
        if self.state.borrow().drag.is_some() {
            return;
        }
        let (x, y) = self.pointer.get();
        let cursor = match self.under(x, y, mods).0 {
            Drag::New(..) => "crosshair",
            Drag::Move(_) => "move",
            Drag::Resize(_, e) => match (e.left, e.top, e.right, e.bottom) {
                (true, true, ..) | (_, _, true, true) => "nwse-resize",
                (_, true, true, _) | (true, _, _, true) => "nesw-resize",
                (true, ..) | (_, _, true, _) => "ew-resize",
                _ => "ns-resize",
            },
        };
        self.area.set_cursor_from_name(Some(cursor));
    }

    pub(super) fn key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        if self.state.borrow().drag.is_some() {
            if key == gdk::Key::Escape {
                self.cancel();
            }
            return glib::Propagation::Stop;
        }
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let far = if shift { GRID } else { 1 };
        let (w, h) = self.size();
        let movable = self.state.borrow().movable();
        let nudge = |dx: i32, dy: i32| {
            if let Some(n) = movable {
                self.change(Change::Moved, |l| {
                    let r = &mut l.items[n].rect;
                    *r = if ctrl {
                        Rect { x1: (r.x1 + dx).max(r.x0 + MIN_SIDE), y1: (r.y1 + dy).max(r.y0 + MIN_SIDE), ..*r }.within(w, h)
                    } else {
                        r.shifted(dx, dy, w, h)
                    };
                });
            }
        };
        let edit = |f: &dyn Fn(&mut Item)| {
            if let Some(n) = self.selected() {
                self.change(Change::List, |l| f(&mut l.items[n]));
            }
        };
        // Lower case, so Caps Lock changes nothing.
        match key.to_lower() {
            gdk::Key::Left => nudge(-far, 0),
            gdk::Key::Right => nudge(far, 0),
            gdk::Key::Up => nudge(0, -far),
            gdk::Key::Down => nudge(0, far),
            gdk::Key::Delete | gdk::Key::BackSpace => {
                if let Some(n) = self.selected() {
                    self.remove(n);
                }
            }
            gdk::Key::d if ctrl => self.duplicate_selected(),
            gdk::Key::z if ctrl => self.step(!shift),
            gdk::Key::y if ctrl => self.step(false),
            _ if ctrl => return glib::Propagation::Proceed,
            gdk::Key::m => self.move_tool.set_active(true),
            gdk::Key::d => self.draw_tool.set_active(true),
            gdk::Key::l => edit(&|i| i.locked = !i.locked),
            gdk::Key::h => edit(&|i| i.hidden = !i.hidden),
            gdk::Key::_1 | gdk::Key::KP_1 if !self.marks() => edit(&|i| i.label = Label::Object),
            gdk::Key::_2 | gdk::Key::KP_2 if !self.marks() => edit(&|i| i.label = Label::Character),
            gdk::Key::_3 | gdk::Key::KP_3 if !self.marks() => edit(&|i| i.label = Label::Text),
            gdk::Key::Return | gdk::Key::KP_Enter if self.selected().is_some() => self.say(Change::Drawn),
            // Past the last box, or before the first, Tab leaves the canvas as usual.
            gdk::Key::Tab if self.selected().map_or(0, |n| n + 1) < self.state.borrow().layout.items.len() => self.select(Some(self.selected().map_or(0, |n| n + 1))),
            gdk::Key::ISO_Left_Tab if self.selected().is_some_and(|n| n > 0) => self.select(self.selected().map(|n| n - 1)),
            gdk::Key::Escape if self.draw_tool.is_active() => self.move_tool.set_active(true),
            gdk::Key::Escape if self.selected().is_some() => self.select(None),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    /// What a press at this point would do, and to which box. The chosen box wins, then the topmost.
    fn under(&self, x: f64, y: f64, mods: gdk::ModifierType) -> (Drag, Option<usize>) {
        let scale = self.scale();
        let (px, py) = ((x / scale) as i32, (y / scale) as i32);
        let s = self.state.borrow();
        let rect = |n: usize| s.layout.items[n].rect;
        if mods.contains(gdk::ModifierType::CONTROL_MASK)
            && let Some(n) = s.movable()
        {
            return (Drag::Move(rect(n)), Some(n));
        }
        if self.draw_tool.is_active() || mods.contains(gdk::ModifierType::SHIFT_MASK) {
            return (Drag::New(px, py), None);
        }
        let reach = (9.0 / scale).ceil() as i32;
        if let Some(n) = s.movable()
            && let Some(edges) = grab(rect(n), px, py, reach)
        {
            return (Drag::Resize(rect(n), edges), Some(n));
        }
        let stack = s.stack(px, py);
        match s.selected.filter(|n| stack.contains(n)).or(stack.first().copied()) {
            Some(n) => (Drag::Move(rect(n)), Some(n)),
            None => (Drag::New(px, py), None),
        }
    }

    pub(super) fn begin(&self, x: f64, y: f64, mods: gdk::ModifierType) {
        // A press that only brings the keyboard back from a caption keeps the box it was for.
        let here = self.area.has_focus();
        self.area.grab_focus();
        let scale = self.scale();
        let (drag, target) = self.under(x, y, mods);
        {
            let mut s = self.state.borrow_mut();
            s.before = Some((s.layout.clone(), s.selected));
            s.drag = Some(drag);
            let again = here && target.is_some() && target == s.selected && !mods.contains(gdk::ModifierType::CONTROL_MASK);
            s.again = again.then_some(((x / scale) as i32, (y / scale) as i32));
        }
        self.select(target);
    }

    /// Puts everything back as it was before the drag.
    fn cancel(&self) {
        {
            let mut s = self.state.borrow_mut();
            s.drag = None;
            if let Some((layout, chosen)) = s.before.take() {
                (s.layout, s.selected) = (layout, chosen);
            }
        }
        self.say(Change::List);
    }

    pub(super) fn drag_by(&self, dx: f64, dy: f64) {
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
            Drag::Move(r) => r.shifted(slide(r.x0, r.x1, dx, &xs, near, grid), slide(r.y0, r.y1, dy, &ys, near, grid), w, h),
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

    pub(super) fn finish(&self) {
        let (drew, moved, below) = {
            let mut s = self.state.borrow_mut();
            // A cancelled drag has nothing left to finish.
            let Some(drag) = s.drag.take() else { return };
            let moved = s.before.take().filter(|b| b.0 != s.layout);
            let again = s.again.take().filter(|_| moved.is_none());
            let below = again.and_then(|(x, y)| {
                let stack = s.stack(x, y);
                let at = stack.iter().position(|&n| Some(n) == s.selected)?;
                Some(stack[(at + 1) % stack.len()])
            });
            let changed = moved.is_some();
            if let Some(b) = moved {
                s.keep(b);
            }
            (matches!(drag, Drag::New(..)) && s.selected.is_some(), changed, below)
        };
        if drew {
            self.say(Change::Drawn);
        } else if moved {
            self.say(Change::Moved);
        } else if below.is_some() {
            self.select(below);
        }
        self.area.queue_draw();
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

    pub(super) fn draw(&self, area: &gtk::DrawingArea, cr: &Context) -> Result<(), gtk::cairo::Error> {
        let scale = self.scale();
        let s = self.state.borrow();
        let shown = |n: &usize| s.layout.items.get(*n).is_some_and(|i| !i.hidden);
        // The chosen box goes on top, so its name and handles are never covered.
        let others = (0..s.layout.items.len()).filter(|n| Some(*n) != s.selected);
        for n in others.chain(s.selected).filter(shown) {
            let (item, chosen) = (&s.layout.items[n], s.selected == Some(n));
            let (r, g, b) = self.colour(n);
            let (x, y) = (item.rect.x0 as f64 * scale, item.rect.y0 as f64 * scale);
            let (w, h) = (item.rect.width() as f64 * scale, item.rect.height() as f64 * scale);
            cr.rectangle(x, y, w, h);
            cr.set_source_rgba(r, g, b, if chosen { 0.22 } else { 0.1 });
            cr.fill()?;
            shade(cr, (x, y, w, h), (r, g, b), if chosen { 0.65 } else { 0.45 })?;
            cr.rectangle(x + 1.0, y + 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0));
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(if chosen { 3.0 } else { 2.0 });
            cr.set_dash(if item.locked { &[6.0, 4.0] } else { &[] }, 0.0);
            cr.stroke()?;
            cr.set_dash(&[], 0.0);
            let head = if self.marks() { (n + 1).to_string() } else { format!("{} {}", n + 1, item.label.title()) };
            name_box(area, cr, (&head, item, (r, g, b)), (x, y, w, h))?;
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
        // While dragging, a line shows what each edge lines up with.
        if s.drag.is_some()
            && !self.free.get()
            && let Some(r) = s.selected.and_then(|n| s.layout.items.get(n)).map(|i| i.rect)
        {
            let (xs, ys) = self.guides();
            let (w, h) = (s.size.0 as f64 * scale, s.size.1 as f64 * scale);
            for x in [r.x0, r.x1].into_iter().filter(|x| xs.contains(x)) {
                cr.move_to(x as f64 * scale, 0.0);
                cr.line_to(x as f64 * scale, h);
            }
            for y in [r.y0, r.y1].into_iter().filter(|y| ys.contains(y)) {
                cr.move_to(0.0, y as f64 * scale);
                cr.line_to(w, y as f64 * scale);
            }
            cr.set_source_rgba(0.96, 0.96, 0.96, 0.7);
            cr.set_line_width(1.0);
            cr.stroke()?;
        }
        Ok(())
    }
}

/// Colour that is strongest at a box's edges and fades inwards, so nested boxes stay easy to tell apart.
fn shade(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), (r, g, b): (f64, f64, f64), strength: f64) -> Result<(), gtk::cairo::Error> {
    let d = 16f64.min(w / 2.0).min(h / 2.0);
    let outer = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    let inner = [(x + d, y + d), (x + w - d, y + d), (x + w - d, y + h - d), (x + d, y + h - d)];
    let inwards = [(0.0, d), (-d, 0.0), (0.0, -d), (d, 0.0)];
    for (n, (dx, dy)) in inwards.into_iter().enumerate() {
        let (from, to) = (outer[n], (n + 1) % 4);
        let fade = LinearGradient::new(from.0, from.1, from.0 + dx, from.1 + dy);
        fade.add_color_stop_rgba(0.0, r, g, b, strength);
        fade.add_color_stop_rgba(1.0, r, g, b, 0.0);
        cr.move_to(from.0, from.1);
        for p in [outer[to], inner[to], inner[n]] {
            cr.line_to(p.0, p.1);
        }
        cr.close_path();
        cr.set_source(&fade)?;
        cr.fill()?;
    }
    Ok(())
}

/// What a box is and its words, along the inside of its top edge, or its left edge if it is narrow.
fn name_box(area: &gtk::DrawingArea, cr: &Context, (head, item, (r, g, b)): (&str, &Item, (f64, f64, f64)), (x, y, w, h): (f64, f64, f64, f64)) -> Result<(), gtk::cairo::Error> {
    let words = if item.label == Label::Text && !item.text.is_empty() { &item.text } else { &item.caption };
    let text = area.create_pango_layout(None);
    text.set_markup(&format!("<b>{head}</b>  {}", glib::markup_escape_text(words)));
    text.set_single_paragraph_mode(true);
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let thick = text.pixel_size().1 as f64 + 2.0;
    let level = w >= 80.0 || w >= h;
    let (long, across) = if level { (w, h) } else { (h, w) };
    if long < 30.0 || across < thick + 6.0 {
        return Ok(());
    }
    cr.save()?;
    if level {
        cr.translate(x + 2.0, y + 2.0);
    } else {
        cr.translate(x + 2.0, y + h - 2.0);
        cr.rotate(-std::f64::consts::FRAC_PI_2);
    }
    cr.rectangle(0.0, 0.0, long - 4.0, thick);
    cr.set_source_rgba(r, g, b, 0.92);
    cr.fill()?;
    text.set_width(((long - 14.0) * gtk::pango::SCALE as f64) as i32);
    cr.move_to(5.0, 1.0);
    cr.set_source_rgb(0.08, 0.08, 0.08);
    pangocairo::functions::show_layout(cr, &text);
    cr.restore()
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

/// How far a box goes when dragged by `d`: either of its edges can catch on a guide.
fn slide(lo: i32, hi: i32, d: i32, guides: &[i32], near: i32, grid: i32) -> i32 {
    let (a, b) = (snap(lo + d, guides, near, grid), snap(hi + d, guides, near, grid));
    if !guides.contains(&a) && guides.contains(&b) { b - hi } else { a - lo }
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
