# OmniShell

<!-- visual:start -->
<p align="center">
  <img src="assets/readme/card.svg" alt="omnishell: Pure-Win32 card-based control hub for the modular native Windows utility suite" width="100%">
</p>
<!-- visual:end -->

Pure-Win32 Rust workspace for window management, system tools and display
control on 64-bit Windows. A card-based hub window carries the UI, and each
tool is its own crate in the workspace.

## Tools

- Display control: brightness and colour temperature
- Window management: pin, roll, resize, workspaces
- System tools: task manager, file explorer, search
- Tray worker with hotkeys, keep-awake mode, night light

## Build

```
cargo build --release
cargo test --workspace
```

The full specification is in `docs/SPEC.md` and the crate layout in
`docs/ARCHITECTURE.md`.