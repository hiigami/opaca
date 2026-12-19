use opaca_redact::{encode, model::*, output::*, source::Source, storage, verify};
use std::fs;
fn input(name: &str) -> (Project, Frame) {
    let s = Source::open(fs::read(format!("fixtures/{name}")).unwrap()).unwrap();
    let f = s.render(0, s.doc.scale(300)).unwrap();
    (Project::new(s.doc), f)
}
fn region(style: Option<Style>) -> Edit {
    Edit {
        id: 1,
        page: 0,
        area: Rect::new(20., 30., 170., 100.),
        pad: 0.,
        style,
    }
}
#[test]
fn removal() {
    for text in [None, Some(""), Some("Ana Ruiz"), Some("Ág\nMaría")] {
        let mut results = vec![];
        for n in 0..2 {
            let (mut p, mut f) = input(&format!("pair{n}.png"));
            p.change(vec![region(text.map(|s| Style {
                text: s.into(),
                ..Style::default()
            }))])
            .unwrap();
            let h = sanitize(&mut f, &p, 0).unwrap();
            let b = encode::png(&f).unwrap();
            verify::inspect(&b, &p, &[h]).unwrap();
            results.push(b);
        }
        assert_eq!(results[0], results[1])
    }
    let (mut p, mut f) = input("pair0.png");
    p.change(vec![region(Some(Style {
        text: "too long".repeat(20),
        ..Style::default()
    }))])
    .unwrap();
    assert!(
        sanitize(&mut f, &p, 0)
            .unwrap_err()
            .to_string()
            .contains("overflows")
    )
}
#[test]
fn broken() {
    for name in ["pair0.png", "fixed.pdf"] {
        let (mut p, mut f) = input(name);
        let mut e = region(None);
        e.area.r = 130.;
        p.change(vec![e]).unwrap();
        // Keep this same test region within the narrow rotated page.
        let make = |f: &Frame| {
            if p.doc.pdf {
                let mut pdf = encode::Pdf::new(1).unwrap();
                pdf.push(p.doc.pages[0], f).unwrap();
                pdf.finish().unwrap()
            } else {
                encode::png(f).unwrap()
            }
        };
        let h = sanitize(&mut f, &p, 0).unwrap();
        let good = make(&f);
        let check = |bad: Vec<u8>, why: &str| {
            verify::inspect(&good, &p, &[h]).unwrap();
            let err = verify::inspect(&bad, &p, &[h]).err().unwrap();
            assert!(format!("{err:#}").contains(why), "{err:#}")
        };
        for extra in [
            b"x".as_slice(),
            b"1 0 obj\n<< /Subtype /Image >>\nendobj\n%%EOF",
            b"BT (hidden) Tj ET",
        ] {
            let mut bad = good.clone();
            bad.extend(extra);
            check(bad, "Trailing")
        }
        let mut wrong = f.clone();
        let a = p.edits()[0].area.pixels(p.doc.pages[0], f.grid);
        wrong.fill([a[0], a[1], a[0] + 1, a[1] + 1], [255; 3]);
        check(make(&wrong), "RGB mismatch");
        if p.doc.pdf {
            let mut bad = good.clone();
            let at = bad.windows(6).position(|w| w == b"0 0 cm").unwrap();
            bad[at] = b'1';
            check(bad, "placement")
        } else {
            let mut bad = good.clone();
            bad[25] = 6;
            let crc = crc32fast::hash(&bad[12..29]);
            bad[29..33].copy_from_slice(&crc.to_be_bytes());
            check(bad, "opaque");
            let mut bad = good.clone();
            bad[45] ^= 1;
            check(bad, "checksum");
            let mut bad = good.clone();
            let end = bad.len() - 16;
            bad.splice(end..end, b"secret".iter().copied());
            bad[33..37].copy_from_slice(&((end + 6 - 41) as u32).to_be_bytes());
            let crc = crc32fast::hash(&bad[37..end + 6]);
            bad[end + 6..end + 10].copy_from_slice(&crc.to_be_bytes());
            check(bad, "payload");
        }
    }
}
#[test]
fn recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.opaca");
    let (mut p, _) = input("invoice.pdf");
    p.change(vec![region(None)]).unwrap();
    let h = storage::save(&path, &p, None).unwrap();
    let mut loaded = storage::load(&path).unwrap().0;
    assert_eq!(p, loaded);
    assert!(loaded.step(false));
    assert!(loaded.step(true));
    loaded.step(false);
    loaded.change(vec![]).unwrap();
    assert!(!loaded.step(true));
    let new = storage::save(&path, &loaded, Some(h)).unwrap();
    assert!(storage::save(&path, &p, Some(h)).is_err());
    assert_eq!(storage::load(&path).unwrap().1, new);
    let bytes = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("4812-7319"));
    p.version = 42;
    assert!(p.validate().is_err());
    let copy = dir.path().join("copy");
    let b = b"same bytes";
    let hash = digest(b);
    storage::publish(&copy, b, hash, || Ok(())).unwrap();
    assert_eq!(digest(&fs::read(&copy).unwrap()), hash);
    assert!(storage::publish(&copy, b, hash, || Ok(())).is_err());
    let other = dir.path().join("alias");
    std::os::unix::fs::symlink(&copy, &other).unwrap();
    assert!(storage::destination(&other).is_err());
    let no = dir.path().join("cancel");
    assert!(storage::publish(&no, b, hash, || anyhow::bail!("cancel")).is_err());
    assert!(!no.exists());
}
#[test]
fn approved_ink_has_clear_bounds() {
    for (w, h, k, size) in [(530, 117, 300. / 72., 13.), (460, 90, 1., 53.)] {
        for align in 0..3 {
            let s = Style {
                text: "Ana Ruiz".into(),
                size,
                align,
                ..Style::default()
            };
            let (rgb, _) = patch(&s, w, h, k).unwrap();
            for (i, px) in rgb.chunks_exact(3).enumerate() {
                if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 {
                    assert_eq!(px, s.fill, "edge pixel {i}");
                }
            }
        }
    }
}
