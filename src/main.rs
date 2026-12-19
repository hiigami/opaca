mod ui;
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--parser")) {
        if opaca_redact::worker::main().is_err() {
            std::process::exit(1)
        }
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--probe")) {
        use opaca_redact::worker::*;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let file = std::fs::File::open("/dev/null").unwrap();
        // F_DUPFD deliberately creates a descriptor inherited across exec.
        let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 42) };
        assert_eq!(fd, 42);
        let _sentinel = unsafe { OwnedFd::from_raw_fd(fd) };
        println!("Pango {}", pangocairo::pango::version_string());
        for job in [Job::Probe, Job::Preview(0, 1.)] {
            let data = std::fs::read("fixtures/invoice.pdf").unwrap();
            match run(data.into(), job, Cancel::default()).unwrap() {
                Reply::Found(..) => unreachable!(),
                Reply::Isolated => {
                    println!("Landlock and seccomp probes passed, inherited descriptor closed")
                }
                Reply::Page(_, f, g) => println!("{} bytes, {} glyphs", f.rgb.len(), g.len()),
            }
        }
        return;
    }
    // Keep multi-MiB parser replies and Cairo buffers out of glibc's
    // per-thread arenas. Adaptive thresholds otherwise retain freed pages
    // across document closes. Set this before GTK or worker threads start.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 512 * 1024);
    }
    // The canvas is already Cairo-rendered. Avoid first-use GPU pipeline
    // stalls in the review window. Honor an explicit GTK renderer override.
    if std::env::var_os("GSK_RENDERER").is_none() {
        // SAFETY: startup is single-threaded, before GTK or any worker starts.
        unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    }
    ui::run();
}
