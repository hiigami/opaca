// Use a private Fontconfig instance in a child so no other test or desktop is affected.
use opaca_redact::{model::*, output::patch};
use std::{fs, path::Path, process::Command};

#[test]
fn changed_fallback_invalidates_live_renderer() {
    if let Some(root) = std::env::var_os("STUDIO_FONT_TEST") {
        let root = Path::new(&root);
        let style = Style {
            family: "DejaVu Serif".into(),
            text: "Aא".into(),
            ..Style::default()
        };
        let (_, faces) = patch(&style, 150, 70, 1.).unwrap();
        assert!(
            faces.contains("DejaVu Serif") && faces.contains("DejaVu Sans"),
            "{faces}"
        );
        let frozen = renderer().to_owned();
        assert_eq!(renderer(), frozen);
        fs::rename(root.join("alternate"), root.join("fonts/fallback.ttf")).unwrap();
        assert_ne!(renderer(), frozen, "live fallback change missed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("fonts")).unwrap();
    for (from, to) in [
        ("Serif", "fonts/regular.ttf"),
        ("Sans", "fonts/fallback.ttf"),
        ("Sans-Bold", "alternate"),
    ] {
        fs::copy(
            format!("/usr/share/fonts/truetype/dejavu/DejaVu{from}.ttf"),
            root.join(to),
        )
        .unwrap();
    }
    let config = root.join("fonts.conf");
    fs::write(
        &config,
        format!(
            "<fontconfig><dir>{0}/fonts</dir><cachedir>{0}/cache</cachedir></fontconfig>",
            root.display()
        ),
    )
    .unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .env("FONTCONFIG_FILE", config)
        .env("STUDIO_FONT_TEST", root)
        .args([
            "--exact",
            "changed_fallback_invalidates_live_renderer",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
