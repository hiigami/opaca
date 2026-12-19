use opaca_redact::source::Source;
use std::fs;

#[test]
fn missing_image_cannot_silently_render_as_white() {
    let mut bytes = fs::read("fixtures/scan.pdf").unwrap();
    let valid = Source::open(bytes.clone()).unwrap().render(0, 1.).unwrap();
    assert!(valid.rgb.iter().filter(|&&v| v < 100).count() > 100);
    let pos = bytes.windows(8).position(|c| c == b"/Scan Do").unwrap();
    bytes[pos..pos + 8].copy_from_slice(b"/Gone Do");
    let result = Source::open(bytes).and_then(|s| s.render(0, 1.));
    if let Ok(frame) = result.as_ref() {
        assert!(
            !frame.rgb.iter().all(|&v| v == 255),
            "missing XObject silently returned a white page"
        );
    }
    assert!(result.unwrap_err().to_string().contains("render"));
}

#[test]
fn single_complete_images_only() {
    for name in ["phone.jpg", "pair0.png"] {
        let good = fs::read(format!("fixtures/{name}")).unwrap();
        Source::open(good.clone()).unwrap();
        for bad in [good[..good.len() - 2].to_vec(), good.repeat(2)] {
            let err = Source::open(bad).err().expect("broken image opened");
            assert!(err.to_string().contains("image boundary"), "{err}");
        }
        if name.ends_with(".jpg") {
            let mut bad = good[..good.len() / 2].to_vec();
            bad.extend([0xff, 0xd9]);
            let err = Source::open(bad)
                .err()
                .expect("partial entropy stream opened");
            assert!(err.to_string().contains("JPEG data"), "{err}");
        }
    }
}

#[test]
fn degenerate_page_and_appearance_boxes() {
    let good = fs::read("fixtures/filled.pdf").unwrap();
    let frame = Source::open(good.clone()).unwrap().render(0, 1.).unwrap();
    assert!(
        frame.rgb[432 * 3 * 265..432 * 3 * 300]
            .iter()
            .filter(|&&v| v < 127)
            .count()
            > 100
    );
    for (old, new) in [
        ("0 0 210 35", "0 0 000 00"),
        ("40 240 250 275", "40 240 040 240"),
        ("0 0 432 540", "0 0 000 000"),
    ] {
        let mut bad = good.clone();
        let i = bad
            .windows(old.len())
            .position(|w| w == old.as_bytes())
            .unwrap();
        bad[i..i + old.len()].copy_from_slice(new.as_bytes());
        let err = Source::open(bad).err().expect("invalid PDF box accepted");
        assert!(err.to_string().contains("box"), "{err}");
    }
}

#[test]
fn fractional_units_and_empty_appearances() {
    let good = fs::read("fixtures/filled.pdf").unwrap();
    let mut pdf = lopdf::Document::load_mem(&good).unwrap();
    let id = pdf.get_pages()[&1];
    for (unit, valid) in [(1.1f32, true), (1e-10, false)] {
        pdf.get_object_mut(id)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("UserUnit", unit);
        let mut bytes = vec![];
        pdf.save_to(&mut bytes).unwrap();
        let result = Source::open(bytes);
        if valid {
            let page = result.unwrap().doc.pages[0];
            let grid = page.grid(300. / 72.).unwrap();
            assert_eq!((grid.w, grid.h), (1980, 2475));
        } else {
            assert!(result.is_err());
        }
    }
    let mut pdf = lopdf::Document::load_mem(&good).unwrap();
    pdf.get_object_mut((7, 0))
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .set_content(b"q Q".to_vec());
    let mut bytes = vec![];
    pdf.save_to(&mut bytes).unwrap();
    assert!(
        Source::open(bytes)
            .err()
            .unwrap()
            .to_string()
            .contains("appearance")
    );
}

#[test]
fn png_profile_and_gamma_are_not_silently_discarded() {
    let original = fs::read("fixtures/pair0.png").unwrap();
    let add = |name: &[u8], data: &[u8]| {
        let mut png = original.clone();
        let body = [name, data].concat();
        let chunk = [
            &(data.len() as u32).to_be_bytes()[..],
            &body,
            &crc32fast::hash(&body).to_be_bytes(),
        ]
        .concat();
        png.splice(33..33, chunk);
        png
    };
    let mut valid = add(b"gAMA", &45455u32.to_be_bytes());
    Source::open(valid.clone()).unwrap();
    valid[48] ^= 1;
    for (bad, reason) in [
        (valid, "checksum"),
        (add(b"gAMA", &100000u32.to_be_bytes()), "sRGB"),
        (add(b"iCCP", b"test\0\0invalid"), "profile"),
    ] {
        let err = Source::open(bad).err().expect("unsupported PNG accepted");
        assert!(err.to_string().contains(reason), "{err}");
    }
}

#[test]
fn missing_appearance_state_does_not_echo_source_content() {
    let good = fs::read("fixtures/filled.pdf").unwrap();
    let mut pdf = lopdf::Document::load_mem(&good).unwrap();
    let mut states = lopdf::Dictionary::new();
    states.set("On", lopdf::Object::Reference((7, 0)));
    for state in ["On", "PRIVATE_STATE_MARKER"] {
        let widget = pdf.get_object_mut((6, 0)).unwrap().as_dict_mut().unwrap();
        widget.set("AS", lopdf::Object::Name(state.as_bytes().to_vec()));
        widget
            .get_mut(b"AP")
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("N", states.clone());
        let mut bytes = vec![];
        pdf.save_to(&mut bytes).unwrap();
        let result = Source::open(bytes);
        if state == "On" {
            result.unwrap();
        } else {
            let message = result.err().unwrap().to_string();
            assert!(message.contains("appearance state"));
            assert!(!message.contains(state));
        }
    }
}

#[test]
fn incomplete_jpeg_color_profile_is_not_treated_as_srgb() {
    let mut image = fs::read("fixtures/phone.jpg").unwrap();
    Source::open(image.clone()).unwrap();
    image.splice(
        2..2,
        b"\xff\xe2\x00\x11ICC_PROFILE\0\x01\x02x".iter().copied(),
    );
    let error = Source::open(image).err().expect("partial profile accepted");
    assert!(error.to_string().contains("profile"), "{error}");
}
