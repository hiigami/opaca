use crate::model::*;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::fd::{AsRawFd, FromRawFd},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
pub const SOURCE_LIMIT: u64 = 128 << 20;
const PROJECT_LIMIT: u64 = 16 << 20;
pub fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .context("Cannot open local file. Locate the original or check permissions.")?;
    read_file(&f, limit)
}
fn read_file(f: &File, limit: u64) -> Result<Vec<u8>> {
    let m = f.metadata()?;
    ensure!(
        m.is_file() && m.len() <= limit,
        "Expected a regular file within the {} MiB limit",
        limit >> 20
    );
    let mut bytes = Vec::with_capacity(m.len() as usize);
    f.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == m.len(), "File changed while reading");
    Ok(bytes)
}
pub fn original(path: &Path, hash: Hash) -> Result<Vec<u8>> {
    let b = read(path, SOURCE_LIMIT)?;
    ensure!(
        digest(&b) == hash,
        "Original changed. Locate a byte-identical copy and retry."
    );
    Ok(b)
}
pub fn load(path: &Path) -> Result<(Project, Hash)> {
    let b = read(path, PROJECT_LIMIT)?;
    decode_project(&b)
}
fn decode_project(b: &[u8]) -> Result<(Project, Hash)> {
    let project: Project =
        serde_json::from_slice(b).map_err(|_| anyhow::anyhow!("Invalid private project data"))?;
    project.validate()?;
    Ok((project, digest(b)))
}
// Strict snaps deny openat2. Pin each directory before looking up the
// next component so O_NOFOLLOW applies to every step, even during renames.
fn open_directory(abs: &Path) -> io::Result<File> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mut dir = OpenOptions::new()
        .read(true)
        .custom_flags(flags | libc::O_PATH)
        .open("/")?;
    for part in abs.components() {
        let name = match part {
            std::path::Component::RootDir => continue,
            std::path::Component::Normal(name) => std::ffi::CString::new(name.as_encoded_bytes())?,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags | libc::O_PATH) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        dir = unsafe { File::from_raw_fd(fd) };
    }
    // Only the destination needs a readable descriptor for flock and fsync.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), c".".as_ptr(), flags | libc::O_RDONLY) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn directory(path: &Path) -> Result<(File, PathBuf)> {
    let parent = path.parent().context("Choose a destination folder")?;
    let abs = std::path::absolute(parent)?;
    ensure!(
        !abs.components()
            .any(|c| c == std::path::Component::ParentDir),
        "Choose a direct folder without aliases"
    );
    let dir = open_directory(&abs).map_err(|err| {
        let message = match err.raw_os_error() {
            Some(libc::ENOTDIR | libc::ELOOP) => "Choose a direct local folder without symlinks",
            _ => "Cannot open the destination folder. Check its location and permissions",
        };
        anyhow::Error::new(err).context(message)
    })?;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
        .join(path.file_name().context("Missing name")?);
    Ok((dir, pinned))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Write,
    FileSync,
    BeforeCapture,
    CaptureSync,
    Publish,
    DirectorySync,
}
type Checkpoint<'a> = &'a dyn Fn(Step) -> io::Result<()>;
fn proceed(_: Step) -> io::Result<()> {
    Ok(())
}

pub fn save(path: &Path, project: &Project, expected: Option<Hash>) -> Result<Hash> {
    save_with(path, project, expected, &proceed)
}

struct FolderLock<'a>(&'a File);

impl<'a> FolderLock<'a> {
    fn acquire(dir: &'a File) -> Result<Self> {
        dir.try_lock().context("Folder busy. Retry Save Project.")?;
        Ok(Self(dir))
    }
}

impl Drop for FolderLock<'_> {
    fn drop(&mut self) {
        // A concurrent spawn can hold a duplicate between fork and exec.
        // Closing our descriptor alone would leave the folder locked.
        let _ = self.0.unlock();
    }
}

