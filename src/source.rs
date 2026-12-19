//! Read-only native rendering. Poppler handles stay in the parser process.
use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use glib::translate::ToGlibPtr;
use image::{DynamicImage, ImageDecoder, codecs::png::PngDecoder};
use std::{
    ffi::{CStr, c_void},
    io::Cursor,
    ptr,
};
type Handle = *mut c_void;
#[link(name = "poppler-glib")]
unsafe extern "C" {
    fn poppler_document_new_from_bytes(
        bytes: *mut glib::ffi::GBytes,
        password: *const i8,
        error: *mut *mut glib::ffi::GError,
    ) -> Handle;
    fn poppler_document_get_n_pages(doc: Handle) -> i32;
    fn poppler_document_get_page(doc: Handle, index: i32) -> Handle;
    fn poppler_page_get_size(page: Handle, w: *mut f64, h: *mut f64);
    fn poppler_page_render(page: Handle, cr: *mut cairo::ffi::cairo_t);
    fn poppler_page_get_text(page: Handle) -> *mut i8;
    fn poppler_page_get_text_layout(
        page: Handle,
        rects: *mut *mut [f64; 4],
        count: *mut u32,
    ) -> i32;
}
// Poppler-GLib returns void from render even for missing resources. It emits
// the failure as a GLib diagnostic instead. Record only a bit, never the
// message (which can include source content). Native calls are synchronous.
thread_local! {
    static PDF_DIAGNOSTIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn begin_pdf() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        glib::log_set_handler(
            Some("Poppler"),
            glib::LogLevels::all(),
            false,
            false,
            |_, _, _| PDF_DIAGNOSTIC.set(true),
        );
    });
    PDF_DIAGNOSTIC.set(false);
}
fn check_render() -> Result<()> {
    ensure!(
        !PDF_DIAGNOSTIC.get(),
        "PDF renderer reported an error. Check for damage or missing resources and flatten a verified copy."
    );
    Ok(())
}

