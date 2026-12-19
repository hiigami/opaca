use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];
pub fn digest(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}
pub const MAX_PIXELS: u64 = 40_000_000;
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub w: f64,
    pub h: f64,
}
impl Page {
    pub fn grid(self, scale: f64) -> Result<Grid> {
        // For the supported PDF resolutions multiply points by integer DPI
        // before division. 432 * (300 / 72) otherwise rounds just above 1800.
        let extent = |v: f64| {
            for dpi in [200., 300., 400.] {
                if scale == dpi / 72. {
                    return (v * dpi / 72.).ceil();
                }
            }
            (v * scale).ceil()
        };
        let w = extent(self.w);
        let h = extent(self.h);
        ensure!(
            w >= 1. && h >= 1. && w <= 20000. && h <= 20000. && w * h <= MAX_PIXELS as f64,
            "Page exceeds 20,000 px per side or 40 MP. Choose a lower DPI."
        );
        Ok(Grid {
            w: w as u32,
            h: h as u32,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub w: u32,
    pub h: u32,
}
impl Grid {
    pub fn len_rgb(self) -> usize {
        self.w as usize * self.h as usize * 3
    }
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub b: f64,
}
impl Rect {
    pub fn new(x: f64, y: f64, r: f64, b: f64) -> Self {
        Self {
            x: x.min(r),
            y: y.min(b),
            r: r.max(x),
            b: b.max(y),
        }
    }
    /// Normalize only pointer input. Floating-point inverse transforms can
    /// otherwise move an intended integer boundary by one output pixel.
    pub fn gesture(self, page: Page) -> Self {
        let unit = |v: f64| (v * 1e8).round() / 1e8;
        Self::new(unit(self.x), unit(self.y), unit(self.r), unit(self.b)).clip(page)
    }
    pub fn pad(self, d: f64) -> Self {
        Self {
            x: self.x - d,
            y: self.y - d,
            r: self.r + d,
            b: self.b + d,
        }
    }
    pub fn clip(self, p: Page) -> Self {
        Self {
            x: self.x.max(0.),
            y: self.y.max(0.),
            r: self.r.min(p.w),
            b: self.b.min(p.h),
        }
    }
    pub fn valid(self, p: Page) -> bool {
        self.x >= 0.
            && self.y >= 0.
            && self.x < self.r
            && self.y < self.b
            && self.r <= p.w
            && self.b <= p.h
    }
    pub fn intersects(self, o: Self) -> bool {
        self.x < o.r && self.r > o.x && self.y < o.b && self.b > o.y
    }
    pub fn union(self, o: Self) -> Self {
        Self {
            x: self.x.min(o.x),
            y: self.y.min(o.y),
            r: self.r.max(o.r),
            b: self.b.max(o.b),
        }
    }
    pub fn pixels(self, p: Page, g: Grid) -> [usize; 4] {
        let sx = g.w as f64;
        let sy = g.h as f64;
        [
            (self.x * sx / p.w).floor() as usize,
            (self.y * sy / p.h).floor() as usize,
            ((self.r * sx / p.w).ceil() as usize).min(g.w as usize),
            ((self.b * sy / p.h).ceil() as usize).min(g.h as usize),
        ]
    }
}
/// Map a PDF rectangle from native bottom-left coordinates into displayed points.
pub fn oriented(crop: Rect, turn: i32, unit: f64, area: Rect) -> Rect {
    let point = |x, y| {
        let (u, v) = match turn.rem_euclid(360) {
            90 => (y - crop.y, x - crop.x),
            180 => (crop.r - x, y - crop.y),
            270 => (crop.b - y, crop.r - x),
            _ => (x - crop.x, crop.b - y),
        };
        (u * unit, v * unit)
    };
    let (x, y) = point(area.x, area.y);
    let (r, b) = point(area.r, area.b);
    Rect::new(x, y, r, b)
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub pdf: bool,
    pub pages: Vec<Page>,
    pub hash: Hash,
}
impl Document {
    pub fn scale(&self, dpi: u32) -> f64 {
        if self.pdf { dpi as f64 / 72. } else { 1. }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frame {
    pub grid: Grid,
    pub rgb: Vec<u8>,
}
impl Frame {
    pub fn fill(&mut self, [x, y, r, b]: [usize; 4], color: [u8; 3]) {
        let stride = self.grid.w as usize * 3;
        for row in self.rgb.chunks_exact_mut(stride).take(b).skip(y) {
            for px in row[x * 3..r * 3].chunks_exact_mut(3) {
                px.copy_from_slice(&color)
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub text: String,
    pub family: String,
    pub size: f64,
    pub bold: bool,
    pub align: u8,
    pub baseline: f64,
    pub ink: [u8; 3],
    pub fill: [u8; 3],
}
impl Default for Style {
    fn default() -> Self {
        Self {
            text: String::new(),
            family: "DejaVu Sans".into(),
            size: 13.,
            bold: false,
            align: 0,
            baseline: 0.,
            ink: [24, 29, 36],
            fill: [255; 3],
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub id: u64,
    pub page: usize,
    pub area: Rect,
    pub pad: f64,
    pub style: Option<Style>,
}
impl Edit {
    pub fn bounds(&self, p: Page) -> Rect {
        self.area.pad(self.pad).clip(p)
    }
    pub fn valid(&self, doc: &Document) -> bool {
        doc.pages
            .get(self.page)
            .is_some_and(|&p| self.area.valid(p))
            && (0.0..=50.).contains(&self.pad)
            && self.id > 0
            && self.id < 1_000_000_000
            && self.style.as_ref().is_none_or(|s| {
                s.text.len() <= 4096
                    && !s.text.contains('\0')
                    && ["DejaVu Sans", "DejaVu Serif", "DejaVu Sans Mono"]
                        .contains(&s.family.as_str())
                    && (1.0..=500.).contains(&s.size)
                    && s.align <= 2
                    && (-500.0..=500.).contains(&s.baseline)
            })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    pub doc: Document,
    pub dpi: u32,
    pub states: Vec<Vec<Edit>>,
    pub cursor: usize,
    pub renderer: String,
}
impl Project {
    pub fn new(doc: Document) -> Self {
        Self {
            version: 1,
            doc,
            dpi: 300,
            states: vec![vec![]],
            cursor: 0,
            renderer: renderer(),
        }
    }
    pub fn edits(&self) -> &[Edit] {
        &self.states[self.cursor]
    }
    pub fn next_id(&self) -> u64 {
        self.states
            .iter()
            .flatten()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            + 1
    }
    pub fn change(&mut self, next: Vec<Edit>) -> Result<()> {
        ensure!(
            {
                let mut ids = std::collections::HashSet::new();
                next.iter().all(|e| e.valid(&self.doc) && ids.insert(e.id))
            },
            "Draw a non-empty region inside the page."
        );
        ensure!(
            self.cursor < 1000
                && next.len() <= 2000
                && self.states[..=self.cursor]
                    .iter()
                    .map(Vec::len)
                    .sum::<usize>()
                    + next.len()
                    <= 30000,
            "History limit reached. Save your project."
        );
        // Reserve space for geometry, settings and JSON overhead. A text byte
        // can expand to six bytes as a JSON escape. Never accept an unsavable edit.
        let budget = self.states[..=self.cursor]
            .iter()
            .flatten()
            .chain(&next)
            .map(|e| {
                if let Some(s) = &e.style {
                    512 + 6 * s.text.len()
                } else {
                    256
                }
            })
            .sum::<usize>();
        ensure!(
            budget <= 15 << 20,
            "History size limit reached. Change was not applied."
        );
        self.cursor += 1;
        self.states.truncate(self.cursor);
        self.states.push(next);
        Ok(())
    }
    pub fn step(&mut self, forward: bool) -> bool {
        let i = if forward {
            self.cursor + 1
        } else {
            self.cursor.saturating_sub(1)
        };
        if i >= self.states.len() || i == self.cursor {
            return false;
        }
        self.cursor = i;
        true
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported private project version");
        ensure!(
            !self.doc.pages.is_empty()
                && self.doc.pages.len() <= 1000
                && (self.doc.pdf || self.doc.pages.len() == 1)
                && matches!(self.dpi, 200 | 300 | 400),
            "Invalid page count or DPI"
        );
        for &p in &self.doc.pages {
            p.grid(self.doc.scale(200))?;
        }
        ensure!(
            self.renderer.len() <= 256
                && self.states.len() <= 1001
                && self.cursor < self.states.len()
                && self.states[0].is_empty()
                && self.states.iter().map(Vec::len).sum::<usize>() <= 30000,
            "Invalid history"
        );
        for state in &self.states {
            let mut ids = std::collections::HashSet::new();
            ensure!(
                state.len() <= 2000 && state.iter().all(|e| e.valid(&self.doc) && ids.insert(e.id)),
                "Invalid project edit or duplicate ID"
            );
        }
        Ok(())
    }
}
pub fn renderer() -> String {
    crate::rendering::fingerprint().unwrap_or_default()
}
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}
impl View {
    pub fn page(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }
    pub fn screen(self, x: f64, y: f64) -> (f64, f64) {
        (x * self.scale + self.x, y * self.scale + self.y)
    }
}

/// Keep the selected glyphs on separate baselines, including vertical text.
/// The input order and explicit line breaks come from the same Poppler text map.
pub fn line_regions(glyphs: &[(char, Rect)], page: Page) -> Vec<Rect> {
    let mut result = Vec::new();
    let mut current: Option<Rect> = None;
    let mut prev: Option<Rect> = None;
    for &(c, rect) in glyphs {
        let r = rect.clip(page);
        let adjacent = prev.is_none_or(|last| last.pad(0.5).intersects(r));
        if c == '\n' || !r.valid(page) || !adjacent {
            if let Some(a) = current.take() {
                result.push(a);
            }
            prev = None;
        }
        if c != '\n' && r.valid(page) {
            current = Some(current.map_or(r, |a| a.union(r)));
            prev = Some(r);
        }
    }
    if let Some(a) = current {
        result.push(a);
    }
    result
}

/// A bounded crop of a virtual page grid, in oriented device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub full: Grid,
    pub x: u32,
    pub y: u32,
    pub size: Grid,
}
impl Tile {
    pub fn viewport(
        page: Page,
        pdf: bool,
        base: Grid,
        view: View,
        width: i32,
        height: i32,
        device: f64,
    ) -> Option<Self> {
        // Leave room for both alignment margins. For a very wide viewport,
        // sample the whole visible area instead of sharpening only its center.
        let fit = 3792. * view.scale / width.max(height).max(1) as f64;
        let scale = if pdf {
            (view.scale * device).min(32767. / page.w.max(page.h))
        } else {
            1.
        }
        .min(fit);
        if width <= 0
            || height <= 0
            || view.scale * device <= base.w as f64 / page.w
            || scale <= base.w as f64 / page.w
        {
            return None;
        }
        let full = Grid {
            w: (page.w * scale).ceil() as u32,
            h: (page.h * scale).ceil() as u32,
        };
        let span = |origin: f64, units: f64, length: i32, limit: u32| {
            let k = limit as f64 / (view.scale * units);
            let first = (-origin * k).floor().max(0.) as u32;
            let end = (((length as f64 - origin) * k).ceil() as u32).min(limit);
            if end <= first {
                return None;
            }
            // Align to a small margin so minor pans can reuse the last tile.
            let start = first.saturating_sub(16) / 128 * 128;
            let stop = (end + 16).next_multiple_of(128).min(limit);
            Some((start, stop - start))
        };
        let (x, w) = span(view.x, page.w, width, full.w)?;
        let (y, h) = span(view.y, page.h, height, full.h)?;
        Some(Self {
            full,
            x,
            y,
            size: Grid { w, h },
        })
    }
    pub fn validate(self) -> Result<()> {
        ensure!(
            (1..=32768).contains(&self.full.w)
                && (1..=32768).contains(&self.full.h)
                && (1..=4096).contains(&self.size.w)
                && (1..=4096).contains(&self.size.h)
                && self.x <= self.full.w.saturating_sub(self.size.w)
                && self.y <= self.full.h.saturating_sub(self.size.h)
                && self.size.w <= self.full.w
                && self.size.h <= self.full.h,
            "Invalid viewport tile"
        );
        Ok(())
    }
}
