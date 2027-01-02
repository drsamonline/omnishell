# OmniShell

<!-- visual:start -->
<p align="center">
  <img src="assets/readme/card.svg" alt="omnishell: Pure-Win32 card-based control hub for the modular native Windows utility suite" width="100%">
</p>
<!-- visual:end -->

**Page:** https://drsamonline.github.io/omnishell/


[![licence](https://img.shields.io/badge/licence-MIT-blue)](LICENSE) [![rust](https://img.shields.io/badge/rust-2021-orange)](Cargo.toml) [![platform](https://img.shields.io/badge/platform-windows%2010%20%2F%2011-lightgrey)](#build) [![crates](https://img.shields.io/badge/workspace-20%20crates-informational)](#tools) [![tests](https://img.shields.io/badge/tests-60%20passing-brightgreen)](#build)

A pure-Win32 Rust workspace for window management, system tools and display
control on 64-bit Windows. One card-based hub window, 18 small native tools,
no Electron and no runtime to install.

## Tools

| Crate | What it does |
|---|---|
| `omnishell` | Card-based hub window, settings and launcher |
| `omnishell-display` | Monitor brightness and colour temperature |
| `omnishell-wallpaper` | Wallpaper set and rotate |
| `omnishell-capture` | Screen capture |
| `omnishell-photo` | Image viewer and quick edits |
| `omnishell-audio` | Volume and output device control |
| `omnishell-winmgr` | Pin, roll up and resize windows |
| `omnishell-workspaces` | Virtual desktops and window sets |
| `omnishell-files` | File explorer with tree and panes |
| `omnishell-taskmgr` | Running processes and resource use |
| `omnishell-notepad` | Plain-text scratchpad |
| `omnishell-calc` | Calculator |
| `omnishell-swazz` | Small utility widgets |
| `omnishell-search` | File and text search index |
| `omnishell-launcher` | Alt+Space application launcher |
| `omnishell-radial` | Radial menu |
| `omnishell-panic` | Panic key: hide everything at once |
| `omnishell-tray` | Tray worker with global hotkeys |

## Build

```
cargo check --workspace
cargo test --workspace
cargo build --release
```

`scripts/build-dist.ps1` builds all 18 binaries and runs the tests.

**Tests:** 67 passed — `cargo test`, run in CI.

## Docs

| File | Contents |
|---|---|
| [`docs/SPEC.md`](docs/SPEC.md) | Specification and feature list |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crate layout and hub design |
| [`docs/FINAL-REPORT.md`](docs/FINAL-REPORT.md) | Phase 6 status and next steps |
| [`docs/FOLLOWUPS.md`](docs/FOLLOWUPS.md) | Open follow-ups |
| [`docs/SESSION-STATE.md`](docs/SESSION-STATE.md) | Working notes from the last session |

## Licence

MIT. © 2026 Dr Sohil Momin.

---

## Support

**Sponsor:** [GitHub Sponsors](https://github.com/sponsors/drsamonline) · [Ko-fi](https://ko-fi.com/matneo) · [PayPal](https://paypal.me/drsohilmomin?locale.x=en_GB&country.x=IN) · [books](https://www.amazon.com/stores/author/B08ZT331LY/allbooks) · UPI `drsohilboi@ybl` — free, offline, no account

Nothing is gated behind it: no accounts, no tracking.
