# OmniShell Specification

## Overview
OmniShell is a pure-Win32 Rust workspace for window management, system tools, and display control.

## Architecture
- Workspace with 20 crates
- Hub-based UI with server components
- Win32 native GUI
- CLI subcommands for system control

## Features
- Display control (brightness, Kelvin)
- Window management (pin, roll, resize, workspaces)
- System tools (task manager, files explorer, search)
- Tray worker with hotkeys
- Keep-awake mode
- Night light

## Build
- Release build: 18/18 binaries, 6.20 MB total
- 60 tests passed, 0 failed