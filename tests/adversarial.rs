use opaca_redact::{encode, model::*, output, storage, verify};
use std::{fs, io::Write, path::Path, process::Command};

fn plan(count: usize) -> Project {
    Project::new(Document {
        pdf: true,
        pages: vec![Page { w: 72., h: 72. }; count],
        hash: digest(b"synthetic export control"),
    })
}

fn edit(id: u64, area: Rect, style: Option<Style>) -> Edit {
    Edit {
        id,
        page: 0,
        area,
        pad: 0.,
        style,
    }
}

fn raster(plan: &Project, color: [u8; 3]) -> Frame {
    let grid = plan.doc.pages[0].grid(plan.doc.scale(plan.dpi)).unwrap();
    Frame {
        grid,
        rgb: color.repeat(grid.len_rgb() / 3),
    }
}

fn pdf(plan: &Project, frames: &[Frame]) -> Vec<u8> {
    let mut writer = encode::Pdf::new(frames.len()).unwrap();
    for (&page, frame) in plan.doc.pages.iter().zip(frames) {
        writer.push(page, frame).unwrap();
    }
    writer.finish().unwrap()
}

fn run(program: &str, args: &[&str], path: &Path, after: &[&str]) -> Vec<u8> {
    let out = Command::new(program)
        .args(args)
        .arg(path)
        .args(after)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{program} {path:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn qpdf(path: &Path) {
    run("qpdf", &["--check"], path, &[]);
}

// Same verifier-before-publication ordering used by Candidate. The deliberately
// malformed candidates never become reviewable, so no Candidate is constructed.
fn verify_and_publish(
    path: &Path,
    data: &[u8],
    plan: &Project,
    expected: &[Hash],
) -> anyhow::Result<()> {
    verify::inspect(data, plan, expected)?;
    storage::publish(path, data, digest(data), || Ok(()))
}

fn reject(dir: &Path, label: &str, data: &[u8], plan: &Project, expected: &[Hash], why: &str) {
    let dest = dir.join(format!("{label}-published.pdf"));
    let err = verify_and_publish(&dest, data, plan, expected).unwrap_err();
    assert!(
        format!("{err:#}").contains(why),
        "{label}: expected {why:?}, got {err:#}"
    );
    assert!(!dest.exists(), "{label}: published a failed candidate");
}

fn at(bytes: &[u8], needle: &[u8]) -> usize {
    bytes
        .windows(needle.len())
        .position(|chunk| chunk == needle)
        .expect("expected token in synthetic PDF")
}

// Rebuild the classic xref from the new byte offsets so structural negatives
// remain valid PDFs. Content streams are supplied with exact lengths.
fn rebuild(control: &[u8], changes: &[(usize, &[u8])], extra: &[&[u8]]) -> Vec<u8> {
    let starts: Vec<_> = (1..=5)
        .map(|id| at(control, format!("\n{id} 0 obj\n").as_bytes()) + 1)
        .chain(std::iter::once(at(control, b"\nxref\n") + 1))
        .collect();
    let mut data = control[..starts[0]].to_vec();
    let mut offsets = Vec::new();
    for (index, range) in starts.windows(2).enumerate() {
        let id = index + 1;
        offsets.push(data.len());
        if let Some((_, body)) = changes.iter().find(|(i, _)| *i == id) {
            writeln!(data, "{id} 0 obj").unwrap();
            data.extend_from_slice(body);
            data.extend(b"\nendobj\n");
        } else {
            data.extend_from_slice(&control[range[0]..range[1]]);
        }
    }
    for body in extra {
        let id = offsets.len() + 1;
        offsets.push(data.len());
        writeln!(data, "{id} 0 obj").unwrap();
        data.extend_from_slice(body);
        data.extend(b"\nendobj\n");
    }
    let xref = data.len();
    let size = offsets.len() + 1;
    writeln!(data, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for pos in offsets {
        writeln!(data, "{pos:010} 00000 n ").unwrap();
    }
    writeln!(
        data,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    data
}

#[test]
fn valid_pdfs_with_hidden_payloads_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut plan = plan(1);
    plan.change(vec![edit(1, Rect::new(0., 0., 72., 72.), None)])
        .unwrap();
    let mut frame = raster(&plan, [255; 3]);
    let expected = [output::sanitize(&mut frame, &plan, 0).unwrap()];
    let good = pdf(&plan, &[frame]);
    let good_path = root.join("control.pdf");
    verify_and_publish(&good_path, &good, &plan, &expected).unwrap();
    assert_eq!(fs::read(&good_path).unwrap(), good);
    qpdf(&good_path);
    let text = |path: &Path| run("pdftotext", &[], path, &["-"]);
    assert!(
        String::from_utf8(text(&good_path))
            .unwrap()
            .trim()
            .is_empty()
    );

    let page = |resources: &str| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72.000000 72.000000] /Resources << {resources} >> /Contents 4 0 R >>"
        )
    };
    let ops =
        "BT /F1 6 Tf 8 36 Td (HIDDEN-TEXT) Tj ET\nq\n72.000000 0 0 72.000000 0 0 cm\n/Im Do\nQ\n";
    let content = format!("<< /Length {} >>\nstream\n{ops}endstream", ops.len());
    let pdf_with_text = rebuild(
        &good,
        &[
            (
                3,
                page("/XObject << /Im 5 0 R >> /Font << /F1 6 0 R >>").as_bytes(),
            ),
            (4, content.as_bytes()),
        ],
        &[b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"],
    );

    // An unused 4 × 1 RGB image, reachable through Resources and absent from
    // the page's paint operators.
    let pixels = b"UNUSED-IMAGE";
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width 4 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {} >>\nstream\n",
        pixels.len()
    )
    .into_bytes();
    image.extend(pixels);
    image.extend(b"\nendstream");
    let pdf_with_image = rebuild(
        &good,
        &[(3, page("/XObject << /Im 5 0 R /Hidden 6 0 R >>").as_bytes())],
        &[&image],
    );

    // The original revision is retained byte for byte. Only the new Info
    // object appears in the supplemental xref, which links to the old xref.
    let prev = at(&good, b"\nxref\n") + 1;
    let mut incremental = good.clone();
    let info = incremental.len();
    incremental.extend(b"6 0 obj\n<< /Title (REVISION-MARKER) >>\nendobj\n");
    let xref = incremental.len();
    writeln!(
        incremental,
        "xref\n6 1\n{info:010} 00000 n \ntrailer\n<< /Size 7 /Root 1 0 R /Info 6 0 R /Prev {prev} >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();

    let render = |path: &Path| run("pdftoppm", &["-singlefile", "-r", "72"], path, &[]);
    let baseline = render(&good_path);
    assert!(baseline.ends_with(&[0; 72 * 72 * 3]));
    // Translate the image one point without changing the stream length,
    // preserving every object offset and leaving the image data untouched.
    let mut translated = good.clone();
    let translation = at(&translated, b"0 0 cm\n");
    translated[translation] = b'1';
    let translated_path = root.join("placement.pdf");
    fs::write(&translated_path, &translated).unwrap();
    qpdf(&translated_path);
    assert_ne!(render(&translated_path), baseline);
    reject(
        root,
        "placement",
        &translated,
        &plan,
        &expected,
        "Incorrect page placement",
    );

    for (label, bytes, why) in [
        ("hidden-text", pdf_with_text, "Unexpected structure"),
        ("unused-image", pdf_with_image, "Unexpected structure"),
        ("incremental", incremental, "extra revision"),
    ] {
        let path = root.join(format!("{label}.pdf"));
        fs::write(&path, &bytes).unwrap();
        qpdf(&path);
        assert_eq!(render(&path), baseline, "{label} changed the visible page");
        match label {
            "hidden-text" => assert!(
                String::from_utf8(text(&path))
                    .unwrap()
                    .contains("HIDDEN-TEXT")
            ),
            "unused-image" => assert_eq!(
                run(
                    "qpdf",
                    &["--show-object=6", "--raw-stream-data"],
                    &path,
                    &[]
                ),
                pixels
            ),
            "incremental" => assert!(
                String::from_utf8(run("pdfinfo", &[], &path, &[]))
                    .unwrap()
                    .contains("REVISION-MARKER")
            ),
            _ => unreachable!(),
        }
        reject(root, label, &bytes, &plan, &expected, why);
    }
}

#[test]
fn canonical_pdfs_with_wrong_pixels_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut plan = plan(2);
    let cover = Rect::new(12., 12., 24., 24.);
    let replacement = Rect::new(30., 20., 69., 48.);
    let old = Style {
        text: "Old".into(),
        size: 8.,
        ..Style::default()
    };
    let approved = Style {
        text: "New".into(),
        ..old.clone()
    };
    plan.change(vec![
        edit(1, cover, None),
        edit(2, replacement, Some(approved)),
    ])
    .unwrap();
    let mut source = raster(&plan, [253, 250, 247]);
    let [x, y, r, b] = cover.pixels(plan.doc.pages[0], source.grid);
    source.fill([x, y, r, b], [110, 70, 55]);
    let mut frame = source.clone();
    let other = raster(&plan, [100, 120, 140]);
    let expected = [
        output::sanitize(&mut frame, &plan, 0).unwrap(),
        verify::reference(&other, &plan, 1).unwrap(),
    ];
    let good = pdf(&plan, &[frame.clone(), other.clone()]);
    let good_path = root.join("control.pdf");
    verify_and_publish(&good_path, &good, &plan, &expected).unwrap();
    assert_eq!(fs::read(&good_path).unwrap(), good);
    qpdf(&good_path);

    let mut gap = frame.clone();
    gap.fill([x, y, x + 1, y + 1], [110, 70, 55]);
    let mut shifted = frame.clone();
    shifted.fill([x, y, x + 1, b], [110, 70, 55]);
    shifted.fill([r, y, r + 1, b], [0; 3]);
    let mut old_plan = plan.clone();
    old_plan
        .change(vec![edit(1, cover, None), edit(2, replacement, Some(old))])
        .unwrap();
    output::sanitize(&mut source, &old_plan, 0).unwrap();
    let mut old_fragment = frame.clone();
    // Keep the approved right-hand portion while restoring a fragment
    // of the old rendered replacement on the left.
    let [l, t, _, bottom] = replacement.pixels(plan.doc.pages[0], frame.grid);
    let stride = frame.grid.w as usize * 3;
    for row in t..bottom {
        let start = row * stride + l * 3;
        let end = start + 36 * 3;
        old_fragment.rgb[start..end].copy_from_slice(&source.rgb[start..end]);
    }
    assert_ne!(old_fragment.rgb, frame.rgb);

    for (label, frames) in [
        ("gap", [gap, other.clone()]),
        ("shifted", [shifted, other.clone()]),
        ("old-ink", [old_fragment, other.clone()]),
        ("page-order", [other, frame]),
    ] {
        let bytes = pdf(&plan, &frames);
        let path = root.join(format!("{label}.pdf"));
        fs::write(&path, &bytes).unwrap();
        qpdf(&path);
        // These pass structure and decompression with hashes for their own
        // pixels, then fail against the reference for the approved revision.
        let wrong_hashes = frames.each_ref().map(|f| digest(&f.rgb));
        verify::inspect(&bytes, &plan, &wrong_hashes).unwrap();
        reject(
            root,
            label,
            &bytes,
            &plan,
            &expected,
            "RGB mismatch on page 1",
        );
    }
}
