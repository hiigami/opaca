use crate::{
    encode,
    model::*,
    storage, verify,
    worker::{self, Cancel, Job, Reply},
};
use anyhow::{Result, bail, ensure};
use pango::prelude::*;
use pangocairo::pango;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};
fn shape(
    cr: &cairo::Context,
    s: &Style,
    k: f64,
    fonts: &mut Vec<String>,
    mut identity: Option<&mut sha2::Sha256>,
) -> Result<pango::Layout> {
    let mut options = cairo::FontOptions::new()?;
    options.set_antialias(cairo::Antialias::Gray);
    cr.set_font_options(&options);
    let layout = pangocairo::functions::create_layout(cr);
    let mut desc = pango::FontDescription::new();
    desc.set_family(&s.family);
    desc.set_weight(if s.bold {
        pango::Weight::Bold
    } else {
        pango::Weight::Normal
    });
    desc.set_absolute_size(s.size * k * pango::SCALE as f64);
    layout.set_font_description(Some(&desc));
    layout.set_text(&s.text);
    ensure!(
        layout.unknown_glyphs_count() == 0,
        "Missing glyphs. Change font or text."
    );
    let mut it = layout.iter();
    loop {
        if let Some(run) = it.run_readonly() {
            let font = run.item().analysis().font();
            let face = font.describe().to_string();
            if let Some(sha) = identity.as_deref_mut() {
                use sha2::Digest;
                sha.update(font.serialize().as_ref());
            }
            if !fonts.contains(&face) {
                fonts.push(face)
            }
        }
        if !it.next_run() {
            break;
        }
    }
    Ok(layout)
}

// Pango's serialized run font includes the resolved face and its file checksum.
// Check actual fallback choices without rerasterizing a reviewed page.
fn resolved_fonts(plan: &Project) -> Result<Hash> {
    use sha2::Digest;
    let mut sha = sha2::Sha256::new();
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, 1, 1)?;
    let cr = cairo::Context::new(&surface)?;
    for edit in plan.edits() {
        if let Some(style) = &edit.style
            && !style.text.is_empty()
        {
            let page = plan.doc.pages[edit.page];
            let k = page.grid(plan.doc.scale(plan.dpi))?.h as f64 / page.h;
            sha.update(edit.id.to_le_bytes());
            shape(&cr, style, k, &mut vec![], Some(&mut sha))?;
        }
    }
    Ok(sha.finalize().into())
}

pub fn patch(s: &Style, w: usize, h: usize, k: f64) -> Result<(Vec<u8>, String)> {
    ensure!(
        w > 0 && h > 0 && w * h <= MAX_PIXELS as usize,
        "Invalid patch"
    );
    let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, w as i32, h as i32)?;
    let cr = cairo::Context::new(&surface)?;
    let color =
        |c: [u8; 3]| cr.set_source_rgb(c[0] as f64 / 255., c[1] as f64 / 255., c[2] as f64 / 255.);
    color(s.fill);
    cr.paint()?;
    let mut fonts = vec![];
    if !s.text.is_empty() {
        let layout = shape(&cr, s, k, &mut fonts, None)?;
        let (ink, _) = layout.pixel_extents();
        let spare = w as i32 - ink.width();
        let left = match s.align {
            1 => spare / 2,
            2 => spare - 3,
            _ => 3,
        };
        let top = (h as i32 - ink.height()) / 2 + (s.baseline * k).round() as i32;
        ensure!(
            left >= 1 && top >= 1 && left + ink.width() < w as i32 && top + ink.height() < h as i32,
            "Text overflows. Shorten it, change size or enlarge the region."
        );
        cr.move_to((left - ink.x()) as f64, (top - ink.y()) as f64);
        color(s.ink);
        pangocairo::functions::show_layout(&cr, &layout);
        cr.status()?;
    }
    drop(cr);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for px in surface.data()?.chunks_exact(4) {
        rgb.extend([px[2], px[1], px[0]])
    }
    // Font ink extents may omit rasterizer fringes. Require an untouched
    // perimeter on the actual rendered patch before allowing approval.
    if !s.text.is_empty() {
        for (y, row) in rgb.chunks_exact(3 * w).enumerate() {
            let clear = if y == 0 || y + 1 == h {
                row.chunks_exact(3).all(|px| px == s.fill)
            } else {
                row[..3] == s.fill && row[row.len() - 3..] == s.fill
            };
            ensure!(
                clear,
                "Text overflows the pixel boundary. Reduce size or enlarge the box."
            );
        }
    }
    Ok((rgb, fonts.join(", ")))
}
fn pixel_rect(edit: &Edit, page: Page, grid: Grid) -> Rect {
    let [x, y, r, b] = edit.bounds(page).pixels(page, grid);
    Rect::new(x as f64, y as f64, r as f64, b as f64)
}

