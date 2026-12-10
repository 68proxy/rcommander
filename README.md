# rcommander

A Norton Commander style file manager for the terminal, for macOS and Linux.

Two side-by-side file panels, a function-key bar at the bottom, and keyboard
control for everything.

## Status

Early development. What works now:

- Two panels listing directories (folders first, then files, with size and date)
- Navigate with the arrow keys, Page Up/Down, Home/End
- **Enter** opens a folder, **Backspace** goes up one level
- **Tab** switches between the left and right panel
- **F10** quits (Ctrl+Q and Ctrl+C also work)

Planned next:

1. File operations: F5 copy, F6 move/rename, F7 make folder, F8 delete
2. F3 viewer and F4 editor, browsing inside archives (zip, tar)
3. Remote panels over SSH/SFTP and FTP, and ready-made downloads

## Keys

| Key | Action |
| --- | --- |
| ↑ ↓ PgUp PgDn Home End | Move the cursor |
| Enter | Open folder |
| Backspace | Go to parent folder |
| Tab | Switch panel |
| F1–F9 | Not available yet |
| F10 | Quit |

## Build and run

You need [Rust](https://rustup.rs) installed. Then:

```sh
git clone https://github.com/68proxy/rcommander
cd rcommander
cargo run --release
```

To start in a specific folder: `cargo run --release -- /path/to/folder`.

Every push is built and tested automatically on Linux and macOS by GitHub
Actions. Each run also keeps a ready-built program you can download from the
run's page under "Artifacts".

On macOS, use a terminal where the F-keys reach programs (in Terminal or
iTerm2 you may need to press `fn` together with the F-key).

## Code layout

- `src/main.rs` starts the program and runs the main loop
- `src/app.rs` holds the application state and handles keys
- `src/panel.rs` is one file panel (listing, cursor, navigation)
- `src/fs.rs` reads directories; later archive and SSH/FTP sources plug in here
- `src/ui.rs` draws the screen

## License

MIT, see [LICENSE](LICENSE).
