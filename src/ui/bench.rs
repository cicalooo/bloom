//! The controls on the left. This file only builds them; `mod.rs` gives them meaning.
use super::flower::Flower;
use crate::library::Folder;
use crate::recipe::{EditLora, Mode, PLACEMENTS, Task, speeds};
use crate::styles::{CONVERSIONS, STYLES};
use gtk::prelude::*;
use gtk::{glib, pango};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const SHAPES: [(&str, f64); 11] = [
    ("Square", 1.0),
    ("Portrait 4:5", 0.8),
    ("Portrait 3:4", 0.75),
    ("Portrait 2:3", 2.0 / 3.0),
    ("Tall 9:16", 9.0 / 16.0),
    ("Tall 9:21", 9.0 / 21.0),
    ("Landscape 5:4", 1.25),
    ("Landscape 4:3", 4.0 / 3.0),
    ("Landscape 3:2", 1.5),
    ("Wide 16:9", 16.0 / 9.0),
    ("Cinema 21:9", 21.0 / 9.0),
];
pub const AREAS: [(&str, f64); 5] = [("0.5 MP", 0.5), ("1 MP", 1.0), ("1.5 MP", 1.5), ("2 MP", 2.0), ("4 MP", 4.0)];
pub const UPSCALES: [(&str, f64); 3] = [("4 MP", 4.0), ("8 MP", 8.0), ("16 MP, slow", 16.0)];
pub const SAMPLERS: [&str; 6] = ["euler", "er_sde", "euler_ancestral", "dpmpp_2m", "res_multistep", "uni_pc"];
pub const SCHEDULERS: [&str; 5] = ["simple", "normal", "beta", "sgm_uniform", "karras"];

const SLOT_TIP: &str = "Drop an image here or click to choose one. Ctrl+V fills the first empty slot";

/// A small image well: click to choose a file, drop or paste to fill.
#[derive(Clone)]
pub struct Slot {
    pub root: gtk::Box,
    pub button: gtk::Button,
    pub clear: gtk::Button,
    picture: gtk::Picture,
    hint: gtk::Label,
}

impl Slot {
    /// Says what an empty slot is for, and what the prompt calls its picture if it has a name there.
    pub fn ask(&self, what: &str, called: Option<&str>) {
        self.hint.set_label(what);
        self.button.update_property(&[gtk::accessible::Property::Label(what)]);
        self.button.set_tooltip_text(Some(&called.map_or_else(|| SLOT_TIP.to_owned(), |c| format!("{c} in the prompt. {SLOT_TIP}"))));
    }

    fn new(hint: &str) -> Slot {
        let picture = gtk::Picture::builder().can_shrink(true).content_fit(gtk::ContentFit::Contain).visible(false).build();
        let label = gtk::Label::builder().label(hint).css_classes(["note"]).build();
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
        inside.set_valign(gtk::Align::Fill);
        label.set_vexpand(true);
        picture.set_vexpand(true);
        inside.append(&label);
        inside.append(&picture);
        let button = gtk::Button::builder().child(&inside).hexpand(true).css_classes(["slot"]).tooltip_text(SLOT_TIP).build();
        button.update_property(&[gtk::accessible::Property::Label(hint)]);
        let clear = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text("Remove this image").halign(gtk::Align::End).valign(gtk::Align::Start).margin_top(3).margin_end(3).visible(false).build();
        let over = gtk::Overlay::builder().child(&button).build();
        over.add_overlay(&clear);
        // Set outright, or the picture's wish to expand would stretch the slot over any spare height.
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(false).build();
        root.append(&over);
        Slot { root, button, clear, picture, hint: label }
    }

    pub fn show(&self, image: Option<&std::path::Path>) {
        // Reading the file again for every change on the bench would be slow with ten of these.
        if self.picture.file().and_then(|f| f.path()).as_deref() != image {
            self.picture.set_filename(image);
        }
        self.picture.set_visible(image.is_some());
        self.hint.set_visible(image.is_none());
        self.clear.set_visible(image.is_some());
        self.button.set_height_request(if image.is_some() { 72 } else { -1 });
        if image.is_some() {
            self.button.add_css_class("filled");
        } else {
            self.button.remove_css_class("filled");
        }
    }
}

