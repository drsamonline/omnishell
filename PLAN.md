# PLAN — omnishell

Audit run on 2027-01-02 against the repository at that date.

## State

| Check | Result |
|---|---|
| Version | 0.2.0 |
| Licence | MIT |
| CI (cargo check + cargo test) | passing |
| Unit tests | 67 |
| Source | 89 files, 38575 lines |
| README card, badges, support block | yes |

## Fixes

- 107 `.unwrap()` calls in the source, 23 of them in `crates/omnishell-search/src/mft_index.rs`. Replace with handled errors so a bad file or a missing API cannot panic the app.
- Done 2027-01-02: CHANGELOG.md added.

## Improvements

- Add a real window screenshot beside the drawn README card.
- Publish a release binary from CI as a workflow artifact.
- Keep `SPEC.md` and the README in step when a feature changes.

## Release

- Tag `v0.2.0` with the notes from this audit.