fn save_with(
    path: &Path,
    project: &Project,
    expected: Option<Hash>,
    checkpoint: Checkpoint<'_>,
) -> Result<Hash> {
    project.validate()?;
    let bytes = serde_json::to_vec(project)?;
    ensure!(
        bytes.len() <= PROJECT_LIMIT as usize,
        "Private project exceeds 16 MiB"
    );
    let (dir, target) = directory(path)?;
    let _lock = FolderLock::acquire(&dir)?;
    let mut stage = stage(&target, &bytes, "Private write failed", checkpoint)?;
    let mut staged = Vec::with_capacity(bytes.len());
    (&mut stage)
        .take(PROJECT_LIMIT + 1)
        .read_to_end(&mut staged)?;
    let (check, h) = decode_project(&staged)?;
    ensure!(
        check == *project && h == digest(&bytes),
        "Private save failed round-trip"
    );
    same_folder(&dir, &directory(path)?.0)?;
    let commit = || {
        checkpoint(Step::Publish)
            .and_then(|()| link_stage(&stage, &dir, &target))
            .context(
                "No project committed. Destination is busy or unwritable. Use Save Project As.",
            )
    };
    if let Some(expected) = expected {
        let identity = check_project(&open_project(&target)?, expected)?;
        let recovery = tempfile::Builder::new()
            .prefix(".opaca-recovery-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(target.parent().unwrap())?;
        let recovery_name = recovery.path().file_name().unwrap().to_owned();
        let display = path
            .parent()
            .unwrap()
            .join(recovery_name)
            .join("previous.opaca");
        // Never let TempDir recursively remove a substituted path. Operate
        // inside the pinned directory even if its parent entry is renamed.
        let recovery = recovery.keep();
        let open_recovery = || -> Result<File> {
            let f = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(&recovery)
                .context("Recovery folder changed")?;
            let m = f.metadata()?;
            ensure!(
                m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0,
                "Recovery folder changed"
            );
            Ok(f)
        };
        let recovery_dir = open_recovery()?;
        let saved = PathBuf::from(format!(
            "/proc/self/fd/{}/previous.opaca",
            recovery_dir.as_raw_fd()
        ));
        let unchanged =
            || same_folder(&recovery_dir, &open_recovery()?).context("Recovery folder changed");
        let capture = (|| -> Result<()> {
            checkpoint(Step::BeforeCapture)?;
            unchanged()?;
            rename_noclobber(&target, &saved)?;
            Ok(())
        })();
        if let Err(error) = capture {
            if unchanged().is_ok() {
                let _ = std::fs::remove_dir(&recovery);
            }
            return Err(error).context("Could not capture the prior project. Use Save Project As.");
        }
        let result = (|| {
            let prior = ReadLease::acquire(open_project(&saved)?)?;
            ensure!(
                check_project(&prior.file, expected)? == identity,
                "Project changed elsewhere. Use Save Project As."
            );
            checkpoint(Step::CaptureSync)
                .and_then(|()| recovery_dir.sync_all())
                .and_then(|()| dir.sync_all())
                .context("Could not sync the prior project for recovery")?;
            same_folder(&dir, &directory(path)?.0)?;
            checkpoint(Step::Publish)?;
            unchanged()?;
            prior.check()?;
            link_stage(&stage, &dir, &target)
                .context("No project committed. Use Save Project As.")?;
            Ok(prior)
        })();
        let prior = match result {
            Ok(prior) => prior,
            Err(error) => {
                return if let Err(rollback) = rename_noclobber(&saved, &target) {
                    Err(error).context(format!(
                    "Save failed. Could not restore the prior name ({rollback}). Recover the retained file at {}.",
                    display.display()
                ))
                } else {
                    if unchanged().is_ok() {
                        let _ = std::fs::remove_dir(&recovery);
                    }
                    recovery_dir.sync_all()
                    .and_then(|()| dir.sync_all())
                    .with_context(|| format!(
                        "{error:#}. The prior name was restored but could not be synced. Check the saved copy."
                    ))?;
                    Err(error)
                };
            }
        };
        checkpoint(Step::DirectorySync)
            .and_then(|()| dir.sync_all())
            .with_context(|| format!(
                "Project committed but directory sync failed. Check saved copy. Prior copy retained at {}.",
                display.display()
            ))?;
        // The new name is durable. Only the app-owned recovery entry is
        // cleaned up. The staging inode has no pathname to unlink.
        prior.check().with_context(|| format!(
            "Project committed. A concurrent writer requested the prior copy, which remains at {}.",
            display.display()
        ))?;
        unchanged().context("Project committed. Recovery folder changed, prior file retained.")?;
        let entry = saved
            .symlink_metadata()
            .context("Project committed. Check the recovery folder.")?;
        ensure!(
            (entry.dev(), entry.ino()) == identity,
            "Project committed. Recovery file changed, cleanup stopped."
        );
        std::fs::remove_file(&saved)
            .and_then(|()| std::fs::remove_dir(&recovery))
            .with_context(|| {
                format!(
                    "Project committed but recovery cleanup failed. Check {}.",
                    display.display()
                )
            })?;
    } else {
        commit()?;
        checkpoint(Step::DirectorySync)
            .and_then(|()| dir.sync_all())
            .context("Project committed but directory sync failed. Check saved copy.")?;
    }
    Ok(h)
}

const PROJECT_CHANGED: &str = "Project changed elsewhere. Use Save Project As.";

fn open_project(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .context(PROJECT_CHANGED)?;
    let m = file.metadata()?;
    ensure!(m.is_file() && m.nlink() == 1, PROJECT_CHANGED);
    Ok(file)
}

fn check_project(file: &File, expected: Hash) -> Result<(u64, u64)> {
    let m = file.metadata()?;
    ensure!(
        m.nlink() == 1
            && decode_project(&read_file(file, PROJECT_LIMIT).context(PROJECT_CHANGED)?)
                .context(PROJECT_CHANGED)?
                .1
                == expected,
        PROJECT_CHANGED,
    );
    Ok((m.dev(), m.ino()))
}

/// The kernel refuses a read lease while anyone can write the inode through
/// an open file or mapping. New writers must request a break of the lease.
struct ReadLease {
    file: File,
    _signal: BlockedSigio,
}

impl Drop for ReadLease {
    fn drop(&mut self) {
        // Release even if a child still holds a duplicate. Lease-break
        // signals must stop before the worker restores its signal mask.
        unsafe {
            libc::fcntl(self.file.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK);
        }
    }
}

impl ReadLease {
    fn acquire(file: File) -> Result<Self> {
        const F_SETOWN_EX: libc::c_int = 15;
        const F_OWNER_TID: libc::pid_t = 0;
        let signal = BlockedSigio::new()?;
        // Linux f_owner_ex. Route any lease-break signal only to this worker.
        let owner = [F_OWNER_TID, unsafe { libc::gettid() }];
        let fd = file.as_raw_fd();
        if unsafe {
            libc::fcntl(fd, F_SETOWN_EX, owner.as_ptr()) < 0
                || libc::fcntl(fd, libc::F_SETLEASE, libc::F_RDLCK) < 0
        } {
            return Err(io::Error::last_os_error()).context(
                "Prior project is busy or its filesystem lacks file leases. Use Save Project As.",
            );
        }
        Ok(Self {
            file,
            _signal: signal,
        })
    }

    fn check(&self) -> Result<()> {
        ensure!(
            unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE) } == libc::F_RDLCK,
            PROJECT_CHANGED,
        );
        Ok(())
    }
}

