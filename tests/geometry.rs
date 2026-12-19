use opaca_redact::{encode, model::*, source::Source};
use std::{fs, process::Command};
fn fixture(name: &str) -> Source {
    Source::open(fs::read(format!("fixtures/{name}")).expect("Run python3 tools/fixtures.py"))
        .unwrap()
}
#[test]
fn fixed() {
    let input = fixture("fixed.pdf");
    let page = input.doc.pages[0];
    assert_eq!(page, Page { w: 144., h: 288. });
    let dir = tempfile::tempdir().unwrap();
    for (area, right, bottom, count) in [
        (Rect::new(54., 60., 126., 108.), 299, 449, 60000),
        (Rect::new(54.2, 60.1, 126.1, 108.2), 300, 450, 60501),
    ] {
        let edit = oriented(Rect::new(18., 36., 306., 180.), 90, 1., area);
        let mut f = input.render(0, 300. / 72.).unwrap();
        assert_eq!(f.grid, Grid { w: 600, h: 1200 });
        let mut project = Project::new(input.doc.clone());
        project
            .change(vec![Edit {
                id: 1,
                page: 0,
                area: edit,
                pad: 0.,
                style: None,
            }])
            .unwrap();
        let expected = opaca_redact::output::sanitize(&mut f, &project, 0).unwrap();
        let mut pdf = encode::Pdf::new(1).unwrap();
        pdf.push(page, &f).unwrap();
        let bytes = pdf.finish().unwrap();
        opaca_redact::verify::inspect(&bytes, &project, &[expected]).unwrap();
        fs::write(dir.path().join("out.pdf"), bytes).unwrap();
        assert!(
            Command::new("pdfimages")
                .current_dir(dir.path())
                .args(["-png", "out.pdf", "img"])
                .status()
                .unwrap()
                .success()
        );
        let img = image::open(dir.path().join("img-000.png"))
            .unwrap()
            .into_rgb8();
        assert_eq!(img.dimensions(), (600, 1200));
        let mut n = 0;
        for (x, y, c) in img.enumerate_pixels() {
            if (100..=right).contains(&x) && (150..=bottom).contains(&y) {
                assert_eq!(c.0, [0; 3]);
                n += 1
            } else {
                assert_eq!(c.0, [255; 3], "exterior {x},{y}")
            }
        }
        assert_eq!(n, count);
        assert!(
            Command::new("mutool")
                .current_dir(dir.path())
                .args(["draw", "-q", "-r", "300", "-o", "second.png", "out.pdf"])
                .status()
                .unwrap()
                .success()
        );
        let view = image::open(dir.path().join("second.png"))
            .unwrap()
            .into_rgb8();
        assert_eq!(view.dimensions(), (600, 1200));
        for (x, y) in [(102, 152), (right - 2, bottom - 2)] {
            assert_eq!(view.get_pixel(x, y).0, [0; 3]);
        }
        for (x, y) in [(97, 155), (105, 147), (right + 3, 200), (150, bottom + 3)] {
            assert_eq!(view.get_pixel(x, y).0, [255; 3]);
        }
    }
}
#[test]
fn turns() {
    let s = fixture("turns.pdf");
    for i in 0..8 {
        let u = if i >= 4 { 2. } else { 1. };
        let p = s.doc.pages[i];
        assert_eq!(p.w, if i % 2 == 0 { 288. * u } else { 144. * u });
        let f = s.render(i, 1.).unwrap();
        let [x, y, r, b] = oriented(
            Rect::new(18., 36., 306., 180.),
            (i * 90) as i32,
            u,
            Rect::new(54., 60., 126., 108.),
        )
        .pixels(p, f.grid);
        for j in y..b {
            for k in x..r {
                let at = (j * f.grid.w as usize + k) * 3;
                assert_eq!(&f.rgb[at..at + 3], &[0; 3], "page {i}, {k},{j}")
            }
        }
        let glyphs = s.glyphs(i).unwrap();
        assert!(glyphs.len() >= 7);
    }
}
#[test]
fn phone() {
    for i in 1..=8 {
        let s = fixture(&format!("orient{i}.jpg"));
        let mut f = s.render(0, 1.).unwrap();
        let (w, h) = if i <= 4 { (160, 90) } else { (90, 160) };
        assert_eq!(f.grid, Grid { w, h });
        let x = if matches!(i, 2 | 3 | 6 | 7) { w - 8 } else { 8 };
        let y = if matches!(i, 3 | 4 | 7 | 8) { h - 8 } else { 8 };
        let at = ((y * w + x) * 3) as usize;
        assert!(f.rgb[at] > 240 && f.rgb[at + 1] < 10);
        f.fill([1, 2, 10, 12], [0; 3]);
        let png = encode::png(&f).unwrap();
        assert_eq!(
            image::load_from_memory(&png)
                .unwrap()
                .into_rgb8()
                .into_raw(),
            f.rgb
        );
    }
}

