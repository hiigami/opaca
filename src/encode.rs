//! Fresh, deterministic RGB-only writers. Inputs are finished rasters, never documents.
use crate::model::*;
use anyhow::{Result, ensure};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

pub const MAX_BYTES: usize = 192 * 1024 * 1024;
fn compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(data)?;
    Ok(z.finish()?)
}
pub fn png(frame: &Frame) -> Result<Vec<u8>> {
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(name);
        out.extend(data);
        out.extend(crc32fast::hash(&out[start..]).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = frame.grid.w.to_be_bytes().to_vec();
    header.extend(frame.grid.h.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let mut data = Vec::with_capacity(frame.rgb.len() + frame.grid.h as usize);
    for row in frame.rgb.chunks_exact(3 * frame.grid.w as usize) {
        data.push(0);
        data.extend(row)
    }
    chunk(&mut out, b"IDAT", &compress(&data)?);
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
pub struct Pdf {
    data: Vec<u8>,
    offsets: Vec<usize>,
}
impl Pdf {
    pub fn new(count: usize) -> Result<Self> {
        let mut pdf = Self {
            data: b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(),
            offsets: vec![],
        };
        pdf.object()?;
        writeln!(pdf.data, "<< /Type /Catalog /Pages 2 0 R >>\nendobj")?;
        pdf.object()?;
        write!(pdf.data, "<< /Type /Pages /Count {count} /Kids [")?;
        for i in 0..count {
            write!(pdf.data, "{} 0 R ", i * 3 + 3)?
        }
        writeln!(pdf.data, "] >>\nendobj")?;
        Ok(pdf)
    }
    fn object(&mut self) -> Result<()> {
        self.offsets.push(self.data.len());
        writeln!(self.data, "{} 0 obj", self.offsets.len())?;
        Ok(())
    }
    pub fn push(&mut self, p: Page, f: &Frame) -> Result<()> {
        self.object()?;
        let id = self.offsets.len();
        writeln!(
            self.data,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.6} {:.6}] /Resources << /XObject << /Im {} 0 R >> >> /Contents {} 0 R >>\nendobj",
            p.w,
            p.h,
            id + 2,
            id + 1
        )?;
        self.object()?;
        let ops = format!("q\n{:.6} 0 0 {:.6} 0 0 cm\n/Im Do\nQ\n", p.w, p.h);
        writeln!(
            self.data,
            "<< /Length {} >>\nstream\n{ops}endstream\nendobj",
            ops.len()
        )?;
        self.object()?;
        let rgb = compress(&f.rgb)?;
        ensure!(
            self.data.len() + rgb.len() < MAX_BYTES,
            "Output exceeds 192 MiB. Choose lower DPI or split the document."
        );
        writeln!(
            self.data,
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream",
            f.grid.w,
            f.grid.h,
            rgb.len()
        )?;
        self.data.extend(rgb);
        self.data.extend(b"\nendstream\nendobj\n");
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let start = self.data.len();
        let count = self.offsets.len() + 1;
        writeln!(self.data, "xref\n0 {count}\n0000000000 65535 f ")?;
        for x in self.offsets {
            writeln!(self.data, "{x:010} 00000 n ")?
        }
        writeln!(
            self.data,
            "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
        )?;
        ensure!(self.data.len() <= MAX_BYTES, "Output exceeds 192 MiB");
        Ok(self.data)
    }
}
