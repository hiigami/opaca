//! One short-lived parser per request. Only the controller knows local paths.
use crate::{model::*, source::Source};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
pub type Cancel = Arc<AtomicBool>;
#[derive(Serialize, Deserialize)]
pub enum Job {
    Find(String, Document, Vec<(usize, Rect)>),
    Render(usize, f64),
    Preview(usize, f64),
    Tile(usize, Tile),
    Probe,
}
#[derive(Serialize, Deserialize)]
pub enum Reply {
    Found(Vec<(usize, Rect)>, Vec<usize>),
    Page(Document, Frame, Vec<(char, Rect)>),
    Isolated,
}
pub fn run(data: Arc<Vec<u8>>, job: Job, cancel: Cancel) -> Result<Reply> {
    run_program(
        &std::env::current_exe()?,
        data,
        job,
        cancel,
        Duration::from_secs(180),
    )
}
fn run_program(
    exe: &std::path::Path,
    data: Arc<Vec<u8>>,
    job: Job,
    cancel: Cancel,
    timeout: Duration,
) -> Result<Reply> {
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    ensure!(
        data.len() as u64 <= crate::storage::SOURCE_LIMIT,
        "Source too large"
    );
    let expected = match &job {
        Job::Render(i, k) => Some((*i, *k, false, None)),
        Job::Preview(i, k) => Some((*i, *k, true, None)),
        Job::Tile(i, tile) => {
            tile.validate()?;
            Some((*i, 1., false, Some(*tile)))
        }
        _ => None,
    };
    let search = if let Job::Find(q, doc, masks) = &job {
        ensure!(
            !q.is_empty() && q.len() <= 4096,
            "Use a shorter search value"
        );
        ensure!(
            masks.len() <= 2000
                && masks
                    .iter()
                    .all(|(i, r)| doc.pages.get(*i).is_some_and(|p| r.valid(*p))),
            "Invalid search masks"
        );
        Some((doc.clone(), masks.clone()))
    } else {
        None
    };
    let mut child = Command::new(exe)
        .arg("--parser")
        .env_clear()
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let write = std::thread::spawn(move || -> Result<()> {
        bincode::serialize_into(&mut input, &job)?;
        input.write_all(&data)?;
        Ok(())
    });
    let read = std::thread::spawn(move || {
        let mut buf = vec![];
        output.take(210 << 20).read_to_end(&mut buf).map(|_| buf)
    });
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) || start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Cancelled or timed out. Retry with a smaller file.")
        }
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "Parser stopped. Check file size, format and isolation support."
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    write
        .join()
        .map_err(|_| anyhow::anyhow!("Input interrupted"))??;
    let out = read
        .join()
        .map_err(|_| anyhow::anyhow!("Output interrupted"))??;
    use bincode::Options;
    let result: Result<Reply, String> = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(210 << 20)
        .deserialize(&out)
        .context("Invalid worker message")?;
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    let reply = result.map_err(|message| {
        if message.len() > 512 || message.chars().any(char::is_control) {
            anyhow::anyhow!("Parser rejected this document. Check the source or flatten first.")
        } else {
            anyhow::Error::msg(message)
        }
    })?;
    match (&reply, expected, search) {
        (Reply::Page(doc, f, glyphs), Some((i, scale, preview, tile)), None) => {
            ensure!(
                (1..=1000).contains(&doc.pages.len()) && i < doc.pages.len(),
                "Invalid worker page"
            );
            let p = doc.pages[i];
            let k = if preview {
                preview_scale(p, doc.pdf, scale)
            } else {
                scale
            };
            ensure!(
                tile.map_or_else(|| p.grid(k), |t| Ok(t.size))? == f.grid
                    && f.rgb.len() == f.grid.len_rgb(),
                "Invalid worker raster"
            );
            ensure!(
                glyphs.len() <= 100_000
                    && glyphs.iter().all(|(_, r)| [r.x, r.y, r.r, r.b]
                        .iter()
                        .all(|v| v.is_finite() && v.abs() < 1e7)),
                "Invalid text map"
            );
        }
        (Reply::Found(found, missing), None, Some((doc, masks))) => {
            ensure!(
                found.len() <= 2000
                    && found
                        .iter()
                        .all(|(i, r)| doc.pages.get(*i).is_some_and(|p| r.valid(*p))
                            && !masks.iter().any(|(j, area)| j == i && area.intersects(*r)))
                    && missing.len() <= doc.pages.len()
                    && missing.iter().all(|i| (1..=doc.pages.len()).contains(i)),
                "Invalid matches"
            );
        }
        (Reply::Isolated, None, None) => (),
        _ => bail!("Unexpected worker message"),
    }
    Ok(reply)
}
fn read_job(input: impl Read) -> Result<Job> {
    use bincode::Options;
    // The largest Find header carries 1000 pages, 2000 masks and a 4 KiB query.
    // Keep the following document bytes on the same stream, separately bounded.
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(128 << 10)
        .deserialize_from(input)?)
}