pub struct Bench {
    pub root: gtk::Box,
    pub task_row: gtk::Box,
    pub tasks: Vec<gtk::ToggleButton>,
    pub edit_part: gtk::Box,
    /// As many as any mode takes. The ones past the first empty slot stay out of sight.
    pub pictures: Vec<Slot>,
    /// Opens the picture to paint over what must not change.
    pub protect: gtk::ToggleButton,
    pub hold_still: gtk::CheckButton,
    pub convert_row: gtk::Box,
    pub convert: gtk::DropDown,
    /// How to reach a photo: the wording alone, or a LoRA as well.
    pub real_row: gtk::Box,
    pub real: [gtk::ToggleButton; 2],
    pub adapter_part: gtk::Box,
    pub adapters: Vec<gtk::ToggleButton>,
    pub adapter_note: gtk::Label,
    pub prompt: gtk::TextView,
    pub buffers: [gtk::TextBuffer; Mode::ALL.len()],
    pub words: gtk::Box,
    pub magic: gtk::CheckButton,
    pub transparent: gtk::CheckButton,
    pub prompt_hint: gtk::Label,
    pub negative: gtk::Entry,
    pub style_row: gtk::Box,
    pub style: gtk::DropDown,
    pub hold_row: gtk::Box,
    pub hold: gtk::Scale,
    pub boxes_part: gtk::Box,
    pub draw_boxes: gtk::ToggleButton,
    pub boxes_menu: gtk::MenuButton,
    pub boxes: gtk::ListBox,
    pub background: gtk::Entry,
    pub upscale_part: gtk::Box,
    pub upscale_to: gtk::DropDown,
    pub upscale_strength: gtk::Scale,
    pub old_print: gtk::CheckButton,
    pub upscale_note: gtk::Label,
    pub start_part: gtk::Box,
    pub start: Slot,
    pub change: gtk::Scale,
    pub steps: gtk::Box,
    pub steps_note: gtk::Label,
    pub steps_part: gtk::Box,
    pub size_part: gtk::Box,
    pub snapback: gtk::CheckButton,
    pub shape: gtk::DropDown,
    pub area: gtk::DropDown,
    pub flip: gtk::Button,
    pub match_source: gtk::CheckButton,
    pub extend: gtk::CheckButton,
    pub extend_note: gtk::Label,
    pub size: gtk::Label,
    pub loras: gtk::Box,
    pub add_lora: gtk::MenuButton,
    pub seed: gtk::Entry,
    pub keep_seed: gtk::ToggleButton,
    pub count: gtk::SpinButton,
    pub model: gtk::DropDown,
    pub model_notes: Notes,
    pub model_warning: gtk::Label,
    pub own_turbo: gtk::CheckButton,
    pub text_encoder: gtk::DropDown,
    pub vae: gtk::DropDown,
    pub step_count: gtk::SpinButton,
    pub cfg: gtk::SpinButton,
    pub sampler: gtk::DropDown,
    pub scheduler: gtk::DropDown,
    /// Steps, CFG, sampler and scheduler, a line each.
    pub tuning: gtk::Grid,
    pub edit_more: gtk::Grid,
    pub hold_a: gtk::Scale,
    pub grounding: gtk::Scale,
    pub place: gtk::DropDown,
    pub place_a: gtk::DropDown,
    pub generate: gtk::Button,
    pub generate_label: gtk::Label,
    pub flower: Flower,
    pub stop: gtk::Button,
    pub grid: gtk::MenuButton,
    /// Shows how many images wait, and lists them.
    pub queue: gtk::MenuButton,
    pub queue_list: gtk::ListBox,
    pub status: gtk::Label,
    pub progress: gtk::ProgressBar,
}

fn name(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["field-name"]).build()
}

fn row(children: &[&dyn AsRef<gtk::Widget>]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for c in children {
        b.append(c.as_ref());
    }
    b
}

