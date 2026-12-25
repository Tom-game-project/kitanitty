use std::{ffi::CString, io, os::fd::RawFd};

pub struct Pty {
    pub master: RawFd,
    pub child: libc::pid_t,
}
impl Pty {
    #[cfg(test)]
    pub fn spawn(cols: u16, rows: u16) -> io::Result<Self> {
        Self::spawn_with(
            cols,
            rows,
            crate::graphics::CW as u16,
            crate::graphics::CH as u16,
            None,
            &[],
            "xterm-256color",
        )
    }
    pub fn spawn_with(
        cols: u16,
        rows: u16,
        cell_w: u16,
        cell_h: u16,
        shell_override: Option<&str>,
        command: &[String],
        term_name: &str,
    ) -> io::Result<Self> {
        let mut master = -1;
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: cols.saturating_mul(cell_w.max(1)),
            ws_ypixel: rows.saturating_mul(cell_h.max(1)),
        };
        // Prepare CStrings before fork so the child does zero heap allocation.
        let term_c =
            CString::new(term_name).unwrap_or_else(|_| CString::new("xterm-256color").unwrap());
        let exec_args: Vec<CString> = if !command.is_empty() {
            command
                .iter()
                .map(|arg| CString::new(arg.as_str()).unwrap_or_else(|_| CString::new("").unwrap()))
                .collect()
        } else {
            let shell = shell_override
                .map(str::to_owned)
                .or_else(|| std::env::var("SHELL").ok().filter(|v| !v.is_empty()))
                .unwrap_or_else(|| "/bin/sh".into());
            vec![CString::new(shell).unwrap_or_else(|_| CString::new("/bin/sh").unwrap())]
        };
        let mut argv: Vec<*const libc::c_char> = exec_args.iter().map(|s| s.as_ptr()).collect();
        argv.push(std::ptr::null());
        // SAFETY: forkpty initializes master and creates a child process with a controlling PTY.
        let child =
            unsafe { libc::forkpty(&mut master, std::ptr::null_mut(), std::ptr::null(), &size) };
        if child < 0 {
            return Err(io::Error::last_os_error());
        }
        if child == 0 {
            let term = c"TERM";
            let color = c"COLORTERM";
            let color_value = c"truecolor";
            // SAFETY: this branch is the freshly forked child; exec replaces it or _exit ends it.
            unsafe {
                // Do not leak a parent multiplexer's environment into a new terminal window.
                for var in [
                    c"TMUX",
                    c"TMUX_PANE",
                    c"ZELLIJ",
                    c"ZELLIJ_SESSION_NAME",
                    c"ZELLIJ_PANE_ID",
                    c"KITTY_WINDOW_ID",
                ] {
                    libc::unsetenv(var.as_ptr());
                }
                libc::setenv(term.as_ptr(), term_c.as_ptr(), 1);
                libc::setenv(color.as_ptr(), color_value.as_ptr(), 1);
                libc::execvp(argv[0], argv.as_ptr());
                libc::_exit(127);
            }
        }
        Ok(Self { master, child })
    }
    pub fn resize(&self, cols: u16, rows: u16, cell_w: u16, cell_h: u16) -> io::Result<()> {
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: cols.saturating_mul(cell_w.max(1)),
            ws_ypixel: rows.saturating_mul(cell_h.max(1)),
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
    #[cfg(test)]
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spawn_clears_parent_multiplexer_env() {
        let pty = Pty::spawn(80, 24).unwrap();
        pty.write_all(b"printf 'Z=[%s] T=[%s]\\n' \"$ZELLIJ\" \"$TMUX\"; exit\n")
            .unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(3) {
            let mut pfd = libc::pollfd {
                fd: pty.master,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll and read use the live owned PTY master.
            let n = unsafe {
                if libc::poll(&mut pfd, 1, 100) <= 0 {
                    continue;
                }
                libc::read(pty.master, buf.as_mut_ptr().cast(), buf.len())
            };
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
            if String::from_utf8_lossy(&out).contains("Z=[] T=[]") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("Z=[] T=[]"),
            "expected cleared ZELLIJ/TMUX in child PTY, got: {text:?}"
        );
    }
}
