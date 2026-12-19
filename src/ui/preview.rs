//! Only the current page, its visible replacement patches and up to three
//! thumbnails are retained. Repaint redactions from live state on every draw.
use super::*;
use opaca_redact::output::patch;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Previews {
    thumbs: Vec<(usize, Button, gtk::DrawingArea, Option<cairo::ImageSurface>)>,
    pub(super) ink: HashMap<u64, cairo::ImageSurface>,
    pub(super) tile: Option<(Tile, cairo::ImageSurface)>,
    requested: Option<Tile>,
    pending: Option<glib::SourceId>,
    zoom: Cancel,
    shape: Cancel,
    thumb: Cancel,
    pub high_water: usize,
}
impl Previews {
    fn cancel_tile(&mut self) {
        if let Some(id) = self.pending.take() {
            id.remove();
        }
        self.zoom.store(true, Ordering::Release);
        self.tile = None;
        self.requested = None;
    }
    pub fn cancel(&mut self) {
        self.shape.store(true, Ordering::Release);
        self.thumb.store(true, Ordering::Release);
        self.cancel_tile();
        self.ink.clear();
        self.thumbs.clear();
    }
}
impl Editor {
    fn account(&mut self) {
        let size = |s: &cairo::ImageSurface| s.stride() as usize * s.height() as usize;
        let bytes = self.surface.iter().map(size).sum::<usize>()
            + self
                .previews
                .tile
                .as_ref()
                .map_or(0, |(_, tile)| size(tile))
            + self.previews.ink.values().map(size).sum::<usize>()
            + self
                .previews
                .thumbs
                .iter()
                .filter_map(|t| t.3.as_ref())
                .map(size)
                .sum::<usize>();
        self.previews.high_water = self.previews.high_water.max(bytes);
        // Even a 40 MP ink layer, 1800² overview and 4096² tile fit the budget.
        assert!(bytes <= 256 << 20);
    }
    pub(super) fn update_tile(&mut self, width: i32, height: i32) {
        let (Some(base), Some(s)) = (&self.surface, &self.session) else {
            return;
        };
        let page = s.project.doc.pages[self.page];
        let device = self.window.surface().map_or(1., |s| s.scale());
        let grid = Grid {
            w: base.width() as u32,
            h: base.height() as u32,
        };
        let target = Tile::viewport(
            page,
            s.project.doc.pdf,
            grid,
            self.view(),
            width,
            height,
            device,
        );
        if target == self.previews.requested {
            return;
        }
        self.previews.cancel_tile();
        let Some(tile) = target else { return };
        self.previews.requested = Some(tile);
        let weak = self.me.clone();
        self.previews.pending = Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(55),
            move || {
                let Some(me) = weak.upgrade() else { return };
                let mut e = me.borrow_mut();
                e.previews.pending = None;
                let i = e.page;
                let Some(session) = &e.session else { return };
                let data = session.data.clone();
                let doc = session.project.doc.clone();
                let token = Cancel::default();
                e.previews.zoom = token.clone();
                let stop = token.clone();
                background(
                    e.tx.clone(),
                    move || {
                        let Reply::Page(actual, frame, _) =
                            worker::run(data, Job::Tile(i, tile), stop)?
                        else {
                            anyhow::bail!("Missing viewport tile");
                        };
                        ensure!(actual == doc, "Viewport snapshot changed");
                        Ok(packed_surface(frame))
                    },
                    move |e, result| {
                        if token.load(Ordering::Acquire) || e.previews.requested != Some(tile) {
                            return;
                        }
                        match result.and_then(|data| from_packed(tile.size, data)) {
                            Ok(image) => {
                                e.previews.tile = Some((tile, image));
                                e.account();
                                e.canvas.queue_draw();
                            }
                            Err(_) => {
                                e.say("High-resolution view unavailable. Zoom again to retry.")
                            }
                        }
                    },
                );
            },
        ));
    }
    pub(super) fn paint_tile(&self, cr: &cairo::Context, page: Page) {
        let Some((tile, image)) = &self.previews.tile else {
            return;
        };
        let _ = cr.save();
        cr.scale(page.w / tile.full.w as f64, page.h / tile.full.h as f64);
        cr.translate(tile.x as f64, tile.y as f64);
        cr.rectangle(0., 0., tile.size.w as f64, tile.size.h as f64);
        cr.clip();
        let _ = cr.set_source_surface(image, 0., 0.);
        cr.source().set_extend(cairo::Extend::Pad);
        let _ = cr.paint();
        let _ = cr.restore();
    }
    pub(super) fn refresh_counts(&self) {
        let Some(p) = self.project() else { return };
        for (i, button, canvas, _) in &self.previews.thumbs {
            let n = p.edits().iter().filter(|e| e.page == *i).count();
            button.set_tooltip_text(Some(&format!("Page {} · {n} edits", i + 1)));
            let text = button
                .child()
                .unwrap()
                .last_child()
                .unwrap()
                .downcast::<Label>()
                .unwrap();
            text.set_text(&format!("Page {}  ·  {n}", i + 1));
            canvas.queue_draw();
        }
    }
    pub(super) fn clear_thumbs(&self) {
        while let Some(c) = self.side.last_child() {
            if c == self.side.first_child().unwrap() {
                break;
            }
            self.side.remove(&c)
        }
    }
    pub(super) fn load_previews(&mut self) {
        self.previews.cancel();
        self.previews.thumb = Cancel::default();
        self.clear_thumbs();
        let me = self.me.upgrade().unwrap();
        let len = self.project().unwrap().doc.pages.len();
        let first = self.page.saturating_sub(1).min(len.saturating_sub(3));
        for i in first..(first + 3).min(len) {
            let b = button(&self.side, "", action(&me, move |e| e.navigate(i)));
            if i == self.page {
                b.add_css_class("suggested-action");
            }
            let col = Panel::new(V, 4);
            let thumb = gtk::DrawingArea::new();
            thumb.set_size_request(100, 104);
            col.append(&thumb);
            col.append(&label(""));
            b.set_child(Some(&col));
            let weak = self.me.clone();
            thumb.set_draw_func(move |_, cr, w, h| {
                let Some(me) = weak.upgrade() else { return };
                let e = me.borrow();
                let Some(plan) = e.project() else { return };
                let Some(&page) = plan.doc.pages.get(i) else {
                    return;
                };
                let k = (w as f64 / page.w).min(h as f64 / page.h);
                cr.translate((w as f64 - page.w * k) / 2., (h as f64 - page.h * k) / 2.);
                cr.scale(k, k);
                cr.rectangle(0., 0., page.w, page.h);
                cr.clip();
                cr.set_source_rgb(1., 1., 1.);
                let _ = cr.paint();
                let img = if i == e.page {
                    e.surface.as_ref()
                } else {
                    e.previews
                        .thumbs
                        .iter()
                        .find(|t| t.0 == i)
                        .and_then(|t| t.3.as_ref())
                };
                if let Some(img) = img {
                    let _ = cr.save();
                    cr.scale(page.w / img.width() as f64, page.h / img.height() as f64);
                    let _ = cr.set_source_surface(img, 0., 0.);
                    cr.source().set_filter(cairo::Filter::Bilinear);
                    let _ = cr.paint();
                    let _ = cr.restore();
                }
                for edit in plan.edits().iter().filter(|a| a.page == i) {
                    mask(cr, edit.bounds(page).pad(1. / k));
                }
            });
            self.previews.thumbs.push((i, b, thumb, None));
        }
        self.refresh_counts();
        self.load_ink();
        self.account();
        self.next_thumb();
    }
    fn next_thumb(&mut self) {
        let Some((i, _, _, _)) = self
            .previews
            .thumbs
            .iter()
            .find(|t| t.0 != self.page && t.3.is_none())
        else {
            return;
        };
        let i = *i;
        let p = self.project().unwrap().doc.pages[i];
        let data = self.session.as_ref().unwrap().data.clone();
        let token = self.previews.thumb.clone();
        let stop = token.clone();
        background(
            self.tx.clone(),
            move || {
                let Reply::Page(_, f, _) =
                    worker::run(data, Job::Preview(i, 200. / p.w.max(p.h)), stop)?
                else {
                    anyhow::bail!("Missing thumbnail")
                };
                Ok(f)
            },
            move |e, r| {
                if token.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(f) = r
                    && let Some(t) = e.previews.thumbs.iter_mut().find(|t| t.0 == i)
                {
                    t.3 = surface(f).ok();
                    t.2.queue_draw();
                    e.account();
                    e.next_thumb()
                }
            },
        )
    }
    pub(super) fn load_ink(&mut self) {
        self.previews.shape.store(true, Ordering::Release);
        self.previews.shape = Cancel::default();
        self.previews.ink.clear();
        let page = self.page_size().unwrap();
        let plan = self.project().unwrap();
        let edits: Vec<_> = plan
            .edits()
            .iter()
            .filter(|e| e.page == self.page && e.style.is_some())
            .cloned()
            .collect();
        if edits.is_empty() {
            return;
        }
        let scale = plan.doc.scale(plan.dpi);
        let stop = self.previews.shape.clone();
        let token = stop.clone();
        background(
            self.tx.clone(),
            move || {
                let grid = page.grid(scale)?;
                let mut images = Vec::new();
                let mut bytes = 0;
                let mut fonts = vec![];
                for edit in edits {
                    ensure!(!stop.load(Ordering::Acquire), "Cancelled");
                    let [x, y, r, b] = edit.bounds(page).pixels(page, grid);
                    let patch_grid = Grid {
                        w: (r - x) as u32,
                        h: (b - y) as u32,
                    };
                    bytes += patch_grid.len_rgb() / 3 * 4;
                    ensure!(
                        bytes <= MAX_PIXELS as usize * 4,
                        "Replacements overlap or exceed the preview limit"
                    );
                    let (rgb, font) = patch(
                        edit.style.as_ref().unwrap(),
                        r - x,
                        b - y,
                        grid.h as f64 / page.h,
                    )?;
                    if !font.is_empty() && !fonts.contains(&font) {
                        fonts.push(font);
                    }
                    images.push((
                        edit.id,
                        (
                            patch_grid,
                            packed_surface(Frame {
                                grid: patch_grid,
                                rgb,
                            }),
                        ),
                    ));
                }
                Ok((images, fonts.join(", ")))
            },
            move |e, result| {
                if token.load(Ordering::Acquire) {
                    return;
                }
                match result {
                    Ok((images, fonts)) => {
                        for (id, (grid, pixels)) in images {
                            if let Ok(s) = from_packed(grid, pixels) {
                                e.previews.ink.insert(id, s);
                            }
                        }
                        e.account();
                        e.canvas.queue_draw();
                        if !fonts.is_empty() && !e.preparing {
                            e.say(&format!("Rendered with {fonts}"));
                        }
                    }
                    Err(err) => e.say(&format!("Check replacement · {err}")),
                }
            },
        );
    }
    pub(super) fn paint_ink(&self, cr: &cairo::Context, edit: &Edit, area: Rect) {
        // Never expose the original while an edited patch is being shaped.
        let p = self.page_size().unwrap();
        let guard = area.pad(1. / self.view().scale).clip(p);
        let Some(img) = self
            .previews
            .ink
            .get(&edit.id)
            .filter(|_| area == edit.bounds(p))
        else {
            mask(cr, guard);
            return;
        };
        // The edge guard should match the approved fill. A black rim looks
        // like a table rule that does not exist in the verified output.
        let [r, g, b] = edit
            .style
            .as_ref()
            .unwrap()
            .fill
            .map(|c| f64::from(c) / 255.);
        cr.set_source_rgb(r, g, b);
        cr.rectangle(guard.x, guard.y, guard.r - guard.x, guard.b - guard.y);
        let _ = cr.fill();
        let plan = self.project().unwrap();
        let Ok(g) = p.grid(plan.doc.scale(plan.dpi)) else {
            return;
        };
        let [x, y, r, b] = area.pixels(p, g);
        let _ = cr.save();
        cr.scale(p.w / g.w as f64, p.h / g.h as f64);
        cr.rectangle(x as f64, y as f64, (r - x) as f64, (b - y) as f64);
        cr.clip();
        let _ = cr.set_source_surface(img, x as f64, y as f64);
        cr.source().set_extend(cairo::Extend::Pad);
        let _ = cr.paint();
        let _ = cr.restore();
    }
}