fn slider(min: f64, max: f64, step: f64, digits: i32, about: &str) -> gtk::Scale {
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    s.set_digits(digits);
    s.set_draw_value(true);
    s.set_value_pos(gtk::PositionType::Right);
    s.set_hexpand(true);
    s.set_tooltip_text(Some(about));
    s
}

/// A label and its control, tied together for screen readers.
fn line(grid: &gtk::Grid, at: i32, text: &str, control: &(impl IsA<gtk::Widget> + IsA<gtk::Accessible>)) {
    let label = name(text);
    control.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
    grid.attach(&label, 0, at, 1, 1);
    grid.attach(control, 1, at, 1, 1);
}

fn grid() -> gtk::Grid {
    gtk::Grid::builder().row_spacing(4).column_spacing(8).build()
}

fn choices(items: &[&str]) -> gtk::DropDown {
    gtk::DropDown::builder().model(&gtk::StringList::new(items)).hexpand(true).build()
}

/// What to say under some of the files in a list, by file.
pub type Notes = Rc<RefCell<HashMap<String, String>>>;

/// Rows of file names without their extension, each with its note if it has one.
fn file_rows(notes: Notes) -> gtk::SignalListItemFactory {
    let rows = gtk::SignalListItemFactory::new();
    rows.connect_setup(|_, i| {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        b.append(&gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).build());
        b.append(&gtk::Label::builder().xalign(0.0).css_classes(["note"]).build());
        i.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&b));
    });
    rows.connect_bind(move |_, i| {
        let i = i.downcast_ref::<gtk::ListItem>().unwrap();
        let text = i.item().and_downcast::<gtk::StringObject>().map(|s| s.string()).unwrap_or_default();
        let label = |w: Option<gtk::Widget>| w.and_downcast::<gtk::Label>().unwrap();
        let (name, note) = (label(i.child().unwrap().first_child()), label(i.child().unwrap().last_child()));
        name.set_label(text.trim_end_matches(".safetensors"));
        name.set_tooltip_text(Some(&text));
        let said = notes.borrow().get(text.as_str()).cloned();
        note.set_visible(said.is_some());
        note.set_label(&said.unwrap_or_default());
    });
    rows
}

/// A list of model files. Typing in it narrows it by file name. The notes show in the open list only.
fn file_choice(about: &str, notes: &Notes) -> gtk::DropDown {
    let text = gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string");
    gtk::DropDown::builder()
        .hexpand(true)
        .expression(text)
        .enable_search(true)
        .search_match_mode(gtk::StringFilterMatchMode::Substring)
        // After the expression, which brings its own rows that never shorten a name.
        .factory(&file_rows(Notes::default()))
        .list_factory(&file_rows(notes.clone()))
        .tooltip_text(about)
        .build()
}

/// Opens one of bloom's model folders in the file manager.
pub fn open_folder(folder: Folder) -> gtk::Button {
    let n = Folder::ALL.iter().position(|f| *f == folder).unwrap_or(0) as i32;
    gtk::Button::builder()
        .icon_name("folder-open-symbolic")
        .tooltip_text(format!("Open the {} folder", folder.title()))
        .valign(gtk::Align::Center)
        .action_name("win.folder")
        .action_target(&n.to_variant())
        .build()
}

