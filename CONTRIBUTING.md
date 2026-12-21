# Contributing to DropLink

Thanks for helping. Bug reports, fixes and translations are all welcome.

## Before you start

- **Bugs:** open an issue with the platform, the app version and the steps to reproduce.
  Logs help.
- **Features and large changes:** open an issue first, so we can agree on the approach before
  you write the code.
- **Security problems:** do not open a public issue. Follow [SECURITY.md](SECURITY.md).

## Making a change

1. Fork the repository and create a branch named `<platform>/<kind>/<slug>`:
   - `platform`: `ios`, `mac`, `windows`, `linux`, `android`, `web`, `relay` or `core`, after
     the platform the change mainly affects;
   - `kind`: `feat`, `fix`, `refactor`, `perf` or `chore`;
   - `slug`: a short kebab-case name, for example `android/fix/share-sheet-crash`.
2. Keep one change per pull request. A change that needs `core/`, `web/` and an app together
   belongs in a single pull request.
3. Run the core tests if you touched `core/`:

   ```bash
   cd core && cargo test --features local-network
   ```

4. Open the pull request against `main` and describe what changes for the user and how you
   tested it.

The pull request CI runs the core tests. Full builds of every platform run on `main`.

## Things to know

- Prefer the smallest change that works. A deleted line is worth more than a new helper.
- The FFI declarations are written by hand. A new `droplink_*` function in the core must also
  be declared in `ios/include/DropLinkCore.h`,
  `core/src/jni_glue.rs` and `JniCoreBridge.kt`.
- `desktop/` holds the desktop app for macOS, Windows and Linux.
- [CLAUDE.md](CLAUDE.md) describes the architecture and the gotchas. It is written for coding
  agents, and works just as well for people.

## License

By contributing you agree that your contribution is licensed under the
[Apache License 2.0](LICENSE), like the rest of the project.
