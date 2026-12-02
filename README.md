<!-- dev -->
<h1 align="center"><img src="doc/media/termcode-panel.gif" width="55%" alt="termcode"></h1>

<p align="center">
  <a href="https://crates.io/crates/termcode"><img src="https://img.shields.io/crates/v/termcode" alt="crates.io version"></a>
  <a href="https://github.com/JonasAtelier/termcode/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/JonasAtelier/termcode/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status on main"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/JonasAtelier/termcode" alt="GPL-3.0 license"></a>
</p>

<!-- /dev -->
<!-- user
# termcode
user -->

Edit code, run it and review the diff in one Linux terminal. Open a project folder to get a file explorer, split editors, a shell and a Git commit graph. termcode also runs as a Code tab in herdr.

<!-- dev -->
![A C file open in termcode, with its Git timeline on the left and a shell running the weather station sample below the editor.](doc/media/workspace.png)
<!-- /dev -->

## Install

With Rust 1.93 or newer and a C linker on Linux, install the published crate and open your project folder.

```sh
cargo install termcode --locked
termcode .
```

**Optional file and folder icons.** Download `JetBrainsMono.zip` from [Nerd Fonts](https://www.nerdfonts.com/font-downloads), then install it for your user and make it your terminal’s font. Installing from a zip needs `unzip`, and on Linux `fontconfig`.

```sh
termcode font install ~/Downloads/JetBrainsMono.zip
termcode font set "JetBrainsMono Nerd Font Mono"
```

Restart termcode and leave **Settings → Icons** on `auto`. See [Fonts](#fonts) for what `set` changes.

Git enables Source Control and ripgrep (`rg`) enables project search. Press **Ctrl+P** to open a file, **Ctrl+S** to save, **F1** to see commands and **Ctrl+Q** to quit. To open directly at a line, run `termcode README.md:12`.

<details>
<summary>Debian, Ubuntu and herdr</summary>

On Debian or Ubuntu, check your architecture with `dpkg --print-architecture`, download the matching package and run `sudo apt install ./termcode_*.deb`. [Latest release](https://github.com/JonasAtelier/termcode/releases/latest)

The package also includes an interactive setup script. Run `/usr/share/termcode/setup.sh` as your user and accept the JetBrainsMono Nerd Font prompt to install the font. You can skip the other optional components.

To add a Code tab in herdr 0.9.1+ from the Debian package, run `herdr plugin link /usr/share/termcode`, then `termcode --tab .`.

</details>

## See it in action

The three demos follow a small weather station from a temperature threshold in the source to the output of the compiled program.
<!-- user

[Watch the animated demos on GitHub](https://github.com/JonasAtelier/termcode#see-it-in-action)
user -->

<a id="open-your-first-file"></a>
<a id="edit-a-file"></a>

### Find your way around a project

- **Quick Open.** Press **Ctrl+P** and type part of a filename to open `station.c`.
- **Go to Symbol.** Type `@station` in Quick Open and press **Enter** to jump to `station_status`.
- **Project search.** Press **Ctrl+T**, then **S**, and search for `HEAT_LIMIT` to see where the threshold is defined and used.
- **Markdown preview.** Open the README, press **Ctrl+K**, then **V**. The temperature table renders beside its Markdown source.

<!-- dev -->
![Quick Open lists station_status for @station. Pressing Enter selects its definition on line 7 of station.c.](doc/media/symbol-jump.png)

<details>
<summary>Watch the navigation demo</summary>

![Quick Open finds station.c and its station_status function. Search finds two uses of HEAT_LIMIT, then a split editor shows the Markdown table beside its source.](doc/media/navigate.gif)

</details>
<!-- /dev -->

<a id="review-changes"></a>

### Run and review a change

- **Integrated terminal.** Press **Ctrl+T**, then **T**, to open a shell under the code. In the demo, `make check` runs three sample readings and prints a heat alert at 30 °C.
- **Side-by-side diff.** Press **Ctrl+G** and select the changed file. The red and green lines show the heat threshold moving from 32 to 30.
- **Commit graph.** Expand a commit under **Graph**, then select a file to read the changes introduced by that commit.
- **git's pager in a window.** In termcode's terminal, `git log`, `git diff` or `git show` opens over the editor, with its branch above. Page it as in less: **/** searches, **&** keeps matching lines, a drag and **Ctrl+C** copy, a click on a commit hash copies it, **q** closes it and returns to the prompt. Settings › Assist Key turns it off, or off for single commands.
- **git's editor in the Commit popup.** In termcode's terminal, `git commit` (and a merge's, a revert's, or a rebase's reword and squash message) opens the Commit popup with git's notes and `--verbose` diff above the message; **Ctrl+Enter** commits, **Esc** aborts. `git rebase -i` edits its todo there: **Alt+↑↓** moves a line, **Alt+P/R/E/S/F/D** sets its verb. Your own `GIT_EDITOR` (or `sequence.editor`) still wins, and Settings › Assist Key turns each off.

<!-- dev -->
![Side-by-side diff of station.c. Line 4 changes HEAT_LIMIT from 32 to 30.](doc/media/heat-limit-diff.png)

<details>
<summary>Watch the run and review demo</summary>

![The terminal prints the three temperature bands. Source Control compares the old and new threshold, then opens the README added by an earlier commit.](doc/media/review.gif)

</details>
<!-- /dev -->

If a repository's Git settings can run external programs, Source Control asks you to trust it before enabling Git.

### Inspect logs, binaries and editor state

- **Log viewer.** Open a `.log` file and choose **log** on its toolbar. Press **/** and type `sensor` to isolate the connection and timeout messages. **F8** jumps to the next problem.
- **ELF inspector.** Open a compiled Linux binary to see its architecture and shared libraries. With `readelf` from GNU binutils installed, you can switch between the report, section sizes and a hexdump.
- **3D models.** Open an `.stl` file (binary or ASCII) to see it shaded, with its triangle count and size. Drag it or press the arrow keys to turn it; the wheel or **+** and **-** zoom; **0** resets the view.
- **Editor API.** From termcode’s terminal, read the branch and changed paths that Source Control sees. The API returns JSON for a script or agent to consume.

```sh
termcode api state.get '{"path":"/git"}'
```

<!-- dev -->
![The station log before and after filtering for sensor. Eight events narrow to two: sensor A connected, then timed out.](doc/media/sensor-filter.png)

<details>
<summary>Watch the log, ELF and API demo</summary>

![The log narrows to two sensor events. The ELF report lists libc, and an API call in the terminal reports src/station.c as modified.](doc/media/inspect.gif)

</details>
<!-- /dev -->

## GitHub activity

Open the GitHub view from the activity bar to browse your contribution calendar and repositories alongside the editor.

<!-- dev -->
![The GitHub sidebar shows a year of contributions and a repository list with the weather project selected.](doc/media/github-activity.png)
<!-- /dev -->

## Serial ports

Install **Serial (xcomm)** from the **+** view or run the command below. Cargo builds the extension.

```sh
termcode ext install https://github.com/JonasAtelier/termcode#extensions/xcomm
```

Choose **Monitor** to watch a port in an editor tab and **Attach** to send input. The panel beside the tab controls baud rate, line format, DTR/RTS and capture. A disconnected adapter reopens when reattached. Add a note to identify a device, or drive an open channel with `serial.*` API calls or `xcomm ctl`. [xcomm](https://crates.io/crates/xcomm)

<!-- dev -->
![Serial Monitor receives three sample temperature readings over a pseudo-terminal. The adjacent settings show baud rate, DTR and RTS.](doc/media/serial-monitor.png)

*Weather station sample received over a pseudo-terminal.*
<!-- /dev -->

## Scripts and AI agents

Scripts can read unsaved buffers and diagnostics, apply edits as one undo step, and use the integrated terminal. termcode asks before an external program changes files or runs commands. Set `termcode.api` to `"read-only"` or `"off"` in Settings to limit access.

`termcode api --skill` prints the agent guide. `termcode mcp` serves the tools over MCP. For a session without a terminal UI, run `termcode --headless --api-stdio`.

## Extensions

The **+** view lists installed, built-in and suggested views. Install from a Git URL or local folder, enable or disable a view, or remove an extension. To build one, run `termcode ext new mine` for a starter or `termcode ext --skill` for the authoring guide. [Extension guide](https://github.com/JonasAtelier/termcode/blob/main/doc/extensions.md)

<!-- dev -->
![The + view filtered to serial shows Serial (xcomm) under Recommended with an Install button.](doc/media/serial-extension.png)
<!-- /dev -->

## Fonts

Your terminal draws termcode’s text with its own font, so `termcode font` installs fonts for your user and sets the terminal’s font. Termcode Mono, termcode’s own monospace font, is built in: `termcode font install termcode-mono`.

- `termcode font install FILE|ZIP|FOLDER` takes the monospace `.ttf` and `.otf` fonts of a file, a `.zip` or a folder you downloaded, with their license file. It does not take `.woff`, `.woff2`, `.ttc` or `.tar.xz`.
- `termcode font list` shows the fonts termcode installed and marks your terminal’s font.
- `termcode font set NAME|FAMILY` edits Ghostty’s or kitty’s config after showing you the change, and keeps the old file as `.bak`. Add `--size 13` (or `13.5`; 6 to 72 points) to set the font’s size as well, or give `--size` alone. On Linux, Ghostty then reloads its config at once (termcode asks it over D-Bus with `busctl`; the question says so first, and `-y` agrees to it too); where it cannot, termcode says so and you press **Ctrl+Shift+,**. In kitty, reload its config with **Ctrl+Shift+F5** (Linux default). A Ghostty window whose size you changed by hand takes a new size with **Ctrl+0**. For other terminals, it prints the setting to add. Add `--terminal ghostty` or `--terminal kitty` when termcode cannot tell which one you use, as in termcode’s own terminal.
- `termcode font remove NAME` deletes a font termcode installed, unless it is your terminal’s font.
- **Settings › Fonts** sets the font in a window: choose one of your monospace fonts (termcode’s marked, your terminal’s chosen), see it drawn below (in Ghostty and kitty), choose its size beside it (shown at that size), then **Use in Ghostty** (or kitty), or **Save**, shows the same change as `font set` and writes it once you agree (Save stores the other settings you changed first), then has Ghostty reload it on Linux as `font set` does.

## Help and settings

**Ctrl+,** opens Settings. The Debian package includes `man termcode`. For more shortcuts, previews and troubleshooting, see the [0.4.0 user guide](https://github.com/JonasAtelier/termcode/blob/v0.4.0/README.md).

To report a problem, press **F1**, choose **Help: Report Issue** and review the copied diagnostics. [Issue tracker](https://github.com/JonasAtelier/termcode/issues/new/choose)

<!-- dev -->
## Run from source

From this checkout on Linux, run `cargo run -- .`. To register it with herdr 0.9.1+, run `herdr plugin link "$PWD"`. [Development guide](AGENTS.md) · [Changelog](CHANGELOG.md)
<!-- /dev -->

## License and credits

<!-- dev -->
© 2026 JonasAtelier · [GPL-3.0 license](LICENSE)
<!-- /dev -->

Default colors come from Microsoft’s VS Code and file icons from Jesse Weed’s Seti UI, both under MIT. Termcode Mono is under the SIL Open Font License 1.1, with Reserved Font Name “Termcode Mono” (`assets/fonts/OFL.txt`, installed beside the font). The Debian package includes its terms and dependency licenses in `/usr/share/doc/termcode/copyright` and `/usr/share/doc/termcode/THIRD-PARTY-LICENSES`.

## macOS (experimental)

Install with `cargo install termcode --locked` (Rust 1.93 or newer), or download
`termcode-aarch64-apple-darwin.tar.gz` (Apple Silicon) or `termcode-x86_64-apple-darwin.tar.gz`
(Intel) from [Releases](https://github.com/JonasAtelier/termcode/releases/latest), then run
`termcode .`. The editor, integrated terminal, API, clipboard, Trash (Finder's),
links (`open`) and serial ports (`/dev/cu.usb*`, up to 2000000 baud) work on macOS.
Picture icons need a Nerd Font found by fontconfig (`brew install fontconfig`).
Physical hardware integrations have not been validated on macOS.