impl Bench {
    pub fn new() -> Bench {
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(9).css_classes(["bench-body"]).build();

        let task_row = gtk::Box::builder().css_classes(["linked"]).homogeneous(true).build();
        let mut tasks: Vec<gtk::ToggleButton> = vec![];
        for (n, task) in Task::ALL.into_iter().enumerate() {
            let b = gtk::ToggleButton::builder().label(task.title()).tooltip_text(format!("Alt+{}", n + 1)).build();
            b.set_group(tasks.first());
            task_row.append(&b);
            tasks.push(b);
        }
        body.append(&task_row);

        // Edit: what to change, and with which adapter.
        let pictures: Vec<Slot> = (1..=Mode::QwenEdit.pictures()).map(|n| Slot::new(&format!("Image {n}"))).collect();
        let slots = gtk::Grid::builder().row_spacing(6).column_spacing(6).column_homogeneous(true).build();
        for (n, slot) in pictures.iter().enumerate() {
            slots.attach(&slot.root, n as i32 % 2, n as i32 / 2, 1, 1);
        }
        let hold_still = gtk::CheckButton::with_label("Hold still");
        hold_still.set_tooltip_text(Some("Adds a LoRA that keeps everything you did not mention in place. Leave it off when something should move, such as a pose"));
        let protect = gtk::ToggleButton::builder().halign(gtk::Align::Start).build();
        let adapter_row = gtk::Box::builder().css_classes(["linked"]).homogeneous(true).build();
        let mut adapters: Vec<gtk::ToggleButton> = vec![];
        for lora in EditLora::ALL {
            let label = match lora {
                EditLora::Identity12 => "Identity 1.2",
                EditLora::Identity2 => "Identity 2",
                EditLora::General2 => "General 2",
            };
            let b = gtk::ToggleButton::with_label(label);
            b.set_group(adapters.first());
            adapter_row.append(&b);
            adapters.push(b);
        }
        let adapter_note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["note"]).build();
        let edit_part = gtk::Box::new(gtk::Orientation::Vertical, 5);
        let adapter_part = gtk::Box::new(gtk::Orientation::Vertical, 5);
        adapter_part.append(&adapter_row);
        adapter_part.append(&adapter_note);
        let changes: Vec<&str> = std::iter::once("Choose a change").chain(CONVERSIONS.iter().map(|c| c.name)).collect();
        let convert = choices(&changes);
        convert.set_tooltip_text(Some("Writes the change into the prompt, where you can edit it"));
        convert.update_property(&[gtk::accessible::Property::Label("Convert")]);
        let convert_row = row(&[&name("Convert"), &convert]);
        let real = [
            gtk::ToggleButton::builder().label("Prompt only").tooltip_text("The wording does all the work").build(),
            gtk::ToggleButton::builder().label("Anything to Real").tooltip_text("Adds the Anything to Real LoRA to your prompt, for when the wording alone falls short").build(),
        ];
        real[1].set_group(Some(&real[0]));
        let real_row = gtk::Box::builder().css_classes(["linked"]).homogeneous(true).build();
        real.iter().for_each(|b| real_row.append(b));
        edit_part.append(&slots);
        edit_part.append(&protect);
        edit_part.append(&hold_still);
        edit_part.append(&convert_row);
        edit_part.append(&real_row);
        edit_part.append(&adapter_part);
        body.append(&edit_part);

