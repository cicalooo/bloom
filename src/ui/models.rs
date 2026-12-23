//! The Models page: set up ComfyUI, sign in, and download only what you want.
use crate::catalogue::{File, GROUPS, Item};
use crate::engine::{Download, Engine};
use crate::hf;
use crate::library::{Entry, Folder, Library, LoraRole};
use gtk::prelude::*;
use gtk::{gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

struct Row {
    item: &'static Item,
    button: gtk::Button,
    state: gtk::Label,
    bar: gtk::ProgressBar,
}

pub struct Models {
    pub root: gtk::ScrolledWindow,
    pub set_up: gtk::Button,
    pub setup_note: gtk::Label,
    pub setup_part: gtk::Box,
    pub folders: gtk::Box,
    pub add_folder: gtk::Button,
    pub add_file: gtk::Button,
    pub shelves: Vec<(Folder, gtk::Expander)>,
    account: gtk::Label,
    sign_in: gtk::Button,
    address: gtk::Entry,
    found: gtk::Box,
    rows: RefCell<Vec<Row>>,
    missing: RefCell<Vec<Vec<File>>>,
    active: RefCell<HashMap<String, Download>>,
    signing_in: Cell<bool>,
    engine: Arc<Engine>,
}

fn text(s: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(s).xalign(0.0).wrap(true).css_classes([class]).build()
}

fn part(title: &str) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(5).build();
    b.append(&text(title, "group-title"));
    b
}