struct Native(Handle);
impl Drop for Native {
    fn drop(&mut self) {
        unsafe { glib::gobject_ffi::g_object_unref(self.0.cast()) }
    }
}
impl Native {
    fn page(&self, i: usize) -> Result<Native> {
        let p = unsafe { poppler_document_get_page(self.0, i as i32) };
        ensure!(!p.is_null(), "Cannot render page {}", i + 1);
        Ok(Native(p))
    }
    fn size(&self) -> Page {
        let mut p = Page { w: 0., h: 0. };
        unsafe { poppler_page_get_size(self.0, &mut p.w, &mut p.h) }
        p
    }
}
enum Content {
    Pdf(Native),
    Image(Frame),
}
pub struct Source {
    pub doc: Document,
    content: Content,
}
impl Source {
    pub fn open(data: Vec<u8>) -> Result<Self> {
        let hash = digest(&data);
        if data.starts_with(b"%PDF-") {
            let structure =
                lopdf::Document::load_mem(&data).context("Malformed or encrypted PDF")?;
            ensure!(!structure.is_encrypted(), "Encrypted PDF is unsupported");
            check_pdf(&structure)?;
            let cat = structure.catalog()?;
            ensure!(
                !cat.has(b"NeedsRendering") && !cat.has(b"OCProperties"),
                "Dynamic forms and optional layers cannot be verified. Flatten first."
            );

            begin_pdf();
            let bytes = glib::Bytes::from_owned(data);
            let raw = unsafe {
                poppler_document_new_from_bytes(
                    bytes.to_glib_none().0,
                    ptr::null(),
                    ptr::null_mut(),
                )
            };
            ensure!(
                !raw.is_null(),
                "Cannot open PDF. Check for encryption or damage."
            );
            let pdf = Native(raw);
            let count = unsafe { poppler_document_get_n_pages(raw) };
            ensure!(
                (1..=1000).contains(&count),
                "Unsupported page count (limit 1,000)"
            );
            let ids = structure.get_pages();
            ensure!(ids.len() == count as usize, "Page tree mismatch");
            let mut pages = vec![];
            for (i, id) in ids.values().enumerate() {
                let dict = structure.get_object(*id)?.as_dict()?;
                check_page(&structure, dict)?;
                let unit = if dict.has(b"UserUnit") {
                    structure
                        .dereference(dict.get(b"UserUnit")?)?
                        .1
                        .as_float()?
                        .to_string()
                        .parse::<f64>()?
                } else {
                    1.
                };
                ensure!(unit > 0. && unit <= 75000., "Invalid UserUnit");
                let p = pdf.page(i)?.size();
                // Match the physical precision of the canonical MediaBox.
                // lopdf stores real numbers as f32. Avoid widening its binary
                // approximation of decimal UserUnit into an extra pixel.
                let points = |v: f64| (v * unit * 1e6).round() / 1e6;
                let page = Page {
                    w: points(p.w),
                    h: points(p.h),
                };
                page.grid(200. / 72.)?;
                pages.push(page);
            }
            check_render()?;
            Ok(Self {
                doc: Document {
                    pdf: true,
                    pages,
                    hash,
                },
                content: Content::Pdf(pdf),
            })
        } else {
            let cursor = Cursor::new(&data);
            let frame = match image::guess_format(&data).ok() {
                Some(image::ImageFormat::Jpeg) => jpeg(&data)?,
                Some(image::ImageFormat::Png) => {
                    let icc = check_png(&data)?;
                    let mut d = PngDecoder::new(cursor).context("Malformed PNG")?;
                    ensure!(!d.is_apng()?, "Animated PNG is unsupported");
                    let profile = d.icc_profile().context("Invalid PNG profile")?;
                    ensure!(!icc || profile.is_some(), "Invalid PNG profile");
                    let orientation = d.orientation().context("Invalid PNG orientation")?;
                    let (w, h) = d.dimensions();
                    Page {
                        w: w.into(),
                        h: h.into(),
                    }
                    .grid(1.)?;
                    photo(
                        DynamicImage::from_decoder(d).context("Malformed PNG pixels")?,
                        orientation,
                        profile,
                    )?
                }
                _ => bail!("Choose a local PDF, PNG or JPEG"),
            };
            let p = Page {
                w: frame.grid.w as f64,
                h: frame.grid.h as f64,
            };
            Ok(Self {
                doc: Document {
                    pdf: false,
                    pages: vec![p],
                    hash,
                },
                content: Content::Image(frame),
            })
        }
    }
    pub fn render(&self, i: usize, scale: f64) -> Result<Frame> {
        let page = *self.doc.pages.get(i).context("Invalid page")?;
        let grid = page.grid(scale)?;
        match &self.content {
            Content::Image(f) => {
                if grid == f.grid {
                    return Ok(f.clone());
                }
                let src = image::ImageBuffer::<image::Rgb<u8>, _>::from_raw(
                    f.grid.w,
                    f.grid.h,
                    &f.rgb[..],
                )
                .unwrap();
                Ok(Frame {
                    grid,
                    rgb: image::imageops::resize(
                        &src,
                        grid.w,
                        grid.h,
                        image::imageops::FilterType::Triangle,
                    )
                    .into_raw(),
                })
            }
            Content::Pdf(_) => self.render_region(
                i,
                Tile {
                    full: grid,
                    x: 0,
                    y: 0,
                    size: grid,
                },
            ),
        }
    }
    pub fn tile(&self, i: usize, tile: Tile) -> Result<Frame> {
        tile.validate()?;
        ensure!(i < self.doc.pages.len(), "Invalid page");
        self.render_region(i, tile)
    }
    fn render_region(&self, i: usize, tile: Tile) -> Result<Frame> {
        let grid = tile.size;
        match &self.content {
            Content::Image(f) => {
                ensure!(
                    tile.full.w <= f.grid.w && tile.full.h <= f.grid.h,
                    "Photo grid mismatch"
                );
                let mut rgb = Vec::with_capacity(grid.len_rgb());
                if tile.full != f.grid {
                    let src = image::ImageBuffer::<image::Rgb<u8>, _>::from_raw(
                        f.grid.w,
                        f.grid.h,
                        &f.rgb[..],
                    )
                    .unwrap();
                    let center = |pos: u32, original: u32, scaled: u32| {
                        ((pos as f32 + 0.5) * original as f32 / scaled as f32 - 0.5)
                            .clamp(0., (original - 1) as f32)
                    };
                    for y in tile.y..tile.y + grid.h {
                        let sy = center(y, f.grid.h, tile.full.h);
                        for x in tile.x..tile.x + grid.w {
                            let sx = center(x, f.grid.w, tile.full.w);
                            rgb.extend_from_slice(
                                &image::imageops::interpolate_bilinear(&src, sx, sy)
                                    .context("Invalid photo tile")?
                                    .0,
                            );
                        }
                    }
                    return Ok(Frame { grid, rgb });
                }
                for y in tile.y..tile.y + grid.h {
                    let offset = ((y * f.grid.w + tile.x) * 3) as usize;
                    rgb.extend_from_slice(&f.rgb[offset..offset + grid.w as usize * 3]);
                }
                Ok(Frame { grid, rgb })
            }
            Content::Pdf(doc) => {
                begin_pdf();
                let p = doc.page(i)?;
                let size = p.size();
                let mut surface = cairo::ImageSurface::create(
                    cairo::Format::Rgb24,
                    grid.w as i32,
                    grid.h as i32,
                )?;
                let cr = cairo::Context::new(&surface)?;
                cr.set_source_rgb(1., 1., 1.);
                cr.paint()?;
                cr.translate(-(tile.x as f64), -(tile.y as f64));
                cr.scale(tile.full.w as f64 / size.w, tile.full.h as f64 / size.h);
                unsafe { poppler_page_render(p.0, cr.to_raw_none()) };
                check_render()?;
                cr.status()?;
                drop(cr);
                let mut rgb = Vec::with_capacity(grid.len_rgb());
                for px in surface.data()?.chunks_exact(4) {
                    rgb.extend_from_slice(&[px[2], px[1], px[0]])
                }
                Ok(Frame { grid, rgb })
            }
        }
    }
    pub fn glyphs(&self, i: usize) -> Result<Vec<(char, Rect)>> {
        let Content::Pdf(doc) = &self.content else {
            return Ok(vec![]);
        };
        begin_pdf();
        let p = doc.page(i)?;
        let k = self.doc.pages[i].w / p.size().w;
        // Both allocations are returned with transfer-full by Poppler.
        unsafe {
            let raw = poppler_page_get_text(p.0);
            if raw.is_null() {
                check_render()?;
                return Ok(vec![]);
            }
            let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
            glib::ffi::g_free(raw.cast());
            let mut rects = ptr::null_mut();
            let mut n = 0;
            if poppler_page_get_text_layout(p.0, &mut rects, &mut n) == 0 || rects.is_null() {
                check_render()?;
                return Ok(vec![]);
            }
            let out = if n > 100_000 || text.chars().count() != n as usize {
                vec![]
            } else {
                text.chars()
                    .zip(std::slice::from_raw_parts(rects, n as usize))
                    .map(|(c, &[x, y, r, b])| (c, Rect::new(x * k, y * k, r * k, b * k)))
                    .collect()
            };
            glib::ffi::g_free(rects.cast());
            check_render()?;
            Ok(out)
        }
    }
}
fn jpeg(data: &[u8]) -> Result<Frame> {
    unsafe extern "C" {
        fn jpeg_check(data: *const u8, len: usize, w: u32, h: u32) -> i32;
    }
    ensure!(
        data.ends_with(&[0xff, 0xd9]),
        "Incomplete JPEG image boundary"
    );
    let mut d =
        image::codecs::jpeg::JpegDecoder::new(Cursor::new(data)).context("Invalid JPEG data")?;
    let (w, h) = d.dimensions();
    Page {
        w: w.into(),
        h: h.into(),
    }
    .grid(1.)?;
    // SAFETY: the checker only reads this live slice during the call.
    let icc = match unsafe { jpeg_check(data.as_ptr(), data.len(), w, h) } {
        1 => false,
        2 => true,
        -2 => bail!("Incomplete JPEG color profile"),
        -1 => bail!("Unexpected JPEG image boundary"),
        _ => bail!("Invalid or truncated JPEG data"),
    };
    let orientation = d.orientation().context("Invalid JPEG orientation")?;
    let profile = d.icc_profile().context("Invalid JPEG profile")?;
    ensure!(icc == profile.is_some(), "Invalid JPEG color profile");
    photo(
        DynamicImage::from_decoder(d).context("Malformed JPEG pixels")?,
        orientation,
        profile,
    )
}

