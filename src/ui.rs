use adw::prelude::*;
use anyhow::{Result, ensure};
use gtk::{
    Box as Panel, Button, Label,
    Orientation::{Horizontal as H, Vertical as V},
    gdk, gio,
};
use opaca_redact::{
    model::*,
    storage,
    worker::{self, Cancel, Job, Reply},
};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::Instant,
};
const PRIVATE: &str = "Private · Requires original · Unencrypted · Do not share";
type Shared = Rc<RefCell<Editor>>;
type Callback = Box<dyn FnOnce(&mut Editor) + Send>;
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Black,
    Replace,
}
#[derive(Default)]
struct Drag {
    start: (f64, f64),
    base: Rect,
    corner: usize,
    pan: Option<(f64, f64)>,
    draft: Option<Rect>,
    anchor: Option<usize>,
}
struct Session {
    path: PathBuf,
    data: Arc<Vec<u8>>,
    project: Project,
    saved: Option<(PathBuf, Hash)>,
    dirty: bool,
    expired: bool,
}
struct Editor {
    me: std::rc::Weak<RefCell<Editor>>,
    tx: async_channel::Sender<Callback>,
    window: adw::ApplicationWindow,
    canvas: gtk::DrawingArea,
    logo: gtk::gdk_pixbuf::Pixbuf,
    stop: Cancel,
    side: Panel,
    inspector: Panel,
    title: Label,
    status: Label,
    info: Label,
    hint: Label,
    detail: Label,
    tools: [gtk::ToggleButton; 3],
    session: Option<Session>,
    page: usize,
    selected: Option<u64>,
    tool: Tool,
    zoom: f64,
    pan: (f64, f64),
    space: bool,
    drag: Option<Drag>,
    surface: Option<cairo::ImageSurface>,
    glyphs: Vec<(char, Rect)>,
    load: Cancel,
    revision: u64,
    busy: bool,
    choosing: std::cell::Cell<bool>,
    selection: Vec<Rect>,
    cover: Button,
    previews: preview::Previews,
    preparing: bool,
    publishing: bool,
    review_window: glib::WeakRef<gtk::Window>,
    #[cfg(feature = "gui-test")]
    last_review: Option<Hash>,
}
fn label(s: &str) -> Label {
    let l = Label::new(Some(s));
    l.set_xalign(0.);
    l
}
fn button(p: &Panel, name: &str, cb: impl Fn() + 'static) -> Button {
    let b = Button::with_label(name);
    if let Some(description) = match name {
        "‹" => Some("Previous page"),
        "›" => Some("Next page"),
        "−" => Some("Zoom out"),
        "+" => Some("Zoom in"),
        "?" => Some("Keyboard shortcuts"),
        _ => None,
    } {
        b.update_property(&[gtk::accessible::Property::Label(description)]);
    }
    b.connect_clicked(move |_| cb());
    p.append(&b);
    b
}
fn margins(w: &impl IsA<gtk::Widget>, n: i32) {
    w.set_margin_top(n);
    w.set_margin_bottom(n);
    w.set_margin_start(n);
    w.set_margin_end(n)
}
fn wrap(s: &str) -> Label {
    let l = label(s);
    l.set_wrap(true);
    l.set_max_width_chars(26);
    l
}
fn action(me: &Shared, f: impl Fn(&mut Editor) + 'static) -> impl Fn() + 'static {
    let weak = Rc::downgrade(me);
    move || {
        if let Some(rc) = weak.upgrade() {
            f(&mut rc.borrow_mut())
        }
    }
}
fn background<T: Send + 'static>(
    tx: async_channel::Sender<Callback>,
    job: impl FnOnce() -> Result<T> + Send + 'static,
    done: impl FnOnce(&mut Editor, Result<T>) + Send + 'static,
) {
    // Keep GTK nonblocking even when a parser stalls. Reject excess work
    // through the ordinary completion path so busy flags always clear.
    type Work = Box<dyn FnOnce(bool) + Send>;
    static POOL: std::sync::OnceLock<async_channel::Sender<Work>> = std::sync::OnceLock::new();
    let queue = POOL.get_or_init(|| {
        let (queue, rx) = async_channel::bounded::<Work>(12);
        for _ in 0..4 {
            let rx = rx.clone();
            std::thread::spawn(move || {
                while let Ok(task) = rx.recv_blocking() {
                    task(true)
                }
            });
        }
        queue
    });
    let work: Work = Box::new(move |run| {
        if run {
            let result = job();
            let _ = tx.send_blocking(Box::new(move |e| done(e, result)));
        } else {
            glib::spawn_future_local(async move {
                let _ = tx
                    .send(Box::new(move |e| {
                        done(e, Err(anyhow::anyhow!("Too many pending actions. Retry.")))
                    }))
                    .await;
            });
        }
    });
    if let Err(full) = queue.try_send(work) {
        full.into_inner()(false)
    }
}
fn surface(f: Frame) -> Result<cairo::ImageSurface> {
    ensure!(f.grid.len_rgb() == f.rgb.len(), "Bad preview size");
    from_packed(f.grid, packed_surface(f))
}
fn packed_surface(f: Frame) -> Vec<u8> {
    let mut data = Vec::with_capacity(f.rgb.len() / 3 * 4);
    for px in f.rgb.chunks_exact(3) {
        data.extend_from_slice(&[px[2], px[1], px[0], 255])
    }
    data
}
fn from_packed(grid: Grid, data: Vec<u8>) -> Result<cairo::ImageSurface> {
    Ok(cairo::ImageSurface::create_for_data(
        data,
        cairo::Format::Rgb24,
        grid.w as i32,
        grid.h as i32,
        grid.w as i32 * 4,
    )?)
}
const APP_ID: &str = "io.snapcraft.opaca";
const DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");

