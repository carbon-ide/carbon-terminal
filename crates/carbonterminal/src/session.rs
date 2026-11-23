//! Open `zsh` on a PTY we own.

use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use portable_pty::{CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem};
use vt100::Parser;

const DEFAULT_ROWS: u16 = 24;
const DEFAULT_COLS: u16 = 80;
const READ_BUFFER: usize = 64 * 1024;

/// Bootstrap for a connection to the installed `zsh`.
pub struct Zsh {
    cwd: PathBuf,
    rows: u16,
    cols: u16,
}

impl Default for Zsh {
    fn default() -> Self {
        Self::new()
    }
}

impl Zsh {
    /// Interactive `zsh` in the current directory, 24 rows by 80 columns.
    pub fn new() -> Self {
        Self {
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            rows: DEFAULT_ROWS,
            cols: DEFAULT_COLS,
        }
    }

    pub fn cwd(mut self, path: impl AsRef<Path>) -> Self {
        self.cwd = path.as_ref().to_path_buf();
        self
    }

    pub fn size(mut self, rows: u16, cols: u16) -> Self {
        self.rows = rows.max(1);
        self.cols = cols.max(1);
        self
    }

    /// Resolve `zsh` on `PATH`, open a PTY, and exec `zsh -i`.
    ///
    /// If `zsh -i` fails to start, retries with no arguments. Does not pass `-l`
    /// and does not fall back to `$SHELL`.
    pub fn connect(self) -> std::io::Result<Terminal> {
        let zsh = resolve_zsh()?;
        match spawn(&self, &zsh, &["-i"]) {
            Ok(terminal) => Ok(terminal),
            Err(_) => spawn(&self, &zsh, &[]),
        }
    }
}

/// Live duplex connection to one `zsh`.
pub struct Terminal {
    parser: Arc<Mutex<Parser>>,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    rows: u16,
    cols: u16,
}

impl Terminal {
    pub fn size(&self) -> (u16, u16) {
        (self.rows, self.cols)
    }

    pub fn with_screen<R>(&self, f: impl FnOnce(&vt100::Screen) -> R) -> R {
        let parser = self.parser.lock().expect("terminal parser");
        f(parser.screen())
    }

    /// Plain-text snapshot of the visible screen, including trailing blank rows.
    pub fn contents(&self) -> String {
        self.with_screen(vt100::Screen::contents)
    }

    pub fn write(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        if rows == self.rows && cols == self.cols {
            return;
        }
        if let Ok(master) = self.master.lock() {
            let _ = master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
        if let Ok(mut parser) = self.parser.lock() {
            parser.screen_mut().set_size(nz(rows), nz(cols));
        }
        self.rows = rows;
        self.cols = cols;
    }

    pub fn alive(&self) -> bool {
        match self.child.lock() {
            Ok(mut child) => matches!(child.try_wait(), Ok(None)),
            Err(_) => false,
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn resolve_zsh() -> std::io::Result<PathBuf> {
    let path = std::env::var_os("PATH").ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "zsh not found on PATH")
    })?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join("zsh");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "zsh not found on PATH",
    ))
}

fn spawn(spec: &Zsh, program: &Path, args: &[&str]) -> std::io::Result<Terminal> {
    let rows = spec.rows.max(1);
    let cols = spec.cols.max(1);
    let system = NativePtySystem::default();
    let pair = system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(to_io)?;

    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.cwd(&spec.cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    if std::env::var_os("LANG").is_none() {
        command.env("LANG", "en_US.UTF-8");
    }
    if std::env::var_os("LC_ALL").is_none() && std::env::var_os("LC_CTYPE").is_none() {
        command.env("LC_CTYPE", "en_US.UTF-8");
    }
    let child = pair.slave.spawn_command(command).map_err(to_io)?;
    drop(pair.slave);

    let reader = pair.master.try_clone_reader().map_err(to_io)?;
    let writer = pair.master.take_writer().map_err(to_io)?;
    let parser = Arc::new(Mutex::new(Parser::new(nz(rows), nz(cols), 0)));
    spawn_reader(reader, parser.clone());

    Ok(Terminal {
        parser,
        writer: Mutex::new(writer),
        master: Mutex::new(pair.master),
        child: Mutex::new(child),
        rows,
        cols,
    })
}

fn spawn_reader(mut reader: Box<dyn Read + Send>, parser: Arc<Mutex<Parser>>) {
    thread::spawn(move || {
        let mut buffer = [0u8; READ_BUFFER];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if let Ok(mut parser) = parser.lock() {
                        parser.process(&buffer[..count]);
                    }
                }
            }
        }
    });
}

fn nz(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value.max(1)).expect("non-zero terminal size")
}

fn to_io(err: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn connect_echoes_marker() {
        let terminal = Zsh::new()
            .cwd(std::env::temp_dir())
            .connect()
            .expect("connect zsh");
        terminal.write(b"echo carbonterminal-marker\n");
        for _ in 0..100 {
            if terminal.contents().contains("carbonterminal-marker") {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("marker never appeared: {:?}", terminal.contents());
    }
}
