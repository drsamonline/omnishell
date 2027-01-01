# OmniShell Architecture

## Project Structure
- `omnishell/Cargo.toml`: workspace root
- `omnishell/crates/`: 20 individual crates
- `omnishell/src/`: source code (hub, UI, Win32)
- `omnishell/dist/`: built binaries (gitignored)
- `omnishell/dist/tools/`: additional tool binaries

## Crates Overview
- `omnishell-core`: core utilities (config, archive, calc, search, theme, panic)
- `omnishell-display`: display control (Kelvin, brightness)
- `omnishell-winmgr`: window management
- `omnishell-tray`: system tray with hotkeys
- `omnishell-files`: file explorer functionality
- `omnishell-search`: search popup utility
- `omnishell-taskmgr`: task manager
- `omnishell-ui`: hub UI components
- `omnishell-audio`: audio controls
- `omnishell-calc`: calculator expression evaluator
- `omnishell-capture`: screen capture
- `omnishell-photo`: photo viewer
- `omnishell-radial`: radial menu launcher
- `omnishell-workspaces`: workspace management
- `omnishell-launcher`: app launcher
- `omnishell-wallpaper`: wallpaper setter
- `omnishell-notepad`: text editor
- `omnishell-panic`: panic handler

## UI Architecture
- Hub window with tabs for each feature
- Standalone binary mode (--tray flag)
- CLI status and control commands

## Build System
- PowerShell build script: scripts/build-dist.ps1
- Stages: test, release build, stage dist/, optional UPX compression, smoke tests