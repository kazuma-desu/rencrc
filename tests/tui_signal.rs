#![cfg(all(feature = "tui", target_os = "linux"))]

use rustix::{
    fs::{OFlags, fcntl_setfl},
    process::{Pid, Signal, kill_process},
    pty::{OpenptFlags, ioctl_tiocgptpeer, openpt, unlockpt},
    termios::{Winsize, tcgetattr, tcsetwinsize},
};
use std::{
    fs::File,
    io::{self, Read},
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn external_signals_restore_idle_terminal_without_a_keypress() -> io::Result<()> {
    for (signal, code) in [(Signal::INT, 130), (Signal::TERM, 143)] {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let mut master = File::from(openpt(flags)?);
        unlockpt(&master)?;
        let tty = ioctl_tiocgptpeer(&master, flags)?;
        fcntl_setfl(&master, OFlags::NONBLOCK)?;
        tcsetwinsize(
            &tty,
            Winsize {
                ws_row: 18,
                ws_col: 60,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )?;
        let before = tcgetattr(&tty)?;
        let mut child = Command::new(env!("CARGO_BIN_EXE_rencrc-tui"))
            .stdin(tty.try_clone()?)
            .stdout(tty.try_clone()?)
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut output = Vec::new();
        let mut sent = false;
        let status = loop {
            let exited = child.try_wait()?;
            if let Err(e) = master.read_to_end(&mut output)
                && e.kind() != io::ErrorKind::WouldBlock
            {
                child.kill()?;
                child.wait()?;
                return Err(e);
            }
            if let Some(status) = exited {
                break status;
            }
            if !sent && output.ends_with(b"\x1b[?25l") {
                kill_process(Pid::from_child(&child), signal)?;
                sent = true;
            }
            if Instant::now() >= deadline {
                child.kill()?;
                child.wait()?;
                panic!("TUI timeout: {signal:?}, signal sent: {sent}");
            }
            std::thread::yield_now();
        };
        assert!(sent);
        let after = tcgetattr(&tty)?;
        assert_eq!(after.local_modes, before.local_modes);
        assert_eq!(after.input_modes, before.input_modes);
        assert_eq!(after.output_modes, before.output_modes);
        assert_eq!(status.code(), Some(code));
        let text = String::from_utf8_lossy(&output);
        assert!(text.contains("\x1b[?2004l"));
        assert!(text.contains("\x1b[?25h"));
        assert!(text.contains("\x1b[?1049l"));
    }
    Ok(())
}
