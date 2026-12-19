//! Release-only comparison to a fresh render. pdfimages extracts the recipient
//! pixels independently. Never run on anything except the generated fixtures.
use opaca_redact::{model::*, source::Source, storage};
use std::fs;
fn main() {
    for (file, name) in [
        ("invoice.pdf", "invoice"),
        ("phone.jpg", "photo"),
        ("traps.pdf", "traps"),
        ("mixed.pdf", "mixed"),
    ] {
        let src = Source::open(fs::read(format!("fixtures/{file}")).unwrap()).unwrap();
        let mut edits = if matches!(name, "invoice" | "photo") {
            let (project, _) = storage::load(format!("out/{file}.opaca").as_ref()).unwrap();
            assert_eq!(project.doc, src.doc);
            let mut edits = project.edits().to_vec();
            edits[0].pad += 1.; // correction after first review
            edits
        } else {
            let area = if name == "traps" {
                Rect::new(0., 0., 432., 320.)
            } else {
                Rect::new(0., 0., 144., 10.)
            };
            vec![Edit {
                id: 1,
                page: 0,
                area,
                pad: 0.,
                style: None,
            }]
        };
        for (i, page) in src.doc.pages.iter().enumerate() {
            let source = src.render(i, src.doc.scale(300)).unwrap();
            let path = if name == "photo" {
                "out/photo.png".into()
            } else {
                format!("out/{name}-{i:03}.png")
            };
            let decoded = image::open(path).unwrap().into_rgb8();
            let grid = source.grid;
            assert_eq!(decoded.dimensions(), (grid.w, grid.h));
            let mut masks = vec![];
            edits.retain(|e| e.page >= i);
            for e in edits.iter().filter(|e| e.page == i) {
                let a = e.bounds(*page);
                let [x, y, r, b] = a.pixels(*page, grid);
                let mut old_ink = 0;
                let mut new_ink = 0;
                for j in y..b {
                    for k in x..r {
                        let at = (j * grid.w as usize + k) * 3;
                        old_ink += usize::from(source.rgb[at] < 120);
                        let px = decoded.get_pixel(k as u32, j as u32).0;
                        if let Some(s) = &e.style {
                            assert_eq!(s.text, "Ana Ruiz");
                            if px[0] < 120 {
                                new_ink += 1;
                            }
                            if j == y || j + 1 == b || k == x || k + 1 == r {
                                assert_eq!(px, s.fill);
                            }
                        } else {
                            assert_eq!(px, [0; 3], "{file} {i} {k},{j}");
                        }
                    }
                }
                if name != "mixed" {
                    assert!(old_ink > 100, "missing control ink {name} {i}");
                }
                if e.style.is_some() {
                    assert!(new_ink > 100 && old_ink > new_ink);
                }
                masks.push([x, y, r, b]);
            }
            let mut exterior = 0;
            for (x, y, px) in decoded.enumerate_pixels() {
                let (x, y) = (x as usize, y as usize);
                if masks
                    .iter()
                    .any(|[l, t, r, b]| (*l..*r).contains(&x) && (*t..*b).contains(&y))
                {
                    continue;
                }
                let at = 3 * (y * grid.w as usize + x);
                assert_eq!(px.0, source.rgb[at..at + 3], "{file} {i} exterior {x},{y}");
                exterior += 1;
            }
            println!(
                "{name} p{} {}x{} · {exterior} unchanged exterior pixels",
                i + 1,
                grid.w,
                grid.h
            );
        }
    }
}
