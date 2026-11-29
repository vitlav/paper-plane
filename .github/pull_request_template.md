## What and why

<!-- What the change does, and why. Link the issue: "Fixes #123". -->

## Checklist

- [ ] The commits follow Conventional Commits (`type(scope): Description`)
- [ ] `cargo +nightly fmt --all` and clippy (`meson test clippy`) are clean
- [ ] A test for the fix or the feature is added (unit, GTK or end-to-end), and it fails without the change
- [ ] `meson test` and the packaging checks pass (see CONTRIBUTING.md)
- [ ] New translatable strings are in `po/POTFILES.in`
- [ ] No new minimum of GLib, GTK, libadwaita or TDLib, or the new API is under a version check
- [ ] For a change of the interface: screenshots before and after are attached

## Screenshots

<!-- Before / after, for a change of the interface. Remove if not needed. -->
