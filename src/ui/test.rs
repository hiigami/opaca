//! Native synthetic tests. Only the file chooser response is injected. The
//! disposable install smoke test also exercises uninstrumented file dialogs.
use super::*;
use std::{cell::Cell, collections::VecDeque, fs, time::Duration};
thread_local! {
    static FILES: RefCell<VecDeque<PathBuf>> = RefCell::default();
}
pub(super) fn next_file() -> Option<PathBuf> {
    FILES.with_borrow_mut(|f| f.pop_front())
}
fn choose(path: &str) {
    FILES.with_borrow_mut(|f| f.push_back(PathBuf::from(path)))
}
async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await
}
async fn until(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..2000 {
        wait(10).await;
        if ready() {
            return;
        }
    }
    panic!("timeout waiting for {what}");
}
async fn ready(me: &Shared) {
    until("page", || {
        let e = me.borrow();
        !e.busy && e.surface.is_some()
    })
    .await
}
fn controls<T: IsA<gtk::Widget> + glib::types::StaticType>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    let mut stack = vec![root.clone().upcast::<gtk::Widget>()];
    let mut out = vec![];
    while let Some(w) = stack.pop() {
        let mut next = w.first_child();
        while let Some(child) = next {
            next = child.next_sibling();
            stack.push(child);
        }
        if let Ok(widget) = w.downcast::<T>() {
            out.push(widget);
        }
    }
    out
}
fn get_button(root: &impl IsA<gtk::Widget>, name: &str) -> Button {
    let buttons = controls::<Button>(root);
    buttons
        .iter()
        .find(|b| b.label().as_deref() == Some(name))
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "missing button {name} in {:?}",
                buttons.iter().filter_map(|b| b.label()).collect::<Vec<_>>()
            )
        })
}
fn press(root: &impl IsA<gtk::Widget>, name: &str) {
    let b = get_button(root, name);
    assert!(b.is_sensitive(), "disabled {name}");
    b.emit_clicked()
}
fn key(me: &Shared, k: gdk::Key, shift: bool) {
    let mut m = gdk::ModifierType::CONTROL_MASK;
    if shift {
        m |= gdk::ModifierType::SHIFT_MASK;
    }
    assert!(me.borrow_mut().key(k, m).is_stop());
}
async fn dialog(me: &Shared, heading: &str) -> adw::AlertDialog {
    let win = me.borrow().window.clone();
    until(heading, || win.visible_dialog().is_some()).await;
    wait(80).await;
    let d = win
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    assert_eq!(d.heading().unwrap().as_str(), heading, "{:?}", d.body());
    d
}
async fn respond(me: &Shared, heading: &str, button: &str) {
    let d = dialog(me, heading).await;
    press(&d, button);
    until("dialog dismissed", || {
        me.borrow().window.visible_dialog().is_none_or(|v| v != d)
    })
    .await;
}
fn review() -> Option<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.title().as_deref() == Some("Review verified copy") && w.is_visible())
}
async fn shot(win: &impl IsA<gtk::Window>, name: &str) {
    wait(280).await;
    let win = win.as_ref();
    let capture = Instant::now();
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(win)).snapshot(
        &snapshot,
        win.width() as f64,
        win.height() as f64,
    );
    let tex = win
        .renderer()
        .unwrap()
        .render_texture(snapshot.to_node().unwrap(), None);
    eprintln!("capture={name} render_ms={}", capture.elapsed().as_millis());
    let path = format!(
        "evidence/{}-{name}.png",
        std::env::var("REDACTION_CAPTURE")
            .unwrap_or_else(|_| std::env::var("GDK_BACKEND").unwrap())
    );
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || tx.send_blocking(tex.save_to_png(path)).unwrap());
    rx.recv().await.unwrap().unwrap();
}
fn draw(e: &mut Editor, r: Rect) {
    let v = e.view();
    let (x, y) = v.screen(r.x, r.y);
    e.begin(x, y);
    e.drag_to((r.r - r.x) * v.scale, (r.b - r.y) * v.scale, true)
}
// Exercise the canvas before the compositor resamples the window. Model a
// pending replacement by withholding the patch for this draw only.
fn check_pending_masks(e: &mut Editor) {
    let scale = e.window.surface().unwrap().scale();
    let (w, h) = (e.canvas.width(), e.canvas.height());
    let mut image = cairo::ImageSurface::create(
        cairo::Format::Rgb24,
        (f64::from(w) * scale).ceil() as i32,
        (f64::from(h) * scale).ceil() as i32,
    )
    .unwrap();
    image.set_device_scale(scale, scale);
    let ink = std::mem::take(&mut e.previews.ink);
    assert!(!ink.is_empty() && e.surface.is_some());
    e.draw(&cairo::Context::new(&image).unwrap(), w, h);
    e.previews.ink = ink;
    let stride = image.stride() as usize;
    let pixels = image.data().unwrap();
    let view = e.view();
    let point = |x, y| {
        let (sx, sy) = view.screen(x, y);
        (sx * scale, sy * scale)
    };
    let rgb = |x: usize, y: usize| {
        let offset = y * stride + x * 4;
        &pixels[offset..offset + 3]
    };
    // The unedited white margin must remain visible.
    let (x, y) = point(14., 140.);
    assert_eq!(rgb(x as usize, y as usize), [255; 3]);
    let mut checked = 0;
    for edit in e.project().unwrap().edits().iter().filter(|a| a.page == 0) {
        let area = edit.bounds(e.page_size().unwrap());
        let (x, y) = point(area.x, area.y);
        let (r, b) = point(area.r, area.b);
        for row in y.floor() as usize..b.ceil() as usize {
            for col in x.floor() as usize..r.ceil() as usize {
                assert_eq!(rgb(col, row), [0; 3], "mask at {col},{row} scale {scale}");
                checked += 1;
            }
        }
    }
    assert!(checked > 1000);
    eprintln!("mask_pixels={checked} scale={scale} canvas={w}x{h}");
}
async fn painted(canvas: &gtk::DrawingArea) {
    let clock = canvas.frame_clock().unwrap();
    let (tx, rx) = async_channel::bounded(1);
    let id = clock.connect_after_paint(move |_| {
        let _ = tx.try_send(());
    });
    canvas.queue_draw();
    rx.recv().await.unwrap();
    clock.disconnect(id);
}
async fn tile_and_close_cycles(me: &Shared) {
    let canvas = me.borrow().canvas.clone();
    let mut samples = vec![];
    let cycles = std::env::var("REDACTION_CYCLES").map_or(24, |v| v.parse::<usize>().unwrap());
    assert!((24..=1000).contains(&cycles));
    for cycle in 0..cycles {
        let path = if cycle % 2 == 0 {
            "fixtures/100.pdf"
        } else {
            "fixtures/scan.pdf"
        };
        me.borrow_mut().open(path.into(), None);
        ready(me).await;
        let (snapshot, rev, start) = {
            let mut e = me.borrow_mut();
            let rev = e.revision;
            let start = Instant::now();
            for _ in 0..10 {
                e.magnify(1.17, None);
            }
            (
                Arc::downgrade(&e.session.as_ref().unwrap().data),
                rev,
                start,
            )
        };
        until("zoomed viewport", || me.borrow().previews.tile.is_some()).await;
        painted(&canvas).await;
        {
            let e = me.borrow();
            let (tile, img) = e.previews.tile.as_ref().unwrap();
            assert!(tile.full.h > 1800 && tile.size.h < tile.full.h);
            assert_eq!(tile.size.w as i32, img.width());
            assert_eq!(e.revision, rev);
            assert!(e.previews.high_water <= 256 << 20);
            if cycle == 0 {
                eprintln!(
                    "tile={}x{} of {}x{} ready_ms={} cache_bytes={}",
                    tile.size.w,
                    tile.size.h,
                    tile.full.w,
                    tile.full.h,
                    start.elapsed().as_millis(),
                    e.previews.high_water
                );
            }
        }
        if cycle == 0 {
            let previous = me.borrow().previews.tile.as_ref().unwrap().0;
            me.borrow_mut().pan.0 += 250.;
            painted(&canvas).await;
            until("panned tile", || {
                me.borrow()
                    .previews
                    .tile
                    .as_ref()
                    .is_some_and(|(t, _)| t.x != previous.x)
            })
            .await;
            assert_eq!(me.borrow().revision, rev);
            me.borrow_mut().magnify(1.5, None);
            painted(&canvas).await;
        }
        key(me, gdk::Key::w, false);
        until("released source snapshot", || snapshot.upgrade().is_none()).await;
        painted(&canvas).await;
        {
            let e = me.borrow();
            assert!(
                e.session.is_none()
                    && e.surface.is_none()
                    && e.previews.tile.is_none()
                    && e.previews.ink.is_empty()
            );
        }
        let stat = fs::read_to_string("/proc/self/statm").unwrap();
        samples.push(
            stat.split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<i64>()
                .unwrap()
                * unsafe { libc::sysconf(libc::_SC_PAGESIZE) },
        );
        if cycle == 5 || (cycle + 1) % 12 == 0 {
            // Ubuntu glibc counters distinguish allocator slack from live data.
            let m = unsafe { libc::mallinfo2() };
            eprintln!(
                "closed={} rss_kib={} used_kib={} free_kib={} mmap_kib={}",
                cycle + 1,
                samples[cycle] / 1024,
                m.uordblks / 1024,
                m.fordblks / 1024,
                m.hblkhd / 1024
            );
        }
    }
    let mib = |n: i64| n as f64 / 1048576.;
    eprintln!(
        "cycles={} closed_ui_mib={:?} growth_after_warmup_mib={:.1}",
        samples.len(),
        samples
            .iter()
            .map(|&n| mib(n).round() as i64)
            .collect::<Vec<_>>(),
        mib(samples[cycles - 1] - samples[5])
    );
    // Exclude first-use allocations and isolated transient frame buffers.
    let median = |values: &[i64]| {
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        sorted[sorted.len() / 2]
    };
    let growth = median(&samples[cycles - 6..]) - median(&samples[5..11]);
    assert!(
        growth < 8 << 20,
        "Closed RSS grew by {:.1} MiB",
        mib(growth)
    );
}

