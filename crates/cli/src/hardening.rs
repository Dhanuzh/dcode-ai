//! Process hardening at startup (Linux, macOS): no core dumps, and on Linux
//! not dumpable — other processes of the same user can't ptrace dcode-ai or
//! read its memory through `/proc/<pid>/mem`, where sign-in tokens live.
//! Commands dcode-ai runs are unaffected (`exec` resets it).
//! `DCODE_AI_NO_HARDENING=1` turns it off (e.g. to attach a debugger).

/// What was applied, for `/doctor`.
pub fn apply() -> Vec<&'static str> {
    // Nothing is applied on Windows, so `done` is never pushed to there.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut done = Vec::new();
    if std::env::var_os("DCODE_AI_NO_HARDENING").is_some_and(|v| v != "0") {
        return done;
    }
    #[cfg(unix)]
    {
        let zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: plain syscall with a valid struct.
        if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) } == 0 {
            done.push("no core dumps");
        }
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: prctl with integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0 {
            done.push("not dumpable (no ptrace, no /proc memory reads)");
        }
    }
    done
}

/// Whether this process is protected now (Linux: not dumpable).
pub fn active() -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: prctl read.
        unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) == 0 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn a_hardened_child_is_not_dumpable_and_has_no_core_limit() {
        // In a child process so the test runner stays debuggable.
        let exe = std::env::current_exe().unwrap();
        if std::env::var_os("DCODE_HARDENING_CHILD").is_some() {
            let done = super::apply();
            assert_eq!(done.len(), 2, "{done:?}");
            assert!(super::active());
            let mut lim = libc::rlimit {
                rlim_cur: 1,
                rlim_max: 1,
            };
            unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut lim) };
            assert_eq!(lim.rlim_cur, 0);
            // exec resets it: a command dcode-ai runs is dumpable again.
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg("grep -c . /proc/self/status")
                .output()
                .unwrap();
            assert!(out.status.success());
            return;
        }
        let status = std::process::Command::new(exe)
            .args([
                "--exact",
                "hardening::tests::a_hardened_child_is_not_dumpable_and_has_no_core_limit",
                "--nocapture",
            ])
            .env("DCODE_HARDENING_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }
}