impl Models {
    pub fn new(engine: &Arc<Engine>) -> Rc<Models> {
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(12).margin_bottom(24).margin_start(16).margin_end(16).build();

        let set_up = gtk::Button::builder().label("Set up ComfyUI").halign(gtk::Align::Start).css_classes(["generate"]).build();
        let setup_note = text("bloom runs its own copy of ComfyUI, about 7 GB, and leaves any other install alone.", "note");
        let setup_part = part("ComfyUI");
        setup_part.append(&setup_note);
        setup_part.append(&set_up);
        body.append(&setup_part);

        // What is on disk, however it got there.
        let library = part("In your library");
        library.append(&text("Copy .safetensors files into these folders, or drop them anywhere in bloom. New ones show up within a few seconds.", "note"));
        let mut shelves = vec![];
        for folder in Folder::ALL {
            let shelf = gtk::Expander::builder().hexpand(true).expanded(true).build();
            let line = gtk::Box::builder().spacing(8).build();
            let open = super::bench::open_folder(folder);
            open.set_valign(gtk::Align::Start);
            line.append(&shelf);
            line.append(&open);
            library.append(&line);
            shelves.push((folder, shelf));
        }
        body.append(&library);

        let mut rows = vec![];
        for group in GROUPS {
            let g = part(group.title);
            for item in group.items {
                let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
                words.append(&text(item.title, "row-title"));
                words.append(&text(item.about, "note"));
                if let Some(page) = item.terms() {
                    let link = gtk::LinkButton::builder().uri(page).label("Accept the terms on Hugging Face first").halign(gtk::Align::Start).css_classes(["terms"]).build();
                    words.append(&link);
                }
                let bar = gtk::ProgressBar::builder().visible(false).margin_top(4).build();
                words.append(&bar);
                let state = gtk::Label::builder().css_classes(["note"]).build();
                let button = gtk::Button::builder().valign(gtk::Align::Center).build();
                button.update_property(&[gtk::accessible::Property::Description(item.title)]);
                let line = gtk::Box::builder().spacing(16).build();
                line.append(&words);
                line.append(&state);
                line.append(&button);
                g.append(&line);
                rows.push(Row { item, button, state, bar });
            }
            body.append(&g);
        }

        let hub = part("Anything else on Hugging Face");
        let account = text("", "note");
        account.set_hexpand(true);
        let sign_in = gtk::Button::builder().label("Sign in").visible(false).build();
        let line = gtk::Box::builder().spacing(16).build();
        line.append(&account);
        line.append(&sign_in);
        hub.append(&line);
        let address = gtk::Entry::builder().placeholder_text("Paste a model page address, or owner/name").hexpand(true).build();
        address.update_property(&[gtk::accessible::Property::Label("Hugging Face address")]);
        let find = gtk::Button::with_label("Find files");
        let line = gtk::Box::builder().spacing(8).build();
        line.append(&address);
        line.append(&find);
        hub.append(&line);
        let found = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        hub.append(&found);
        body.append(&hub);

        let local = part("On this computer");
        local.append(&text("bloom can also read models from a folder another ComfyUI uses, without copying them.", "note"));
        let folders = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        local.append(&folders);
        let (add_file, add_folder) = (gtk::Button::with_label("Add a file"), gtk::Button::with_label("Read from a folder"));
        let line = gtk::Box::builder().spacing(8).build();
        line.append(&add_file);
        line.append(&add_folder);
        local.append(&line);
        body.append(&local);

        // A readable column rather than rows stretched across the window.
        let column = gtk::Box::builder().halign(gtk::Align::Center).build();
        body.set_width_request(640);
        column.append(&body);
        let root = gtk::ScrolledWindow::builder().child(&column).hscrollbar_policy(gtk::PolicyType::Never).build();

        let me = Rc::new(Models {
            root, set_up, setup_note, setup_part, folders, add_folder, add_file, shelves, account, sign_in, address, found,
            rows: RefCell::new(rows),
            missing: RefCell::default(),
            active: RefCell::default(),
            signing_in: Cell::new(false),
            engine: engine.clone(),
        });
        for (n, row) in me.rows.borrow().iter().enumerate() {
            row.button.connect_clicked(glib::clone!(#[weak] me, move |_| me.press(n)));
        }
        find.connect_clicked(glib::clone!(#[weak] me, move |_| me.find()));
        me.address.connect_activate(glib::clone!(#[weak] me, move |_| me.find()));
        me.sign_in.connect_clicked(glib::clone!(#[weak] me, move |_| me.sign_in()));
        me.check_account();
        me
    }

    fn press(&self, n: usize) {
        let files = self.missing.borrow().get(n).cloned().unwrap_or_default();
        let active: Vec<&File> = files.iter().filter(|f| self.is_active(f.name())).collect();
        if active.is_empty() {
            files.into_iter().for_each(|f| self.engine.download(f));
        } else {
            active.iter().for_each(|f| self.engine.stop_download(f.name()));
        }
    }

    pub fn is_active(&self, file: &str) -> bool {
        matches!(self.active.borrow().get(file), Some(Download::Waiting | Download::Progress(..)))
    }

    /// Bytes fetched and wanted across these files, if any is on its way.
    pub fn progress(&self, files: &[File]) -> Option<(u64, u64)> {
        if !files.iter().any(|f| self.is_active(f.name())) {
            return None;
        }
        let active = self.active.borrow();
        Some(files.iter().fold((0, 0), |(done, all), f| match active.get(f.name()) {
            Some(Download::Progress(d, t)) => (done + d, all + t),
            Some(Download::Done) => (done + f.bytes, all + f.bytes),
            _ => (done, all + f.bytes),
        }))
    }

    pub fn failure(&self, files: &[File]) -> Option<String> {
        let active = self.active.borrow();
        files.iter().find_map(|f| match active.get(f.name()) {
            Some(Download::Failed(why)) => Some(why.clone()),
            _ => None,
        })
    }

    pub fn note(&self, file: &str, state: Download) {
        self.active.borrow_mut().insert(file.into(), state);
    }

    pub fn refresh(&self, lib: &Library) {
        let rows = self.rows.borrow();
        self.missing.replace(rows.iter().map(|r| r.item.missing(lib)).collect());
        for (row, files) in rows.iter().zip(self.missing.borrow().iter()) {
            let left: u64 = files.iter().map(|f| f.bytes).sum();
            let progress = self.progress(files);
            let failed = self.failure(files);
            row.button.set_visible(!files.is_empty());
            row.button.set_label(if progress.is_some() { "Pause" } else { "Download" });
            row.bar.set_visible(progress.is_some());
            row.state.remove_css_class("done");
            row.state.set_label(&match (&progress, &failed) {
                _ if files.is_empty() => {
                    row.state.add_css_class("done");
                    "Ready".into()
                }
                (Some((done, all)), _) => {
                    row.bar.set_fraction(*done as f64 / (*all).max(1) as f64);
                    format!("{} of {}", hf::size(*done), hf::size(*all))
                }
                (None, Some(_)) => "Stopped".into(),
                _ => hf::size(left),
            });
            row.state.set_tooltip_text(failed.as_deref());
        }
    }

    /// Lists every model file bloom can see, and says which it can use.
    pub fn show_library(&self, lib: &Library) {
        for (folder, shelf) in &self.shelves {
            let files: Vec<&Entry> = lib.entries.iter().filter(|e| e.folder == *folder).collect();
            shelf.set_label(Some(&match files.len() {
                0 => format!("No {} yet", folder.title()),
                1 => format!("1 file in {}", folder.title()),
                n => format!("{n} files in {}", folder.title()),
            }));
            let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(14).build();
            for e in files {
                let name = gtk::Label::builder().label(e.title()).xalign(0.0).hexpand(true).ellipsize(pango::EllipsizeMode::Middle).tooltip_text(e.path.display().to_string()).build();
                let line = gtk::Box::builder().spacing(12).build();
                line.append(&name);
                line.append(&gtk::Label::builder().label(use_of(e)).css_classes(["note"]).build());
                line.append(&gtk::Label::builder().label(hf::size(e.bytes)).width_chars(8).xalign(1.0).css_classes(["note"]).build());
                list.append(&line);
            }
            shelf.set_child(Some(&list));
        }
    }

    fn check_account(self: &Rc<Self>) {
        let http = self.engine.http.clone();
        let who = self.engine.rt.spawn(async move { hf::whoami(&http).await });
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = me)] self, async move {
            let (line, offer) = match who.await {
                Ok(Ok(Some(name))) => (format!("Signed in as {name}"), false),
                Ok(Ok(None)) => ("Not signed in. Only models that ask you to accept terms need it.".into(), true),
                _ => ("Hugging Face can't be reached right now".into(), true),
            };
            me.account.set_label(&line);
            me.sign_in.set_visible(offer);
            me.sign_in.set_sensitive(true);
            me.signing_in.set(false);
        }));
    }

    fn sign_in(self: &Rc<Self>) {
        if self.signing_in.replace(true) {
            return;
        }
        self.sign_in.set_sensitive(false);
        self.account.set_label("Asking Hugging Face for a code");
        let (tx, rx) = async_channel::bounded(1);
        let login = self.engine.rt.spawn(hf::sign_in(move |url, code| drop(tx.try_send((url, code)))));
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = me)] self, async move {
            if let Ok((url, code)) = rx.recv().await {
                me.account.set_label(&format!("Confirm the code {code} in your browser. bloom carries on by itself."));
                let window = me.root.root().and_downcast::<gtk::Window>();
                let _ = gtk::UriLauncher::new(&url).launch_future(window.as_ref()).await;
            }
            match login.await {
                Ok(Ok(())) => me.check_account(),
                Ok(Err(e)) => {
                    me.account.set_label(&crate::engine::plain(&e));
                    me.sign_in.set_sensitive(true);
                    me.signing_in.set(false);
                }
                Err(_) => me.check_account(),
            }
        }));
    }

