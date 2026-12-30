//! The list of layout boxes on the bench, and their JSON and layout files.
use super::canvas::Change;
use super::{App, Mode};
use crate::engine::plain;
use crate::layout::{Label, Layout};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

impl App {
    pub(super) fn wire_boxes(self: &Rc<Self>) {
        self.bench.draw_boxes.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| {
            if b.is_active() {
                app.bench.protect.set_active(false);
            }
            app.show_page();
            if b.is_active() {
                app.canvas.area.grab_focus();
            }
        }));
        self.canvas.connect_changed(glib::clone!(#[strong(rename_to = app)] self, move |c| {
            let mut layout = app.canvas.layout();
            app.edit(|r| {
                // The background is typed on the bench, so the canvas's copy may be old.
                layout.background = std::mem::take(&mut r.layout.background);
                r.layout = layout;
            });
            match c {
                Change::Moved => {}
                Change::Selected => {
                    app.mark_box();
                    if let Some(row) = app.chosen_row()
                        && let Some(view) = row.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>()
                    {
                        view.scroll_to(&row, None);
                    }
                }
                Change::List => app.fill_boxes(),
                Change::Drawn => {
                    app.fill_boxes();
                    let field = app.chosen_row().and_then(|row| find(row.upcast_ref(), &|w| w.is::<gtk::Entry>() || w.is::<gtk::TextView>()));
                    if let Some(field) = field {
                        field.grab_focus();
                        if let Some(entry) = field.downcast_ref::<gtk::Entry>() {
                            entry.set_position(-1);
                        }
                    }
                }
            }
        }));

        let add = |name: &str, f: fn(&Rc<App>)| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(glib::clone!(#[strong(rename_to = app)] self, move |_, _| f(&app)));
            self.window.add_action(&a);
        };
        add("boxes-json", |app| app.open_json());
        add("boxes-open", |app| app.open_layout());
        add("boxes-save", |app| app.save_layout());
        add("boxes-blank", |app| app.canvas.backdrop.set_paintable(gdk::Paintable::NONE));
        add("boxes-clear", |app| {
            app.canvas.change(Change::List, |l| {
                l.items.clear();
                l.style_description = None;
            })
        });
        add("boxes-send", |app| app.send_boxes());
    }

    pub(super) fn fill_boxes_menu(&self) {
        let send = if self.mode() == Mode::Ideogram { "Send to MOSS" } else { "Send to Ideogram" };
        let menu = gio::Menu::new();
        for (label, action) in [("Edit as JSON", "win.boxes-json"), ("Open a layout", "win.boxes-open"), ("Save this layout", "win.boxes-save"), (send, "win.boxes-send"), ("Clear the backdrop", "win.boxes-blank"), ("Remove all boxes", "win.boxes-clear")] {
            menu.append(Some(label), Some(action));
        }
        self.bench.boxes_menu.set_menu_model(Some(&menu));
    }

    /// Takes the boxes, prompt and size to the other model that reads boxes. Undo there brings its own boxes back.
    fn send_boxes(self: &Rc<Self>) {
        let from = self.draft();
        self.open_mode(if from.mode == Mode::Ideogram { Mode::Moss } else { Mode::Ideogram });
        self.canvas.remember();
        self.set_draft(|r| {
            (r.width, r.height) = (from.width, from.height);
            r.prompt = from.prompt;
            r.layout = from.layout;
        });
        self.bench.draw_boxes.set_active(true);
    }

    fn chosen_row(&self) -> Option<gtk::ListBoxRow> {
        self.canvas.selected().and_then(|n| self.bench.boxes.row_at_index(n as i32))
    }

    fn mark_box(&self) {
        let chosen = self.canvas.selected();
        let mut n = 0;
        while let Some(row) = self.bench.boxes.row_at_index(n) {
            if let Some(inside) = row.child() {
                let on = chosen == Some(n as usize);
                if on { inside.add_css_class("chosen") } else { inside.remove_css_class("chosen") }
                if let Some(details) = inside.last_child() {
                    details.set_visible(on);
                }
            }
            n += 1;
        }
    }

    pub(super) fn fill_boxes(self: &Rc<Self>) {
        let list = &self.bench.boxes;
        // GTK gives the keyboard of a removed row to the first one, which would choose that box.
        let held = GtkWindowExt::focus(&self.window).is_some_and(|f| f.is_ancestor(list));
        if held {
            GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        }
        list.remove_all();
        if self.mode().has_boxes() {
            for n in 0..self.canvas.layout().items.len() {
                list.append(&self.box_row(n));
            }
        }
        list.set_visible(list.row_at_index(0).is_some());
        self.mark_box();
        if held {
            match self.chosen_row().and_then(|row| find(row.upcast_ref(), &|w| w.is::<gtk::DropDown>())) {
                Some(kind) => kind.grab_focus(),
                None => self.canvas.area.grab_focus(),
            };
        }
    }

    fn box_row(self: &Rc<Self>, n: usize) -> gtk::ListBoxRow {
        let item = self.canvas.layout().items[n].clone();
        let (marks, (r, g, b)) = (self.canvas.marks(), self.canvas.colour(n));
        let swatch = gtk::DrawingArea::builder().content_width(16).content_height(20).valign(gtk::Align::Center).tooltip_text("Drag to change the order").cursor(&gdk::Cursor::from_name("grab", None).unwrap()).build();
        swatch.set_draw_func(move |area, cr, w, h| {
            cr.set_source_rgb(r, g, b);
            let _ = cr.paint();
            // The same number the canvas shows.
            let number = area.create_pango_layout(Some(&(n + 1).to_string()));
            let (tw, th) = number.pixel_size();
            cr.move_to((w - tw) as f64 / 2.0, (h - th) as f64 / 2.0);
            cr.set_source_rgb(0.08, 0.08, 0.08);
            pangocairo::functions::show_layout(cr, &number);
        });
        let kind = gtk::DropDown::from_strings(&Label::ALL.map(Label::title));
        kind.set_selected(Label::ALL.iter().position(|l| *l == item.label).unwrap_or(0) as u32);
        kind.update_property(&[gtk::accessible::Property::Label("What is in this box")]);
        let hide = gtk::ToggleButton::builder().icon_name("view-conceal-symbolic").tooltip_text("Leave this box out").active(item.hidden).css_classes(["quiet"]).build();
        let lock = gtk::ToggleButton::builder().icon_name("changes-prevent-symbolic").tooltip_text("Lock in place").active(item.locked).css_classes(["quiet"]).build();
        let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove this box").css_classes(["quiet"]).build();
        let caption = gtk::Entry::builder().hexpand(true).text(&item.caption).placeholder_text(match item.label {
            _ if marks => "What to change here",
            Label::Text => "How the words look",
            _ => "What goes here",
        }).build();
        caption.update_property(&[gtk::accessible::Property::Label("Caption")]);
        // One line holds what matters; the rest shows only for the chosen box.
        let (top, details) = (gtk::Box::builder().spacing(4).build(), gtk::Box::builder().spacing(4).margin_start(12).margin_top(2).build());
        top.append(&swatch);
        kind.set_visible(!marks);
        details.append(&kind);
        details.append(&lock);
        if item.label == Label::Text {
            // A text view, because where the lines break is part of the layout.
            let words = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).accepts_tab(false).hexpand(true).height_request(26).left_margin(8).right_margin(8).top_margin(4).bottom_margin(4).build();
            words.update_property(&[gtk::accessible::Property::Label("Words to write")]);
            words.set_tooltip_text(Some("The words to write, with line breaks where you want them"));
            words.add_css_class("prompt");
            words.buffer().set_text(&item.text);
            words.buffer().connect_changed(glib::clone!(#[strong(rename_to = app)] self, move |b| {
                let text = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
                app.canvas.write(n, |i| i.text = text);
            }));
            top.append(&words);
            details.append(&caption);
        } else {
            top.append(&caption);
        }
        top.append(&hide);
        top.append(&remove);
        let inside = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["box-row"]).build();
        inside.append(&top);
        inside.append(&details);

        // Enter or Esc goes back to the canvas, ready for the next box.
        caption.connect_activate(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.canvas.area.grab_focus();
        }));
        let back = gtk::EventControllerKey::new();
        back.connect_key_pressed(glib::clone!(#[strong(rename_to = app)] self, move |_, key, _, _| {
            if key == gdk::Key::Escape && app.canvas.area.is_mapped() {
                app.canvas.area.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }));
        inside.add_controller(back);
        caption.connect_changed(glib::clone!(#[strong(rename_to = app)] self, move |e| app.canvas.write(n, |i| i.caption = e.text().into())));
        kind.connect_selected_notify(glib::clone!(#[strong(rename_to = app)] self, move |d| {
            let label = Label::ALL[d.selected() as usize];
            app.later(move |app| app.canvas.change(Change::List, |l| l.items[n].label = label));
        }));
        hide.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| app.canvas.change(Change::Moved, |l| l.items[n].hidden = b.is_active())));
        lock.connect_toggled(glib::clone!(#[strong(rename_to = app)] self, move |b| app.canvas.change(Change::Moved, |l| l.items[n].locked = b.is_active())));
        remove.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
            app.later(move |app| app.canvas.remove(n));
        }));
        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(glib::clone!(#[strong(rename_to = app)] self, move |_| app.canvas.select(Some(n))));
        inside.add_controller(focus);

        // Order matters: it is the order the model reads the boxes in.
        let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&(n as u32).to_value())));
        swatch.add_controller(drag);
        let row = gtk::ListBoxRow::builder().child(&inside).activatable(false).focusable(false).build();
        let drop = gtk::DropTarget::new(glib::Type::U32, gdk::DragAction::MOVE);
        drop.connect_drop(glib::clone!(#[strong(rename_to = app)] self, move |_, v, _, _| {
            let Ok(from) = v.get::<u32>() else { return false };
            app.later(move |app| app.canvas.reorder(from as usize, n));
            true
        }));
        row.add_controller(drop);
        row
    }

    /// Runs after the current signal, for changes that destroy the widget sending it.
    fn later(self: &Rc<Self>, f: impl FnOnce(&Rc<App>) + 'static) {
        glib::idle_add_local_once(glib::clone!(#[strong(rename_to = app)] self, move || f(&app)));
    }

    /// Takes layout JSON from the JSON window or a file, resizing the canvas if it says so.
    pub fn read_layout(self: &Rc<Self>, text: &str) -> anyhow::Result<()> {
        let r = self.draft();
        let (mut layout, caption, (w, h)) = Layout::from_json(text, r.width, r.height)?;
        // Boxes that are left out are not in the JSON, so they have to be carried over.
        layout.items.extend(r.layout.items.into_iter().filter(|i| i.hidden));
        self.canvas.remember();
        let snap = |v: u32| (v.max(256) / 16) * 16;
        self.set_draft(|r| {
            (r.width, r.height) = (snap(w), snap(h));
            r.layout = layout;
            r.prompt = caption;
        });
        Ok(())
    }

    fn open_json(self: &Rc<Self>) {
        let view = gtk::TextView::builder().monospace(true).wrap_mode(gtk::WrapMode::WordChar).left_margin(12).right_margin(12).top_margin(12).bottom_margin(12).css_classes(["code"]).build();
        view.update_property(&[gtk::accessible::Property::Label("Layout JSON")]);
        let note = gtk::Label::builder().xalign(0.0).wrap(true).margin_start(16).margin_end(16).margin_top(10).margin_bottom(12).css_classes(["note"]).build();
        let r = self.draft();
        let styled = if r.mode.has_styles() && !r.style.is_empty() { " with your style added to the caption" } else { "" };
        let good = format!("{} reads this{styled}. Changes here move the boxes as you type.", r.mode.model().title());
        note.set_label(&good);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).build());
        body.append(&note);
        let window = gtk::Window::builder().title("Layout JSON").transient_for(&self.window).default_width(560).default_height(640).child(&body).build();

        let (refreshing, unfinished) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let show = glib::clone!(#[strong(rename_to = app)] self, #[weak] view, #[strong] refreshing, move || {
            let r = app.draft();
            let json: serde_json::Value = serde_json::from_str(&r.layout_json(&r.prompt)).unwrap_or_default();
            refreshing.set(true);
            view.buffer().set_text(&serde_json::to_string_pretty(&json).unwrap_or_default());
            refreshing.set(false);
        });
        show();
        view.buffer().connect_changed(glib::clone!(#[strong(rename_to = app)] self, #[weak] note, #[strong] unfinished, move |b| {
            // Only what a person changes counts.
            if !refreshing.get() {
                let text = b.text(&b.start_iter(), &b.end_iter(), false);
                let read = app.read_layout(&text);
                unfinished.set(read.is_err());
                note.set_label(&read.map_or_else(|e| plain(&e), |()| good.clone()));
            }
        }));
        // Follow the canvas on the way in and out of this window, but never over text that can't be read yet.
        window.connect_is_active_notify(move |_| {
            if !unfinished.get() {
                show();
            }
        });
        window.present();
    }

    fn open_layout(self: &Rc<Self>) {
        gtk::FileDialog::builder().title("Open a layout").build().open(Some(&self.window), gio::Cancellable::NONE, glib::clone!(#[strong(rename_to = app)] self, move |f| {
            let Some(path) = f.ok().and_then(|f| f.path()) else { return };
            let read = std::fs::read_to_string(&path).map_err(Into::into).and_then(|t| app.read_layout(&t));
            match read {
                Ok(()) => app.bench.draw_boxes.set_active(true),
                Err(e) => app.toast(&plain(&e)),
            }
        }));
    }

    fn save_layout(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Save this layout").initial_name("layout.json").build();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, glib::clone!(#[strong(rename_to = app)] self, move |f| {
            let Some(path) = f.ok().and_then(|f| f.path()) else { return };
            match app.write_layout(&path) {
                Ok(()) => app.toast("Layout saved"),
                Err(e) => app.toast(&format!("The layout could not be saved: {}", plain(&e))),
            }
        }));
    }

    /// The JSON the open model reads plus the canvas size, so other tools for that model can open it too.
    fn write_layout(&self, path: &Path) -> anyhow::Result<()> {
        let r = self.draft();
        let mut json: serde_json::Value = serde_json::from_str(&r.layout_json(&r.prompt))?;
        json["width"] = r.width.into();
        json["height"] = r.height.into();
        crate::paths::write_atomic(path, &serde_json::to_vec_pretty(&json)?)
    }
}

/// The first widget inside `w` that fits.
pub(super) fn find(w: &gtk::Widget, fits: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if fits(w) {
        return Some(w.clone());
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(found) = find(&c, fits) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}
