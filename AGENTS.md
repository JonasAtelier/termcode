# Repository Guidelines

## Project Structure & Module Organization

`termcode` is a Linux terminal editor and Git panel, built with Rust 2021 and Ratatui. It runs standalone or as a herdr workspace tab.

- `src/main.rs`: CLI parsing, workspace resolution, and herdr launching.
- `src/panel/`: application state (`mod.rs`: the `App`, commands) and its behaviour by topic: `event_loop.rs` (startup, the terminal set up and restored, input, `step`), `layout.rs` (where editor groups sit), `keys.rs`, `mouse.rs`, `tabs.rs`, `qdiff.rs`, `find.rs`, `search.rs`, `quick.rs`, `rename.rs`, `sidebar.rs`, `gitfs.rs`; its tests in `tests/` (`mod.rs` shared helpers, a file per topic).
- `src/ui/` (`mod.rs`; `text.rs` the editor body, `diffs.rs`, `panels.rs` the terminal, Outline and previews, `sidebar.rs` the side bar's lists, `popups.rs` find, Quick Open and prompts, `graphics.rs` pictures: Kitty or half-blocks, `blocks.rs` block boundaries (`termcode.blocks.style`); kept free of drawing for tests: `decor.rs` indent rainbow, guides, gutter marks and scrollbar geometry, `minimap.rs` the minimap's geometry and colours), `src/editor/` (`mod.rs` the buffer, its edits, undo and movement; `highlight.rs` syntax highlighting; `semantic.rs` its fixes so VS Code themes colour code as VS Code does: scope aliases, C/C++ semantic tokens; `backup.rs` hot-exit backups; `find.rs` find; `text.rs` line, width and word helpers): rendering and editing.
- `src/nav/`: Go to Definition, Peek and Find All References without an index (`mod.rs` the lookup: the buffer, then one `rg`; `goto.rs` the commands, keys and what they draw: the peek, the jump flash, the Ctrl+hover link; `hover.rs` the hover card: a function's docs or a problem's messages; `symbols.rs` document symbols for Go to Symbol (`@`) and the breadcrumbs).
- `src/media/`: pictures, PDFs and 3D models in an editor tab (`mod.rs` its state, jobs and input), `pdf.rs` a PDF through poppler's tools and as a document, `draw.rs` the tab drawn, `stl.rs` STL parsing and the software rasterizer, `thumb.rs` the picture card shown while the pointer rests on an image.
- `src/look/`: a file shown other than as its text (`panel::other_look`'s `preview:`, `patch:`, `usage:`, `log:` tabs; `Shows::Elf`, `Shows::Size`): `markdown.rs` the Markdown preview (also GitHub READMEs), `patch.rs` a patch as a diff, `log.rs` a log file's log look, `size.rs` an ELF's size and a linker map's memory usage, `elf.rs` readelf's report.
- `src/ext/`: the view subsystem (DSA-like). `mod.rs`: `Ops` (a driver's ops table), `DRIVERS` (in-tree: Programmer, GitHub, the + view), dispatch the frame calls; `process.rs`: extensions (programs filling slots over JSON-RPC on stdio; `api::host` serves them); `manifest.rs`: an extension's `termcode-extension.json` read and checked, where extensions are installed; `manager.rs`: the + view (install, on/off, remove); `install.rs`: `termcode ext`. A built-in view adds an `OPS` const and an entry in `DRIVERS`, never a special case in the frame. Guides: doc/extensions.md, skills/termcode-extension/SKILL.md, examples/extension/ (small), extensions/xcomm/ (the Serial view, out of tree: its own crate on the xcomm crate, built by its manifest at install; it serves the API's `serial.*`).
- `src/programmer/`: the Programmer view, a built-in driver (`mod.rs` its state and `OPS`, the jobs run and finished, the Serial Console, its page's input; `cli.rs` the tools run with their output read, STM32_Programmer_CLI found and its arguments; `arduino.rs` arduino-cli's boards and sketches; `idf.rs` ESP-IDF's `idf.py`; `serial.rs` a serial port read on a thread; `draw.rs` its side bar, pages, job card and log; `tests.rs`).
- `src/api/`: termcode's API (`mod.rs` the socket, its clients and waits; `methods.rs` the JSON-RPC methods; `mcp.rs` `termcode mcp`), doc/api.md.
- `src/term.rs`: the integrated terminals; `src/github/` (`mod.rs` its state, fetching, actions and input; `gh.rs` the remote, `gh` run and its JSON read into the view's data; `draw.rs`; `page/mod.rs` a repository's page, `page/about.rs` its ABOUT and INSIGHTS lines and traffic charts): the GitHub view.
- `src/git/`: Git. The backend never draws (`mod.rs` status and stage writes, `ops/mod.rs` history, refs, stash, remotes, hunks, blame (`ops/exec.rs` how they run git: modes, caps, errors, the Git Output log, cancel; tests in `ops/tests.rs`), `graph.rs` History lanes, `trust.rs` repository trust); its UI: `actions.rs` (the operation runner, the Git: commands, pickers, status bar items), `edit.rs` (`termcode git-editor`), `pager.rs` (`termcode pager`). `src/scm/`: the Source Control view (`mod.rs` its state, git work and input, `draw.rs` its drawing), `commit.rs` its commit dialog, its UI tests in `ui_tests.rs`.
- `src/parse.rs`: pure parsers; `src/settings/` (`mod.rs` settings.json, `dialog/` the Settings dialog: `mod.rs` its state and input, `fields.rs` the settings it lists and the settings.json template, `draw.rs` its drawing; `fonts.rs` Settings › Fonts), `src/theme/` (`mod.rs` the palette, token colours and UI icon sets, `file_icons.rs` the Explorer's file icons, `depth.rs` colours fitted to the terminal's colour depth), `src/session.rs`: configuration, appearance, and persistence.
- `src/font/`: `termcode font` (`mod.rs` the CLI: fonts installed, listed, removed and set, fontconfig's monospace fonts; `terminal.rs` the terminal's config, Ghostty or kitty: which terminal this is, its font and size, a change written and reloaded; `tests.rs`); Settings › Fonts uses both.
- `src/lint/`: problems, as VS Code's squiggles (`mod.rs` their state, the check after a typing pause, shellcheck and Rust's syntax; `c.rs` C/C++: the compiler and flags a file is checked with, its messages read; `cargo.rs` `cargo check` on save; `tests.rs`).
- `assets/`: embedded themes, icon data, and upstream licenses.
- `examples/gen_seti.rs`: icon-data generator; `herdr-plugin.toml`: plugin integration.

Tests live beside implementation in `src/`; `target/` contains ignored build output.

## Build, Test, and Development Commands

- `cargo check -j2`: type-check without producing the executable.
- `cargo build -j2`: build the debug binary.
- `cargo test -j2`: run the standard test suite.
- `cargo test -j2 parse::tests`: run a focused module's tests.
- `cargo run -- .`: open this repository in an interactive terminal.
- `cargo run -- --tab .`: open a herdr workspace tab.
- `README.md` is for both: blocks between `<!-- dev -->` and `<!-- /dev -->` (and table rows ending `<!--dev-->`) are for building termcode; `<!-- user` ... `user -->` blocks are for people who install it. `scripts/user-readme.sh` writes the installed copy.
- `scripts/deb.sh`: build the static amd64 and arm64 `.deb`s (no build-machine paths in the binary).
- Changes worth telling users go under the next version in `CHANGELOG.md`. Version `X.Y.Z`: X for a new feature or a huge change (a new view in the side bar, a new kind of page), Y for a change to a pane or view (the minimap, quick keys), Z for bug fixes. A release bumps only the largest kind it holds, the lower numbers back to 0 (1.4.2 with a fix and a minimap change: 1.5.0).
- CI and releases build with the Rust pinned as `RUSTUP_TOOLCHAIN` in `.github/workflows/ci.yml` and `release.yml` (1.97.1, as here; a release checks they agree); bump them together, on purpose, after `cargo clippy --all-targets -- -D warnings` passes with the new one. `rust-version` in `Cargo.toml` (1.93) is checked by ci.yml's `msrv` job.
- Release: date that `CHANGELOG.md` section, bump the version in `Cargo.toml` and `herdr-plugin.toml`, then push a `vX.Y.Z` tag on main; see "Releases" below.
- `cargo install --path . --root ~/.local -j2`: install locally; then `herdr plugin link "$PWD"` registers the plugin. Keep `~/.local/bin` on `PATH`.

Check `free -m` before builds; adjust concurrency to available memory. Git and ripgrep (`rg`) support repository operations and search.

## Releases

`.github/workflows/ci.yml` checks every push to main and every pull request (lint, tests, the
package as crates.io would get it, `rust-version`), with read-only permissions and no
secrets. `.github/workflows/release.yml` runs on a `v*` tag: those checks, the tag against
`Cargo.toml`, `herdr-plugin.toml` and `CHANGELOG.md`, a check that the `crates-io` environment
requires a reviewer, the `.deb`s (built, installed and run on Debian and Ubuntu), then
`cargo publish` once the owner approves, then the GitHub Release (that version's CHANGELOG
section and the `.deb`s). Actions are pinned by commit SHA;
Dependabot (`.github/dependabot.yml`) proposes their updates once a month. A release refuses a
`.cargo/config*` or a `rust-toolchain*` file in the repository: they would run beside the
token. From the Actions tab, release.yml only checks and builds; it never publishes.

crates.io: the publish job uses Trusted Publishing: `rust-lang/crates-io-auth-action` trades
GitHub's OIDC token for a crates.io token that lasts 30 minutes and is revoked when the job
ends. crates.io trusts only what the crate's configuration names (crates.io, termcode,
Settings, Trusted Publishing, GitHub):

    Repository owner   JonasAtelier
    Repository name    termcode
    Workflow filename  release.yml
    Environment        crates-io

Renaming the workflow file or the environment breaks publishing until the configuration
follows. The `crates-io` environment is what makes a person approve; it was made once with
(the owner as reviewer, only `v*` tags may use it):

    gh api -X PUT repos/JonasAtelier/termcode/environments/crates-io --input - <<EOF
    {"reviewers": [{"type": "User", "id": $(gh api user -q .id)}],
     "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
    EOF
    gh api -X POST repos/JonasAtelier/termcode/environments/crates-io/deployment-branch-policies \
      -f name='v*' -f type=tag

The first version on crates.io (1.2.0) went out with a token, as Trusted Publishing is set in
a crate's settings and the crate must exist: a token for `termcode` only (`publish-new`,
`publish-update`), kept as the environment secret `CARGO_REGISTRY_TOKEN` for that release.
Then the configuration above was added on crates.io, the secret deleted, the token revoked,
and "require Trusted Publishing" turned on: no token can publish termcode any more. The
publish job's "stored token" step still uses such a secret if one is ever set again.

## Coding Style & Naming Conventions

Use four-space indentation, `snake_case` functions/modules, `PascalCase` types, and `SCREAMING_SNAKE_CASE` constants. Match surrounding formatting; avoid unrelated reformatting. Rustfmt and Clippy are available through `cargo fmt` and `cargo clippy`; no repository-specific configuration is present. Keep parsers free of I/O and retain upstream asset licenses.

## Testing Guidelines

Use Rust's built-in `#[test]` functions inside `#[cfg(test)] mod tests`, with descriptive `snake_case` names. Add behavioral regression tests for fixes; use temporary repositories for Git mutations. No numeric coverage threshold is configured. Ignored performance tests require explicit selection and their documented environment variables. Manually verify terminal interaction changes, including input, rendering, and terminal restoration on exit.

## Commit & Pull Request Guidelines

Follow the history's `<area>: <short imperative summary>` convention (`term:`, `pager:`, `ui:`, `fix:`). Explain changed behavior in concise body bullets and include actual test results. Keep changes focused. PRs should describe the problem, link relevant issues, list verification, and attach terminal screenshots for visible UI changes. Update `README.md` when commands, settings, or keybindings change.