struct BlockedSigio {
    signal: libc::sigset_t,
    previous: libc::sigset_t,
}

impl BlockedSigio {
    fn new() -> Result<Self> {
        unsafe {
            let mut signal = std::mem::zeroed();
            let mut previous = std::mem::zeroed();
            libc::sigemptyset(&mut signal);
            libc::sigaddset(&mut signal, libc::SIGIO);
            let status = libc::pthread_sigmask(libc::SIG_BLOCK, &signal, &mut previous);
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status))
                    .context("Cannot protect the prior project");
            }
            Ok(Self { signal, previous })
        }
    }
}

impl Drop for BlockedSigio {
    fn drop(&mut self) {
        unsafe {
            // A pending thread-directed SIGIO has a terminating default
            // action. Consume it after releasing the lease, before unmasking.
            let timeout = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            while libc::sigtimedwait(&self.signal, std::ptr::null_mut(), &timeout) < 0
                && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
            {}
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.previous, std::ptr::null_mut());
        }
    }
}

fn rename_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes());
    let from = name(from)?;
    let to = name(to)?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn stage(target: &Path, bytes: &[u8], failure: &str, checkpoint: Checkpoint<'_>) -> Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .mode(0o600)
        .open(target.parent().unwrap())
        .context("Choose a local filesystem supporting private temporary files")?;
    checkpoint(Step::Write)
        .and_then(|()| file.write_all(bytes))
        .with_context(|| format!("{failure}. Check available space and permissions."))?;
    checkpoint(Step::FileSync)
        .and_then(|()| file.sync_all())
        .with_context(|| format!("{failure} while syncing staged bytes."))?;
    file.rewind()?;
    Ok(file)
}

