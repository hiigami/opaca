use opaca_redact::{encode, model::*, output, source::Source, storage, verify};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    process::Command,
};

fn project() -> Project {
    Project::new(
        Source::open(fs::read("fixtures/pair0.png").unwrap())
            .unwrap()
            .doc,
    )
}
fn change(id: u64) -> Edit {
    Edit {
        id,
        page: 0,
        area: Rect::new(20., 30., 170., 100.),
        pad: 0.,
        style: None,
    }
}
#[test]
fn cold_recovery_and_private_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("source");
    let alt = dir.path().join("moved");
    let dst = dir.path().join("private.opaca");
    fs::copy("fixtures/pair0.png", &src).unwrap();
    let mut p = project();
    let hash = p.doc.hash;
    let original = storage::original(&src, hash).unwrap();
    fs::rename(&src, &alt).unwrap();
    assert!(
        storage::original(&src, hash)
            .unwrap_err()
            .to_string()
            .contains("Locate")
    );
    assert_eq!(storage::original(&alt, hash).unwrap(), original);
    fs::copy("fixtures/pair1.png", &src).unwrap();
    assert!(
        storage::original(&src, hash)
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    p.change(vec![change(1)]).unwrap();
    let h = storage::save(&dst, &p, None).unwrap();
    assert_eq!(fs::metadata(&dst).unwrap().mode() & 0o777, 0o600);
    let bytes = fs::read(&dst).unwrap();
    for marker in [
        b"\x89PNG".as_slice(),
        b"4812-7319",
        b"pair0.png",
        b"source",
        b"thumbnail",
    ] {
        assert!(!bytes.windows(marker.len()).any(|v| v == marker));
    }
    let mut bad = p.clone();
    bad.renderer = "old rendering environment".into();
    assert_ne!(bad.renderer, renderer());
    let mut wrong = serde_json::to_value(&p).unwrap();
    for (field, v, why) in [
        ("cursor", 200, "history"),
        ("dpi", 72, "DPI"),
        ("version", 0, "version"),
    ] {
        let mut changed = wrong.clone();
        changed[field] = v.into();
        let file = dir.path().join("bad");
        fs::write(&file, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(storage::load(&file).unwrap_err().to_string().contains(why));
    }
    wrong["path"] = "https://invalid.example".into();
    assert!(serde_json::from_value::<Project>(wrong).is_err());
    for mutate in [0, 1, 2] {
        let mut copy = p.clone();
        match mutate {
            0 => copy.states[1][0].page = 1,
            1 => copy.states[1][0].area.x = f64::NAN,
            _ => copy.states[1].push(change(1)),
        }
        assert!(
            storage::save(&dst, &copy, Some(h))
                .unwrap_err()
                .to_string()
                .contains("Invalid project edit")
        );
        assert_eq!(fs::read(&dst).unwrap(), bytes);
    }
    let mut huge = change(2);
    huge.style = Some(Style {
        text: "\x01".repeat(4096),
        ..Style::default()
    });
    let mut limited = project();
    for i in 0..1000 {
        if limited.change(vec![huge.clone()]).is_err() {
            break;
        }
        assert!(i < 999);
    }
    storage::save(&dir.path().join("bounded"), &limited, None).unwrap();
    assert_eq!(fs::read(alt).unwrap(), original);
}
#[test]
fn aliases_substitution_and_digest() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let p = project();
    let private = folder.join("p");
    let h = storage::save(&private, &p, None).unwrap();
    let link = dir.path().join("link");
    fs::hard_link(&private, &link).unwrap();
    let changed = storage::save(&private, &p, Some(h)).unwrap_err();
    assert!(
        changed.to_string().contains("changed elsewhere"),
        "{changed:#}"
    );
    assert_eq!(storage::load(&private).unwrap().1, h);
    let alias = dir.path().join("alias");
    symlink(&folder, &alias).unwrap();
    let nested = folder.join("nested");
    fs::create_dir(&nested).unwrap();
    let indirect = alias.join("nested/private.opaca");
    assert!(storage::save(&indirect, &p, None).is_err());
    assert!(storage::destination(&indirect).is_err());
    assert!(!nested.join("private.opaca").exists());
    let direct = nested.join("private.opaca");
    let saved = storage::save(&direct, &p, None).unwrap();
    assert_eq!(storage::load(&direct).unwrap().1, saved);
    assert!(
        storage::destination(&alias.join("new"))
            .unwrap_err()
            .to_string()
            .contains("without symlinks")
    );
    let dest = folder.join("copy");
    let pinned = storage::destination(&dest).unwrap();
    let payload = b"valid";
    let hash = digest(payload);
    storage::publish(&folder.join("control"), payload, hash, || Ok(())).unwrap();
    let err = storage::publish(&dest, b"altered", hash, || Ok(())).unwrap_err();
    assert!(err.to_string().contains("digest mismatch"));
    assert!(!dest.exists());
    fs::rename(&folder, dir.path().join("moved")).unwrap();
    fs::create_dir(&folder).unwrap();
    let err = storage::publish_in(&pinned, &dest, payload, hash, || Ok(())).unwrap_err();
    assert!(err.to_string().contains("folder changed"));
    assert!(!dest.exists());
    let err = storage::publish(&dest, payload, hash, || {
        fs::write(&dest, b"other writer")?;
        Ok(())
    })
    .unwrap_err();
    assert!(err.to_string().contains("No export committed"));
    assert_eq!(fs::read(dest).unwrap(), b"other writer");
}
#[test]
fn interrupted_and_full_filesystem() {
    use std::os::unix::process::ExitStatusExt;
    if let Ok(root) = std::env::var("STUDIO_FAULT_DIR") {
        let root = std::path::Path::new(&root);
        let b = [7u8; 4096];
        let dest = root.join("copy");
        if std::env::var("STUDIO_FAULT").unwrap() == "interrupt" {
            let _ = storage::publish(&dest, &b, digest(&b), || {
                unsafe {
                    libc::raise(libc::SIGKILL);
                }
                unreachable!()
            });
            panic!("guard not reached");
        }
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(
                libc::setrlimit(
                    libc::RLIMIT_FSIZE,
                    &libc::rlimit {
                        rlim_cur: 64,
                        rlim_max: 64
                    }
                ),
                0
            );
        }
        let path = root.join("private");
        let (p, h) = storage::load(&path).unwrap();
        for err in [
            storage::save(&path, &p, Some(h)).unwrap_err(),
            storage::publish(&dest, &b, digest(&b), || Ok(())).unwrap_err(),
        ] {
            assert_eq!(
                err.downcast_ref::<std::io::Error>().unwrap().raw_os_error(),
                Some(libc::EFBIG)
            );
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private");
    let hash = storage::save(&path, &project(), None).unwrap();
    let b = [7u8; 4096];
    storage::publish(&dir.path().join("control"), &b, digest(&b), || Ok(())).unwrap();
    for mode in ["interrupt", "limit"] {
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "interrupted_and_full_filesystem"])
            .env("STUDIO_FAULT_DIR", dir.path())
            .env("STUDIO_FAULT", mode)
            .output()
            .unwrap();
        let status = status.status;
        if mode == "interrupt" {
            assert_eq!(status.signal(), Some(libc::SIGKILL))
        } else {
            assert!(status.success())
        }
        assert!(!dir.path().join("copy").exists());
        assert_eq!(storage::load(&path).unwrap().1, hash);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    let blocked = dir.path().join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o500)).unwrap();
    let err = storage::publish(&blocked.join("copy"), &b, digest(&b), || Ok(())).unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(!blocked.join("copy").exists());
}
#[test]
fn unsupported_and_static_appearances() {
    let load = |name: &str| Source::open(fs::read(format!("fixtures/{name}")).unwrap());
    let regular = load("invoice.pdf").unwrap().render(0, 1.).unwrap();
    let filled = load("filled.pdf").unwrap().render(0, 1.).unwrap();
    let ink = |f: &Frame| {
        f.rgb[3 * 432 * 265..3 * 432 * 300]
            .iter()
            .filter(|&&v| v < 127)
            .count()
    };
    assert_eq!(ink(&regular), 0);
    assert!(ink(&filled) > 100);
    let image = load("profile.png").unwrap().render(0, 1.).unwrap();
    assert_eq!(&image.rgb[3 * (360 * 110 + 300)..][..3], &[255; 3]);
    for (name, reason) in [
        ("dynamic.pdf", "Dynamic"),
        ("animated.png", "Animated"),
        ("signed.pdf", "Signed"),
        ("bad-rotation.pdf", "rotation"),
        ("no-appearance.pdf", "static appearance"),
    ] {
        let err = load(name).err().unwrap();
        assert!(err.to_string().contains(reason), "{err:#}");
    }
    let s = load("mixed.pdf").unwrap();
    assert_eq!(
        s.doc.pages,
        [
            Page { w: 144., h: 288. },
            Page { w: 432., h: 540. },
            Page { w: 576., h: 288. }
        ]
    );
    assert!(Page { w: 8000., h: 8000. }.grid(1.).is_err());
}
#[test]
fn precedence_and_overflow_recovery() {
    let s = Source::open(fs::read("fixtures/pair0.png").unwrap()).unwrap();
    let src = s.render(0, 1.).unwrap();
    let mut p = Project::new(s.doc);
    let mut black = change(1);
    black.area.r = 60.;
    let mut text = change(2);
    text.style = Some(Style {
        text: "Ana Ruiz".into(),
        ..Style::default()
    });
    p.change(vec![black.clone(), text.clone()]).unwrap();
    let mut f = src.clone();
    let h = output::sanitize(&mut f, &p, 0).unwrap();
    let good = encode::png(&f).unwrap();
    verify::inspect(&good, &p, &[h]).unwrap();
    for x in [20, 59, 61, 168, 175] {
        let mut wrong = f.clone();
        wrong.fill([x, 40, x + 1, 41], [3, 4, 5]);
        assert!(
            verify::inspect(&encode::png(&wrong).unwrap(), &p, &[h])
                .err()
                .unwrap()
                .to_string()
                .contains("RGB mismatch")
        );
    }
    let mut old = f.clone();
    old.fill([20, 30, 60, 100], [255; 3]);
    assert!(verify::inspect(&encode::png(&old).unwrap(), &p, &[h]).is_err());
    let mut shifted = src.clone();
    shifted.fill([21, 30, 171, 100], [0; 3]);
    assert!(verify::inspect(&encode::png(&shifted).unwrap(), &p, &[h]).is_err());
    black.style = Some(Style::default());
    p.change(vec![black, text.clone()]).unwrap();
    assert!(
        output::sanitize(&mut f, &p, 0)
            .unwrap_err()
            .to_string()
            .contains("Overlapping")
    );
    text.style.as_mut().unwrap().text = "long value".repeat(30);
    p.change(vec![text.clone()]).unwrap();
    assert!(
        output::sanitize(&mut f, &p, 0)
            .unwrap_err()
            .to_string()
            .contains("overflows")
    );
    text.style.as_mut().unwrap().text = "Ána".into();
    p.change(vec![text]).unwrap();
    output::sanitize(&mut f, &p, 0).unwrap();
}

