//! CarbonTerminal opens the installed `zsh` on a PTY and exposes that connection.
//!
//! It does not draw a terminal, attach to a session another process already owns,
//! or spawn anything other than `zsh`.
//!
//! ```no_run
//! let terminal = carbonterminal::Zsh::new()
//!     .cwd(std::env::current_dir()?)
//!     .size(24, 80)
//!     .connect()?;
//! terminal.write(b"echo hello\n");
//! # Ok::<(), std::io::Error>(())
//! ```

mod session;

pub use session::{Terminal, Zsh};
