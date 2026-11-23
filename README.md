# CarbonTerminal

CarbonTerminal connects to the `zsh` already installed on the machine. It is a sister project to [CarbonUI](../carbonui), which is a sister project to [Carbonide](../carbonide). It does not depend on either of them.

The library opens a PTY, starts `zsh -i` in a directory you choose, and gives you the duplex connection: write bytes, resize, and read the screen. It does not draw a terminal, list other sessions, or spawn any other program.

## Connect

```rust
let terminal = carbonterminal::Zsh::new()
    .cwd(std::env::current_dir()?)
    .size(24, 80)
    .connect()?;

terminal.write(b"echo hello\n");
let screen = terminal.contents();
```

`connect` resolves `zsh` on `PATH`. A missing `zsh` is an error. It does not fall back to `$SHELL`.

## Layout

- `crates/carbonterminal` — the library. Depends on `portable-pty` and `vt100`.
# carbonterminal
