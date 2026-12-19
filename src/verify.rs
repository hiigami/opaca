//! Independent recognizer for the canonical output grammar. No PDF input parsing here.
use crate::model::*;
use anyhow::{Context, Result, ensure};
use flate2::{Compression, bufread::ZlibDecoder, write::ZlibEncoder};
use std::io::{Read, Write};
use std::ops::Range;
#[derive(Clone)]
pub struct PageData {
    pub grid: Grid,
    stream: Range<usize>,
    png: bool,
}
impl PageData {
    pub fn decode(&self, data: &[u8]) -> Result<Frame> {
        let z = &data[self.stream.clone()];
        let mut decoder = ZlibDecoder::new(z);
        let expected = self.grid.len_rgb() + if self.png { self.grid.h as usize } else { 0 };
        let mut raw = Vec::with_capacity(expected);
        decoder
            .by_ref()
            .take(expected as u64 + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            raw.len() == expected && decoder.total_in() == z.len() as u64,
            "Compressed length or trailing payload"
        );
        // Canonical deflate also rules out ignored bits, alternate headers and empty blocks.
        let mut check = ZlibEncoder::new(Vec::new(), Compression::new(1));
        check.write_all(&raw)?;
        ensure!(check.finish()? == z, "Noncanonical compression or checksum");
        let rgb = if self.png {
            let mut pixels = Vec::with_capacity(self.grid.len_rgb());
            for row in raw.chunks_exact(1 + self.grid.w as usize * 3) {
                ensure!(row[0] == 0, "Unexpected PNG filter");
                pixels.extend(&row[1..])
            }
            pixels
        } else {
            raw
        };
        Ok(Frame {
            grid: self.grid,
            rgb,
        })
    }
}
struct Scan<'a> {
    data: &'a [u8],
    pos: usize,
    offsets: Vec<usize>,
}
impl<'a> Scan<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let part = self
            .data
            .get(self.pos..self.pos.checked_add(n).context("Oversized field")?)
            .context("Truncated candidate")?;
        self.pos += n;
        Ok(part)
    }
    fn expect(&mut self, s: impl AsRef<[u8]>) -> Result<()> {
        let s = s.as_ref();
        ensure!(
            self.take(s.len())? == s,
            "Unexpected structure at byte {}",
            self.pos - s.len()
        );
        Ok(())
    }
    fn object(&mut self) -> Result<()> {
        self.offsets.push(self.pos);
        self.expect(format!("{} 0 obj\n", self.offsets.len()))
    }
    fn chunk(&mut self, name: &[u8]) -> Result<Range<usize>> {
        let n = u32::from_be_bytes(self.take(4)?.try_into()?) as usize;
        let start = self.pos;
        self.expect(name)?;
        self.take(n)?;
        let end = self.pos;
        ensure!(
            self.take(4)? == crc32fast::hash(&self.data[start..end]).to_be_bytes(),
            "PNG checksum failure"
        );
        Ok(start + 4..end)
    }
    fn png(&mut self, g: Grid) -> Result<PageData> {
        self.expect(b"\x89PNG\r\n\x1a\n")?;
        let h = &self.data[self.chunk(b"IHDR")?];
        ensure!(
            h.len() == 13
                && h[..4] == g.w.to_be_bytes()
                && h[4..8] == g.h.to_be_bytes()
                && h[8..] == [8, 2, 0, 0, 0],
            "Expected opaque RGB PNG at original dimensions"
        );
        let stream = self.chunk(b"IDAT")?;
        ensure!(self.chunk(b"IEND")?.is_empty(), "Unexpected IEND data");
        Ok(PageData {
            grid: g,
            stream,
            png: true,
        })
    }
    fn pdf(&mut self, plan: &Project) -> Result<Vec<PageData>> {
        let n = plan.doc.pages.len();
        self.expect(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
        self.object()?;
        self.expect("<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")?;
        self.object()?;
        self.expect(format!("<< /Type /Pages /Count {n} /Kids ["))?;
        for id in (3..3 * n + 3).step_by(3) {
            self.expect(format!("{id} 0 R "))?
        }
        self.expect("] >>\nendobj\n")?;
        let mut pages = vec![];
        for (i, p) in plan.doc.pages.iter().enumerate() {
            let g = p.grid(plan.doc.scale(plan.dpi))?;
            let (w, h) = (format!("{:.6}", p.w), format!("{:.6}", p.h));
            self.object()?;
            self.expect(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /Im {} 0 R >> >> /Contents {} 0 R >>\nendobj\n",5+3*i,4+3*i))?;
            let ops = format!("q\n{w} 0 0 {h} 0 0 cm\n/Im Do\nQ\n");
            self.object()?;
            self.expect(format!("<< /Length {} >>\nstream\n", ops.len()))?;
            self.expect(ops).context("Incorrect page placement")?;
            self.expect("endstream\nendobj\n")?;
            self.object()?;
            self.expect(format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length ",g.w,g.h))?;
            let start = self.pos;
            while self.data.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1
            }
            let len = std::str::from_utf8(&self.data[start..self.pos])?.parse::<usize>()?;
            ensure!(
                len.to_string().len() == self.pos - start,
                "Ambiguous image length"
            );
            self.expect(" >>\nstream\n")?;
            let start = self.pos;
            self.take(len)?;
            pages.push(PageData {
                grid: g,
                stream: start..self.pos,
                png: false,
            });
            self.expect("\nendstream\nendobj\n")?;
        }
        let xref = self.pos;
        let count = 3 * n + 3;
        self.expect(format!("xref\n0 {count}\n0000000000 65535 f \n"))?;
        for pos in std::mem::take(&mut self.offsets) {
            self.expect(format!("{pos:010} 00000 n \n"))?
        }
        self.expect(format!(
            "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        ))?;
        Ok(pages)
    }
}
pub fn inspect(data: &[u8], plan: &Project, expected: &[Hash]) -> Result<Vec<PageData>> {
    inspect_while(data, plan, expected, || Ok(()))
}
pub fn inspect_while(
    data: &[u8],
    plan: &Project,
    expected: &[Hash],
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Vec<PageData>> {
    plan.validate()?;
    let mut scan = Scan {
        data,
        pos: 0,
        offsets: vec![],
    };
    let pages = if plan.doc.pdf {
        scan.pdf(plan)?
    } else {
        vec![scan.png(plan.doc.pages[0].grid(1.)?)?]
    };
    ensure!(scan.pos == data.len(), "Trailing bytes or extra revision");
    ensure!(pages.len() == expected.len(), "Missing page reference");
    for (i, p) in pages.iter().enumerate() {
        checkpoint()?;
        let f = p.decode(data)?;
        ensure!(
            digest(&f.rgb) == expected[i],
            "Sanitized RGB mismatch on page {}",
            i + 1
        );
    }
    Ok(pages)
}
/// Reference built row by row using independent bounds and newly shaped clean patches.
pub fn reference(source: &Frame, plan: &Project, page: usize) -> Result<Hash> {
    reference_while(source, plan, page, || Ok(()))
}
pub(crate) fn reference_while(
    source: &Frame,
    plan: &Project,
    page: usize,
    checkpoint: impl Fn() -> Result<()>,
) -> Result<Hash> {
    let p = plan.doc.pages[page];
    use sha2::{Digest, Sha256};
    let g = source.grid;
    let mut layers = vec![];
    // Derive membership and precedence independently of the encoder's edit list.
    let on_page = || plan.edits().iter().filter(|e| e.page == page);
    for edit in on_page()
        .filter(|e| e.style.is_some())
        .chain(on_page().filter(|e| e.style.is_none()))
    {
        checkpoint()?;
        let a = edit.area;
        let left = ((a.x - edit.pad).max(0.) * f64::from(g.w) / p.w).trunc() as usize;
        let top = ((a.y - edit.pad).max(0.) * f64::from(g.h) / p.h).trunc() as usize;
        let right = (((a.r + edit.pad) * f64::from(g.w) / p.w).ceil() as usize).min(g.w as usize);
        let bottom = (((a.b + edit.pad) * f64::from(g.h) / p.h).ceil() as usize).min(g.h as usize);
        ensure!(left < right && top < bottom, "Empty reference region");
        let ink = edit
            .style
            .as_ref()
            .map(|s| crate::output::patch(s, right - left, bottom - top, g.h as f64 / p.h))
            .transpose()?;
        layers.push((left, top, right, bottom, ink));
    }
    let mut sha = Sha256::new();
    for (y, row) in source.rgb.chunks_exact(g.w as usize * 3).enumerate() {
        checkpoint()?;
        let mut clean = row.to_vec();
        for (l, t, r, b, patch) in &layers {
            if y < *t || y >= *b {
                continue;
            }
            let slice = &mut clean[l * 3..r * 3];
            if let Some((pixels, _)) = patch {
                let pos = (y - t) * slice.len();
                slice.copy_from_slice(&pixels[pos..pos + (r - l) * 3]);
            } else {
                slice.fill(0)
            }
        }
        sha.update(&clean);
    }
    Ok(sha.finalize().into())
}