#[test]
fn reject_large_overlapping_history_before_rendering() {
    use opaca_redact::worker::Cancel;
    let original = std::path::PathBuf::from("fixtures/pair0.png");
    let mut plan = project();
    let mut first = change(1);
    first.style = Some(Style::default());
    plan.change(vec![first.clone()]).unwrap();
    let mut frame = Source::open(fs::read(&original).unwrap())
        .unwrap()
        .render(0, 1.)
        .unwrap();
    let expected = output::sanitize(&mut frame, &plan, 0).unwrap();
    verify::inspect(&encode::png(&frame).unwrap(), &plan, &[expected]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("copy.png");
    plan.change(
        (1..=2000)
            .map(|id| Edit {
                id,
                ..first.clone()
            })
            .collect(),
    )
    .unwrap();
    let err = output::Candidate::build(plan, original, dest.clone(), 1, Cancel::default(), |_| {
        panic!("overlapping project reached render")
    })
    .err()
    .unwrap();
    assert!(err.to_string().contains("Overlapping replacements"));
    assert!(!dest.exists());
}

#[test]
fn export_never_replaces_a_destination_created_during_review() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original.png");
    let original = b"private original";
    fs::write(&source, original).unwrap();
    let data = b"reviewed bytes";
    for kind in ["regular", "hardlink", "symlink"] {
        let path = dir.path().join(kind);
        let pinned = storage::destination(&path).unwrap();
        match kind {
            "regular" => fs::write(&path, b"existing copy").unwrap(),
            "hardlink" => fs::hard_link(&source, &path).unwrap(),
            _ => symlink(&source, &path).unwrap(),
        }
        let before = fs::symlink_metadata(&path).unwrap();
        let error = storage::publish_in(&pinned, &path, data, digest(data), || Ok(())).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert!(storage::destination(&path).is_err());
        assert_eq!(fs::symlink_metadata(&path).unwrap().ino(), before.ino());
        assert_eq!(fs::read(&source).unwrap(), original);
        if kind == "regular" {
            assert_eq!(fs::read(&path).unwrap(), b"existing copy");
        }
    }
}