    fn find(self: &Rc<Self>) {
        while let Some(c) = self.found.first_child() {
            self.found.remove(&c);
        }
        let Some((repo, file)) = hf::parse_address(&self.address.text()) else {
            self.found.append(&text("Use an address such as huggingface.co/owner/name", "note"));
            return;
        };
        let waiting = text("Looking", "note");
        self.found.append(&waiting);
        let (http, asked) = (self.engine.http.clone(), repo.clone());
        let list = self.engine.rt.spawn(async move { hf::list(&http, &asked).await });
        glib::spawn_future_local(glib::clone!(#[weak(rename_to = me)] self, async move {
            let list = list.await;
            me.found.remove(&waiting);
            let files = match list {
                Ok(Ok(files)) => files,
                Ok(Err(e)) => return me.found.append(&text(&crate::engine::plain(&e), "note")),
                Err(_) => return,
            };
            let files: Vec<_> = files.into_iter().filter(|f| file.as_ref().is_none_or(|want| *want == f.path)).collect();
            if files.is_empty() {
                me.found.append(&text("There are no .safetensors files there", "note"));
            }
            for f in files {
                me.found.append(&me.found_row(&repo, f));
            }
        }));
    }

    fn found_row(&self, repo: &str, f: hf::Remote) -> gtk::Box {
        let name = gtk::Label::builder().label(&f.path).xalign(0.0).hexpand(true).ellipsize(pango::EllipsizeMode::Middle).tooltip_text(&f.path).build();
        let folder = gtk::DropDown::from_strings(&["Model", "Text encoder", "VAE", "LoRA"]);
        folder.set_tooltip_text(Some("What kind of file this is"));
        let path = f.path.to_lowercase();
        // A guess the person can correct before downloading.
        let guess = match () {
            _ if path.contains("lora") => 3,
            _ if path.contains("vae") => 2,
            _ if path.contains("text_encoder") || path.contains("clip") => 1,
            _ if f.bytes < 3_000_000_000 => 3,
            _ => 0,
        };
        folder.set_selected(guess);
        let get = gtk::Button::with_label("Download");
        let (engine, repo) = (self.engine.clone(), repo.to_owned());
        let size = hf::size(f.bytes);
        get.connect_clicked(glib::clone!(#[weak] folder, move |b| {
            let folder = Folder::ALL[folder.selected() as usize];
            engine.download(File { repo: repo.clone(), path: f.path.clone(), folder, bytes: f.bytes });
            b.set_sensitive(false);
            b.set_label("Added");
        }));
        let row = gtk::Box::builder().spacing(8).build();
        row.append(&name);
        row.append(&text(&size, "note"));
        row.append(&folder);
        row.append(&get);
        row
    }

    /// Lists the extra model folders; `forget` gets the index to drop.
    pub fn show_folders(&self, paths: &[std::path::PathBuf], forget: impl Fn(usize) + Clone + 'static) {
        while let Some(c) = self.folders.first_child() {
            self.folders.remove(&c);
        }
        for (n, p) in paths.iter().enumerate() {
            let label = text(&p.display().to_string(), "note");
            label.set_hexpand(true);
            let drop = gtk::Button::builder().label("Stop reading").css_classes(["quiet"]).build();
            let forget = forget.clone();
            drop.connect_clicked(move |_| forget(n));
            let row = gtk::Box::builder().spacing(8).build();
            row.append(&label);
            row.append(&drop);
            self.folders.append(&row);
        }
    }
}

fn use_of(e: &Entry) -> &'static str {
    match (e.folder, e.role, e.family) {
        (Folder::TextEncoders | Folder::Vae, ..) => "",
        (Folder::Loras, LoraRole::Speed, _) => "Step adapter",
        (Folder::Loras, LoraRole::Edit, _) => "Task adapter",
        (_, _, Some(model)) => model.title(),
        (Folder::Loras, _, None) => "May not fit",
        (_, _, None) => "Not for bloom",
    }
}

pub fn safetensors_filter() -> gio::ListStore {
    let f = gtk::FileFilter::new();
    f.set_name(Some("Model files"));
    f.add_suffix("safetensors");
    let store = gio::ListStore::new::<gtk::FileFilter>();
    store.append(&f);
    store
}