// The pixel decoder may stop before IEND or ignore invalid ancillary chunks.
// Check framing and color declarations before handing it a single image.
fn check_png(data: &[u8]) -> Result<bool> {
    let mut rest = &data[8..];
    let mut icc = false;
    let mut srgb = false;
    let mut standard = true;
    loop {
        let n = u32::from_be_bytes(
            rest.get(..4)
                .context("Missing PNG image boundary")?
                .try_into()?,
        ) as usize;
        let chunk = rest.get(4..8 + n).context("Truncated PNG image boundary")?;
        let crc = rest
            .get(8 + n..12 + n)
            .context("Truncated PNG image boundary")?;
        ensure!(
            crc == crc32fast::hash(chunk).to_be_bytes(),
            "Invalid PNG checksum"
        );
        rest = &rest[12 + n..];
        let value = &chunk[4..];
        match &chunk[..4] {
            b"iCCP" => {
                ensure!(!icc && n <= 4 << 20, "Invalid or oversized PNG profile");
                icc = true;
            }
            b"sRGB" => {
                ensure!(
                    !srgb && n == 1 && value[0] <= 3,
                    "Invalid PNG sRGB declaration"
                );
                srgb = true;
            }
            b"gAMA" => standard &= value == 45455u32.to_be_bytes(),
            b"cHRM" => {
                standard &= value
                    == [31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000]
                        .map(u32::to_be_bytes)
                        .as_flattened()
            }
            b"cICP" => ensure!(value == [1, 13, 0, 1], "Convert this PNG to sRGB first"),
            b"acTL" => bail!("Animated PNG is unsupported"),
            b"IEND" => {
                ensure!(rest.is_empty() && n == 0, "Unexpected PNG image boundary");
                ensure!(
                    !(icc && srgb) && (standard || icc),
                    "Convert this PNG to sRGB first"
                );
                return Ok(icc);
            }
            _ => (),
        }
    }
}
fn photo(
    mut im: DynamicImage,
    orientation: image::metadata::Orientation,
    profile: Option<Vec<u8>>,
) -> Result<Frame> {
    im.apply_orientation(orientation);
    let grid = Grid {
        w: im.width(),
        h: im.height(),
    };
    if let Some(profile) = profile {
        use moxcms::{ColorProfile, DataColorSpace, Layout};
        ensure!(profile.len() <= 4 << 20, "Color profile exceeds 4 MiB");
        let source = ColorProfile::new_from_slice(&profile).context("Invalid color profile")?;
        ensure!(
            source.color_space == DataColorSpace::Rgb,
            "Convert this image to sRGB first"
        );
        let transform = source.create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            Default::default(),
        )?;
        let mut rgba = im.into_rgba8();
        let mut row = vec![0; grid.w as usize * 4];
        for dst in rgba.chunks_exact_mut(row.len()) {
            row.copy_from_slice(dst);
            transform.transform(&row, dst)?;
        }
        im = DynamicImage::ImageRgba8(rgba);
    }
    let rgb = if im.color().has_alpha() {
        let mut out = Vec::with_capacity(grid.len_rgb());
        for px in im.into_rgba8().pixels() {
            let a = px[3] as u32;
            for c in &px.0[..3] {
                out.push(((*c as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
            }
        }
        out
    } else {
        im.into_rgb8().into_raw()
    };
    Ok(Frame { grid, rgb })
}

// Poppler draws the screen appearance. Require an explicit, static appearance for
// visible widgets and annotations that depend on an author-supplied rendering.
fn check_pdf(doc: &lopdf::Document) -> Result<()> {
    use lopdf::Object;
    fn walk(obj: &Object) -> Result<()> {
        let d = match obj {
            Object::Dictionary(d) => d,
            Object::Stream(s) => {
                ensure!(!s.dict.has(b"F"), "External streams are unsupported");
                &s.dict
            }
            Object::Array(a) => {
                for item in a {
                    walk(item)?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        let name = |k| d.get(k).and_then(Object::as_name).unwrap_or_default();
        ensure!(
            name(b"FT") != b"Sig" && name(b"Type") != b"Sig" && !d.has(b"ByteRange"),
            "Signed PDF. Rasterization loses signatures. Use a verified flattened copy."
        );
        ensure!(
            !d.has(b"JavaScript")
                && !d.has(b"JS")
                && !d.has(b"RichMediaContent")
                && !d.has(b"XFA")
                && !d.has(b"AA")
                && !matches!(
                    name(b"S"),
                    b"Launch" | b"JavaScript" | b"SubmitForm" | b"ImportData"
                ),
            "Dynamic PDF content is unsupported"
        );
        if let Ok(rot) = d.get(b"Rotate") {
            ensure!(
                rot.as_i64().is_ok_and(|v| v % 90 == 0),
                "Unsupported PDF rotation"
            );
        }
        for (_, obj) in d.iter() {
            walk(obj)?;
        }
        Ok(())
    }
    for obj in doc.objects.values() {
        walk(obj)?;
    }
    if let Ok(form) = doc.catalog()?.get(b"AcroForm") {
        let form = doc.dereference(form)?.1.as_dict()?;
        ensure!(
            !form.has(b"XFA")
                && (!form.has(b"NeedAppearances")
                    || !doc
                        .dereference(form.get(b"NeedAppearances")?)?
                        .1
                        .as_bool()?),
            "Form values need regenerated appearances. Flatten first."
        );
    }
    Ok(())
}
fn pdf_box(doc: &lopdf::Document, obj: &lopdf::Object) -> Result<Rect> {
    let values = doc.dereference(obj)?.1.as_array()?;
    ensure!(values.len() == 4, "Invalid PDF box");
    let mut coords = [0.; 4];
    for (c, v) in coords.iter_mut().zip(values) {
        *c = doc.dereference(v)?.1.as_float()? as f64;
        ensure!(c.is_finite(), "Invalid PDF box");
    }
    let [x, y, r, b] = coords;
    ensure!(
        x < r && y < b,
        "Degenerate PDF box. Check or flatten this document."
    );
    Ok(Rect::new(x, y, r, b))
}

fn page_boxes<'a>(doc: &'a lopdf::Document, mut node: &'a lopdf::Dictionary) -> Result<()> {
    let mut media = None;
    let mut crop = None;
    for _ in 0..128 {
        if media.is_none()
            && let Ok(obj) = node.get(b"MediaBox")
        {
            media = Some(pdf_box(doc, obj)?);
        }
        if crop.is_none()
            && let Ok(obj) = node.get(b"CropBox")
        {
            crop = Some(pdf_box(doc, obj)?);
        }
        if !node.has(b"Parent") || (media.is_some() && crop.is_some()) {
            let page = media.context("Missing PDF media box")?;
            ensure!(
                crop.is_none_or(|c| page.intersects(c)),
                "Empty PDF crop box"
            );
            return Ok(());
        }
        node = doc.dereference(node.get(b"Parent")?)?.1.as_dict()?;
    }
    bail!("Invalid or too deeply nested page tree")
}

fn check_page(doc: &lopdf::Document, page: &lopdf::Dictionary) -> Result<()> {
    page_boxes(doc, page)?;
    if let Ok(contents) = page.get(b"Contents") {
        let contents = doc.dereference(contents)?.1;
        if let Ok(a) = contents.as_array() {
            for stream in a {
                doc.dereference(stream)?
                    .1
                    .as_stream()
                    .context("Broken page contents")?;
            }
        } else if !matches!(contents, lopdf::Object::Null) {
            contents.as_stream().context("Broken page contents")?;
        }
    }
    if let Ok(items) = page.get(b"Annots") {
        for item in doc.dereference(items)?.1.as_array()? {
            let d = doc.dereference(item)?.1.as_dict()?;
            let subtype = d.get(b"Subtype")?.as_name()?;
            if subtype == b"Link" && !d.has(b"AP") {
                continue;
            }
            ensure!(
                matches!(
                    subtype,
                    b"Widget"
                        | b"Stamp"
                        | b"FreeText"
                        | b"Square"
                        | b"Circle"
                        | b"Highlight"
                        | b"Line"
                        | b"Ink"
                        | b"Link"
                        | b"Underline"
                        | b"StrikeOut"
                ),
                "Unsupported annotation. Flatten and check the original first."
            );
            let ap = doc
                .get_dict_in_dict(d, b"AP")
                .context("Annotation lacks a static appearance. Flatten first.")?;
            pdf_box(doc, d.get(b"Rect")?)?;
            let normal = doc.dereference(ap.get(b"N")?)?.1;
            let selected = if let Ok(states) = normal.as_dict() {
                doc.dereference(
                    states
                        .get(d.get(b"AS")?.as_name()?)
                        .context("Missing annotation appearance state. Flatten first.")?,
                )?
                .1
            } else {
                normal
            };
            let stream = selected
                .as_stream()
                .context("Missing visible annotation appearance")?;
            pdf_box(doc, stream.dict.get(b"BBox")?)?;
            ensure!(
                stream.dict.get(b"Subtype")?.as_name()? == b"Form",
                "Invalid annotation appearance"
            );
            // Bound decompression before parsing appearance operators.
            // Accept raw and single Flate streams with no predictor.
            const LIMIT: usize = 4 << 20;
            let mut decoded = Vec::new();
            let content = if stream.is_compressed() {
                ensure!(
                    stream.filters()? == [b"FlateDecode".as_slice()]
                        && !stream.dict.has(b"DecodeParms"),
                    "Unsupported annotation appearance. Flatten first."
                );
                let mut z = flate2::Decompress::new(true);
                decoded.reserve_exact(LIMIT + 1);
                let end = z
                    .decompress_vec(
                        &stream.content,
                        &mut decoded,
                        flate2::FlushDecompress::Finish,
                    )
                    .context("Invalid compressed appearance")?;
                ensure!(
                    end == flate2::Status::StreamEnd && z.total_in() == stream.content.len() as u64,
                    "Incomplete or oversized annotation appearance"
                );
                &decoded
            } else {
                &stream.content
            };
            ensure!(content.len() <= LIMIT, "Oversized annotation appearance");
            let ops = lopdf::content::Content::decode(content)
                .context("Invalid annotation appearance")?;
            ensure!(
                ops.operations.iter().any(|op| matches!(
                    op.operator.as_str(),
                    "Tj" | "TJ"
                        | "'"
                        | "\""
                        | "Do"
                        | "sh"
                        | "S"
                        | "s"
                        | "f"
                        | "f*"
                        | "F"
                        | "B"
                        | "B*"
                        | "b"
                        | "b*"
                        | "BI"
                )),
                "Empty annotation appearance. Flatten first."
            );
        }
    }
    Ok(())
}
