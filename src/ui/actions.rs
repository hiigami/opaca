use super::*;
use opaca_redact::output::Candidate;
use std::cell::Cell;
impl Editor {
    pub(super) fn export(&mut self) {
        let Some(p) = self.project() else { return };
        if self.session.as_ref().unwrap().expired {
            self.say("Fonts or renderer changed. Save privately, restart and review again.");
            return;
        }
        if self.busy {
            return;
        }
        let unedited = p.edits().is_empty();
        let (heading, body) = if !unedited {
            (
                "Prepare redacted copy",
                "Review the actual output before publishing. Choose a new local filename.",
            )
        } else if p.states[p.cursor + 1..]
            .iter()
            .any(|state| !state.is_empty())
        {
            (
                "No active redactions",
                "Your edits are undone. All visible content will remain visible. Cancel and use Redo to restore edits before exporting.",
            )
        } else {
            (
                "No active redactions",
                "All visible content will remain visible. Cancel to add blackouts or replacements before exporting.",
            )
        };
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        let panel = Panel::new(V, 8);
        let dpi = gtk::DropDown::from_strings(&["200 dpi", "300 dpi", "400 dpi"]);
        dpi.set_selected(p.dpi / 100 - 2);
        dpi.set_visible(p.doc.pdf);
        panel.append(&dpi);
        let estimate = wrap("");
        panel.append(&estimate);
        let doc = p.doc.clone();
        let update = move |d: &gtk::DropDown| {
            let px = doc
                .pages
                .iter()
                .map(|p| p.w * p.h * doc.scale(200 + d.selected() * 100).powi(2))
                .sum::<f64>();
            estimate.set_text(&format!(
                "{:.1} MP · {:.0} MiB raw across {} pages",
                px / 1e6,
                px * 3. / 1048576.,
                doc.pages.len()
            ))
        };
        update(&dpi);
        dpi.connect_selected_notify(update);
        dialog.set_extra_child(Some(&panel));
        dialog.add_response("cancel", "Cancel");
        dialog.set_close_response("cancel");
        if unedited {
            dialog.add_response("next", "Continue without redactions…");
            dialog.set_response_appearance("next", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
        } else {
            dialog.add_response("next", "Choose destination…");
            dialog.set_default_response(Some("next"));
        }
        let weak = self.me.clone();
        dialog.choose(Some(&self.window), None::<&gio::Cancellable>, move |r| {
            if r == "next"
                && let Some(rc) = weak.upgrade()
            {
                let mut e = rc.borrow_mut();
                let d = 200 + dpi.selected() * 100;
                if e.project().unwrap().dpi != d {
                    e.session.as_mut().unwrap().project.dpi = d;
                    e.invalidate()
                }
                let name = match (unedited, e.project().unwrap().doc.pdf) {
                    (true, true) => "unredacted-copy.pdf",
                    (true, false) => "unredacted-copy.png",
                    (false, true) => "redacted-copy.pdf",
                    (false, false) => "redacted-copy.png",
                };
                e.choose("Export Redacted Copy", Some(name), |editor, path| {
                    let suffix = if editor.project().is_some_and(|p| p.doc.pdf) {
                        "pdf"
                    } else {
                        "png"
                    };
                    if path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case(suffix))
                    {
                        editor.prepare(path)
                    } else {
                        editor.error(anyhow::anyhow!(
                            "Choose a new .{suffix} filename for the recipient copy."
                        ));
                    }
                })
            }
        })
    }
    pub(super) fn prepare(&mut self, dest: PathBuf) {
        self.stop.store(true, Ordering::Release);
        self.stop = Cancel::default();
        let token = self.stop.clone();
        let cancel = token.clone();
        let progress = token.clone();
        let Some(s) = &self.session else { return };
        self.preparing = true;
        let (p, src, rev) = (s.project.clone(), s.path.clone(), self.revision);
        let tx = self.tx.clone();
        let count = p.doc.pages.len();
        self.say("Preparing copy… Stop to cancel.");
        background(
            tx.clone(),
            move || {
                Candidate::build(p, src, dest, rev, cancel, |i| {
                    let progress = progress.clone();
                    let _ = tx.try_send(Box::new(move |e| {
                        if rev == e.revision
                            && Arc::ptr_eq(&progress, &e.stop)
                            && !progress.load(Ordering::Acquire)
                        {
                            e.say(&if i == count {
                                "Verifying structure and every RGB row…".into()
                            } else {
                                format!("Rendering {} / {count} · Stop to cancel", i + 1)
                            })
                        }
                    }));
                })
            },
            move |e, r| {
                if !Arc::ptr_eq(&token, &e.stop) {
                    return;
                }
                e.preparing = false;
                if token.load(Ordering::Acquire) || rev != e.revision {
                    e.say("Preparation cancelled.");
                    return;
                }
                match r {
                    Ok(c) => e.review(Arc::new(c)),
                    Err(err) => e.error(err),
                }
            },
        )
    }
    pub(super) fn review(&mut self, c: Arc<Candidate>) {
        #[cfg(feature = "gui-test")]
        {
            self.last_review = Some(c.hash);
        }
        #[cfg(feature = "gui-test")]
        eprintln!("verified_bytes={}", c.bytes.len());
        self.say("Verified · review before publishing");
        let w = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title("Review verified copy")
            .default_width(960)
            .default_height(760)
            .build();
        let outer = Panel::new(V, 8);
        margins(&outer, 12);
        w.set_child(Some(&outer));
        let row = Panel::new(H, 8);
        outer.append(&row);
        let n = c.pages.len();
        let count = c.plan.edits().len();
        let details = label(&format!(
            "{count} edit{} · {n} page{} · {} bytes",
            if count == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" },
            c.bytes.len()
        ));
        row.append(&details);
        let pos = label("");
        row.append(&pos);
        let page = Rc::new(Cell::new(0usize));
        let area = gtk::ScrolledWindow::new();
        area.set_vexpand(true);
        area.set_hexpand(true);
        outer.append(&area);
        let picture = gtk::Picture::new();
        picture.set_alternative_text(Some("Verified page image"));
        // The texture's natural size is in pixels, not logical units. Keep
        // it out of the measuring pass, and size its container explicitly.
        let frame = gtk::Overlay::new();
        frame.add_overlay(&picture);
        area.set_child(Some(&frame));
        let pixel = gtk::ToggleButton::with_label("1:1 pixels");
        row.append(&pixel);
        let approve = Button::with_label(if count == 0 {
            "No redactions applied · Export unchanged appearance"
        } else {
            "Approve and export"
        });
        approve.add_css_class(if count == 0 {
            "destructive-action"
        } else {
            "suggested-action"
        });
        let page_names = (0..n)
            .map(|i| {
                format!(
                    "Page {} · Edits {}",
                    i + 1,
                    c.plan.edits().iter().filter(|e| e.page == i).count()
                )
            })
            .collect::<Vec<_>>();
        let overview =
            gtk::DropDown::from_strings(&page_names.iter().map(String::as_str).collect::<Vec<_>>());
        overview.set_tooltip_text(Some("Page overview"));
        row.append(&overview);
        let warning = label("");
        warning.set_wrap(true);
        warning.set_max_width_chars(90);
        outer.append(&warning);
        let serial = Rc::new(Cell::new(0u64));
        let close_id = serial.clone();
        w.connect_close_request(move |_| {
            close_id.set(u64::MAX);
            glib::Propagation::Proceed
        });
        // One active decoder and one pending request. New navigation replaces
        // the pending request without retaining obsolete full-page buffers.
        let (requests, jobs) = async_channel::bounded::<(
            usize,
            bool,
            async_channel::Sender<Result<(Grid, Vec<u8>)>>,
        )>(1);
        let candidate = c.clone();
        std::thread::spawn(move || {
            while let Ok((i, full, reply)) = jobs.recv_blocking() {
                let result = candidate.pages[i]
                    .decode(&candidate.bytes)
                    .map(|frame| {
                        let g = frame.grid;
                        if full || g.w.max(g.h) <= 1600 {
                            return frame;
                        }
                        let img = image::RgbImage::from_raw(g.w, g.h, frame.rgb).unwrap();
                        let k = 1600. / g.w.max(g.h) as f64;
                        let small = image::imageops::thumbnail(
                            &img,
                            (g.w as f64 * k).round().max(1.) as u32,
                            (g.h as f64 * k).round().max(1.) as u32,
                        );
                        Frame {
                            grid: Grid {
                                w: small.width(),
                                h: small.height(),
                            },
                            rgb: small.into_raw(),
                        }
                    })
                    .map(|frame| (frame.grid, packed_surface(frame)));
                let _ = reply.send_blocking(result);
            }
        });
        let target = Rc::new(Cell::new(None));
        let load = {
            let target = target.clone();
            let pending = Rc::new(RefCell::new(c.overlaps.clone()));
            let pic = picture.clone();
            let data = c.clone();
            let index = page.clone();
            let ok = approve.clone();
            let overview = overview.downgrade();
            let pixel = pixel.downgrade();
            Rc::new(move |i: usize| {
                let i = i.min(n - 1);
                if serial.get() == u64::MAX {
                    return;
                }
                target.set(None);
                index.set(i);
                if let Some(list) = overview.upgrade() {
                    list.set_selected(i as u32);
                }
                let prefix = format!("p{}", i + 1);
                let issues = data
                    .warnings
                    .iter()
                    .filter(|s| s.starts_with(&format!("{prefix} ")))
                    .cloned()
                    .collect::<Vec<_>>();
                let mut message = issues.join(" · ");
                if !data.fonts.is_empty() {
                    message.push_str(&format!("   Fonts · {}", data.fonts.join(", ")));
                }
                warning.set_text(&message);
                warning.set_visible(!message.is_empty());
                let id = serial.get() + 1;
                serial.set(id);
                let serial = serial.clone();
                let pic = pic.clone();
                let ok = ok.clone();
                let data = data.clone();
                let g = data.pages[i].grid;
                pos.set_text(&format!("{} / {n} · {} × {}", i + 1, g.w, g.h));
                pic.set_paintable(None::<&gdk::Texture>);
                ok.set_sensitive(false);
                let (send, recv) = async_channel::bounded(1);
                let full = pixel.upgrade().is_some_and(|b| b.is_active());
                let _ = requests.force_send((i, full, send));
                let warning = warning.clone();
                let frame = frame.clone();
                let pending = pending.clone();
                glib::spawn_future_local(async move {
                    let result = recv.recv().await;
                    if serial.get() != id {
                        return;
                    }
                    if let Ok(Ok((g, pixels))) = result {
                        let scale = pic
                            .native()
                            .and_then(|w| w.surface())
                            .map_or(1., |s| s.scale());
                        let alignment = if full {
                            gtk::Align::Center
                        } else {
                            gtk::Align::Fill
                        };
                        frame.set_halign(alignment);
                        frame.set_valign(alignment);
                        if full {
                            frame.set_size_request(
                                (g.w as f64 / scale).round() as i32,
                                (g.h as f64 / scale).round() as i32,
                            );
                        } else {
                            frame.set_size_request(-1, -1);
                        }
                        let tex = gdk::MemoryTexture::new(
                            g.w as i32,
                            g.h as i32,
                            gdk::MemoryFormat::B8g8r8a8Premultiplied,
                            &glib::Bytes::from_owned(pixels),
                            4 * g.w as usize,
                        );
                        pic.set_paintable(Some(&tex));
                        // Count a conflict as reviewed only once its decoded
                        // image has made it through a GTK paint. Navigation
                        // or closing the window invalidates this callback.
                        let Some(clock) = pic.frame_clock() else {
                            return;
                        };
                        let (sent, painted) = async_channel::bounded(1);
                        let cancel = sent.clone();
                        let unmap = pic.connect_unmap(move |_| {
                            cancel.close();
                        });
                        let handler = clock.connect_after_paint(move |_| {
                            let _ = sent.try_send(());
                        });
                        pic.queue_draw();
                        let _ = painted.recv().await;
                        clock.disconnect(handler);
                        pic.disconnect(unmap);
                        if serial.get() != id || !pic.is_mapped() {
                            return;
                        }
                        pending.borrow_mut().remove(&i);
                        let next = pending.borrow().first().copied();
                        if let Some(page) = next {
                            warning.set_text(&format!(
                                "{}   Inspect the overlap on page {} before approval.",
                                warning.text(),
                                page + 1
                            ));
                            warning.set_visible(true);
                        }
                        ok.set_sensitive(next.is_none())
                    } else {
                        warning.set_visible(true);
                        warning.set_text("Review decode failed. Go back and prepare again.");
                    }
                });
            })
        };
        for (name, delta) in [("Previous", -1), ("Next", 1)] {
            let load = load.clone();
            let page = page.clone();
            button(&row, name, move || {
                load(page.get().saturating_add_signed(delta))
            });
        }
        let jump = load.clone();
        let current = page.clone();
        overview.connect_selected_notify(move |list| {
            let i = list.selected() as usize;
            if i != current.get() {
                jump(i)
            }
        });
        let magnify = load.clone();
        let current = page.clone();
        pixel.connect_toggled(move |_| magnify(current.get()));
        load(0);
        let edits = Panel::new(H, 5);
        let sc = gtk::ScrolledWindow::new();
        sc.set_min_content_height(42);
        sc.set_child(Some(&edits));
        outer.append(&sc);
        for edit in c.plan.edits() {
            let i = edit.page;
            let go = load.clone();
            let chosen = target.clone();
            let id = edit.id;
            button(
                &edits,
                &format!(
                    "{} #{} · p{} +{}",
                    if edit.style.is_some() { "Text" } else { "Box" },
                    edit.id,
                    i + 1,
                    edit.pad
                ),
                move || {
                    go(i);
                    chosen.set(Some(id));
                },
            );
        }
        let limits = if c.plan.doc.pdf {
            "PDF pages become images. Selection, search, accessibility, vector detail, forms, links and signatures are lost. Size may increase."
        } else {
            "The PNG keeps the oriented pixel dimensions. Transparency is flattened on white. Check replacement colors and texture."
        };
        let notice = label(&format!(
            "Verified structure, placement, lossless RGB and edits. Check edges, scans and overlaps. Missed content, inference, backups and history remain possible. {limits}"
        ));
        notice.set_wrap(true);
        notice.set_max_width_chars(100);
        outer.append(&notice);
        let end = Panel::new(H, 10);
        outer.append(&end);
        let back = w.downgrade();
        let weak = self.me.clone();
        button(&end, "Back to edit", move || {
            if let Some(w) = back.upgrade() {
                w.close();
            }
            if let Some(rc) = weak.upgrade() {
                let mut e = rc.borrow_mut();
                e.navigate(page.get());
                if let Some(id) = target.get() {
                    e.focus_region(id);
                }
            }
        });
        end.append(&approve);
        let weak = self.me.clone();
        let win = w.downgrade();
        let approved = self.stop.clone();
        approve.connect_clicked(move |button| {
            let Some(w) = win
                .upgrade()
                .filter(|w| w.is_visible() && button.is_sensitive())
            else {
                return;
            };
            w.close();
            if let Some(rc) = weak.upgrade() {
                let mut e = rc.borrow_mut();
                if !Arc::ptr_eq(&approved, &e.stop)
                    || approved.load(Ordering::Acquire)
                    || e.revision != c.revision
                    || e.project() != Some(&c.plan)
                {
                    e.say("Review expired. Prepare the current document again.");
                    return;
                }
                e.commit(c.clone())
            }
        });
        self.review_window = w.downgrade();
        w.present()
    }
    pub(super) fn commit(&mut self, c: Arc<Candidate>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.publishing = true;
        let active = self.revision;
        let token = self.stop.clone();
        let path = c.dest.clone();
        self.say("Publishing… Stop cancels before commit.");
        background(
            self.tx.clone(),
            move || c.commit(active, &token),
            move |e, r| {
                e.busy = false;
                e.publishing = false;
                match r {
                    Err(err) => e.error(err),
                    Ok(()) => {
                        e.say("Exported reviewed bytes · private work unchanged");
                        let d = adw::AlertDialog::new(
                            Some("Copy exported"),
                            Some("Published the same SHA-256 verified file."),
                        );
                        d.add_responses(&[
                            ("close", "Close"),
                            ("open", "Open Export"),
                            ("show", "Reveal Export"),
                        ]);
                        let parent = e.window.clone();
                        d.choose(Some(&e.window), None::<&gio::Cancellable>, move |r| {
                            let launch = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
                            match r.as_str() {
                                "open" => {
                                    launch.launch(Some(&parent), None::<&gio::Cancellable>, |_| ())
                                }
                                "show" => launch.open_containing_folder(
                                    Some(&parent),
                                    None::<&gio::Cancellable>,
                                    |_| (),
                                ),
                                _ => (),
                            }
                        })
                    }
                }
            },
        )
    }
    pub(super) fn numeric(&mut self, replace: bool) {
        if !self.editable() {
            return;
        }
        let Some(p) = self.page_size() else {
            return;
        };
        self.properties(Edit {
            page: self.page,
            area: Rect::new(p.w * 0.1, p.h * 0.1, p.w * 0.5, p.h * 0.2),
            pad: 0.,
            id: self.project().unwrap().next_id(),
            style: replace.then(Style::default),
        })
    }
    pub(super) fn properties(&mut self, mut edit: Edit) {
        if !self.editable() {
            return;
        }
        let Some(page) = self.page_size() else { return };
        let rev = self.revision;
        let s = edit.style.clone().unwrap_or_default();
        let is_text = edit.style.is_some();
        let d = adw::AlertDialog::new(
            Some(if is_text {
                "Replace Text"
            } else {
                "Adjust blackout"
            }),
            Some(
                "Padding expands the erased area. Check rules and texture. Blackouts always cover new text.",
            ),
        );
        let panel = Panel::new(V, 5);
        let text = gtk::TextView::new();
        text.set_height_request(62);
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.update_property(&[gtk::accessible::Property::Label(
            "Replacement text, blank erases",
        )]);
        text.buffer().set_text(&s.text);
        panel.append(&text);
        text.set_visible(is_text);
        let spin = |name: &str, min, max, v, show| {
            let row = Panel::new(H, 8);
            row.append(&label(name));
            let b = gtk::SpinButton::with_range(min, max, 0.5);
            b.update_property(&[gtk::accessible::Property::Label(name)]);
            b.set_digits(2);
            b.set_value(v);
            row.append(&b);
            panel.append(&row);
            row.set_visible(show);
            b
        };
        let left = spin("Left", 0., page.w, edit.area.x, true);
        let top = spin("Top", 0., page.h, edit.area.y, true);
        let right = spin("Right", 0., page.w, edit.area.r, true);
        let bottom = spin("Bottom", 0., page.h, edit.area.b, true);
        let pad = spin("Padding", 0., 50., edit.pad, true);
        let size = spin("Size", 1., 500., s.size, is_text);
        let base = spin("Baseline offset", -500., 500., s.baseline, is_text);
        let families = ["DejaVu Sans", "DejaVu Serif", "DejaVu Sans Mono"];
        let family = gtk::DropDown::from_strings(&families);
        family.set_selected(families.iter().position(|&f| f == s.family).unwrap_or(0) as u32);
        family.update_property(&[gtk::accessible::Property::Label("Replacement font")]);
        let align = gtk::DropDown::from_strings(&["Left", "Center", "Right"]);
        align.update_property(&[gtk::accessible::Property::Label("Alignment")]);
        align.set_selected(s.align as u32);
        let bold = gtk::CheckButton::with_label("Bold");
        bold.set_active(s.bold);
        let opts = Panel::new(H, 4);
        opts.append(&family);
        opts.append(&align);
        opts.append(&bold);
        panel.append(&opts);
        opts.set_visible(is_text);
        let colors = Panel::new(H, 4);
        panel.append(&colors);
        colors.set_visible(is_text);
        let color = |name: &str, c: [u8; 3]| {
            colors.append(&label(name));
            let dialog = gtk::ColorDialog::new();
            dialog.set_with_alpha(false);
            let b = gtk::ColorDialogButton::new(Some(dialog));
            b.update_property(&[gtk::accessible::Property::Label(name)]);
            b.set_rgba(&gdk::RGBA::new(
                c[0] as f32 / 255.,
                c[1] as f32 / 255.,
                c[2] as f32 / 255.,
                1.,
            ));
            colors.append(&b);
            b
        };
        let ink = color("Ink", s.ink);
        let fill = color("Fill", s.fill);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_propagate_natural_width(true);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(415);
        scroll.set_child(Some(&panel));
        d.set_extra_child(Some(&scroll));
        d.add_responses(&[("cancel", "Cancel"), ("apply", "Apply")]);
        let weak = self.me.clone();
        d.choose(Some(&self.window), None::<&gio::Cancellable>, move |r| {
            if r == "apply"
                && let Some(rc) = weak.upgrade()
            {
                let mut e = rc.borrow_mut();
                if rev != e.revision || e.page != edit.page || e.busy {
                    return;
                }
                edit.area = Rect {
                    x: left.value(),
                    y: top.value(),
                    r: right.value(),
                    b: bottom.value(),
                };
                edit.pad = pad.value();
                if !edit.valid(&e.project().unwrap().doc) {
                    e.error(anyhow::anyhow!("Choose a non-empty area inside the page."));
                    return;
                }
                if is_text {
                    let rgb = |b: gtk::ColorDialogButton| {
                        let c = b.rgba();
                        [c.red(), c.green(), c.blue()].map(|x| (x * 255.).round() as u8)
                    };
                    let buf = text.buffer();
                    let value = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                    let style = Style {
                        text: value.into(),
                        ink: rgb(ink),
                        fill: rgb(fill),
                        family: families[family.selected() as usize].into(),
                        size: size.value(),
                        align: align.selected() as u8,
                        bold: bold.is_active(),
                        baseline: base.value(),
                    };
                    edit.style = Some(style)
                }
                e.put(edit)
            }
        })
    }
    pub(super) fn find(&mut self) {
        if !self.editable() {
            return;
        }
        let d = adw::AlertDialog::new(
            Some("Find selectable text"),
            Some("Exact match. Scans need manual review."),
        );
        let field = gtk::Entry::new();
        field.update_property(&[gtk::accessible::Property::Label("Search text")]);
        field.set_visibility(false);
        field.set_max_length(1024);
        field.set_activates_default(true);
        d.set_extra_child(Some(&field));
        d.add_responses(&[("cancel", "Cancel"), ("go", "Find")]);
        d.set_default_response(Some("go"));
        let weak = self.me.clone();
        d.choose(Some(&self.window), None::<&gio::Cancellable>, move |r| {
            if r == "go"
                && !field.text().is_empty()
                && let Some(rc) = weak.upgrade()
            {
                rc.borrow_mut().search(field.text().into())
            }
        })
    }
    fn search(&mut self, value: String) {
        if !self.editable() {
            return;
        }
        let s = self.session.as_ref().unwrap();
        let data = s.data.clone();
        let doc = s.project.doc.clone();
        let masks = s
            .project
            .edits()
            .iter()
            .map(|e| (e.page, e.bounds(doc.pages[e.page])))
            .collect();
        let rev = self.revision;
        self.stop.store(true, Ordering::Release);
        self.stop = Cancel::default();
        let stop = self.stop.clone();
        let token = stop.clone();
        self.preparing = false;
        self.say("Finding matches… Stop to cancel.");
        background(
            self.tx.clone(),
            move || worker::run(data, Job::Find(value, doc, masks), stop),
            move |e, r| {
                if e.revision == rev && !e.busy && !token.load(Ordering::Acquire) {
                    match r {
                        Ok(Reply::Found(found, missing)) => {
                            let d = adw::AlertDialog::new(
                                Some(&format!("{} matches", found.len())),
                                Some(
                                    "Only mapped, uncovered text is searched. Check scans and other occurrences manually.",
                                ),
                            );
                            let mut list = found
                                .iter()
                                .enumerate()
                                .map(|(n, (i, r))| {
                                    format!(
                                        "{} · Page {} · x {:.1}  y {:.1}",
                                        n + 1,
                                        i + 1,
                                        r.x,
                                        r.y
                                    )
                                })
                                .collect::<Vec<_>>();
                            if !missing.is_empty() {
                                list.push(format!("No reliable text map on pages {missing:?}"));
                            }
                            let lines = wrap(&list.join("\n"));
                            let sc = gtk::ScrolledWindow::new();
                            sc.set_min_content_height(125);
                            sc.set_child(Some(&lines));
                            d.set_extra_child(Some(&sc));
                            d.add_response("cancel", "Close");
                            if !found.is_empty() {
                                d.add_response("cover", "Black out all")
                            }
                            let weak = e.me.clone();
                            d.choose(Some(&e.window), None::<&gio::Cancellable>, move |r| {
                                if r == "cover"
                                    && let Some(rc) = weak.upgrade()
                                {
                                    let mut e = rc.borrow_mut();
                                    if e.revision == rev
                                        && !e.busy
                                        && !token.load(Ordering::Acquire)
                                    {
                                        e.bulk(found)
                                    }
                                }
                            })
                        }
                        Err(err) => e.error(err),
                        _ => (),
                    }
                }
            },
        )
    }
    pub(super) fn bulk(&mut self, found: Vec<(usize, Rect)>) {
        let p = self.project().unwrap();
        let mut next = p.edits().to_vec();
        let id = p.next_id();
        for (j, (page, area)) in found.into_iter().enumerate() {
            next.push(Edit {
                page,
                area,
                pad: 1.,
                id: id + j as u64,
                style: None,
            })
        }
        self.change(next)
    }
}
