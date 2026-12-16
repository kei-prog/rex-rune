//! A child without a PTY that owns its process group until we reap it.
use std::{
    io,
    process::{Child, Command},
};

pub(crate) struct Group(pub Child);

#[cfg(unix)]
impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        #[cfg(target_os = "linux")]
        unsafe {
            // The host thread that forks lives as long as the child. Check for
            // the parent exiting before the death signal was armed.
            let parent = libc::getpid();
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    libc::_exit(1);
                }
                Ok(())
            });
        }
        command.spawn().map(Self)
    }

    pub fn exited(&self) -> io::Result<bool> {
        // As with Pty, hold the leader's PID until we signal the entire group.
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        if unsafe {
            libc::waitid(
                libc::P_PID,
                self.0.id(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        } == -1
        {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { info.assume_init().si_pid() } != 0)
    }

    pub fn terminate(&self) {
        // The unreaped leader owns this process group.
        unsafe { libc::kill(-(self.0.id() as libc::pid_t), libc::SIGTERM) };
    }
}

#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        self.terminate();
        // Cancellation and fast exit can drop the future without another poll.
        // Keep the fallback within the two-second exit budget even at 16 children.
        for _ in 0..10 {
            if self.exited().unwrap_or(true) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        unsafe { libc::kill(-(self.0.id() as libc::pid_t), libc::SIGKILL) };
        let _ = self.0.wait();
    }
}

#[cfg(not(unix))]
impl Group {
    pub fn spawn(_: &mut Command) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn exited(&self) -> io::Result<bool> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn terminate(&self) {}
}