pub fn run() {
    glib::set_application_name("Opaca");
    gio::resources_register_include!("opaca.gresource").expect("Opaca icons");
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.set_option_context_summary(Some(DESCRIPTION));
    app.set_option_context_parameter_string(Some("[FILE]"));
    app.set_option_context_description(Some(
        "Open one local PDF, PNG, JPEG or private Opaca project (.opaca).",
    ));
    app.connect_startup(|_| gtk::Window::set_default_icon_name(APP_ID));
    let current = Rc::new(RefCell::new(std::rc::Weak::<RefCell<Editor>>::new()));
    let present = move |app: &adw::Application| {
        if let Some(editor) = current.borrow().upgrade() {
            editor.borrow().window.present();
            return editor;
        }
        let editor = build(app);
        current.replace(Rc::downgrade(&editor));
        editor
    };
    let activate = present.clone();
    app.connect_activate(move |app| {
        activate(app);
    });
    app.connect_open(move |app, files, _| {
        let editor = present(app);
        let mut e = editor.borrow_mut();
        // Native file choosers are separate from libadwaita's dialog stack.
        // A second launch must not swap documents under a pending save or export.
        if e.choosing.get()
            || e.window.visible_dialog().is_some()
            || e.review_window.upgrade().is_some_and(|w| w.is_visible())
        {
            e.say("Finish the current dialog before opening another file.");
        } else if let [file] = files
            && let Some(path) = file.path()
        {
            e.before(Action::File(path));
        } else {
            e.say("Open one local file at a time.");
        }
    });
    app.run();
}
fn build(app: &adw::Application) -> Shared {
    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Opaca")
        .default_width(1160)
        .default_height(810)
        .build();
    let root = Panel::new(V, 0);
    win.set_content(Some(&root));
    let bar = adw::HeaderBar::new();
    let title = label("Opaca");
    title.add_css_class("heading");
    title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    bar.set_title_widget(Some(&title));
    root.append(&bar);
    let left = Panel::new(H, 5);
    let right = Panel::new(H, 5);
    bar.pack_start(&left);
    bar.pack_end(&right);
    let toolbar = Panel::new(H, 6);
    margins(&toolbar, 7);
    root.append(&toolbar);
    let group = Panel::new(H, 0);
    group.add_css_class("linked");
    toolbar.append(&group);
    let tools = ["Select", "Blackout", "Replace Text"].map(|s| {
        let b = gtk::ToggleButton::with_label(s);
        group.append(&b);
        b
    });
    tools[1].set_group(Some(&tools[0]));
    tools[2].set_group(Some(&tools[0]));
    tools[1].set_active(true);
    let hint = label("Drag across private content to cover it.");
    hint.set_hexpand(true);
    hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
    hint.add_css_class("dim-label");
    hint.set_margin_start(10);
    toolbar.append(&hint);
    let compact_hint = label("");
    compact_hint.add_css_class("dim-label");
    compact_hint.set_margin_start(12);
    compact_hint.set_margin_bottom(6);
    compact_hint.set_visible(false);
    hint.bind_property("label", &compact_hint, "label")
        .sync_create()
        .build();
    root.append(&compact_hint);
    let body = Panel::new(H, 0);
    body.set_vexpand(true);
    root.append(&body);
    let side = Panel::new(V, 10);
    side.set_width_request(132);
    margins(&side, 12);
    body.append(&side);
    let canvas = gtk::DrawingArea::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);
    canvas.set_focusable(true);
    body.append(&canvas);
    let inspector = Panel::new(V, 10);
    inspector.set_width_request(205);
    margins(&inspector, 14);
    body.append(&inspector);
    let detail = wrap("Draw a box to begin.");
    let info = label("Page —");
    let footer = Panel::new(H, 6);
    margins(&footer, 6);
    root.append(&footer);
    let status = label("Open a local PDF, PNG or JPEG.");
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    footer.append(&status);
    footer.append(&info);
    let cover = Button::with_label("Cover selection");
    cover.set_visible(false);
    toolbar.append(&cover);
    canvas.update_property(&[gtk::accessible::Property::Label(
        "Document page. Drag to edit, or press Control B for a numeric region.",
    )]);
    let (tx, rx) = async_channel::bounded::<Callback>(16);
    let me = Rc::new_cyclic(|weak| {
        RefCell::new(Editor {
            me: weak.clone(),
            tx,
            window: win.clone(),
            canvas: canvas.clone(),
            logo: gtk::gdk_pixbuf::Pixbuf::from_resource(
                "/io/snapcraft/opaca/icons/128x128/apps/io.snapcraft.opaca.png",
            )
            .expect("Opaca logo"),
            stop: Cancel::default(),
            side: side.clone(),
            inspector: inspector.clone(),
            title,
            status,
            info,
            hint,
            detail: detail.clone(),
            tools: tools.clone(),
            session: None,
            page: 0,
            selected: None,
            tool: Tool::Black,
            zoom: 0.,
            pan: (0., 0.),
            space: false,
            drag: None,
            surface: None,
            glyphs: vec![],
            load: Cancel::default(),
            revision: 0,
            busy: false,
            choosing: Default::default(),
            selection: Vec::new(),
            cover: cover.clone(),
            previews: Default::default(),
            preparing: false,
            publishing: false,
            review_window: glib::WeakRef::new(),
            #[cfg(feature = "gui-test")]
            last_review: None,
        })
    });
    let weak = Rc::downgrade(&me);
    glib::spawn_future_local(async move {
        while let Ok(cb) = rx.recv().await {
            if let Some(rc) = weak.upgrade() {
                cb(&mut rc.borrow_mut())
            } else {
                break;
            }
        }
    });
    let cb = action(&me, Editor::cover_selection);
    cover.connect_clicked(move |_| cb());
    let add = |p: &Panel, s: &str, f: fn(&mut Editor)| button(p, s, action(&me, f));
    add(&left, "Open Document", |e| e.before(Action::Open(false)));
    let open_project = add(&left, "Open Private Project", |e| {
        e.before(Action::Open(true))
    });
    let save_project = add(&right, "Save Project", |e| e.save(false, None));
    let export = add(&right, "Export Copy", Editor::export);
    export.add_css_class("suggested-action");
    for (i, t) in tools.iter().enumerate() {
        let cb = action(&me, move |e| {
            e.set_tool([Tool::Select, Tool::Black, Tool::Replace][i])
        });
        t.connect_clicked(move |_| cb());
    }
    add(&toolbar, "Find", Editor::find);
    add(&toolbar, "Stop", |e| e.stop.store(true, Ordering::Release));
    add(&toolbar, "Undo", |e| e.step(false));
    add(&toolbar, "Redo", |e| e.step(true));
    add(&toolbar, "?", Editor::help).set_tooltip_text(Some("Keyboard shortcuts"));
    let pages = label("PAGES");
    pages.add_css_class("caption-heading");
    side.append(&pages);
    let head = label("Inspector");
    head.add_css_class("title-3");
    inspector.append(&head);
    inspector.append(&detail);
    add(&inspector, "Edit region…", |e| {
        if let Some(a) = e.selected().cloned() {
            e.properties(a)
        }
    });
    add(&inspector, "Duplicate", Editor::duplicate);
    add(&inspector, "Delete", Editor::delete);
    let spacer = Panel::new(V, 0);
    spacer.set_vexpand(true);
    inspector.append(&spacer);
    add(&inspector, "Save Project As…", |e| e.save(true, None));
    add(&inspector, "Locate Original…", Editor::locate);
    let private = wrap(PRIVATE);
    let compact_private = label(PRIVATE);
    compact_private.add_css_class("caption");
    compact_private.set_margin_start(12);
    compact_private.set_visible(false);
    root.append(&compact_private);
    private.add_css_class("caption");
    inspector.append(&private);
    add(&footer, "‹", |e| e.go(-1)).set_tooltip_text(Some("Previous page"));
    add(&footer, "›", |e| e.go(1)).set_tooltip_text(Some("Next page"));
    add(&footer, "−", |e| e.magnify(0.8, None)).set_tooltip_text(Some("Zoom out"));
    add(&footer, "+", |e| e.magnify(1.25, None)).set_tooltip_text(Some("Zoom in"));
    add(&footer, "Fit Page", |e| e.fit(false));
    add(&footer, "Fit Width", |e| e.fit(true));
    let state = me.clone();
    canvas.set_draw_func(move |_, cr, w, h| {
        let mut e = state.borrow_mut();
        e.update_tile(w, h);
        e.draw(cr, w, h);
    });
    let gesture = gtk::GestureDrag::new();
    let state = me.clone();
    gesture.connect_drag_begin(move |_, x, y| state.borrow_mut().begin(x, y));
    let state = me.clone();
    gesture.connect_drag_update(move |_, x, y| state.borrow_mut().drag_to(x, y, false));
    let state = me.clone();
    gesture.connect_drag_end(move |_, x, y| state.borrow_mut().drag_to(x, y, true));
    canvas.add_controller(gesture);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let state = me.clone();
    scroll.connect_scroll(move |c, x, y| {
        let mut e = state.borrow_mut();
        if c.current_event_state()
            .contains(gdk::ModifierType::CONTROL_MASK)
        {
            let pos = c
                .current_event()
                .and_then(|v| v.position())
                .and_then(|(x, y)| {
                    e.window
                        .compute_point(&e.canvas, &gtk::graphene::Point::new(x as f32, y as f32))
                })
                .map(|p| (p.x() as f64, p.y() as f64));
            e.magnify(1.15f64.powf(-y), pos);
        } else {
            e.pan.0 -= x * 32.;
            e.pan.1 -= y * 32.;
            e.canvas.queue_draw()
        }
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);
    let keys = gtk::EventControllerKey::new();
    let state = me.clone();
    keys.connect_key_pressed(move |_, k, _, m| state.borrow_mut().key(k, m));
    let state = me.clone();
    keys.connect_key_released(move |_, k, _, _| {
        if k == gdk::Key::space {
            state.borrow_mut().space = false
        }
    });
    win.add_controller(keys);
    let drop = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
    let state = me.clone();
    drop.connect_drop(move |_, v, _, _| {
        if let Some(p) = v.get::<gio::File>().ok().and_then(|f| f.path()) {
            state.borrow_mut().before(Action::File(p));
            true
        } else {
            false
        }
    });
    win.add_controller(drop);
    let state = me.clone();
    win.connect_close_request(move |_| {
        state.borrow_mut().before(Action::Close);
        glib::Propagation::Stop
    });
    let state = me.clone();
    canvas.connect_resize(move |_, _, _| {
        // Never hide siblings during allocation. GTK needs a fresh layout pass.
        let state = state.clone();
        let compact_hint = compact_hint.clone();
        let compact_private = compact_private.clone();
        let open_project = open_project.clone();
        let save_project = save_project.clone();
        glib::idle_add_local_once(move || {
            let Ok(e) = state.try_borrow() else { return };
            let w = &e.window;
            let width = w.width();
            let compact = width < 820;
            e.side.set_visible(width >= 930);
            compact_hint.set_visible(width < 930);
            e.hint.set_visible(width >= 930);
            e.inspector.set_visible(!compact);
            compact_private.set_visible(compact);
            open_project.set_label(if compact {
                "Project…"
            } else {
                "Open Private Project"
            });
            save_project.set_label(if compact { "Save" } else { "Save Project" });
            if e.session.is_some() {
                e.zoom_label();
            }
            e.canvas.queue_draw();
        });
    });
    let weak = me.borrow().me.clone();
    glib::timeout_add_seconds_local(2, move || {
        let Some(rc) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let e = rc.borrow();
        if let Some(s) = &e.session
            && !s.expired
            && !e.busy
        {
            let id = Arc::downgrade(&s.data);
            let stamp = s.project.renderer.clone();
            let review = e
                .review_window
                .upgrade()
                .filter(|w| w.is_visible())
                .map(|_| (s.path.clone(), s.project.doc.hash));
            let token = e.stop.clone();
            background(
                e.tx.clone(),
                move || {
                    Ok((
                        opaca_redact::rendering::check(&stamp).is_ok(),
                        review.is_none_or(|(path, hash)| storage::original(&path, hash).is_ok()),
                    ))
                },
                move |e, result| {
                    let Ok((render_ok, source_ok)) = result else {
                        return;
                    };
                    if e.busy || (render_ok && source_ok) {
                        return;
                    }
                    let Some(session) = &mut e.session else {
                        return;
                    };
                    if session.expired || !id.ptr_eq(&Arc::downgrade(&session.data)) {
                        return;
                    }
                    if render_ok {
                        if Arc::ptr_eq(&token, &e.stop)
                            && let Some(w) = e.review_window.upgrade().filter(|w| w.is_visible())
                        {
                            e.stop.store(true, Ordering::Release);
                            w.close();
                            e.say("Original missing or changed. Locate a byte-identical original and review again.");
                        }
                        return;
                    }
                    session.expired = true;
                    e.revision += 1;
                    e.stop.store(true, Ordering::Release);
                    e.load.store(true, Ordering::Release);
                    e.previews.cancel();
                    e.surface = None;
                    e.drag = None;
                    e.selected = None;
                    e.clear_thumbs();
                    e.glyphs.clear();
                    e.clear_selection();
                    e.refresh();
                    if let Some(w) = e.review_window.upgrade() {
                        w.close();
                    }
                    e.say("Fonts or renderer changed. Save privately, restart and review again.");
                },
            );
        }
        glib::ControlFlow::Continue
    });
    win.present();
    canvas.grab_focus();
    #[cfg(feature = "gui-test")]
    if std::env::var_os("OPACA_GUI_TEST").is_some() {
        test::start(me.clone());
    }
    me
}
enum Action {
    Open(bool),
    File(PathBuf),
    CloseDocument,
    Close,
}
impl Editor {
    fn say(&self, s: &str) {
        self.status.set_text(s);
        self.status.set_tooltip_text(Some(s))
    }
    fn error(&self, err: anyhow::Error) {
        self.say("Could not complete the action. Your edits are still available.");
        let dialog = adw::AlertDialog::new(Some("Action stopped"), Some(&format!("{err:#}")));
        dialog.add_response("ok", "Back to editor");
        dialog.present(Some(&self.window));
    }
    fn about(&self) {
        adw::AboutDialog::builder()
            .application_name("Opaca")
            .license_type(gtk::License::Gpl30Only)
            .application_icon(APP_ID)
            .version(env!("CARGO_PKG_VERSION"))
            .comments(DESCRIPTION)
            .build()
            .present(Some(&self.window));
    }
    fn help(&mut self) {
        let d = adw::AlertDialog::new(
            Some("Keyboard shortcuts"),
            Some(
                "Ctrl+O   Open document\nCtrl+W   Close document\nCtrl+P   Open private project\nCtrl+S / Ctrl+Shift+S   Save project / Save as\nCtrl+L   Locate original\nCtrl+B / Ctrl+R   New blackout / replacement\nCtrl+F   Find text\nEnter   Cover selected text or adjust box\nCtrl+Shift+E   Export copy\nCtrl+Z / Ctrl+Shift+Z   Undo / Redo\nF6 / Shift+F6   Next / previous region on page\nCtrl+D   Duplicate\nArrows   Move selection\nDelete   Remove selection\nPage Up / Down   Change page\nSpace + drag   Pan\nCtrl + wheel   Zoom\nEscape   Clear selection",
            ),
        );
        d.add_responses(&[("about", "About Opaca"), ("ok", "Close")]);
        let weak = self.me.clone();
        d.choose(Some(&self.window), None::<&gio::Cancellable>, move |res| {
            if res == "about"
                && let Some(me) = weak.upgrade()
            {
                me.borrow().about();
            }
        })
    }
    fn before(&mut self, a: Action) {
        if self.busy {
            if self.publishing && matches!(a, Action::Close | Action::CloseDocument) {
                self.stop.store(true, Ordering::Release);
                self.say("Stopping publication. Wait for the result before closing.");
                return;
            }
            self.say("Wait for the current file operation.");
            return;
        }
        if !self.session.as_ref().is_some_and(|s| s.dirty) {
            self.proceed(a);
            return;
        }
        let d = adw::AlertDialog::new(
            Some("Save private changes?"),
            Some("Discarding will lose edits since your last save."),
        );
        d.add_responses(&[
            ("cancel", "Cancel"),
            ("discard", "Discard"),
            ("save", "Save"),
        ]);
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        let weak = self.me.clone();
        d.choose(Some(&self.window), None::<&gio::Cancellable>, move |res| {
            if let Some(rc) = weak.upgrade() {
                let mut e = rc.borrow_mut();
                match res.as_str() {
                    "discard" => e.proceed(a),
                    "save" => e.save(false, Some(a)),
                    _ => (),
                }
            }
        })
    }
    fn proceed(&mut self, a: Action) {
        self.stop.store(true, Ordering::Release);
        match a {
            Action::CloseDocument => {
                self.load.store(true, Ordering::Release);
                self.previews.cancel();
                self.revision += 1;
                self.session = None;
                self.surface = None;
                self.drag = None;
                self.selected = None;
                self.glyphs = vec![];
                self.clear_selection();
                self.clear_thumbs();
                self.title.set_text("Opaca");
                self.info.set_text("Page —");
                self.detail.set_text("Draw a box to begin.");
                self.say("Open a local PDF, PNG or JPEG.");
            }
            Action::Close => {
                self.load.store(true, Ordering::Release);
                self.previews.cancel();
                self.window.destroy()
            }
            Action::Open(project) => self.choose(
                if project {
                    "Open Private Project"
                } else {
                    "Open Document"
                },
                None,
                move |e, p| {
                    if project || private_project(&p) {
                        e.open_project(p)
                    } else {
                        e.open(p, None)
                    }
                },
            ),
            Action::File(p) => {
                if private_project(&p) {
                    self.open_project(p)
                } else {
                    self.open(p, None)
                }
            }
        }
    }
    fn choose(
        &self,
        title: &str,
        name: Option<&str>,
        f: impl FnOnce(&mut Self, PathBuf) + 'static,
    ) {
        #[cfg(feature = "gui-test")]
        if let Some(path) = test::next_file() {
            let weak = self.me.clone();
            glib::idle_add_local_once(move || {
                if let Some(rc) = weak.upgrade() {
                    f(&mut rc.borrow_mut(), path);
                }
            });
            return;
        }
        let file = gtk::FileDialog::builder().title(title).modal(true).build();
        if title == "Open Private Project" {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Private projects (.opaca)"));
            filter.add_pattern("*.opaca");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            file.set_filters(Some(&filters));
            file.set_default_filter(Some(&filter));
        }
        let weak = self.me.clone();
        self.choosing.set(true);
        let cb = move |res: Result<gio::File, glib::Error>| {
            if let Some(rc) = weak.upgrade() {
                let mut e = rc.borrow_mut();
                e.choosing.set(false);
                let Ok(file) = res else { return };
                if let Some(p) = file.path() {
                    f(&mut e, p)
                } else {
                    e.say("Only local files are supported.")
                }
            }
        };
        if let Some(n) = name {
            file.set_initial_name(Some(n));
            file.save(Some(&self.window), None::<&gio::Cancellable>, cb)
        } else {
            file.open(Some(&self.window), None::<&gio::Cancellable>, cb)
        }
    }
    fn open_project(&mut self, path: PathBuf) {
        if !private_project(&path) {
            return self.error(anyhow::anyhow!("Select the private .opaca project first. You will choose the original PDF or image next."));
        }
        if self.busy {
            return;
        }
        self.stop.store(true, Ordering::Release);
        self.drag = None;
        let p = path.clone();
        self.busy = true;
        background(
            self.tx.clone(),
            move || storage::load(&p),
            move |e, res| {
                e.busy = false;
                match res {
                    Ok((project, h)) => e.choose(
                        "Locate Original · choose matching bytes",
                        None,
                        move |e, source| {
                            if private_project(&source) {
                                e.error(anyhow::anyhow!("The project was already selected. Reopen it, then choose the original PDF, PNG or JPEG when asked to locate the original."));
                                return;
                            }
                            e.open(source, Some((project, path, h)))
                        },
                    ),
                    Err(err) => e.error(err),
                }
            },
        )
    }
    fn locate(&mut self) {
        if self.busy || self.session.is_none() {
            return;
        }
        self.stop.store(true, Ordering::Release);
        self.choose("Locate Original", None, |e, path| {
            if let Some(s) = &e.session {
                let hash = s.project.doc.hash;
                let p = path.clone();
                e.busy = true;
                background(
                    e.tx.clone(),
                    move || storage::original(&p, hash).map(|_| ()),
                    move |e, result| {
                        e.busy = false;
                        match result {
                            Ok(()) => {
                                e.session.as_mut().unwrap().path = path;
                                e.say("Original matched.")
                            }
                            Err(err) => e.error(err),
                        }
                    },
                )
            }
        })
    }
    fn open(&mut self, path: PathBuf, linked: Option<(Project, PathBuf, Hash)>) {
        if self.busy {
            return;
        }
        self.drag = None;
        self.stop.store(true, Ordering::Release);
        self.load.store(true, Ordering::Release);
        self.load = Cancel::default();
        let cancel = self.load.clone();
        let id = cancel.clone();
        let revision = self.revision;
        let start = Instant::now();
        self.say("Opening local snapshot…");
        self.busy = true;
        background(
            self.tx.clone(),
            move || {
                let data = Arc::new(storage::read(&path, storage::SOURCE_LIMIT)?);
                let Reply::Page(doc, f, g) =
                    worker::run(data.clone(), Job::Preview(0, 2.), cancel.clone())?
                else {
                    anyhow::bail!("Missing preview")
                };
                ensure!(doc.hash == digest(&data), "Snapshot mismatch");
                let (mut project, saved) = if let Some((pr, p, h)) = linked {
                    ensure!(pr.doc == doc, "Original mismatch. Locate identical bytes.");
                    (pr, Some((p, h)))
                } else {
                    (Project::new(doc), None)
                };
                project.validate()?;
                let current = opaca_redact::rendering::fingerprint()?;
                let changed = project.renderer != current;
                project.renderer = current;
                Ok((
                    Session {
                        path,
                        data,
                        project,
                        saved,
                        dirty: false,
                        expired: false,
                    },
                    (f.grid, packed_surface(f)),
                    g,
                    changed,
                ))
            },
            move |e, result| {
                e.busy = false;
                match result {
                    Ok((s, f, g, changed)) => {
                        if !Arc::ptr_eq(&id, &e.load) || e.revision != revision {
                            return;
                        }
                        e.previews.cancel();
                        e.previews = Default::default();
                        e.clear_selection();
                        let restored = s.saved.is_some();
                        e.session = Some(s);
                        e.page = 0;
                        e.selected = None;
                        e.revision += 1;
                        e.glyphs = g;
                        e.surface = from_packed(f.0, f.1).ok();
                        e.fit(false);
                        e.load_previews();
                        e.canvas.grab_focus();
                        e.say(if changed {
                            "Rendering libraries or fonts changed. Check every replacement before export."
                        } else if restored {
                            "Reopened. Fonts or rendering may differ. Review again before sharing."
                        } else {
                            "Original read-only · white background · check signatures and scans"
                        });
                        #[cfg(feature = "gui-test")]
                        eprintln!("open_ms={:.1}", start.elapsed().as_secs_f64() * 1000.);
                        let _ = start;
                    }
                    Err(err) => e.error(err),
                }
            },
        )
    }
    fn save(&mut self, as_new: bool, after: Option<Action>) {
        let Some(s) = &self.session else { return };
        if self.busy {
            return;
        }
        if !as_new && let Some((p, h)) = s.saved.clone() {
            self.write(p, Some(h), after);
            return;
        }
        self.choose(
            "Save Private Project",
            Some("private.opaca"),
            move |e, p| e.write(p, None, after),
        )
    }
    fn write(&mut self, path: PathBuf, old: Option<Hash>, after: Option<Action>) {
        let Some(s) = &self.session else { return };
        let path = if old.is_some() {
            // Existing projects always keep their validated path, including recovery names.
            path
        } else {
            match new_project_path(path) {
                Ok(path) => path,
                Err(err) => return self.error(err),
            }
        };
        if path == s.path {
            self.say("Choose a private project name separate from the original.");
            return;
        }
        let project = s.project.clone();
        let p = path.clone();
        self.busy = true;
        let rev = self.revision;
        background(
            self.tx.clone(),
            move || storage::save(&p, &project, old),
            move |e, res| {
                e.busy = false;
                match res {
                    Ok(h) => {
                        let s = e.session.as_mut().unwrap();
                        s.saved = Some((path, h));
                        s.dirty = rev != e.revision;
                        e.refresh();
                        e.say(&format!("Saved · {PRIVATE}"));
                        if e.revision == rev
                            && let Some(a) = after
                        {
                            e.proceed(a)
                        }
                    }
                    Err(err) => e.error(err),
                }
            },
        )
    }