async fn assert_pixel_size(w: &gtk::Window, width: i32, height: i32) {
    let pic = controls::<gtk::Picture>(w).remove(0);
    let scale = w.surface().unwrap().scale();
    assert_eq!(pic.paintable().unwrap().intrinsic_width(), width);
    assert_eq!(pic.paintable().unwrap().intrinsic_height(), height);
    let layout_start = Instant::now();
    until("pixel layout", || {
        pic.width() == (width as f64 / scale).round() as i32
            && pic.height() == (height as f64 / scale).round() as i32
    })
    .await;
    eprintln!(
        "pixel_view={}x{} logical={}x{} scale={scale} layout_wait_ms={}",
        width,
        height,
        pic.width(),
        pic.height(),
        layout_start.elapsed().as_millis()
    );
    assert_eq!(
        (pic.width(), pic.height()),
        (
            (width as f64 / scale).round() as i32,
            (height as f64 / scale).round() as i32
        )
    );
}

async fn live_change(me: &Shared) {
    let path = PathBuf::from("out/live-source.png");
    fs::copy("fixtures/pair0.png", &path).unwrap();
    me.borrow_mut().open(path.clone(), None);
    ready(me).await;
    key(me, gdk::Key::E, true);
    let d = dialog(me, "No active redactions").await;
    assert_eq!(d.default_response().as_deref(), Some("cancel"));
    assert!(!d.body().contains("Redo"));
    respond(me, "No active redactions", "Cancel").await;
    draw(&mut me.borrow_mut(), Rect::new(20., 30., 170., 100.));
    me.borrow_mut().step(false);
    key(me, gdk::Key::E, true);
    let d = dialog(me, "No active redactions").await;
    assert!(d.body().contains("Redo"));
    assert_eq!(d.default_response().as_deref(), Some("cancel"));
    respond(me, "No active redactions", "Cancel").await;
    assert!(review().is_none());
    let dest = PathBuf::from("out/expired.png");
    me.borrow_mut().prepare(dest.clone());
    until("unedited review", || review().is_some()).await;
    let zero = get_button(
        &review().unwrap(),
        "No redactions applied · Export unchanged appearance",
    );
    until("unedited approval", || zero.is_sensitive()).await;
    let small = review().unwrap();
    press(&small, "1:1 pixels");
    until("native small image", || zero.is_sensitive()).await;
    assert_pixel_size(&small, 360, 180).await;
    fs::copy("fixtures/pair1.png", &path).unwrap();
    until("changed original closes review", || review().is_none()).await;
    zero.emit_clicked();
    assert!(!me.borrow().publishing && !dest.exists());
    fs::copy("fixtures/pair0.png", &path).unwrap();
    {
        let mut e = me.borrow_mut();
        e.put(Edit {
            id: 1,
            page: 0,
            area: Rect::new(20., 30., 170., 100.),
            pad: 0.,
            style: Some(Style {
                family: "DejaVu Serif".into(),
                text: "Aא".into(),
                ..Style::default()
            }),
        });
        e.prepare(dest.clone());
    }
    until("font review", || review().is_some()).await;
    let w = review().unwrap();
    let approve = get_button(&w, "Approve and export");
    until("font approval enabled", || approve.is_sensitive()).await;
    let font = PathBuf::from("out/font-test/fallback.ttf");
    let alt = PathBuf::from("out/alternate");
    fs::copy("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", &alt).unwrap();
    fs::rename(alt, font).unwrap();
    until("expired font review", || {
        review().is_none() && me.borrow().session.as_ref().unwrap().expired
    })
    .await;
    approve.emit_clicked();
    {
        let mut e = me.borrow_mut();
        let before = e.project().unwrap().clone();
        e.step(false);
        draw(&mut e, Rect::new(21., 31., 171., 101.));
        e.change(vec![]);
        assert_eq!(e.project(), Some(&before));
    }
    assert!(!me.borrow().publishing && !dest.exists());
    me.borrow_mut()
        .write("out/expired.opaca".into(), None, None);
    until("private save after invalidation", || {
        !me.borrow().session.as_ref().unwrap().dirty
    })
    .await;
    assert!(!dest.exists());
    eprintln!("live_change=review_closed stale_approval_refused private_save_passed");
}