#[test]
fn physical_grid() {
    let doc = fixture("invoice.pdf").doc;
    for dpi in [200, 300, 400] {
        let g = doc.pages[0].grid(doc.scale(dpi)).unwrap();
        assert_eq!(
            g,
            Grid {
                w: dpi * 6,
                h: dpi * 15 / 2
            }
        );
    }
}

#[test]
fn viewport_and_edges() {
    let p = Page { w: 900., h: 1200. };
    let g = p.grid(1.).unwrap();
    let expected = Rect::new(80., 495., 540., 585.);
    for scale in [0.01, 0.5133, 0.55, 1.25, 1.5, 3.1, 32.] {
        let view = View {
            scale,
            x: 131.23,
            y: -274.19,
        };
        let (x, y) = view.screen(80., 495.);
        let (a, b) = view.page(x, y);
        let (x, y) = view.screen(540., 585.);
        let (r, t) = view.page(x, y);
        let rect = Rect::new(a, b, r, t).gesture(p);
        assert_eq!(rect, expected);
        assert_eq!(rect.pixels(p, g), [80, 495, 540, 585]);
    }
    assert_eq!(
        Rect::new(0., 0., 900., 1200.).pad(4.).clip(p).pixels(p, g),
        [0, 0, 900, 1200]
    );
    // Persisted fractional edits are never snapped by export.
    assert_eq!(
        Rect::new(79.999999999, 495., 540., 585.000000001).pixels(p, g),
        [79, 495, 540, 586]
    );
}

#[test]
fn lines_and_rotated_selection() {
    let s = fixture("turns.pdf");
    for i in 0..8 {
        let glyphs = s.glyphs(i).unwrap();
        let p = s.doc.pages[i];
        let regions = line_regions(&glyphs, p);
        assert_eq!(regions.len(), 1, "page {i} {regions:?}");
        let r = regions[0];
        assert_eq!(r.r - r.x > r.b - r.y, i % 2 == 0);
    }
    let invoice = fixture("invoice.pdf");
    let glyphs = invoice.glyphs(0).unwrap();
    let regions = line_regions(&glyphs, invoice.doc.pages[0]);
    assert!(regions.len() >= 8);
    assert!(regions.iter().all(|r| r.b - r.y < 30.));
}

#[test]
fn viewport_tile_matches_oriented_raster() {
    for (name, i, scale) in [
        ("turns.pdf", 5, 4.),
        ("invoice.pdf", 0, 5.),
        ("phone.jpg", 0, 1.),
    ] {
        let s = fixture(name);
        let page = s.doc.pages[i];
        let full = s.render(i, scale).unwrap();
        let view = View {
            scale: scale / 1.25,
            x: -320.,
            y: -310.,
        };
        let base = page.grid(0.3).unwrap();
        let tile = Tile::viewport(page, s.doc.pdf, base, view, 400, 345, 1.25).unwrap();
        assert!(tile.x > 0 && tile.y > 0 && tile.full == full.grid);
        let image = s.tile(i, tile).unwrap();
        for (row, actual) in image.rgb.chunks_exact(tile.size.w as usize * 3).enumerate() {
            let offset = ((row + tile.y as usize) * full.grid.w as usize + tile.x as usize) * 3;
            assert!(
                actual == &full.rgb[offset..offset + actual.len()],
                "{name} row {row}"
            );
        }
        assert!(
            s.tile(
                i,
                Tile {
                    x: u32::MAX,
                    ..tile
                }
            )
            .is_err()
        );
        assert!(
            s.tile(
                i,
                Tile {
                    size: Grid { w: 4097, h: 1 },
                    ..tile
                }
            )
            .is_err()
        );
        assert!(
            Tile::viewport(
                page,
                s.doc.pdf,
                base,
                View { x: 5000., ..view },
                400,
                345,
                1.25
            )
            .is_none()
        );
    }
}

#[test]
fn large_zoomed_photo_viewport_covers_both_edges() {
    let page = Page { w: 4000., h: 6000. };
    let v = View {
        scale: 0.35,
        x: 0.,
        y: -200.,
    };
    let tile = Tile::viewport(page, false, page.grid(0.3).unwrap(), v, 1400, 1600, 1.25).unwrap();
    tile.validate().unwrap();
    assert!(tile.full.h > 1800);
    assert!(tile.y as f64 * page.h / tile.full.h as f64 <= v.page(0., 0.).1);
    assert!((tile.y + tile.size.h) as f64 * page.h / tile.full.h as f64 >= v.page(0., 1600.).1);
}
