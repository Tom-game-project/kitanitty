use std::{ffi::CString, io, os::fd::RawFd};

pub struct Pty {
    pub master: RawFd,
    pub child: libc::pid_t,
}
impl Pty {
    pub fn spawn(cols: u16, rows: u16) -> io::Result<Self> {
        let mut master = -1;
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: cols.saturating_mul(crate::graphics::CW as u16),
            ws_ypixel: rows.saturating_mul(crate::graphics::CH as u16),
        };
        // SAFETY: forkpty initializes master and creates a child process with a controlling PTY.
        let child =
            unsafe { libc::forkpty(&mut master, std::ptr::null_mut(), std::ptr::null(), &size) };
        if child < 0 {
            return Err(io::Error::last_os_error());
        }
        if child == 0 {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            let shell = CString::new(shell).unwrap_or_else(|_| CString::new("/bin/sh").unwrap());
            let term = c"TERM";
            let term_value = c"xterm-256color";
            let color = c"COLORTERM";
            let color_value = c"truecolor";
            // SAFETY: this branch is the freshly forked child; exec replaces it or _exit ends it.
            unsafe {
                libc::setenv(term.as_ptr(), term_value.as_ptr(), 1);
                libc::setenv(color.as_ptr(), color_value.as_ptr(), 1);
                libc::execl(
                    shell.as_ptr(),
                    shell.as_ptr(),
                    std::ptr::null::<libc::c_char>(),
                );
                libc::_exit(127);
            }
        }
        Ok(Self { master, child })
    }
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: cols.saturating_mul(crate::graphics::CW as u16),
            ws_ypixel: rows.saturating_mul(crate::graphics::CH as u16),
        };
        // SAFETY: master is an open PTY file descriptor and size is initialized.
        if unsafe { libc::ioctl(self.master, libc::TIOCSWINSZ, &size) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: child is the process group leader created by forkpty.
        unsafe {
            libc::kill(-self.child, libc::SIGWINCH);
        }
        Ok(())
    }
    pub fn try_write(&self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            // SAFETY: the PTY owns master, and bytes remains valid during write.
            let n = unsafe { libc::write(self.master, bytes.as_ptr().cast(), bytes.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => return Ok(0),
                _ => return Err(err),
            }
        }
    }
    pub fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.try_write(bytes)?;
            if n == 0 {
                let mut descriptor = libc::pollfd {
                    fd: self.master,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: descriptor points to a valid pollfd for the owned PTY.
                if unsafe { libc::poll(&mut descriptor, 1, -1) } < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            bytes = &bytes[n..];
        }
        Ok(())
    }
}
impl Drop for Pty {
    fn drop(&mut self) {
        /* SAFETY: owned file descriptor. */
        unsafe {
            libc::close(self.master);
        }
    }
}
