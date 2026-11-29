[github-license-mit]: https://github.com/FedericoBruzzone/tdlib-rs/blob/main/LICENSE-MIT
[github-license-apache]: https://github.com/FedericoBruzzone/tdlib-rs/blob/main/LICENSE-APACHE

# tdlib-rs

[![Latest version](https://img.shields.io/crates/v/tdlib_rs.svg)](https://crates.io/crates/tdlib_rs)
[![Documentation](https://docs.rs/tdlib-rs/badge.svg)](https://docs.rs/tdlib-rs/latest/tdlib_rs/)
[![CI Linux](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-linux.yml/badge.svg)](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-linux.yml)
[![CI Windows](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-windows.yml/badge.svg)](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-windows.yml)
[![CI macOS](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-macos.yml/badge.svg)](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/ci-macos.yml)
<!-- [![CD](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/cd.yml/badge.svg)](https://github.com/FedericoBruzzone/tdlib-rs/actions/workflows/cd.yml) -->
[![downloads](https://img.shields.io/crates/d/tdlib_rs)](https://crates.io/crates/tdlib_rs)
![license](https://img.shields.io/crates/l/tdlib_rs)

A Rust wrapper around the Telegram Database library. It includes a generator to automatically generate the types and functions from the TDLib's [Type Language](https://core.telegram.org/mtproto/TL) file.

## Why this fork?

This is an improved version of the [tdlib-rs](https://github.com/paper-plane-developers/tdlib-rs) library, with the following additional features:

1. It is cross-platform, it works on Windows, Linux and MacOS.
2. Not required `tdlib` to be compiled and installed on the system.
3. Not required `pkg-config` to build the library and associated exported variables.
4. Four different ways to build the library:
    - `download-tdlib`: download the precompiled library from the GitHub releases.
    - `local-tdlib`: use the `tdlib` installed on the system.
    - `pkg-config`: use the `pkg-config` to build the library.
    - `static`: statically link `tdjson` (to be used with `download-tdlib` or `local-tdlib`).
5. It is possible to download the `tdlib` library from the GitHub releases.

## Information

We provide a precompiled version of the library for the supported platforms:

- Linux (x86_64)
- Linux (arm64)
- macOS Intel (x86_64)
- macOS Apple Silicon (arm64)
- Windows (x86_64)
- Windows (arm64)

We compile it in the CI and we upload the artifacts to the GitHub releases, so we can download it and use to build this library.

It's mainly created for using it in the [tgt](https://github.com/FedericoBruzzone/tgt) client, but it should work also for any other Rust project.

Current supported TDLib version: [1.8.71](https://github.com/tdlib/td/commit/f10611ee1f03f91ddae8185483a1ccfd3d664668).

## Cargo features

Please see the documentation of the module `build` for more information about the features [here](https://docs.rs/tdlib-rs/latest/tdlib_rs/build/index.html).
It functions that you can use to build the library in different ways.

### download-tdlib

If you don't want to compile and intall the `tdlib` on your system manually, you should enable the `download-tdlib` feature in the `Cargo.toml` file:

```toml
[dependencies]
tdlib = { version = "...", features = [ "download-tdlib" ] }

[build-dependencies]
tdlib = { version = "...", features = [ "download-tdlib" ] }
```

```rust
// build.rs
fn main() {
    tdlib_rs::build::build(None);
}
```

The prebuilt TDLib of `download-tdlib` is always the version above, with its bundled `tl/api.tl`.
It is downloaded from `https://github.com/FedericoBruzzone/tdlib-rs/releases/download/v<crate version>/`;
set the `TDLIB_RS_DOWNLOAD_URL` environment variable to another base URL of the same layout
(for example the releases of a fork) to download the archives from there.
If your code needs another TDLib version, build it from source and use `local-tdlib` or `pkg-config`,
which generate the API from the schema of that TDLib.
With `download-tdlib` the build warns if `TDLIB_RS_TL_FILE` overrides the schema, as it then does not match the downloaded library.

### local-tdlib

`local-tdlib` require you to have the `tdlib` compiled and installed in a prefix (for example with `cmake --install`), and the following variables exported, for example in the `.bashrc` file:

```sh
# The path to the tdlib folder
export LOCAL_TDLIB_PATH=$HOME/lib/tdlib
```

Then you can enable the `local-tdlib` feature in the `Cargo.toml` file:

```toml
[dependencies]
tdlib = { version = "...", features = [ "local-tdlib" ] }

[build-dependencies]
tdlib = { version = "...", features = [ "local-tdlib" ] }
```

```rust
// build.rs
fn main() {
    tdlib_rs::build::build(None);
}
```

The JSON interface of TDLib changes between versions, so the API is generated from the TL schema of the TDLib in `LOCAL_TDLIB_PATH`.
Its version is read from `lib/pkgconfig/tdjson.pc` (`Version`) or from `lib/cmake/Td/TdConfigVersion.cmake`,
and the schema is chosen in the same order as with `pkg-config`: the `TDLIB_RS_TL_FILE` environment variable,
the `tl_schema` variable of `tdjson.pc`, the bundled `tl/api_<version>.tl`, else the build fails.
If the version cannot be found, the bundled `tl/api.tl` is used and the build prints a warning.

### pkg-config

If you want to use the `pkg-config` to build this library, you should enable the `pkg-config` feature in the `Cargo.toml` file:

```toml
[dependencies]
tdlib = { version = "...", features = [ "pkg-config" ] }

[build-dependencies]
tdlib = { version = "...", features = [ "pkg-config" ] }
```

```rust
// build.rs
fn main() {
    tdlib_rs::build::build(None);
}
```

remember to have the `tdlib` (version 1.8.71) compiled on your system, and the following variables exported, for example in the `.bashrc` file:

```sh
# pkg-config configuration
export PKG_CONFIG_PATH=$HOME/lib/tdlib/lib/pkgconfig/:$PKG_CONFIG_PATH

# dynmic linker configuration
export LD_LIBRARY_PATH=$HOME/lib/tdlib/lib/:$LD_LIBRARY_PATH
```

The JSON interface of TDLib changes between versions, so the API is generated from the TL schema of the system `tdlib`:
the file in the `tl_schema` variable of the `tdjson` pkg-config package (`pkg-config --variable=tl_schema tdjson`), if set,
or else the bundled `tl/api_<version>.tl` for the found `tdjson` version.
The build fails if neither exists; the `TDLIB_RS_TL_FILE` environment variable overrides the schema
(`td/generate/scheme/td_api.tl` of the installed TDLib version).

### docs

This feature skip the linking of the library and only generate the code of `generated.rs`.
Is used only for testing.

### static

This feature enables static linking for `tdjson`, so the final binary does not require `tdjson` to be installed in the target system runtime.

Use it together with `download-tdlib` or `local-tdlib`:

```toml
[dependencies]
tdlib-rs = { version = "...", features = ["download-tdlib", "static"] }
```

Only TDLib (`libtd*.a`) is linked statically. OpenSSL and zlib are linked statically too when the TDLib prefix has
`libssl.a`, `libcrypto.a` and `libz.a`; otherwise the shared libraries of the system are found with `pkg-config`
(the packages `openssl` and `zlib`). The `TDLIB_RS_STATIC_DEPS` environment variable chooses the mode:
`auto` (default), `static` (the static libraries of the prefix only) or `system` (the system libraries only).

The C++ standard library of the static TDLib is found from the symbols in `libtdutils.a`: libstdc++ (`stdc++`, TDLib
built with GCC, as the prebuilt Linux TDLib) or libc++ (`c++`, TDLib built with clang and libc++, as the prebuilt macOS
TDLib); the `TDLIB_RS_CXX_STDLIB` environment variable sets it.

### build-script

The build script of a crate that calls `tdlib_rs::build::build` is linked with `tdlib-rs`, which links `tdjson`,
so the build script cannot run (nor can `cargo clippy`) without `LD_LIBRARY_PATH` set to the TDLib directory
(`local-tdlib`, `pkg-config`). Enable the `build-script` feature of `tdlib-rs` in `[build-dependencies]` only:
`tdlib-rs` is then built without the API and without linking `tdjson`, and has only the `build` module.

```toml
[dependencies]
tdlib-rs = { version = "...", features = ["local-tdlib"] }

[build-dependencies]
tdlib-rs = { version = "...", features = ["local-tdlib", "build-script"] }
```

### bots-only-api

This feature enable the generation of the functions only used by Telegram bots.

## License

This repository are licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE][github-license-apache] or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT][github-license-mit] or <http://opensource.org/licenses/MIT>)

at your option.

Please review the license file provided in the repository for more information regarding the terms and conditions of the license.

## Contact

If you have any questions, suggestions, or feedback, do not hesitate to [contact me](https://federicobruzzone.github.io/).

Mantainers:

- [FedericoBruzzone](https://github.com/FedericoBruzzone)
- [Andreal2000](https://github.com/Andreal2000)

## Credits

- [grammers](https://github.com/Lonami/grammers): the `tdlib-tl-gen` and `tdlib-tl-parser` projects are forks of the `grammers-tl-gen` and `grammers-tl-parser` projects.
- [rust-tdlib](https://github.com/aCLr/rust-tdlib): for inspiration about some client code.
- [tdlib-rs](https://github.com/paper-plane-developers/tdlib-rs): for inspiration about the generator code.