// Check all grids and conflicts before allocating any output or shaping ink.
fn check_regions(plan: &Project, i: usize) -> Result<Grid> {
    let page = plan.doc.pages[i];
    let grid = page.grid(plan.doc.scale(plan.dpi))?;
    let mut occupied = vec![];
    for edit in plan
        .edits()
        .iter()
        .filter(|e| e.page == i && e.style.is_some())
    {
        let rect = pixel_rect(edit, page, grid);
        ensure!(
            !occupied.iter().any(|&a| rect.intersects(a)),
            "Overlapping replacements. Adjust their edges or padding."
        );
        occupied.push(rect);
    }
    Ok(grid)
}

pub fn sanitize(f: &mut Frame, plan: &Project, i: usize) -> Result<Hash> {
    sanitize_page(f, plan, i, &mut vec![], || Ok(()))
}

fn sanitize_page(
    f: &mut Frame,
    plan: &Project,
    i: usize,
    fonts: &mut Vec<String>,
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Hash> {
    let p = plan.doc.pages[i];
    let g = f.grid;
    ensure!(
        check_regions(plan, i)? == g && f.rgb.len() == g.len_rgb(),
        "Source grid mismatch"
    );
    let mut edits: Vec<_> = plan.edits().iter().filter(|e| e.page == i).collect();
    edits.sort_by_key(|e| e.style.is_none());
    let expected = verify::reference_while(f, plan, i, &checkpoint)?;
    for e in edits {
        checkpoint()?;
        let bounds = e.bounds(p).pixels(p, g);
        if let Some(s) = &e.style {
            let [x, y, r, b] = bounds;
            let (pixels, face) = patch(s, r - x, b - y, g.h as f64 / p.h)?;
            if !face.is_empty() && !fonts.contains(&face) {
                fonts.push(face);
            }
            for (row, src) in pixels.chunks_exact(3 * (r - x)).enumerate() {
                let pos = 3 * ((row + y) * g.w as usize + x);
                f.rgb[pos..pos + src.len()].copy_from_slice(src)
            }
        } else {
            f.fill(bounds, [0; 3])
        }
    }
    Ok(expected)
}
pub struct Candidate {
    folder: std::fs::File,
    resolved: Hash,
    pub warnings: Vec<String>,
    pub overlaps: std::collections::BTreeSet<usize>,
    pub fonts: Vec<String>,
    pub hash: Hash,
    pub bytes: Vec<u8>,
    pub pages: Vec<verify::PageData>,
    pub revision: u64,
    pub dest: PathBuf,
    pub source: PathBuf,
    pub plan: Project,
}
impl Candidate {
    pub fn build(
        plan: Project,
        source: PathBuf,
        dest: PathBuf,
        revision: u64,
        stop: Cancel,
        progress: impl Fn(usize),
    ) -> Result<Self> {
        let folder = storage::destination(&dest)?;
        let mut warnings = Vec::new();
        let mut fonts = Vec::new();
        let checkpoint = || {
            ensure!(!stop.load(Ordering::Acquire), "Cancelled");
            Ok(())
        };
        plan.validate()?;
        let mut overlaps = std::collections::BTreeSet::new();
        for i in 0..plan.doc.pages.len() {
            checkpoint()?;
            check_regions(&plan, i)?;
        }
        crate::rendering::check(&plan.renderer)?;
        let resolved = resolved_fonts(&plan)?;
        let data = Arc::new(storage::original(&source, plan.doc.hash)?);
        let mut expected = vec![];
        let mut pdf = encode::Pdf::new(plan.doc.pages.len())?;
        let mut bytes = vec![];
        for (i, &page) in plan.doc.pages.iter().enumerate() {
            progress(i);
            let Reply::Page(doc, mut f, glyphs) = worker::run(
                data.clone(),
                Job::Render(i, plan.doc.scale(plan.dpi)),
                stop.clone(),
            )?
            else {
                bail!("Missing page")
            };
            ensure!(doc == plan.doc, "Document identity changed");
            checkpoint()?;
            let edits = plan
                .edits()
                .iter()
                .filter(|e| e.page == i)
                .collect::<Vec<_>>();
            if glyphs.is_empty() {
                warnings.push(format!("p{} · Check scans manually", i + 1));
            }
            for edit in &edits {
                checkpoint()?;
                let area = edit.bounds(page);
                if glyphs.iter().any(|(ch, r)| {
                    !ch.is_whitespace() && r.intersects(area) && area.union(*r) != area
                }) {
                    warnings.push(format!("p{} #{} · Edge crosses a glyph", i + 1, edit.id));
                }
                if edit.style.is_some()
                    && edits.iter().any(|b| {
                        b.style.is_none()
                            && pixel_rect(edit, page, f.grid)
                                .intersects(pixel_rect(b, page, f.grid))
                    })
                {
                    overlaps.insert(i);
                    warnings.push(format!(
                        "p{} #{} · Blackout covers replacement",
                        i + 1,
                        edit.id
                    ));
                }
            }
            expected.push(sanitize_page(&mut f, &plan, i, &mut fonts, checkpoint)?);
            checkpoint()?;
            if plan.doc.pdf {
                pdf.push(page, &f)?
            } else {
                bytes = encode::png(&f)?
            }
        }
        drop(data);
        if plan.doc.pdf {
            bytes = pdf.finish()?
        }
        progress(plan.doc.pages.len());
        ensure!(!stop.load(Ordering::Acquire), "Cancelled");
        let pages = verify::inspect_while(&bytes, &plan, &expected, checkpoint)?;
        let hash = digest(&bytes);
        storage::original(&source, plan.doc.hash)?;
        ensure!(
            resolved_fonts(&plan)? == resolved,
            "Resolved fonts changed. Review again."
        );
        crate::rendering::check(&plan.renderer)?;
        ensure!(!stop.load(Ordering::Acquire), "Cancelled");
        Ok(Self {
            folder,
            resolved,
            warnings,
            overlaps,
            fonts,
            hash,
            bytes,
            pages,
            revision,
            dest,
            source,
            plan,
        })
    }
    pub fn commit(&self, active: u64, stop: &Cancel) -> Result<()> {
        ensure!(
            active == self.revision && digest(&self.bytes) == self.hash,
            "Stale review or staged bytes changed"
        );
        storage::publish_cancellable(
            &self.folder,
            &self.dest,
            &self.bytes,
            self.hash,
            || {
                ensure!(
                    resolved_fonts(&self.plan)? == self.resolved,
                    "Resolved fonts changed. Review again."
                );
                crate::rendering::check(&self.plan.renderer)?;
                storage::original(&self.source, self.plan.doc.hash)?;
                ensure!(
                    !stop.load(Ordering::Acquire),
                    "Cancelled before publication"
                );
                Ok(())
            },
            stop,
        )
    }
}