fn link_stage(stage: &File, dir: &File, target: &Path) -> io::Result<()> {
    let from = std::ffi::CString::new(format!("/proc/self/fd/{}", stage.as_raw_fd()))?;
    let name = std::ffi::CString::new(target.file_name().unwrap().as_encoded_bytes())?;
    if unsafe {
        libc::linkat(
            libc::AT_FDCWD,
            from.as_ptr(),
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub fn destination(path: &Path) -> Result<File> {
    let (dir, p) = directory(path)?;
    ensure!(
        matches!(p.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),
        "Choose a new destination. Existing files and links cannot be replaced."
    );
    Ok(dir)
}
fn same_folder(a: &File, b: &File) -> Result<()> {
    let (a, b) = (a.metadata()?, b.metadata()?);
    ensure!(
        (a.dev(), a.ino()) == (b.dev(), b.ino()),
        "Destination folder changed. Choose again."
    );
    Ok(())
}
/// The unnamed inode is neither reachable nor replaceable via a staging pathname.
pub fn publish(
    path: &Path,
    data: &[u8],
    hash: Hash,
    guard: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let dir = destination(path)?;
    publish_in(&dir, path, data, hash, guard)
}
pub fn publish_in(
    frozen: &File,
    path: &Path,
    data: &[u8],
    hash: Hash,
    guard: impl FnOnce() -> Result<()>,
) -> Result<()> {
    publish_with(frozen, path, data, hash, guard, &proceed, None)
}

pub(crate) fn publish_cancellable(
    frozen: &File,
    path: &Path,
    data: &[u8],
    hash: Hash,
    guard: impl FnOnce() -> Result<()>,
    stop: &crate::worker::Cancel,
) -> Result<()> {
    publish_with(frozen, path, data, hash, guard, &proceed, Some(stop))
}

fn publish_with(
    frozen: &File,
    path: &Path,
    data: &[u8],
    hash: Hash,
    guard: impl FnOnce() -> Result<()>,
    checkpoint: Checkpoint<'_>,
    stop: Option<&crate::worker::Cancel>,
) -> Result<()> {
    let (dir, target) = directory(path)?;
    same_folder(frozen, &dir)?;
    let mut f = stage(&target, data, "Export write failed", checkpoint)?;
    let mut sha = <sha2::Sha256 as sha2::Digest>::new();
    io::copy(&mut f, &mut sha)?;
    use sha2::Digest;
    ensure!(Hash::from(sha.finalize()) == hash, "Staged digest mismatch");
    guard()?;
    same_folder(frozen, &directory(path)?.0)?;
    checkpoint(Step::Publish).context("No export committed. Choose a new writable name.")?;
    ensure!(
        !stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Acquire)),
        "Cancelled before publication"
    );
    link_stage(&f, &dir, &target).context("No export committed. Choose a new writable name.")?;
    checkpoint(Step::DirectorySync)
        .and_then(|()| dir.sync_all())
        .context("Export committed but directory sync failed. Check the copy.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn projects() -> (Project, Project) {
        let old = Project::new(Document {
            pdf: true,
            pages: vec![Page { w: 20., h: 20. }],
            hash: digest(b"synthetic source"),
        });
        let mut new = old.clone();
        new.dpi = 400;
        (old, new)
    }

    fn recovery_path(dir: &Path) -> PathBuf {
        let matches = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".opaca-recovery-")
            })
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].metadata().unwrap().mode() & 0o777, 0o700);
        matches[0].join("previous.opaca")
    }

    #[test]
    fn save_and_publish_report_io_errors_at_commit_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let control = dir.path().join("control.opaca");
        let (old, new) = projects();
        let h = save(&control, &old, None).unwrap();
        assert_ne!(save(&control, &new, Some(h)).unwrap(), h);
        assert_eq!(load(&control).unwrap().0, new);
        assert_eq!(control.metadata().unwrap().mode() & 0o777, 0o600);
        let content = b"reviewed copy";
        let hash = digest(content);
        let export = dir.path().join("control.copy");
        publish(&export, content, hash, || Ok(())).unwrap();
        assert_eq!(digest(&fs::read(export).unwrap()), hash);
        for (step, errno) in [
            (Step::Write, libc::ENOSPC),
            (Step::FileSync, libc::EIO),
            (Step::BeforeCapture, libc::EACCES),
            (Step::CaptureSync, libc::EIO),
            (Step::Publish, libc::EACCES),
            (Step::DirectorySync, libc::EIO),
        ] {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join("current.opaca");
            let export = d.path().join("out");
            let h = save(&path, &old, None).unwrap();
            let fault = |at| {
                if at != step {
                    return Ok(());
                }
                if at == Step::Write {
                    // Real ENOSPC without consuming disk space or modifying a mounted filesystem.
                    return OpenOptions::new()
                        .write(true)
                        .open("/dev/full")?
                        .write_all(content);
                }
                Err(io::Error::from_raw_os_error(errno))
            };
            let err = save_with(&path, &new, Some(h), &fault).unwrap_err();
            assert_eq!(
                err.downcast_ref::<io::Error>().unwrap().raw_os_error(),
                Some(errno)
            );
            let actual = load(&path).unwrap();
            let committed = step == Step::DirectorySync;
            if committed {
                assert!(err.to_string().contains("Project committed"));
                assert_eq!(actual.0, new);
                assert_eq!(load(&recovery_path(d.path())).unwrap().1, h);
            } else {
                assert_eq!(actual.1, h);
                assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
            }
            if matches!(step, Step::BeforeCapture | Step::CaptureSync) {
                continue;
            }
            let folder = destination(&export).unwrap();
            let error =
                publish_with(&folder, &export, content, hash, || Ok(()), &fault, None).unwrap_err();
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().raw_os_error(),
                Some(errno)
            );
            assert_eq!(export.exists(), committed);
            if committed {
                assert!(error.to_string().contains("Export committed"));
                assert_eq!(digest(&fs::read(&export).unwrap()), hash);
            }
        }
    }

    #[test]
    fn cancellation_at_final_link() {
        let root = tempfile::tempdir().unwrap();
        let stop = crate::worker::Cancel::default();
        for cancel in [false, true] {
            let path = root.path().join(if cancel { "cancel" } else { "control" });
            let result = publish_with(
                &destination(&path).unwrap(),
                &path,
                b"rgb",
                digest(b"rgb"),
                || Ok(()),
                &|step| {
                    if step == Step::Publish && cancel {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                    Ok(())
                },
                Some(&stop),
            );
            if cancel {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("Cancelled before publication")
                );
                assert!(!path.exists());
            } else {
                result.unwrap();
                assert_eq!(fs::read(path).unwrap(), b"rgb");
            }
        }
    }

    #[test]
    fn destination_folder_is_rechecked_after_the_export_guard() {
        let root = tempfile::tempdir().unwrap();
        let chosen = root.path().join("chosen");
        let moved = root.path().join("moved");
        fs::create_dir(&chosen).unwrap();
        let dest = chosen.join("approved");
        let bytes = b"reviewed copy";
        let hash = digest(bytes);
        publish(&dest, bytes, hash, || Ok(())).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), bytes);
        fs::remove_file(&dest).unwrap();

        let error = publish(&dest, bytes, hash, || {
            fs::rename(&chosen, &moved)?;
            fs::create_dir(&chosen)?;
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("Destination folder changed"));
        assert!(!dest.exists());
        assert!(!moved.join("approved").exists());
    }

    #[test]
    fn recovery_folder_substitution_never_touches_unrelated_files() {
        use std::os::unix::fs::symlink;
        let (old, new) = projects();
        for boundary in [Step::DirectorySync, Step::BeforeCapture] {
            let dir = tempfile::tempdir().unwrap();
            let other = tempfile::tempdir().unwrap();
            let unrelated = other.path().join("previous.opaca");
            fs::write(&unrelated, b"unrelated").unwrap();
            let path = dir.path().join("private.opaca");
            let moved = dir.path().join("moved");
            let h = save(&path, &old, None).unwrap();
            let result = save_with(&path, &new, Some(h), &|step| {
                if step == boundary {
                    let recovery = recovery_path(dir.path());
                    let parent = recovery.parent().unwrap();
                    fs::rename(parent, &moved)?;
                    symlink(other.path(), parent)?;
                }
                Ok(())
            });
            assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
            assert!(format!("{:#}", result.unwrap_err()).contains("Recovery folder changed"));
            if boundary == Step::BeforeCapture {
                assert_eq!(load(&path).unwrap().1, h);
            } else {
                assert_eq!(load(&path).unwrap().0, new);
                assert_eq!(load(&moved.join("previous.opaca")).unwrap().1, h);
            }
        }
    }

    #[test]
    fn independent_project_writers_preserve_each_copy() {
        let (old, new) = projects();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.opaca");
        let unrelated = dir.path().join("unrelated");
        let h = save(&path, &old, None).unwrap();

        let err = save_with(&path, &new, Some(h), &|step| {
            if step == Step::BeforeCapture {
                fs::write(&unrelated, b"independent file")?;
                fs::rename(&unrelated, &path)?;
            }
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("Project changed elsewhere"));
        assert_eq!(fs::read(&path).unwrap(), b"independent file");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        let h = save(&unrelated, &old, None).unwrap();
        fs::rename(&unrelated, &path).unwrap();
        let err = save_with(&path, &new, Some(h), &|step| {
            if step == Step::Publish {
                let cooperative = save(&path, &new, None).unwrap_err();
                assert!(cooperative.to_string().contains("Folder busy"));
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?
                    .write_all(b"racing destination")?;
            }
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("Recover the retained file"));
        assert_eq!(fs::read(&path).unwrap(), b"racing destination");
        assert_eq!(load(&recovery_path(dir.path())).unwrap().1, h);
    }

    #[test]
    fn folder_lock_ends_even_with_an_inherited_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let file = File::open(dir.path()).unwrap();
        let other = File::open(dir.path()).unwrap();
        let guard = FolderLock::acquire(&file).unwrap();
        let inherited = guard.0.try_clone().unwrap();
        assert!(other.try_lock().is_err());
        drop(guard);
        drop(file);
        other.try_lock().unwrap();
        drop(inherited);
    }

    #[test]
    fn project_lease_ends_before_signals_are_unblocked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.opaca");
        save(&path, &projects().0, None).unwrap();
        let lease = ReadLease::acquire(open_project(&path).unwrap()).unwrap();
        let inherited = lease.file.try_clone().unwrap();
        lease.check().unwrap();
        drop(lease);
        assert_eq!(
            unsafe { libc::fcntl(inherited.as_raw_fd(), libc::F_GETLEASE) },
            libc::F_UNLCK
        );
    }

    #[test]
    fn project_lease_rejects_writers_without_signalling_the_process() {
        let (old, new) = projects();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.opaca");
        let h = save(&path, &old, None).unwrap();

        let writer = OpenOptions::new().write(true).open(&path).unwrap();
        let err = save(&path, &new, Some(h)).unwrap_err();
        assert!(err.to_string().contains("Prior project is busy"));
        assert_eq!(load(&path).unwrap().1, h);
        drop(writer);

        let err = save_with(&path, &new, Some(h), &|step| {
            if step == Step::Publish {
                let recovery = recovery_path(dir.path());
                let denial = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(recovery)
                    .unwrap_err();
                assert_eq!(denial.raw_os_error(), Some(libc::EWOULDBLOCK));
            }
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("Project changed elsewhere"));
        assert_eq!(load(&path).unwrap().1, h);
        assert!(OpenOptions::new().write(true).open(&path).is_ok());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_ne!(save(&path, &new, Some(h)).unwrap(), h);
    }

    #[test]
    fn interrupted_project_update_leaves_recoverable_previous_copy() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::Command;

        let (_, new) = projects();
        if let Some(root) = std::env::var_os("OPACA_CRASH_DIR") {
            let path = Path::new(&root).join("previous.opaca");
            let (_, h) = load(&path).unwrap();
            let _ = save_with(&path, &new, Some(h), &|step| {
                if step == Step::Publish {
                    unsafe { libc::raise(libc::SIGKILL) };
                }
                Ok(())
            });
            panic!("interruption checkpoint did not fire");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("previous.opaca");
        let (old, _) = projects();
        let h = save(&path, &old, None).unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::tests::interrupted_project_update_leaves_recoverable_previous_copy",
            ])
            .env("OPACA_CRASH_DIR", dir.path())
            .output()
            .unwrap();
        assert_eq!(output.status.signal(), Some(libc::SIGKILL), "{output:?}");
        assert!(!path.exists());
        assert_eq!(load(&recovery_path(dir.path())).unwrap().1, h);
    }
}
