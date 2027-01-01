# OmniShell Follow-up Ideas

## High Priority
1. **Install UPX and rebuild** - Compress the 18 binaries to reduce size (currently 6.20 MB uncompressed). Script warns if UPX not found.
2. **Clean legacy unused source** - Review and optionally delete stale source in src/core/, src/services/, src/win32/ that is no longer needed in v2.

## Medium Priority
3. **Add more CLI subcommands** - Extend the CLI in src/main.rs with additional utility commands (file operations, system info, etc.).
4. **Enhance hub UI** - Add more tabs or settings to the Hub window (currently has Files, Search, TaskMgr, WinMgr, Display tabs).
5. **Add unit tests** - Write tests for core utilities (config, archive, calc, search, theme).

## Low Priority
6. **Add about box** - Add an "About" dialog to the Hub window.
7. **Internationalization** - Add support for multiple languages.
8. **Plugin system** - Allow third-party crates to register additional features.

## Deprioritized
9. **Dark mode** - Add dark theme support (currently uses WinRust style).
10. **Analytics** - Add usage tracking (not aligned with privacy focus).