async fn benchmark(me: &Shared) {
    let canvas = me.borrow().canvas.clone();
    for file in [
        "100.pdf", "100.pdf", "100.pdf", "100.pdf", "100.pdf", "100.pdf", "500.pdf", "scan.pdf",
        "24mp.jpg", "100.pdf",
    ] {
        let start = Instant::now();
        let path = PathBuf::from("fixtures").join(file);
        me.borrow_mut().open(path.clone(), None);
        ready(me).await;
        painted(&canvas).await;
        assert_eq!(me.borrow().session.as_ref().unwrap().path, path);
        eprintln!(
            "fixture={file} usable_after_paint_ms={:.1}",
            start.elapsed().as_secs_f64() * 1000.
        );
        if file == "500.pdf" {
            for i in [499, 2, 72, 498, 1, 20, 400, 0] {
                me.borrow_mut().navigate(i);
            }
            ready(me).await;
            assert_eq!(me.borrow().page, 0);
        }
        if file == "24mp.jpg" {
            me.borrow_mut().magnify(10., None);
            until("native photo tile", || me.borrow().previews.tile.is_some()).await;
            assert_eq!(
                me.borrow().previews.tile.as_ref().unwrap().0.full,
                Grid { w: 4000, h: 6000 }
            );
            me.borrow_mut().fit(false);
            painted(&canvas).await;
            assert!(me.borrow().previews.tile.is_none());
        }
        if matches!(file, "scan.pdf" | "24mp.jpg") {
            let t = Instant::now();
            let dest = PathBuf::from(if file == "scan.pdf" {
                "out/stress.pdf"
            } else {
                "out/stress.png"
            });
            me.borrow_mut().prepare(dest.clone());
            until("stress review", || review().is_some()).await;
            let w = review().unwrap();
            eprintln!("stress={file} verified_ms={}", t.elapsed().as_millis());
            let publish = get_button(&w, "No redactions applied · Export unchanged appearance");
            until("stress approval", || publish.is_sensitive()).await;
            let reviewed = me.borrow().last_review.unwrap();
            publish.emit_clicked();
            respond(me, "Copy exported", "Close").await;
            let bytes = fs::read(&dest).unwrap();
            assert_eq!(digest(&bytes), reviewed);
            assert!(me.borrow().session.as_ref().unwrap().saved.is_none());
            eprintln!(
                "stress={file} published_ms={} bytes={} reviewed=published",
                t.elapsed().as_millis(),
                bytes.len()
            );
            ready(me).await;
        }
    }
    {
        let mut e = me.borrow_mut();
        draw(&mut e, Rect::new(25., 110., 120., 150.));
        e.prepare("out/cancelled.pdf".into());
    }
    let mut samples = vec![];
    for i in 0..150 {
        let t = Instant::now();
        {
            let mut e = me.borrow_mut();
            match i % 6 {
                0 => e.magnify(1.08, None),
                1 => e.magnify(1. / 1.08, None),
                2 | 3 => {
                    e.pan.0 += if i % 6 == 2 { 12. } else { -12. };
                    e.canvas.queue_draw()
                }
                4 | 5 if i < 48 => {
                    assert!(e.preparing);
                    e.go(if i % 6 == 4 { 1 } else { -1 });
                }
                4 => e.step(false),
                _ => e.step(true),
            }
        }
        painted(&canvas).await;
        samples.push(t.elapsed().as_secs_f64() * 1000.);
        if i == 52 {
            assert!(me.borrow().stop.load(Ordering::Acquire));
            until("edit cancellation", || !me.borrow().preparing).await;
            eprintln!("edit_cancel_ms={:.1}", t.elapsed().as_secs_f64() * 1000.);
            assert!(!std::path::Path::new("out/cancelled.pdf").exists());
        }
    }
    samples.sort_by(f64::total_cmp);
    eprintln!(
        "after_paint_proxy_n={} p95_ms={:.2} worst_ms={:.2}",
        samples.len(),
        samples[142],
        samples[149]
    );
    ready(me).await;
    let mut e = me.borrow_mut();
    e.prepare("out/swapped.pdf".into());
    e.open("fixtures/scan.pdf".into(), None);
    let before = e.revision;
    e.step(false);
    assert_eq!(before, e.revision);
    assert!(e.stop.load(Ordering::Acquire));
}
async fn create(me: &Shared, invoice: bool) {
    let win = me.borrow().window.clone();
    let file = if invoice { "invoice.pdf" } else { "phone.jpg" };
    if invoice {
        choose(&format!("fixtures/{file}"));
        key(me, gdk::Key::o, false);
    }
    until("open document", || {
        me.borrow()
            .session
            .as_ref()
            .is_some_and(|s| s.path.ends_with(file))
    })
    .await;
    ready(me).await;
    if invoice {
        assert!(!std::path::Path::new("out/swapped.pdf").exists());
        press(&win, "Select");
        {
            let mut e = me.borrow_mut();
            draw(&mut e, Rect::new(34., 133., 101., 144.));
            assert_eq!(e.selection.len(), 1);
        }
        press(&win, "Cover selection");
        press(&win, "Undo");
        press(&win, "Find");
        let d = dialog(me, "Find selectable text").await;
        controls::<gtk::Entry>(&d)[0].set_text("4812-7319");
        respond(me, "Find selectable text", "Find").await;
        respond(me, "2 matches", "Black out all").await;
        assert_eq!(me.borrow().project().unwrap().edits().len(), 2);
        key(me, gdk::Key::z, false);
        assert!(me.borrow().project().unwrap().edits().is_empty());
        key(me, gdk::Key::Z, true);
        me.borrow_mut().navigate(2);
        ready(me).await;
        assert!(me.borrow().glyphs.is_empty());
        press(&win, "Blackout");
        draw(&mut me.borrow_mut(), Rect::new(91., 119., 226., 161.));
        me.borrow_mut().navigate(0);
        ready(me).await;
    } else {
        press(&win, "Blackout");
        draw(&mut me.borrow_mut(), Rect::new(80., 290., 475., 386.));
    }
    press(&win, "Replace Text");
    let area = if invoice {
        Rect::new(38., 211., 165., 239.)
    } else {
        Rect::new(80., 495., 540., 585.)
    };
    draw(&mut me.borrow_mut(), area);
    let d = dialog(me, "Replace Text").await;
    controls::<gtk::TextView>(&d)[0]
        .buffer()
        .set_text("Ana Ruiz");
    if !invoice {
        controls::<gtk::SpinButton>(&d)
            .iter()
            .find(|b| b.value() == 13.)
            .unwrap()
            .set_value(53.);
    }
    respond(me, "Replace Text", "Apply").await;
    until("replacement preview", || {
        !me.borrow().previews.ink.is_empty()
    })
    .await;
    shot(&win, if invoice { "editing" } else { "photo" }).await;
    if invoice {
        check_pending_masks(&mut me.borrow_mut());
        let canvas = me.borrow().canvas.clone();
        win.unmaximize();
        win.set_default_size(720, 680);
        until("compact allocation", || {
            win.width() < 820 && !me.borrow().inspector.is_visible()
        })
        .await;
        // Resize and switch the style in separate frames. Rebuilding
        // both widget trees in a single turn can block the compositor.
        painted(&canvas).await;
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        painted(&canvas).await;
        assert!(adw::StyleManager::default().is_dark());
        shot(&win, "compact-dark").await;
        check_pending_masks(&mut me.borrow_mut());
        assert!(
            !me.borrow().side.is_visible() && !me.borrow().inspector.is_visible(),
            "width {}",
            win.width()
        );
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
        painted(&canvas).await;
        assert!(!adw::StyleManager::default().is_dark());
        win.set_default_size(1160, 810);
        until("desktop restored", || {
            win.width() >= 930 && me.borrow().side.is_visible()
        })
        .await;
        painted(&canvas).await;
    }
    choose(&format!("out/{file}.opaca"));
    key(me, gdk::Key::s, false);
    until("save", || {
        me.borrow()
            .session
            .as_ref()
            .is_some_and(|s| !s.dirty && s.saved.is_some())
    })
    .await;
    assert!(
        me.borrow()
            .project()
            .unwrap()
            .edits()
            .last()
            .unwrap()
            .style
            .is_some()
    );
}
async fn reopen(me: &Shared, invoice: bool) {
    let file = if invoice { "invoice.pdf" } else { "phone.jpg" };
    let dest = if invoice {
        "out/invoice.pdf"
    } else {
        "out/photo.png"
    };
    choose(&format!("out/{file}.opaca"));
    choose(&format!("fixtures/{file}"));
    key(me, if invoice { gdk::Key::o } else { gdk::Key::p }, false);
    ready(me).await;
    key(me, gdk::Key::z, false);
    assert!(
        me.borrow()
            .project()
            .unwrap()
            .edits()
            .iter()
            .all(|a| a.style.is_none())
    );
    key(me, gdk::Key::Z, true);
    assert_eq!(
        me.borrow().project().unwrap().edits().len(),
        if invoice { 4 } else { 2 }
    );
    for pass in 0..2 {
        choose(dest);
        key(me, gdk::Key::E, true);
        respond(me, "Prepare redacted copy", "Choose destination…").await;
        let t = Instant::now();
        until("verified review", || review().is_some()).await;
        let w = review().unwrap();
        let approve = get_button(&w, "Approve and export");
        until("decoded review", || approve.is_sensitive()).await;
        eprintln!("fixture={file} review_ms={}", t.elapsed().as_millis());
        if pass == 0 {
            let edit = me.borrow().project().unwrap().edits()[0].clone();
            press(&w, &format!("Box #{} · p1 +{}", edit.id, edit.pad));
            until("chosen edit", || approve.is_sensitive()).await;
            press(&w, "Back to edit");
            ready(me).await;
            assert_eq!(me.borrow().selected, Some(edit.id));
            let window = me.borrow().window.clone();
            press(&window, "Edit region…");
            let d = dialog(me, "Adjust blackout").await;
            let padding = controls::<gtk::SpinButton>(&d)
                .into_iter()
                .find(|spin| spin.adjustment().upper() == 50.)
                .unwrap();
            padding.set_value(edit.pad + 1.);
            respond(me, "Adjust blackout", "Apply").await;
            assert_eq!(me.borrow().project().unwrap().edits()[0].pad, edit.pad + 1.);
            approve.emit_clicked();
            assert!(!me.borrow().publishing && !std::path::Path::new(dest).exists());
            continue;
        }
        shot(&w, if invoice { "review" } else { "photo-review" }).await;
        if invoice {
            for _ in 0..2 {
                press(&w, "Next");
                until("next review page", || approve.is_sensitive()).await;
            }
            press(&w, "1:1 pixels");
            until("pixel magnifier", || approve.is_sensitive()).await;
            assert_pixel_size(&w, 1800, 2250).await;
        }
        let hash = me.borrow().last_review.unwrap();
        approve.emit_clicked();
        respond(me, "Copy exported", "Close").await;
        let bytes = fs::read(dest).unwrap();
        assert_eq!(digest(&bytes), hash);
        let e = me.borrow();
        assert!(e.session.as_ref().unwrap().dirty);
        assert_eq!(
            digest(&fs::read(format!("fixtures/{file}")).unwrap()),
            e.project().unwrap().doc.hash
        );
        eprintln!(
            "published={} elapsed_ms={} reviewed=published {}",
            bytes.len(),
            t.elapsed().as_millis(),
            hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
    }
}
async fn exercise_candidates(me: &Shared) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        use opaca_redact::output::Candidate;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("original");
        let dest = temp.path().join("copy");
        fs::copy("fixtures/pair0.png", &path).unwrap();
        let data = fs::read(&path).unwrap();
        let Reply::Page(doc, _, _) =
            worker::run(data.clone().into(), Job::Preview(0, 1.), Cancel::default()).unwrap()
        else {
            panic!()
        };
        let mut plan = Project::new(doc);
        let edit = Edit {
            id: 1,
            page: 0,
            area: Rect::new(20., 30., 170., 100.),
            pad: 0.,
            style: None,
        };
        plan.change(vec![edit]).unwrap();
        let mut candidate = Candidate::build(
            plan.clone(),
            path.clone(),
            dest.clone(),
            7,
            Cancel::default(),
            |_| {},
        )
        .unwrap();
        let approved = candidate.hash;
        candidate.commit(7, &Cancel::default()).unwrap();
        assert_eq!(digest(&fs::read(&dest).unwrap()), approved);
        fs::remove_file(&dest).unwrap();
        let refuse = |c: &Candidate, rev, cancel: Cancel, reason: &str| {
            let error = c.commit(rev, &cancel).unwrap_err();
            assert!(error.to_string().contains(reason), "{error:#}");
            assert!(!dest.exists());
        };
        refuse(&candidate, 8, Cancel::default(), "Stale review");
        let stop = Cancel::default();
        stop.store(true, Ordering::Release);
        refuse(&candidate, 7, stop, "Cancelled before publication");
        candidate.bytes[41] ^= 1;
        refuse(&candidate, 7, Cancel::default(), "staged bytes changed");
        candidate.bytes[41] ^= 1;
        fs::copy("fixtures/pair1.png", &path).unwrap();
        refuse(&candidate, 7, Cancel::default(), "Original changed");
        fs::write(&path, &data).unwrap();
        candidate.commit(7, &Cancel::default()).unwrap();
        assert_eq!(digest(&fs::read(&dest).unwrap()), approved);
        fs::remove_file(&dest).unwrap();
        let failure = Candidate::build(
            plan.clone(),
            path.clone(),
            dest.clone(),
            8,
            Cancel::default(),
            |i| {
                if i == plan.doc.pages.len() {
                    fs::copy("fixtures/pair1.png", &path).unwrap();
                }
            },
        )
        .err()
        .expect("changed original reached review");
        assert!(failure.to_string().contains("Original changed") && !dest.exists());
        let build = |name: &str, area: Rect| {
            let source = PathBuf::from(format!("fixtures/{name}.pdf"));
            let data = fs::read(&source).unwrap();
            let Reply::Page(doc, _, _) =
                worker::run(data.into(), Job::Preview(0, 1.), Cancel::default()).unwrap()
            else {
                panic!()
            };
            let mut plan = Project::new(doc);
            plan.change(vec![Edit {
                id: 1,
                page: 0,
                area,
                pad: 0.,
                style: None,
            }])
            .unwrap();
            let dest = PathBuf::from(format!("out/{name}.pdf"));
            let c = Candidate::build(plan, source, dest, 8, Cancel::default(), |_| {}).unwrap();
            c.commit(8, &Cancel::default()).unwrap();
            assert_eq!(digest(&fs::read(&c.dest).unwrap()), c.hash);
        };
        build("traps", Rect::new(0., 0., 432., 320.));
        build("mixed", Rect::new(0., 0., 144., 10.));
        tx.send_blocking(()).unwrap();
    });
    rx.recv().await.unwrap();
    // A DPI change invalidates the active preparation and all older approvals.
    {
        let mut e = me.borrow_mut();
        e.prepare("out/obsolete.pdf".into());
        e.session.as_mut().unwrap().project.dpi = 400;
        e.invalidate();
    }
    until("DPI cancellation", || !me.borrow().preparing).await;
    assert!(!std::path::Path::new("out/obsolete.pdf").exists());
    // A conflict on page 2 exists only after outward rounding. The review
    // must show that page before allowing approval, even after page 1 loads.
    {
        let mut e = me.borrow_mut();
        e.change(vec![
            Edit {
                id: 1,
                page: 1,
                area: Rect::new(10., 20., 60.01, 40.),
                pad: 0.,
                style: Some(Style::default()),
            },
            Edit {
                id: 2,
                page: 1,
                area: Rect::new(60.02, 20., 80., 40.),
                pad: 0.,
                style: None,
            },
        ]);
        e.prepare("out/obsolete.pdf".into());
    }
    until("overlap review", || review().is_some()).await;
    let w = review().unwrap();
    let approve = get_button(&w, "Approve and export");
    until("first page decoded", || {
        controls::<gtk::Picture>(&w)[0].paintable().is_some()
    })
    .await;
    assert!(!approve.is_sensitive());
    press(&w, "Next");
    until("overlap reviewed", || approve.is_sensitive()).await;
    {
        let mut e = me.borrow_mut();
        e.session.as_mut().unwrap().project.dpi = 300;
        e.invalidate();
    }
    approve.emit_clicked();
    assert!(!me.borrow().publishing && !std::path::Path::new("out/obsolete.pdf").exists());
    me.borrow_mut()
        .write("out/not-private.pdf".into(), None, None);
    respond(me, "Action stopped", "Back to editor").await;
    assert!(!std::path::Path::new("out/not-private.pdf").exists());
    me.borrow_mut().session.as_mut().unwrap().dirty = false;
    eprintln!(
        "verified controls, stale revision, DPI, cancel, source change, staged substitution, mixed pages, hidden markers"
    );
}
pub fn start(me: Shared) {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        hook(info);
        std::process::exit(1)
    }));
    glib::spawn_future_local(async move {
        wait(300).await;
        let window = me.borrow().window.clone();
        let surface = window.surface().unwrap();
        eprintln!(
            "display={} scale={}",
            surface.display().type_(),
            surface.scale()
        );
        eprintln!(
            "renderer={} gpu_device={}",
            window.renderer().unwrap().type_(),
            fs::read_dir("/proc/self/fd")
                .unwrap()
                .flatten()
                .any(|f| fs::read_link(f.path()).is_ok_and(|p| p.starts_with("/dev/dri")))
        );
        if std::env::var("GDK_BACKEND").as_deref() == Ok("wayland") {
            assert_eq!(surface.display().type_().name(), "GdkWaylandDisplay");
        }
        if std::env::var("WAYLAND_DISPLAY").as_deref() == Ok("opaca-test") {
            assert_eq!(surface.scale(), 1.25);
        }
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
        assert!(!adw::StyleManager::default().is_dark());
        if std::env::var("OPACA_GUI_TEST").as_deref() == Ok("start") {
            for (theme, scheme) in [
                ("light", adw::ColorScheme::ForceLight),
                ("dark", adw::ColorScheme::ForceDark),
            ] {
                adw::StyleManager::default().set_color_scheme(scheme);
                shot(&window, &format!("launch-{theme}")).await;
                key(&me, gdk::Key::F1, false);
                let about = window
                    .visible_dialog()
                    .unwrap()
                    .downcast::<adw::AboutDialog>()
                    .unwrap();
                assert_eq!(about.application_name(), "Opaca");
                assert_eq!(about.application_icon(), APP_ID);
                assert_eq!(about.comments(), DESCRIPTION);
                shot(&window, &format!("about-{theme}")).await;
                about.close();
                until("close About", || window.visible_dialog().is_none()).await;
            }
            adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
            let canvas = me.borrow().canvas.clone();
            painted(&canvas).await;
        }
        let peak = Rc::new(Cell::new(0));
        let worst = peak.clone();
        let high = Rc::new(Cell::new(0));
        let cache = high.clone();
        let weak = Rc::downgrade(&me);
        let mut last = Instant::now();
        glib::timeout_add_local(Duration::from_millis(10), move || {
            if last.elapsed().as_millis() > 80 {
                eprintln!(
                    "slow_heartbeat_ms={} during={}",
                    last.elapsed().as_millis(),
                    if review().is_some() {
                        "review"
                    } else {
                        "editor"
                    }
                );
            }
            worst.set(worst.get().max(last.elapsed().as_millis()));
            last = Instant::now();
            if let Some(e) = weak.upgrade() {
                cache.set(cache.get().max(e.borrow().previews.high_water));
            }
            glib::ControlFlow::Continue
        });
        let phase = std::env::var("OPACA_GUI_TEST").unwrap();
        match phase.as_str() {
            "cycles" => tile_and_close_cycles(&me).await,
            "fonts" => live_change(&me).await,
            "start" => {
                benchmark(&me).await;
                ready(&me).await;
                exercise_candidates(&me).await;
                create(&me, true).await;
            }
            "invoice" => {
                reopen(&me, true).await;
                me.borrow_mut().before(Action::Open(false));
                respond(&me, "Save private changes?", "Cancel").await;
                assert!(me.borrow().session.as_ref().unwrap().dirty);
                choose("fixtures/phone.jpg");
                me.borrow_mut().before(Action::Open(false));
                respond(&me, "Save private changes?", "Discard").await;
                until("phone", || {
                    me.borrow()
                        .session
                        .as_ref()
                        .is_some_and(|s| s.path.ends_with("phone.jpg"))
                })
                .await;
                ready(&me).await;
                create(&me, false).await;
            }
            "phone" => {
                reopen(&me, false).await;
                choose("fixtures/invoice.pdf");
                me.borrow_mut().locate();
                let _ = dialog(&me, "Action stopped").await;
                shot(&window, "error").await;
                respond(&me, "Action stopped", "Back to editor").await;
            }
            _ => panic!("test phase"),
        }
        assert!(next_file().is_none());
        eprintln!(
            "phase={phase} heartbeat_max_ms={} cache_high_water_bytes={}",
            peak.get(),
            high.get()
        );
        fs::write(format!("out/{phase}.passed"), "ok").unwrap();
        window.destroy();
    });
}
