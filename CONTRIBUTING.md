# Contributing to Paper Plane

Thank you for helping. This file tells how to propose a change; how to build
Paper Plane is in the [README](README.md).

The repository is [vitlav/paper-plane](https://github.com/vitlav/paper-plane).
Pull requests go to the main branch `main`; the
maintainer reviews them, tests the application on a test stand and builds the
releases.

## Before you start

- Search the [issues](https://github.com/vitlav/paper-plane/issues) and the
  pull requests: someone may already work on it.
- For a bigger change, open an issue first and tell what you plan.
- Translations are made on [Weblate](https://hosted.weblate.org/engage/paper-plane),
  not in pull requests; new translatable strings must be in `po/POTFILES.in`
  (`build-aux/check-packaging.py` checks it).

## Style

- **Rust**: `cargo +nightly fmt --all` (the configuration is `.rustfmt.toml`;
  `nix develop` provides a nightly rustfmt and accepts `+nightly`)
  and no `clippy` warnings: the Meson test `clippy` runs it with `-D warnings`.
  The CI job `Rustfmt` checks the format. Follow the style of the code around
  you, and do not `unwrap()` what TDLib or the user can make fail: a panic in
  a callback aborts the application.
- **UI**: Blueprint (`.blp`) files in `data/resources/ui` and `src/ui`, 4
  spaces (`.editorconfig`). Do not use a property or a widget that is newer
  than the minimums of `meson.build` without a version check
  (`build-aux/validate-ui.py` is part of the Meson tests).
- **Commits**: [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0),
  in English: `type(scope): Description`, with the description capitalised.
  Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`,
  `chore`, `style`. The release notes are made from `feat`, `fix` and `perf`,
  so write their subjects for users. One logical change per commit; do not
  mix a fix with reformatting. Explain why in the body. The CI job `Check
  Commit Style` checks the subjects. Do not add `Co-Authored-By` lines that
  you cannot stand behind.
- **Dependencies** that the Rust code needs go to `Cargo.toml` and
  `Cargo.lock`; do not raise the minimum versions of GLib, GTK and
  libadwaita (those of ALT p11, see the README) for one feature.

## A test for every fix

A fix comes with a test that fails without it; a feature comes with a test of
its behaviour. Choose the lowest level that can show the bug:

1. a **unit test** (`#[test]` next to the code, `cargo test`);
2. a **GTK check** (a unit test that builds a widget; it needs a display and
   is skipped without one, or fails when `PAPER_PLANE_REQUIRE_DISPLAY=1`);
3. an **end-to-end test**: the application runs for real with a fake
   `libtdjson` and a scenario (`tests/e2e/scenarios/*.json`), see
   [tests/e2e/README.md](tests/e2e/README.md).

`tests/COVERAGE.md` lists what is tested by what; add your test to the table
(`tests/check_coverage.py` checks it), and when the behaviour can be broken by
a small change of the code, add a mutation to `tests/mutations.py`.

## Running the tests

With the Devel build (`-Dprofile=development`, see the README for the
libraries), under a display and a D-Bus session:

```shell
meson setup _build -Dprofile=development -Dprefix=$PWD/_inst
meson install -C _build
glib-compile-schemas _inst/share/glib-2.0/schemas

# clippy, the unit and GTK tests, the UI checks
GDK_BACKEND=x11 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 GTK_A11Y=none PAPER_PLANE_REQUIRE_DISPLAY=1 \
  dbus-run-session -- xvfb-run -a -s "-screen 0 1280x800x24" \
  meson test -C _build --print-errorlogs --num-processes 1

# the checks of the packaging files (doap, Flatpak manifest, CI, minimums)
meson test -C _build --setup packaging --suite packaging --print-errorlogs
```

The end-to-end tests (`tests/e2e/run.py`, the fake `libtdjson`) are run as
described in [tests/e2e/README.md](tests/e2e/README.md); `build-aux/e2e.sh`
builds, installs and runs them under Xvfb in one go
(`build-aux/e2e.sh -k <name>` for some of them).

## Analysis

`build-aux/analyze.sh` runs the static analysis and the sanitizers; CI runs
them once a week (the job `Analysis`) and on request:

```shell
build-aux/analyze.sh clippy      # clippy with pedantic and nursery, a report
build-aux/analyze.sh panics      # unwrap, expect, indexing, panics, a report
build-aux/analyze.sh audit       # cargo audit of Cargo.lock
build-aux/analyze.sh asan-unit   # unit and GTK tests under AddressSanitizer
build-aux/analyze.sh glib-e2e    # the end-to-end tests with G_DEBUG=fatal-criticals
```

The variables and the other runs are described at the top of the script.

## Pull requests

- Rebase on `next`; a pull request has no merge commits.
- Fill in the checklist of the pull request template. For a change of the
  interface, attach screenshots before and after (the end-to-end tests make
  them: `auto-screenshot`).
- Review remarks are fixed in the commits they concern (amend and
  force-push), not by extra "fix review" commits.

## Releases

Done by the maintainer, with `build-aux/release.sh VERSION` (`--dry-run` shows
what it does): it raises the version in `meson.build`, `Cargo.toml` and
`Cargo.lock`, adds the `<release>` to the metainfo from the Conventional
Commits since the last tag, checks `po/POTFILES.in` and the translations, and
makes the branch `release/vVERSION` for a pull request. After its merge,
`build-aux/release.sh --tag VERSION` does the rest with no git remote needed:
it signs the tag `vVERSION` on `main` and pushes it, waits for CI, signs the
tarball of the draft release and uploads the signature (with `gh`), sets the
release notes of the draft as Markdown, and asks whether to publish the draft.
If the tag is already there, the same command finishes the release: it signs
the draft again and offers to publish it. CI builds the source tarball with the
vendored crates and the Flatpak bundle of `app.drey.PaperPlane`
(`build-aux/app.drey.PaperPlane.json`, the default profile, while pull
requests and `main` build the Devel one) and drafts the GitHub Release, which
the maintainer publishes.
