//! Fingerprint local rendering inputs outside GTK. Fontconfig includes fallback
//! families, user fonts and custom search paths. Never persist those paths.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::{CStr, OsStr, c_void},
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcConfigGetFontDirs(config: *mut c_void) -> *mut c_void;
    fn FcConfigGetConfigFiles(config: *mut c_void) -> *mut c_void;
    fn FcStrListNext(list: *mut c_void) -> *const u8;
    fn FcStrListDone(list: *mut c_void);
    fn poppler_get_version() -> *const libc::c_char;
}

fn font_paths() -> Result<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    // NULL selects the current configuration. Each returned list holds a
    // reference to its strings through FcStrListDone.
    for get in [FcConfigGetFontDirs, FcConfigGetConfigFiles] {
        unsafe {
            let list = get(std::ptr::null_mut());
            ensure!(!list.is_null(), "Cannot inspect font configuration");
            loop {
                let item = FcStrListNext(list);
                if item.is_null() {
                    break;
                }
                let path = OsStr::from_bytes(CStr::from_ptr(item.cast()).to_bytes());
                paths.insert(PathBuf::from(path));
            }
            FcStrListDone(list);
        }
    }
    Ok(paths)
}

fn stamp(sha: &mut Sha256, path: &Path) -> Result<()> {
    sha.update(path.as_os_str().as_bytes());
    sha.update([0]);
    match fs::metadata(path) {
        Ok(m) => {
            // ctime catches in-place changes even when size and mtime are restored.
            for value in [
                m.dev(),
                m.ino(),
                m.len(),
                m.ctime() as u64,
                m.ctime_nsec() as u64,
            ] {
                sha.update(value.to_le_bytes());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => sha.update(b"missing"),
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

pub fn fingerprint() -> Result<String> {
    let mut sha = Sha256::new();
    let mut paths = font_paths()?;
    // Fontconfig lists the scanned subdirectories separately. Watch directory
    // identity too, so installing a new fallback invalidates an old selection.
    for dir in paths.clone() {
        if dir.is_dir() {
            for item in fs::read_dir(&dir)? {
                paths.insert(item?.path());
            }
        }
    }
    for path in paths {
        stamp(&mut sha, &path)?;
    }
    for name in ["Sans", "Serif", "SansMono"] {
        for suffix in ["", "-Bold"] {
            let path = format!("/usr/share/fonts/truetype/dejavu/DejaVu{name}{suffix}.ttf");
            io::copy(
                &mut fs::File::open(path).context("Install the DejaVu fonts")?,
                &mut sha,
            )?;
        }
    }
    // Include the libraries used by fresh parser processes. A package upgrade
    // can replace a library without changing the parent process's version API.
    let maps = fs::read_to_string("/proc/self/maps")?;
    let mut libs = BTreeSet::new();
    for line in maps.lines() {
        if let Some((_, path)) = line.split_once('/') {
            let path = PathBuf::from(format!("/{path}"));
            let name = path.file_name().unwrap_or_default().as_bytes();
            if [
                b"libpoppler".as_slice(),
                b"libjpeg",
                b"libpango",
                b"libcairo",
                b"libharfbuzz",
                b"libfontconfig",
                b"libfreetype",
                b"liblcms2",
                b"libz.so",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
                && name.windows(3).any(|s| s == b".so")
            {
                ensure!(
                    !name.ends_with(b" (deleted)"),
                    "Rendering library updated. Restart the app."
                );
                libs.insert(path);
            }
        }
    }
    ensure!(!libs.is_empty(), "Cannot identify rendering libraries");
    for lib in libs {
        stamp(&mut sha, &lib)?;
    }
    let version = unsafe { CStr::from_ptr(poppler_get_version()) }.to_string_lossy();
    Ok(format!(
        "Poppler {version} · Pango {} · Cairo {} · fonts and libraries {:x} · sRGB white v3",
        pangocairo::pango::version_string(),
        cairo::version_string(),
        sha.finalize()
    ))
}

pub fn check(frozen: &str) -> Result<()> {
    ensure!(
        fingerprint()? == frozen,
        "Fonts or renderer changed. Save privately, restart and review again."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_size_library_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("libcairo.so");
        let capture = || {
            let mut sha = Sha256::new();
            stamp(&mut sha, &path).unwrap();
            sha.finalize()
        };
        fs::write(&path, b"version A").unwrap();
        let frozen = capture();
        assert_eq!(frozen, capture());
        let next = tmp.path().join("update");
        fs::write(&next, b"version B").unwrap();
        fs::rename(next, &path).unwrap();
        assert_ne!(frozen, capture());
    }
}
