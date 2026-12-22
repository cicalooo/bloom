//! bloom's one ornament, and it counts: one petal per sampling step.
use gtk::cairo::Context;
use gtk::prelude::*;
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::Rc;

const POLLEN: (f64, f64, f64) = (1.0, 0.784, 0.239);
const OUTLINE: (f64, f64, f64) = (0.81, 0.81, 0.81);

#[derive(Clone)]
pub struct Flower {
    pub area: gtk::DrawingArea,
    petals: Rc<Cell<u32>>,
    /// Petals open now, and where they are heading.
    open: Rc<Cell<f64>>,
    target: Rc<Cell<f64>>,
}

impl Flower {
    pub fn new(size: i32, petals: u32) -> Flower {
        let area = gtk::DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .css_classes(["flower"])
            .build();
        let me = Flower { area, petals: Rc::new(Cell::new(petals)), open: Rc::default(), target: Rc::default() };
        let (petals, open) = (me.petals.clone(), me.open.clone());
        me.area.set_draw_func(move |area, cr, w, h| {
            let c = area.color();
            let petal = (c.red() as f64, c.green() as f64, c.blue() as f64);
            let _ = draw(cr, w as f64, h as f64, petals.get(), open.get(), petal);
        });
        me
    }

    /// Shows `open` of `petals` at once, with no movement.
    pub fn set(&self, petals: u32, open: u32) {
        self.petals.set(petals);
        self.open.set(open as f64);
        self.target.set(open as f64);
        self.area.queue_draw();
    }

    /// Opens petals up to `open`, moving only if the desktop allows animation.
    pub fn open_to(&self, open: u32) {
        let target = open.min(self.petals.get()) as f64;
        let still = !self.area.settings().is_gtk_enable_animations() || !self.area.is_mapped();
        if still || target < self.open.get() {
            return self.set(self.petals.get(), target as u32);
        }
        let idle = self.open.get() >= self.target.get();
        self.target.set(target);
        if !idle {
            return;
        }
        let (now, target, last) = (self.open.clone(), self.target.clone(), Cell::new(0i64));
        self.area.add_tick_callback(move |area, clock| {
            let time = clock.frame_time();
            let dt = if last.get() == 0 { 0.0 } else { (time - last.get()) as f64 / 1e6 };
            last.set(time);
            // One petal takes a quarter second; a backlog opens faster so it never lags the sampler.
            let speed = 4.0 * (target.get() - now.get()).max(1.0);
            now.set((now.get() + dt * speed).min(target.get()));
            area.queue_draw();
            if now.get() >= target.get() { gtk::glib::ControlFlow::Break } else { gtk::glib::ControlFlow::Continue }
        });
    }
}

/// Petals per ring, outermost first. Past a dozen they no longer fit in one.
pub fn rings(n: u32) -> Vec<u32> {
    match n {
        0..=12 => vec![n],
        13..=34 => {
            let outer = (n * 4).div_ceil(7);
            vec![outer, n - outer]
        }
        _ => {
            let (outer, middle) = ((n * 2).div_ceil(5), n / 3);
            vec![outer, middle, n - outer - middle]
        }
    }
}

fn draw(cr: &Context, w: f64, h: f64, petals: u32, open: f64, colour: (f64, f64, f64)) -> Result<(), gtk::cairo::Error> {
    let radius = w.min(h) / 2.0 - 1.5;
    cr.translate(w / 2.0, h / 2.0);
    let line = (radius / 26.0).clamp(0.8, 2.5);
    let mut first = 0;
    for (ring, &count) in rings(petals).iter().enumerate() {
        let length = radius * [1.0, 0.74, 0.5][ring];
        let half = (length * (TAU / 2.0 / count.max(1) as f64).sin() * 0.92).min(length * 0.4);
        for n in 0..count {
            let grown = (open - (first + n) as f64).clamp(0.0, 1.0);
            cr.save()?;
            cr.rotate(TAU * (n as f64 + ring as f64 * 0.5) / count as f64);
            petal(cr, length, half);
            cr.set_source_rgba(OUTLINE.0, OUTLINE.1, OUTLINE.2, if grown < 1.0 { 0.55 } else { 0.0 });
            cr.set_line_width(line);
            cr.stroke()?;
            if grown > 0.0 {
                let ease = 1.0 - (1.0 - grown).powi(3);
                petal(cr, length * ease, half * ease);
                cr.set_source_rgb(colour.0, colour.1, colour.2);
                cr.fill_preserve()?;
                cr.set_source_rgb(colour.0 * 0.5, colour.1 * 0.5, colour.2 * 0.5);
                cr.stroke()?;
            }
            cr.restore()?;
        }
        first += count;
    }
    cr.arc(0.0, 0.0, radius * 0.13, 0.0, TAU);
    let centre = if petals > 0 && open >= petals as f64 { POLLEN } else { OUTLINE };
    cr.set_source_rgb(centre.0, centre.1, centre.2);
    cr.fill()
}

fn petal(cr: &Context, length: f64, half: f64) {
    cr.new_path();
    cr.move_to(0.0, 0.0);
    cr.curve_to(-half * 1.1, -length * 0.3, -half * 1.3, -length * 0.92, 0.0, -length);
    cr.curve_to(half * 1.3, -length * 0.92, half * 1.1, -length * 0.3, 0.0, 0.0);
    cr.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_gets_exactly_one_petal() {
        for n in 0..=150 {
            assert_eq!(rings(n).iter().sum::<u32>(), n);
        }
        assert_eq!(rings(8), [8]);
        assert_eq!(rings(52).len(), 3);
    }

    #[test]
    fn draws_at_any_size_and_count() {
        let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 40, 40).unwrap();
        for (n, open) in [(0, 0.0), (1, 0.5), (2, 2.0), (25, 7.3), (52, 52.0)] {
            draw(&Context::new(&surface).unwrap(), 40.0, 40.0, n, open, (0.0, 0.4, 1.0)).unwrap();
            draw(&Context::new(&surface).unwrap(), 2.0, 2.0, n, open, (0.0, 0.4, 1.0)).unwrap();
        }
    }
}