        // Upscale: how large, and how hard.
        let upscale_to = choices(&UPSCALES.map(|u| u.0));
        upscale_to.update_property(&[gtk::accessible::Property::Label("Upscale to")]);
        let upscale_strength = slider(0.5, 1.0, 0.05, 2, "Lower is softer, and invents less");
        let upscale_note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["note"]).build();
        let upscale_part = gtk::Box::new(gtk::Orientation::Vertical, 5);
        upscale_part.append(&row(&[&name("Upscale to"), &upscale_to]));
        upscale_part.append(&row(&[&name("Strength"), &upscale_strength]));
        let old_print = gtk::CheckButton::with_label("Old print, with scratches or fading");
        upscale_part.append(&old_print);
        upscale_part.append(&upscale_note);
        body.append(&upscale_part);

        // Prompt. One buffer per mode, so each keeps its own text and undo history.
        let buffers = std::array::from_fn(|_| gtk::TextBuffer::builder().enable_undo(true).build());
        let prompt = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .left_margin(8)
            .right_margin(8)
            .top_margin(6)
            .bottom_margin(6)
            .pixels_inside_wrap(2)
            .build();
        prompt.update_property(&[gtk::accessible::Property::Label("Prompt")]);
        let scroll = gtk::ScrolledWindow::builder().child(&prompt).hscrollbar_policy(gtk::PolicyType::Never).min_content_height(88).max_content_height(260).propagate_natural_height(true).css_classes(["prompt"]).build();
        let prompt_hint = gtk::Label::builder().xalign(0.0).yalign(0.0).wrap(true).margin_start(8).margin_end(8).margin_top(6).halign(gtk::Align::Start).valign(gtk::Align::Start).can_target(false).css_classes(["placeholder"]).build();
        let over = gtk::Overlay::builder().child(&scroll).build();
        over.add_overlay(&prompt_hint);
        let negative = gtk::Entry::builder().placeholder_text("Negative prompt, what to keep out").build();
        negative.update_property(&[gtk::accessible::Property::Label("Negative prompt")]);
        let looks: Vec<&str> = std::iter::once("No added style").chain(STYLES.iter().map(|s| s.0)).collect();
        let style = choices(&looks);
        style.update_property(&[gtk::accessible::Property::Label("Style")]);
        let style_row = row(&[&name("Style"), &style]);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 5);
        words.append(&over);
        words.append(&style_row);
        let magic = gtk::CheckButton::with_label("Magic prompt");
        words.append(&magic);
        let transparent = gtk::CheckButton::with_label("Transparent background");
        words.append(&transparent);
        words.append(&negative);
        body.append(&words);

        let hold = slider(0.0, 10.0, 0.1, 1, "Higher stays closer to the reference. 1 is neutral");
        let hold_row = row(&[&name("Likeness"), &hold]);
        body.append(&hold_row);

        // Layout boxes.
        let draw_boxes = gtk::ToggleButton::with_label("Draw boxes");
        draw_boxes.set_tooltip_text(Some("Place objects, people and text where you want them"));
        let boxes_menu = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("Layout file and JSON").build();
        let spacer = gtk::Box::builder().hexpand(true).build();
        let boxes = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxes-list"]).build();
        let boxes_part = gtk::Box::new(gtk::Orientation::Vertical, 4);
        boxes_part.append(&row(&[&draw_boxes, &spacer, &boxes_menu]));
        boxes_part.append(&boxes);
        let background = gtk::Entry::builder().placeholder_text("Background, or empty to use the prompt").build();
        background.update_property(&[gtk::accessible::Property::Label("Background")]);
        boxes_part.append(&background);
        body.append(&boxes_part);

        // Steps, one flower each.
        let steps = gtk::Box::builder().homogeneous(true).css_classes(["steps"]).build();
        let steps_note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["note"]).build();
        let steps_part = gtk::Box::new(gtk::Orientation::Vertical, 1);
        steps_part.append(&steps);
        steps_part.append(&steps_note);
        body.append(&steps_part);

        // Size.
        let shape = choices(&SHAPES.map(|s| s.0));
        let area = choices(&AREAS.map(|a| a.0));
        area.set_hexpand(false);
        let flip = gtk::Button::builder().icon_name("object-rotate-right-symbolic").tooltip_text("Swap width and height").build();
        flip.update_property(&[gtk::accessible::Property::Label("Swap width and height")]);
        shape.update_property(&[gtk::accessible::Property::Label("Shape")]);
        area.update_property(&[gtk::accessible::Property::Label("Size in megapixels")]);
        let match_source = gtk::CheckButton::with_label("Same size as the image to edit");
        let size = gtk::Label::builder().xalign(0.0).css_classes(["note"]).build();
        let size_part = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let snapback = gtk::CheckButton::with_label("Keep untouched areas exact");
        let extend = gtk::CheckButton::with_label("Extend around the image");
        extend.set_tooltip_text(Some("Keeps the image as it is, in the middle of a new shape or size, and fills the space around it. The prompt can say what goes there"));
        let extend_note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["note"]).build();
        size_part.append(&match_source);
        size_part.append(&extend);
        size_part.append(&snapback);
        size_part.append(&row(&[&shape, &area, &flip, &size]));
        size_part.append(&extend_note);
        body.append(&size_part);

        // The files behind the flowers. Picking a base model here holds it while the steps change.
        let model_notes = Notes::default();
        let model = file_choice("Base model. One you pick here stays when you change steps", &model_notes);
        let text_encoder = file_choice("CLIP, the text encoder", &Notes::default());
        let vae = file_choice("VAE", &Notes::default());
        let files = grid();
        let own_turbo = gtk::CheckButton::with_label("Turbo bypass");
        line(&files, 0, "Model", &model);
        let model_warning = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["note"]).build();
        files.attach(&model_warning, 1, 1, 2, 1);
        files.attach(&own_turbo, 1, 2, 1, 1);
        line(&files, 3, "CLIP", &text_encoder);
        line(&files, 4, "VAE", &vae);
        for (at, folder) in [(0, Folder::Models), (3, Folder::TextEncoders), (4, Folder::Vae)] {
            files.attach(&open_folder(folder), 2, at, 1, 1);
        }
        body.append(&files);

        // Start image, for text-to-image modes.
        let start = Slot::new("Start image, optional");
        let change = slider(0.1, 1.0, 0.05, 2, "Low keeps the start image, high moves away from it");
        let start_part = gtk::Box::new(gtk::Orientation::Vertical, 4);
        start_part.append(&start.root);
        start_part.append(&row(&[&name("Change"), &change]));
        body.append(&start_part);

        let loras = gtk::Box::new(gtk::Orientation::Vertical, 3);
        let add_lora = gtk::MenuButton::builder().label("Add a LoRA").halign(gtk::Align::Start).build();
        let lora_part = gtk::Box::new(gtk::Orientation::Vertical, 4);
        lora_part.append(&loras);
        lora_part.append(&row(&[&add_lora, &open_folder(Folder::Loras)]));
        body.append(&lora_part);

        let seed = gtk::Entry::builder().placeholder_text("Random").input_purpose(gtk::InputPurpose::Digits).hexpand(true).width_chars(8).build();
        let keep_seed = gtk::ToggleButton::builder().label("Keep").tooltip_text("Use this seed again instead of a new one each time").build();
        let count = gtk::SpinButton::with_range(1.0, 32.0, 1.0);
        count.set_tooltip_text(Some("How many images to make"));
        count.update_property(&[gtk::accessible::Property::Label("How many images")]);
        seed.update_property(&[gtk::accessible::Property::Label("Seed")]);
        body.append(&row(&[&name("Seed"), &seed, &keep_seed, &name("Images"), &count]));

        // Everything a flower already chose, for when it should be otherwise.
        let step_count = gtk::SpinButton::with_range(1.0, 150.0, 1.0);
        let cfg = gtk::SpinButton::with_range(1.0, 20.0, 0.1);
        cfg.set_digits(1);
        cfg.set_tooltip_text(Some("1 turns the negative prompt off and halves the work"));
        let (sampler, scheduler) = (choices(&SAMPLERS), choices(&SCHEDULERS));
        let g = grid();
        line(&g, 0, "Steps", &step_count);
        line(&g, 1, "CFG", &cfg);
        line(&g, 2, "Sampler", &sampler);
        line(&g, 3, "Scheduler", &scheduler);
        let edit_more = grid();
        let hold_a = slider(0.0, 10.0, 0.1, 1, "How closely to keep the first image when there are two");
        let grounding = slider(384.0, 1536.0, 64.0, 0, "Lower follows the instruction harder, higher keeps more likeness");
        let place_names = PLACEMENTS.map(|p| match p {
            "aligned (trained)" => "In place",
            "beside (right of target)" => "Beside, moves freely",
            _ => "Content only, experimental",
        });
        let (place, place_a) = (choices(&place_names), choices(&place_names));
        line(&edit_more, 0, "First image hold", &hold_a);
        line(&edit_more, 1, "Grounding", &grounding);
        line(&edit_more, 2, "Reference", &place);
        line(&edit_more, 3, "First image", &place_a);
        let more = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(5).build();
        more.append(&edit_more);
        more.append(&g);
        body.append(&gtk::Expander::builder().label("Fine tuning").child(&more).build());

        // The main button, always in view.
        let flower = Flower::new(22, 8);
        let generate_label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).build();
        let inside = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
        inside.append(&flower.area);
        inside.append(&generate_label);
        let generate = gtk::Button::builder().child(&inside).hexpand(true).css_classes(["generate"]).build();
        let stop = gtk::Button::builder().label("Stop").tooltip_text("Stop this image and clear the ones waiting (Esc)").visible(false).build();
        let status = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["note"]).build();
        let progress = gtk::ProgressBar::builder().visible(false).build();
        let foot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(5).css_classes(["bench-foot"]).build();
        let grid = gtk::MenuButton::builder().icon_name("view-grid-symbolic").tooltip_text("Compare: make this in several ways, side by side").build();
        foot.append(&row(&[&generate, &grid, &stop]));
        foot.append(&progress);
        status.set_hexpand(true);
        let queue_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        let queue_scroll = gtk::ScrolledWindow::builder().child(&queue_list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(320).min_content_width(340).build();
        let queue = gtk::MenuButton::builder().popover(&gtk::Popover::builder().child(&queue_scroll).build()).valign(gtk::Align::Start).tooltip_text("See, reorder or remove the images that are waiting").visible(false).build();
        foot.append(&row(&[&status, &queue]));

        let scroll = gtk::ScrolledWindow::builder().child(&body).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(330).css_classes(["bench"]).build();
        root.append(&scroll);
        root.append(&foot);

        Bench {
            root, task_row, tasks, convert_row, convert, real_row, real, adapter_part, words, magic, background,
            upscale_part, upscale_to, upscale_strength, upscale_note, steps_part, size_part, snapback, tuning: g,
            edit_part, pictures, protect, hold_still, transparent, old_print, extend, extend_note, adapters, adapter_note, prompt, buffers, prompt_hint, negative, style_row, style, hold_row, hold,
            boxes_part, draw_boxes, boxes_menu, boxes, start_part, start, change, steps, steps_note, shape, area, flip,
            match_source, size, loras, add_lora, seed, keep_seed, count, model, model_notes, model_warning, own_turbo, text_encoder, vae, step_count, cfg, sampler, scheduler,
            edit_more, hold_a, grounding, place, place_a, generate, generate_label, flower, stop, grid, queue, queue_list, status, progress,
        }
    }

    /// Rebuilds the flowers for a mode. `pick` gets the index of the one clicked.
    pub fn show_steps(&self, mode: Mode, pick: impl Fn(usize) + Clone + 'static) {
        while let Some(c) = self.steps.first_child() {
            self.steps.remove(&c);
        }
        let mut group: Option<gtk::ToggleButton> = None;
        for (n, s) in speeds(mode).iter().enumerate() {
            let flower = Flower::new(34, s.steps);
            let inside = gtk::Box::new(gtk::Orientation::Vertical, 1);
            inside.append(&flower.area);
            inside.append(&gtk::Label::new(Some(&format!("{} steps", s.steps))));
            let b = gtk::ToggleButton::builder().child(&inside).tooltip_text(s.about).build();
            b.set_group(group.as_ref());
            group.get_or_insert_with(|| b.clone());
            let petals = s.steps;
            b.connect_toggled(move |b| flower.set(petals, if b.is_active() { petals } else { 0 }));
            let pick = pick.clone();
            b.connect_clicked(move |_| pick(n));
            self.steps.append(&b);
        }
    }

    /// Fills the chosen flower; a hand-tuned recipe matches none of them.
    pub fn choose_steps(&self, chosen: Option<usize>) {
        let mut child = self.steps.first_child();
        let mut n = 0;
        while let Some(c) = child {
            if let Some(b) = c.downcast_ref::<gtk::ToggleButton>() {
                b.set_active(chosen == Some(n));
            }
            n += 1;
            child = c.next_sibling();
        }
    }

    pub fn text(&self, mode: Mode) -> glib::GString {
        let b = &self.buffers[mode as usize];
        b.text(&b.start_iter(), &b.end_iter(), false)
    }
}