    fn set_tool(&mut self, t: Tool) {
        self.drag = None;
        self.clear_selection();
        self.tool = t;
        self.tools[t as usize].set_active(true);
        self.hint.set_text(match t {
            Tool::Select => "Drag over text to select, or move a box by dragging it.",
            Tool::Black => "Drag across private content to cover it.",
            Tool::Replace => "Draw the area to erase and replace.",
        });
        self.canvas.grab_focus();
    }
    fn project(&self) -> Option<&Project> {
        self.session.as_ref().map(|s| &s.project)
    }
    fn page_size(&self) -> Option<Page> {
        self.project().map(|p| p.doc.pages[self.page])
    }
    fn editable(&self) -> bool {
        !self.busy && self.session.as_ref().is_some_and(|s| !s.expired)
    }
    fn selected(&self) -> Option<&Edit> {
        self.project()?
            .edits()
            .iter()
            .find(|e| Some(e.id) == self.selected)
    }
    fn refresh(&self) {
        let Some(s) = &self.session else { return };
        let p = &s.project;
        self.title.set_text(&format!(
            "{}{} · Opaca",
            if s.dirty { "● " } else { "" },
            s.path.file_name().unwrap_or_default().to_string_lossy()
        ));
        self.zoom_label();
        self.detail.set_text(&if let Some(e) = self.selected() {
            format!(
                "{}  #{}\n{:.1} × {:.1} {}\nPadding  {:.1}",
                if e.style.is_some() {
                    "Replacement"
                } else {
                    "Blackout"
                },
                e.id,
                e.area.r - e.area.x,
                e.area.b - e.area.y,
                if p.doc.pdf { "pt" } else { "px" },
                e.pad
            )
        } else {
            format!(
                "{} edits\n{}",
                p.edits().len(),
                if self.glyphs.is_empty() {
                    "No reliable text map. Cover manually."
                } else {
                    "Selectable text"
                }
            )
        });
        self.canvas.queue_draw();
        self.side.queue_draw();
        self.refresh_counts();
    }
    fn zoom_label(&self) {
        if let Some(p) = self.project() {
            self.info.set_text(&format!(
                "{} / {}    {:.0}%",
                self.page + 1,
                p.doc.pages.len(),
                self.view().scale * 100.
            ));
        }
    }
    fn clear_selection(&mut self) {
        self.selection.clear();
        self.cover.set_visible(false);
        self.canvas.queue_draw();
    }
    fn cover_selection(&mut self) {
        if self.busy || self.selection.is_empty() {
            return;
        }
        let found = self.selection.drain(..).map(|r| (self.page, r)).collect();
        self.bulk(found);
    }
    fn invalidate(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.revision += 1;
        self.session.as_mut().unwrap().dirty = true;
        self.clear_selection();
        self.drag = None;
        if !self.session.as_ref().unwrap().expired {
            self.load_ink();
        }
        self.refresh()
    }
    fn change(&mut self, edits: Vec<Edit>) {
        if !self.editable() {
            return;
        }
        if let Some(s) = &mut self.session {
            match s.project.change(edits) {
                Ok(()) => self.invalidate(),
                Err(err) => self.error(err),
            }
        }
    }
    fn step(&mut self, next: bool) {
        if !self.editable() {
            return;
        }
        if let Some(s) = &mut self.session
            && s.project.step(next)
        {
            self.selected = None;
            self.invalidate()
        }
    }
    fn delete(&mut self) {
        if !self.editable() {
            return;
        }
        if let Some(id) = self.selected.take()
            && let Some(p) = self.project()
        {
            self.change(p.edits().iter().filter(|e| e.id != id).cloned().collect())
        }
    }
    fn duplicate(&mut self) {
        if let Some(mut e) = self.selected().cloned() {
            e.id = self.project().unwrap().next_id();
            e.area = shift(e.area, 12., 12., self.page_size().unwrap());
            self.put(e)
        }
    }
    fn put(&mut self, e: Edit) {
        if !self.editable() {
            return;
        }
        let mut edits = self.project().unwrap().edits().to_vec();
        self.selected = Some(e.id);
        if let Some(o) = edits.iter_mut().find(|o| o.id == e.id) {
            *o = e
        } else {
            edits.push(e)
        }
        self.change(edits)
    }
    fn focus_region(&mut self, id: u64) {
        self.set_tool(Tool::Select);
        self.selected = Some(id);
        self.fit(false);
        self.say(&format!(
            "Region #{id} selected · Enter adjusts · Arrows move · Delete removes"
        ));
    }
    fn go(&mut self, d: isize) {
        self.navigate(self.page.saturating_add_signed(d))
    }
    fn navigate(&mut self, i: usize) {
        let Some(s) = &self.session else { return };
        if self.busy || s.expired || i >= s.project.doc.pages.len() {
            return;
        }
        self.drag = None;
        self.clear_selection();
        self.previews.cancel();
        self.page = i;
        self.selected = None;
        self.pan = (0., 0.);
        self.surface = None;
        self.glyphs.clear();
        self.load.store(true, Ordering::Release);
        self.load = Cancel::default();
        let token = self.load.clone();
        let id = token.clone();
        let data = self.session.as_ref().unwrap().data.clone();
        self.refresh();
        background(
            self.tx.clone(),
            move || {
                std::thread::sleep(std::time::Duration::from_millis(30));
                let Reply::Page(_, f, g) = worker::run(data, Job::Preview(i, 2.), token)? else {
                    anyhow::bail!("Missing preview");
                };
                Ok((f.grid, packed_surface(f), g))
            },
            move |e, r| {
                if !Arc::ptr_eq(&id, &e.load) || id.load(Ordering::Acquire) {
                    return;
                }
                match r {
                    Ok((grid, pixels, g)) => {
                        e.surface = from_packed(grid, pixels).ok();
                        e.glyphs = g;
                        e.load_previews();
                        e.refresh()
                    }
                    Err(err) => e.error(err),
                }
            },
        )
    }
    fn view(&self) -> View {
        let p = self.page_size().unwrap_or(Page { w: 1., h: 1. });
        let w = self.canvas.width() as f64;
        let h = self.canvas.height() as f64;
        let scale = if self.zoom > 0. {
            self.zoom
        } else {
            ((w - 50.) / p.w).min((h - 44.) / p.h).max(0.01)
        };
        View {
            scale,
            x: (w - scale * p.w) * 0.5 + self.pan.0,
            y: (h - scale * p.h) * 0.5 + self.pan.1,
        }
    }
    fn fit(&mut self, width: bool) {
        self.pan = (0., 0.);
        self.zoom = 0.;
        if width && let Some(p) = self.page_size() {
            self.zoom = (self.canvas.width() as f64 - 40.) / p.w;
            self.pan.1 = (p.h * self.zoom - self.canvas.height() as f64) * 0.5 + 18.
        }
        self.refresh()
    }
    fn magnify(&mut self, k: f64, pos: Option<(f64, f64)>) {
        let v = self.view();
        let (x, y) = pos.unwrap_or((
            self.canvas.width() as f64 * 0.5,
            self.canvas.height() as f64 * 0.5,
        ));
        let (u, t) = v.page(x, y);
        self.zoom = (k * v.scale).clamp(0.01, 32.);
        let (a, b) = self.view().screen(u, t);
        self.pan.0 += x - a;
        self.pan.1 += y - b;
        self.zoom_label();
        self.canvas.queue_draw()
    }
    fn draw(&self, cr: &cairo::Context, w: i32, h: i32) {
        let dark = adw::StyleManager::default().is_dark();
        if dark {
            cr.set_source_rgb(0.10, 0.11, 0.12)
        } else {
            cr.set_source_rgb(0.86, 0.88, 0.89)
        }
        let _ = cr.paint();
        let Some(p) = self.page_size() else {
            let (cx, cy) = (f64::from(w) / 2., f64::from(h) / 2.);
            cr.set_source_pixbuf(&self.logo, cx - 64., cy - 98.);
            let _ = cr.paint();
            cr.set_source_color(&self.canvas.color());
            cr.set_font_size(22.);
            let prompt = "Drop a PDF, PNG or JPEG";
            if let Ok(bounds) = cr.text_extents(prompt) {
                cr.move_to(cx - bounds.width() / 2., cy + 72.);
                let _ = cr.show_text(prompt);
            }
            return;
        };
        if self.session.as_ref().unwrap().expired {
            return;
        }
        let v = self.view();
        cr.translate(v.x, v.y);
        cr.scale(v.scale, v.scale);
        cr.rectangle(0., 0., p.w, p.h);
        cr.set_source_rgb(1., 1., 1.);
        let _ = cr.fill();
        if let Some(surface) = &self.surface {
            let _ = cr.save();
            cr.scale(p.w / surface.width() as f64, p.h / surface.height() as f64);
            let _ = cr.set_source_surface(surface, 0., 0.);
            cr.source().set_filter(cairo::Filter::Good);
            let _ = cr.paint();
            let _ = cr.restore();
        }
        self.paint_tile(cr, p);
        let mut selected = None;
        for black in [false, true] {
            for e in self
                .project()
                .unwrap()
                .edits()
                .iter()
                .filter(|e| e.page == self.page && e.style.is_none() == black)
            {
                let mut r = e.area;
                if Some(e.id) == self.selected {
                    r = self.drag.as_ref().and_then(|d| d.draft).unwrap_or(r);
                    selected = Some(r.pad(e.pad).clip(p))
                }
                let a = r.pad(e.pad).clip(p);
                if e.style.is_some() {
                    self.paint_ink(cr, e, a)
                } else {
                    mask(cr, a.pad(1. / v.scale).clip(p))
                }
            }
        }
        if self.selected.is_none()
            && let Some(r) = self.drag.as_ref().and_then(|d| d.draft)
        {
            mask(cr, r.pad(1. / v.scale).clip(p));
            selected = Some(r)
        }
        for r in &self.selection {
            cr.set_source_rgba(0.1, 0.45, 0.95, 0.35);
            cr.rectangle(r.x, r.y, r.r - r.x, r.b - r.y);
            let _ = cr.fill();
        }
        if let Some(r) = selected {
            let q = 4. / v.scale;
            // Keep antialiased handles outside even the partially covered
            // pixels at fractional mask boundaries.
            let outline = r.pad(HANDLE_OFFSET / v.scale);
            cr.set_source_rgb(0., 0.44, 0.9);
            cr.set_line_width(1.6 / v.scale);
            cr.rectangle(
                outline.x,
                outline.y,
                outline.r - outline.x,
                outline.b - outline.y,
            );
            let _ = cr.stroke();
            for (x, y) in corners(outline) {
                cr.rectangle(x - q, y - q, 2. * q, 2. * q);
                let _ = cr.fill();
            }
        }
    }
    fn begin(&mut self, x: f64, y: f64) {
        if !self.editable() {
            return;
        }
        self.canvas.grab_focus();
        self.clear_selection();
        let Some(p) = self.page_size() else { return };
        let v = self.view();
        let (x, y) = v.page(x, y);
        let mut d = Drag {
            start: (x, y),
            ..Drag::default()
        };
        if self.space {
            d.pan = Some(self.pan)
        } else {
            if let Some(e) = self.selected() {
                for (j, (a, b)) in corners(e.bounds(p).pad(HANDLE_OFFSET / v.scale))
                    .iter()
                    .enumerate()
                {
                    if (x - a).abs() < 11. / v.scale && (y - b).abs() < 11. / v.scale {
                        d.corner = j + 1;
                        d.base = e.area;
                        self.drag = Some(d);
                        return;
                    }
                }
            }
            self.selected = None;
            if self.tool == Tool::Select {
                if let Some(e) = self.project().unwrap().edits().iter().rev().find(|e| {
                    e.page == self.page
                        && e.area.intersects(Rect::new(x, y, x, y).pad(1. / v.scale))
                }) {
                    d.base = e.area;
                    self.selected = Some(e.id)
                } else {
                    d.anchor = self.glyphs.iter().position(|(c, r)| {
                        !c.is_whitespace() && r.intersects(Rect::new(x, y, x, y).pad(1. / v.scale))
                    });
                }
            } else if x < 0. || y < 0. || x > p.w || y > p.h {
                return;
            }
        }
        self.drag = Some(d);
        self.refresh()
    }
    fn drag_to(&mut self, dx: f64, dy: f64, end: bool) {
        if !self.editable() {
            return;
        }
        let Some(p) = self.page_size() else { return };
        let v = self.view();
        let Some(d) = &mut self.drag else { return };
        let (x, y) = d.start;
        let (u, t) = (dx / v.scale, dy / v.scale);
        if let Some(pan) = d.pan {
            self.pan = (pan.0 + dx, pan.1 + dy)
        } else if d.corner > 0 {
            let (a, b) = corners(d.base)[(d.corner + 1) % 4];
            let (cx, cy) = corners(d.base)[d.corner - 1];
            d.draft = Some(Rect::new(a, b, cx + u, cy + t).clip(p))
        } else if self.selected.is_some() {
            d.draft = Some(shift(d.base, u, t, p))
        } else if let Some(anchor) = d.anchor {
            let distance = |r: Rect| {
                let (a, b) = (x + u, y + t);
                (a - a.clamp(r.x, r.r)).powi(2) + (b - b.clamp(r.y, r.b)).powi(2)
            };
            let last = self
                .glyphs
                .iter()
                .enumerate()
                .filter(|(_, (_, r))| r.valid(p))
                .min_by(|(_, a), (_, b)| distance(a.1).total_cmp(&distance(b.1)))
                .map_or(anchor, |(i, _)| i);
            self.selection = line_regions(&self.glyphs[anchor.min(last)..=anchor.max(last)], p);
            self.cover.set_visible(!self.selection.is_empty());
        } else if self.tool != Tool::Select {
            d.draft = Some(Rect::new(x, y, x + u, y + t).clip(p))
        }
        self.canvas.queue_draw();
        if !end {
            return;
        }
        let d = self.drag.take().unwrap();
        let Some(area) = d.draft else { return };
        let area = area.gesture(p);
        if !area.valid(p) || dx.abs() + dy.abs() < 1. {
            return;
        }
        if let Some(mut e) = self.selected().cloned() {
            e.area = area;
            self.put(e)
        } else {
            let e = Edit {
                id: self.project().unwrap().next_id(),
                page: self.page,
                area,
                pad: 0.,
                style: None,
            };
            if self.tool == Tool::Replace {
                self.properties(Edit {
                    style: Some(Style::default()),
                    ..e
                })
            } else {
                self.put(e)
            }
        }
    }
    fn key(&mut self, k: gdk::Key, m: gdk::ModifierType) -> glib::Propagation {
        use gdk::Key as K;
        if self.window.visible_dialog().is_some()
            || gtk::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.is::<gtk::Editable>() || w.is::<gtk::TextView>())
        {
            return glib::Propagation::Proceed;
        }
        let ctrl = m.contains(gdk::ModifierType::CONTROL_MASK);
        let shift_key = m.contains(gdk::ModifierType::SHIFT_MASK);
        match k {
            K::F1 => self.about(),
            K::S if ctrl && shift_key => self.save(true, None),
            K::w if ctrl => self.before(Action::CloseDocument),
            K::q if ctrl => self.before(Action::Close),
            K::p if ctrl => self.before(Action::Open(true)),
            K::l if ctrl => self.locate(),
            K::f if ctrl => self.find(),
            K::b | K::r if ctrl => self.numeric(k == K::r),
            K::Return if !self.selection.is_empty() => self.cover_selection(),
            K::Return if self.canvas.has_focus() => {
                if let Some(edit) = self.selected().cloned() {
                    self.properties(edit)
                }
            }
            K::s if ctrl => self.save(false, None),
            K::o if ctrl => self.before(Action::Open(false)),
            K::E if ctrl && shift_key => self.export(),
            K::z | K::Z if ctrl => self.step(shift_key),
            K::F6 if self.editable() => {
                let ids = self
                    .project()
                    .unwrap()
                    .edits()
                    .iter()
                    .filter(|e| e.page == self.page)
                    .map(|e| e.id)
                    .collect::<Vec<_>>();
                if ids.is_empty() {
                    self.say("No regions on this page.");
                } else {
                    let current = ids.iter().position(|&id| Some(id) == self.selected);
                    let next = if shift_key {
                        (current.unwrap_or(0) + ids.len() - 1) % ids.len()
                    } else {
                        current.map_or(0, |i| (i + 1) % ids.len())
                    };
                    self.focus_region(ids[next]);
                }
            }
            K::d if ctrl => self.duplicate(),
            K::Delete => self.delete(),
            K::Escape => {
                self.clear_selection();
                self.selected = None;
                self.drag = None;
                self.refresh()
            }
            K::Page_Down => self.go(1),
            K::Page_Up => self.go(-1),
            K::space if self.canvas.has_focus() => self.space = true,
            K::Up | K::Down | K::Left | K::Right if self.canvas.has_focus() => {
                if let Some(mut e) = self.selected().cloned() {
                    let step = if shift_key { 10. } else { 1. };
                    let (x, y) = match k {
                        K::Up => (0., -step),
                        K::Down => (0., step),
                        K::Left => (-step, 0.),
                        _ => (step, 0.),
                    };
                    e.area = shift(e.area, x, y, self.page_size().unwrap());
                    self.put(e)
                }
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }
}
const HANDLE_OFFSET: f64 = 5.;
fn corners(r: Rect) -> [(f64, f64); 4] {
    [(r.x, r.y), (r.r, r.y), (r.r, r.b), (r.x, r.b)]
}
fn shift(r: Rect, x: f64, y: f64, p: Page) -> Rect {
    let x = x.clamp(-r.x, p.w - r.r);
    let y = y.clamp(-r.y, p.h - r.b);
    Rect::new(r.x + x, r.y + y, r.r + x, r.b + y).clip(p)
}
fn mask(cr: &cairo::Context, r: Rect) {
    cr.set_source_rgb(0., 0., 0.);
    cr.rectangle(r.x, r.y, r.r - r.x, r.b - r.y);
    let _ = cr.fill();
}
#[cfg(feature = "gui-test")]
mod test;

mod actions;
mod preview;

fn private_project(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext == "opaca")
}

fn new_project_path(mut path: PathBuf) -> Result<PathBuf> {
    if path.extension().is_none() {
        path.set_extension("opaca");
    }
    ensure!(
        private_project(&path)
            && !matches!(
                path.with_extension("").extension().and_then(|e| e.to_str()),
                Some("opaca" | "redact")
            ),
        "Use a single .opaca suffix for private projects. {PRIVATE}"
    );
    Ok(path)
}

#[cfg(test)]
mod project_names {
    use super::*;

    #[test]
    fn private_suffixes_stay_separate_from_export_formats() {
        for (name, expected) in [
            ("plan", "plan.opaca"),
            ("plan.opaca", "plan.opaca"),
            ("á b.pdf.opaca", "á b.pdf.opaca"),
        ] {
            assert_eq!(
                new_project_path(name.into()).unwrap(),
                PathBuf::from(expected)
            );
        }
        for name in [
            "plan.pdf",
            "plan.png",
            "plan.redact",
            "plan.redact.opaca",
            "plan.opaca.opaca",
            "plan.opaca.redact",
        ] {
            assert!(new_project_path(name.into()).is_err());
        }
    }
}
