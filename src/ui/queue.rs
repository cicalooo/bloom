//! The images still waiting to be made.
use super::App;
use crate::recipe::Recipe;
use gtk::glib;
use gtk::prelude::*;
use std::rc::Rc;

impl App {
    /// Adds an image to the queue. Everything that makes one goes through here, so the list stays right.
    pub(super) fn enqueue(self: &Rc<Self>, r: Recipe) -> u64 {
        let id = self.engine.enqueue(r);
        self.fill_queue();
        id
    }

    pub(super) fn fill_queue(self: &Rc<Self>) {
        let (list, waiting) = (&self.bench.queue_list, self.engine.queued());
        list.remove_all();
        self.bench.queue.set_visible(!waiting.is_empty());
        self.bench.queue.set_label(&format!("{} waiting", waiting.len()));
        if waiting.is_empty() {
            self.bench.queue.popdown();
        }
        let last = waiting.len().saturating_sub(1);
        for (n, (id, r)) in waiting.into_iter().enumerate() {
            let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
            words.append(&gtk::Label::builder().label(title(&r)).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
            words.append(&gtk::Label::builder().label(format!("{}, {} steps, seed {}", r.mode.model().title(), r.steps, r.seed)).xalign(0.0).css_classes(["note"]).build());
            let row = gtk::Box::builder().spacing(4).margin_top(3).margin_bottom(3).build();
            row.append(&words);
            for (icon, tip, usable) in [("go-up-symbolic", "Make this one sooner", n > 0), ("go-down-symbolic", "Make this one later", n < last), ("window-close-symbolic", "Remove", true)] {
                let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).sensitive(usable).valign(gtk::Align::Center).css_classes(["quiet"]).build();
                b.connect_clicked(glib::clone!(#[strong(rename_to = app)] self, move |_| {
                    match icon {
                        "go-up-symbolic" => app.engine.move_job(id, true),
                        "go-down-symbolic" => app.engine.move_job(id, false),
                        _ if app.engine.unqueue(id) => app.settle_grid(id, None),
                        _ => {}
                    }
                    app.fill_queue();
                }));
                row.append(&b);
            }
            list.append(&gtk::ListBoxRow::builder().child(&row).activatable(false).focusable(false).build());
        }
    }
}

/// The start of the prompt, or what the job does if it has none.
fn title(r: &Recipe) -> String {
    match r.prompt.split_whitespace().collect::<Vec<_>>().join(" ") {
        words if words.is_empty() => r.mode.task().title().into(),
        words => words,
    }
}