pub fn main() -> Result<()> {
    isolate()?;
    let mut input = std::io::stdin().lock();
    let job = read_job(&mut input)?;
    let mut data = vec![];
    input
        .take(crate::storage::SOURCE_LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= crate::storage::SOURCE_LIMIT,
        "Source too large"
    );
    let result = execute(job, data).map_err(|e| format!("{e}"));
    bincode::serialize_into(std::io::BufWriter::new(std::io::stdout().lock()), &result)?;
    Ok(())
}
fn preview_scale(page: Page, pdf: bool, requested: f64) -> f64 {
    requested
        .min(1800. / page.w.max(page.h))
        .min(if pdf { 4. } else { 1. })
}
fn execute(job: Job, data: Vec<u8>) -> Result<Reply> {
    if matches!(job, Job::Probe) {
        ensure!(
            unsafe { libc::fcntl(42, libc::F_GETFD) == -1 }
                && std::net::UdpSocket::bind("127.0.0.1:0").is_err()
                && std::fs::File::open("/etc/passwd").is_err()
                && std::fs::File::open("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").is_ok(),
            "Isolation probe failed"
        );
        return Ok(Reply::Isolated);
    }
    let s = Source::open(data)?;
    match job {
        Job::Find(value, doc, masks) => {
            ensure!(s.doc == doc, "Search snapshot mismatch");
            let query: Vec<_> = value.chars().collect();
            ensure!(!query.is_empty(), "Empty query");
            let mut found = vec![];
            let mut missing = vec![];
            for (i, &p) in s.doc.pages.iter().enumerate() {
                let glyphs = s.glyphs(i)?;
                if glyphs.is_empty() {
                    missing.push(i + 1)
                }
                for run in glyphs.windows(query.len()) {
                    if run.iter().map(|g| g.0).eq(query.iter().copied()) {
                        let a = run.iter().map(|g| g.1).reduce(Rect::union).unwrap().clip(p);
                        if a.valid(p)
                            && !masks.iter().any(|(j, area)| *j == i && area.intersects(a))
                        {
                            found.push((i, a));
                            ensure!(found.len() <= 2000, "Too many matches. Narrow search.")
                        }
                    }
                }
            }
            Ok(Reply::Found(found, missing))
        }
        Job::Tile(i, tile) => {
            let f = s.tile(i, tile)?;
            Ok(Reply::Page(s.doc, f, vec![]))
        }
        Job::Render(i, scale) => {
            let f = s.render(i, scale)?;
            let glyphs = s.glyphs(i)?;
            Ok(Reply::Page(s.doc, f, glyphs))
        }
        Job::Preview(i, scale) => {
            let f = s.render(
                i,
                preview_scale(
                    *s.doc.pages.get(i).context("Missing page")?,
                    s.doc.pdf,
                    scale,
                ),
            )?;
            let glyphs = s.glyphs(i)?;
            Ok(Reply::Page(s.doc, f, glyphs))
        }
        Job::Probe => unreachable!(),
    }
}
#[link(name = "seccomp")]
unsafe extern "C" {
    fn seccomp_init(def: u32) -> *mut libc::c_void;
    fn seccomp_load(ctx: *mut libc::c_void) -> i32;
    fn seccomp_rule_add(ctx: *mut libc::c_void, action: u32, syscall: i32, n: u32, ...) -> i32;
}
fn isolate() -> Result<()> {
    use libc::*;
    // Landlock ABI 3 includes truncate. No writable filesystem rules.
    #[repr(C, packed)]
    struct PathRule {
        rights: u64,
        parent: i32,
    }
    unsafe {
        // Landlock cannot revoke inherited open file descriptions. The
        // single-threaded parser only needs stdin, stdout and stderr.
        ensure!(
            syscall(SYS_close_range, 3u32, u32::MAX, 0u32) == 0,
            "Cannot close inherited descriptors"
        );
        for (which, max) in [
            (RLIMIT_AS, 1536 << 20),
            (RLIMIT_CPU, 150),
            (RLIMIT_NOFILE, 64),
            (RLIMIT_CORE, 0),
            (RLIMIT_FSIZE, 0),
        ] {
            ensure!(
                setrlimit(
                    which,
                    &rlimit {
                        rlim_cur: max,
                        rlim_max: max
                    }
                ) == 0,
                "Resource limits unavailable"
            );
        }
        ensure!(
            prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0,
            "Cannot limit privileges"
        );
        let mask = (1u64 << 15) - 1;
        let fd = syscall(SYS_landlock_create_ruleset, &mask, 8, 0) as i32;
        ensure!(fd >= 0, "Landlock ABI 3 required");
        for path in [
            c"/usr/share/fonts",
            c"/etc/fonts",
            c"/var/cache/fontconfig",
            c"/usr/share/poppler",
            c"/usr/share/fontconfig",
            c"/usr/share/locale",
        ] {
            let parent = open(path.as_ptr(), O_PATH | O_CLOEXEC);
            if parent < 0 {
                continue;
            }
            let rule = PathRule {
                rights: 4 | 8,
                parent,
            };
            ensure!(
                syscall(SYS_landlock_add_rule, fd, 1, &rule, 0) == 0,
                "Landlock path restriction failed"
            );
            close(parent);
        }
        ensure!(
            syscall(SYS_landlock_restrict_self, fd, 0) == 0,
            "Cannot enforce Landlock"
        );
        close(fd);
        let ctx = seccomp_init(0x50000 | EPERM as u32);
        ensure!(!ctx.is_null(), "Cannot configure seccomp");
        for call in [
            SYS_read,
            SYS_write,
            SYS_readv,
            SYS_writev,
            SYS_openat,
            SYS_close,
            SYS_fstat,
            SYS_newfstatat,
            SYS_statx,
            SYS_stat,
            SYS_lstat,
            SYS_lseek,
            SYS_pread64,
            SYS_access,
            SYS_faccessat,
            SYS_faccessat2,
            SYS_readlink,
            SYS_readlinkat,
            SYS_getdents64,
            SYS_fcntl,
            SYS_mmap,
            SYS_munmap,
            SYS_mprotect,
            SYS_madvise,
            SYS_mremap,
            SYS_brk,
            SYS_getrandom,
            SYS_getpid,
            SYS_gettid,
            SYS_getuid,
            SYS_geteuid,
            SYS_getgid,
            SYS_getegid,
            SYS_getcwd,
            SYS_futex,
            SYS_clock_gettime,
            SYS_sched_yield,
            SYS_sched_getaffinity,
            SYS_rt_sigaction,
            SYS_rt_sigprocmask,
            SYS_rt_sigreturn,
            SYS_sigaltstack,
            SYS_exit_group,
            SYS_exit,
            SYS_uname,
            SYS_sysinfo,
            SYS_poll,
            SYS_ppoll,
            SYS_prlimit64,
            SYS_getrusage,
            SYS_dup,
            SYS_dup2,
            SYS_dup3,
        ] {
            ensure!(
                seccomp_rule_add(ctx, 0x7fff0000, call as i32, 0) == 0,
                "Cannot restrict system calls"
            );
        }
        ensure!(seccomp_load(ctx) == 0, "Cannot enforce seccomp");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_job_preserves_document_boundary() {
        let doc = Document {
            pdf: true,
            pages: vec![Page { w: 20., h: 20. }; 1000],
            hash: digest(b"source"),
        };
        let job = Job::Find(
            "x".repeat(4096),
            doc.clone(),
            vec![(0, Rect::new(1., 1., 2., 2.)); 2000],
        );
        let mut bytes = bincode::serialize(&job).unwrap();
        bytes.extend_from_slice(b"document");
        let mut input = bytes.as_slice();
        assert!(matches!(read_job(&mut input), Ok(Job::Find(..))));
        assert_eq!(input, b"document");
        let oversized = Job::Find("x".repeat(128 << 10), doc, vec![]);
        assert!(read_job(bincode::serialize(&oversized).unwrap().as_slice()).is_err());
    }

    #[test]
    fn interrupted_workers_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("never.pdf");
        let run = |path: &str, timeout| {
            run_program(
                std::path::Path::new(path),
                Arc::default(),
                Job::Probe,
                Cancel::default(),
                timeout,
            )
            .err()
            .unwrap()
            .to_string()
        };
        assert!(run("/usr/bin/false", Duration::from_secs(1)).contains("Parser stopped"));
        assert!(run("/usr/bin/true", Duration::ZERO).contains("timed out"));
        assert!(!dest.exists());
    }
}
