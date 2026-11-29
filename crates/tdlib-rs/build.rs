// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` and `tdlib-rs` projects.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
use std::env;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use tdlib_rs_gen::generate_rust_code;
use tdlib_rs_parser::parse_tl_file;
use tdlib_rs_parser::tl::Definition;

#[cfg(feature = "local-tdlib")]
#[path = "src/local_tdlib.rs"]
mod local_tdlib;

#[cfg(all(
    feature = "static",
    any(feature = "download-tdlib", feature = "local-tdlib")
))]
#[path = "src/external_libs.rs"]
mod external_libs;

/// The default base URL of the releases with the prebuilt TDLib, overridden by `TDLIB_RS_DOWNLOAD_URL`.
#[cfg(feature = "download-tdlib")]
const DEFAULT_DOWNLOAD_URL: &str = "https://github.com/FedericoBruzzone/tdlib-rs/releases/download";

#[allow(dead_code)]
#[cfg(not(any(feature = "docs", feature = "pkg-config")))]
/// The version of the TDLib library.
const TDLIB_VERSION: &str = "1.8.71";

/// Load the type language definitions from a certain file.
/// Parse errors will be printed to `stderr`, and only the
/// valid results will be returned.
fn load_tl(file: &str) -> std::io::Result<Vec<Definition>> {
    let mut file = File::open(file)?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    Ok(parse_tl_file(contents)
        .filter_map(|d| match d {
            Ok(d) => Some(d),
            Err(e) => {
                eprintln!("TL: parse error: {e:?}");
                None
            }
        })
        .collect())
}

/// Select the TL schema matching the TDLib the crate is linked with.
///
/// The JSON interface of TDLib is not stable between versions, so the
/// generated API has to match the schema of the linked library exactly.
/// The schema is chosen in the following order:
/// - the file in the `TDLIB_RS_TL_FILE` environment variable;
/// - for the system TDLib found with pkg-config or the TDLib in
///   `LOCAL_TDLIB_PATH`: the file in the `tl_schema` variable of its `tdjson`
///   pkg-config package, if the package sets it, or else the bundled
///   `tl/api_<tdjson version>.tl`;
/// - the bundled `tl/api.tl` of the TDLib version the crate is released
///   with, when TDLib is downloaded, or when the version of the TDLib in
///   `LOCAL_TDLIB_PATH` cannot be found.
fn tl_file(tdjson_version: Option<&str>, tl_schema: Option<String>) -> String {
    if let Ok(file) = env::var("TDLIB_RS_TL_FILE") {
        return file;
    }
    let Some(version) = tdjson_version else {
        #[cfg(feature = "local-tdlib")]
        println!(
            "cargo:warning=tdlib-rs: cannot find the version of the TDLib in LOCAL_TDLIB_PATH \
             (no lib/pkgconfig/tdjson.pc and no lib/cmake/Td/TdConfigVersion.cmake), \
             assuming TDLib {TDLIB_VERSION}; set TDLIB_RS_TL_FILE to the schema of that TDLib \
             if it is another version"
        );
        return "tl/api.tl".to_string();
    };
    #[cfg(feature = "pkg-config")]
    let tl_schema = tl_schema.or_else(|| {
        pkg_config::get_variable("tdjson", "tl_schema")
            .ok()
            .filter(|file| !file.is_empty())
    });
    if let Some(file) = tl_schema {
        if !Path::new(&file).exists() {
            panic!(
                "The TL schema {file} of TDLib {version} from the tl_schema \
                 variable of the tdjson pkg-config package does not exist"
            );
        }
        return file;
    }
    let file = format!("tl/api_{version}.tl");
    if !Path::new(&file).exists() {
        panic!(
            "No TL schema for TDLib {version}: the tdjson pkg-config package \
             has no tl_schema variable and {file} is not bundled; set \
             TDLIB_RS_TL_FILE to td/generate/scheme/td_api.tl of that TDLib version"
        );
    }
    file
}

#[cfg(feature = "local-tdlib")]
/// Copy all files from a directory to another.
fn copy_dir_all(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::create_dir_all(&dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_all(entry.path(), dst.as_ref().join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), dst.as_ref().join(entry.file_name()))?;
        }
    }
    Ok(())
}

#[cfg(feature = "local-tdlib")]
/// Copy all the tdlib folder find in the LOCAL_TDLIB_PATH environment variable to the OUT_DIR/tdlib folder
fn copy_local_tdlib() {
    match env::var("LOCAL_TDLIB_PATH") {
        Ok(tdlib_path) => {
            let out_dir = env::var("OUT_DIR").unwrap();
            let prefix = format!("{out_dir}/tdlib");
            copy_dir_all(Path::new(&tdlib_path), Path::new(&prefix)).unwrap();
        }
        Err(_) => {
            panic!("The LOCAL_TDLIB_PATH env variable must be set to the path of the tdlib folder");
        }
    };
}

#[cfg(any(feature = "download-tdlib", feature = "local-tdlib"))]
/// Build the project using the generic build configuration.
/// The current supported platforms are:
/// - Android x86_64
/// - Android aarch64
/// - Linux x86_64
/// - Linux aarch64
/// - Windows x86_64
/// - Windows aarch64
/// - MacOS x86_64
/// - MacOS aarch64
#[allow(unused_variables)]
fn generic_build(lib_version: &str) {
    let out_dir = env::var("OUT_DIR").unwrap();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let prefix = format!("{out_dir}/tdlib");
    let include_dir = format!("{prefix}/include");
    let lib_dir = format!("{prefix}/lib");
    #[cfg(not(feature = "static"))]
    let dynamic_lib_path = match target_os.as_str() {
        "android" => format!("{lib_dir}/libtdjson.so"),
        "linux" => format!("{lib_dir}/libtdjson.so.{lib_version}"),
        "macos" => format!("{lib_dir}/libtdjson.{lib_version}.dylib"),
        "windows" => format!(r"{lib_dir}\tdjson.lib"),
        _ => panic!("Unsupported target OS: {target_os}"),
    };

    #[cfg(feature = "static")]
    let static_libs = [
        "tdactor",
        "tdapi",
        "tdclient",
        "tdcore",
        "tddb",
        "tde2e",
        "tdjson_private",
        "tdjson_static",
        "tdmtproto",
        "tdnet",
        "tdsqlite",
        "tdutils",
    ];

    #[cfg(feature = "static")]
    let all_static_libs: Vec<String> = static_libs.iter().map(|name| name.to_string()).collect();

    #[cfg(feature = "static")]
    let missing_static_libs: Vec<String> = all_static_libs
        .iter()
        .filter_map(|name| {
            let path = if target_os == "windows" {
                format!(r"{lib_dir}\{name}.lib")
            } else {
                format!("{lib_dir}/lib{name}.a")
            };

            if std::path::PathBuf::from(path.clone()).exists() {
                None
            } else {
                Some(path)
            }
        })
        .collect();

    #[cfg(feature = "static")]
    if !missing_static_libs.is_empty() {
        panic!(
            "required TDLib static libraries not found: {}",
            missing_static_libs.join(", ")
        );
    }

    #[cfg(not(feature = "static"))]
    if !std::path::PathBuf::from(dynamic_lib_path.clone()).exists() {
        panic!("tdjson shared library not found at {dynamic_lib_path}");
    }

    #[cfg(not(feature = "static"))]
    if target_os == "windows" {
        let bin_dir = format!(r"{prefix}\bin");
        println!("cargo:rustc-link-search=native={bin_dir}");
    }

    println!("cargo:rustc-link-search=native={lib_dir}");
    println!("cargo:include={include_dir}");
    #[cfg(feature = "static")]
    for link_name in &all_static_libs {
        println!("cargo:rustc-link-lib=static={link_name}");
    }
    #[cfg(feature = "static")]
    external_libs::link(&target_os, &lib_dir);
    #[cfg(feature = "static")]
    {
        // Link C++ standard library for static tdlib
        if target_os == "linux" || target_os == "macos" {
            for name in external_libs::cxx_stdlib(&target_os, &lib_dir) {
                println!("cargo:rustc-link-lib={name}");
            }
        } else if target_os == "android" {
            println!("cargo:rustc-link-lib=static=c++_static");
        } else if target_os == "windows" {
            // Windows system libraries required by TDLib
            println!("cargo:rustc-link-lib=psapi");
            println!("cargo:rustc-link-lib=Normaliz");
            println!("cargo:rustc-link-lib=Crypt32");
            // AcceptEx of td::ServerSocketFd
            println!("cargo:rustc-link-lib=Mswsock");
            println!("cargo:rustc-link-lib=advapi32");
            println!("cargo:rustc-link-lib=user32");
        } else {
            panic!("Unsupported target OS: {target_os}");
        }
    }
    #[cfg(not(feature = "static"))]
    println!("cargo:rustc-link-lib=dylib=tdjson");
    #[cfg(not(feature = "static"))]
    println!("cargo:rustc-link-arg=-Wl,-rpath,{lib_dir}");
}

#[cfg(feature = "download-tdlib")]
fn download_tdlib() {
    let base_url =
        env::var("TDLIB_RS_DOWNLOAD_URL").unwrap_or_else(|_| DEFAULT_DOWNLOAD_URL.to_string());
    let base_url = base_url.trim_end_matches('/');
    let url = format!(
        "{}/v{}/tdlib-{}-{}-{}.zip",
        base_url,
        env!("CARGO_PKG_VERSION"),
        TDLIB_VERSION,
        std::env::var("CARGO_CFG_TARGET_OS").unwrap(),
        std::env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
    );

    let out_dir = env::var("OUT_DIR").unwrap();
    let tdlib_dir = format!("{}/tdlib", out_dir);
    let zip_path = format!("{}.zip", tdlib_dir);

    // Download a prebuilt tdlib archive using a blocking HTTP client.
    let response = ureq::get(&url).call();

    let mut response = match response {
        Ok(response) => response,
        Err(err) => {
            panic!(
                "[{}] Failed to download file: {}\n{}\n{}",
                "Your OS or architecture may be unsupported.",
                "Please try using the `pkg-config` or `local-tdlib` features.",
                err,
                url
            )
        }
    };

    // Create a file to write to
    let mut dest = File::create(&zip_path).unwrap();
    let mut response_reader = response.body_mut().as_reader();
    std::io::copy(&mut response_reader, &mut dest).unwrap();

    let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let outpath = Path::new(&out_dir).join(&name);

        if name.ends_with('/') {
            std::fs::create_dir_all(&outpath).unwrap();
        } else {
            if let Some(p) = outpath.parent()
                && !p.exists()
            {
                std::fs::create_dir_all(p).unwrap();
            }
            let mut outfile = File::create(&outpath).unwrap();
            std::io::copy(&mut file, &mut outfile).unwrap();
        }

        // Get and set permissions
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = file.unix_mode() {
                std::fs::set_permissions(&outpath, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        }
    }

    let _ = std::fs::remove_file(&zip_path);
}

fn main() -> std::io::Result<()> {
    // The build script of a crate uses only the `build` module: no API to generate and no tdjson
    // to link, so that the build script does not need tdjson when it runs.
    if cfg!(feature = "build-script") {
        return Ok(());
    }

    #[cfg(all(feature = "docs", feature = "pkg-config"))]
    compile_error!(
        "feature \"docs\" and feature \"pkg-config\" cannot be enabled at the same time"
    );
    #[cfg(all(feature = "docs", feature = "download-tdlib"))]
    compile_error!(
        "feature \"docs\" and feature \"download-tdlib\" cannot be enabled at the same time"
    );
    #[cfg(all(feature = "pkg-config", feature = "download-tdlib"))]
    compile_error!(
        "feature \"pkg-config\" and feature \"download-tdlib\" cannot be enabled at the same time"
    );
    #[cfg(all(feature = "static", feature = "pkg-config"))]
    compile_error!(
        "feature \"static\" and feature \"pkg-config\" cannot be enabled at the same time"
    );

    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "download-tdlib")]
    println!("cargo:rerun-if-env-changed=TDLIB_RS_DOWNLOAD_URL");

    #[cfg(feature = "local-tdlib")]
    println!("cargo:rerun-if-env-changed=LOCAL_TDLIB_PATH");

    // It requires the following variables to be set:
    // - export PKG_CONFIG_PATH=$HOME/lib/tdlib/lib/pkgconfig/:$PKG_CONFIG_PATH
    // - export LD_LIBRARY_PATH=$HOME/lib/tdlib/lib/:$LD_LIBRARY_PATH
    #[cfg(feature = "pkg-config")]
    let tdjson_version = system_deps::Config::new()
        .probe()
        .unwrap()
        .get_by_name("tdjson")
        .map(|lib| lib.version.clone());
    #[cfg(feature = "pkg-config")]
    let tl_schema: Option<String> = None;
    // The version and the schema of the TDLib in LOCAL_TDLIB_PATH
    #[cfg(feature = "local-tdlib")]
    let local_info =
        local_tdlib::detect(Path::new(&env::var("LOCAL_TDLIB_PATH").expect(
            "The LOCAL_TDLIB_PATH env variable must be set to the path of the tdlib folder",
        )));
    #[cfg(feature = "local-tdlib")]
    let (tdjson_version, tl_schema) = (local_info.version, local_info.tl_schema);
    #[cfg(not(any(feature = "pkg-config", feature = "local-tdlib")))]
    let (tdjson_version, tl_schema): (Option<String>, Option<String>) = (None, None);

    // Prevent linking libraries to avoid documentation failure
    #[cfg(not(feature = "docs"))]
    {
        #[cfg(feature = "download-tdlib")]
        {
            if env::var("TDLIB_RS_TL_FILE").is_ok() {
                println!(
                    "cargo:warning=tdlib-rs: download-tdlib provides the prebuilt TDLib \
                     {TDLIB_VERSION}, but TDLIB_RS_TL_FILE overrides the schema; the API will \
                     not match the downloaded library unless it is the schema of \
                     TDLib {TDLIB_VERSION}. For a newer TDLib use the local-tdlib or \
                     pkg-config feature"
                );
            }
            download_tdlib();
        }

        // It requires the following variable to be set:
        // - export LOCAL_TDLIB_PATH=$HOME/lib/tdlib
        #[cfg(feature = "local-tdlib")]
        copy_local_tdlib();

        #[cfg(feature = "download-tdlib")]
        generic_build(TDLIB_VERSION);
        #[cfg(feature = "local-tdlib")]
        generic_build(tdjson_version.as_deref().unwrap_or(TDLIB_VERSION));
    }

    let out_dir = env::var("OUT_DIR").unwrap();

    println!("cargo:rerun-if-env-changed=TDLIB_RS_TL_FILE");
    let tl_file = tl_file(tdjson_version.as_deref(), tl_schema);
    println!("cargo:rerun-if-changed={tl_file}");
    println!("cargo:warning=tdlib-rs: generating the API from {tl_file}");
    let definitions = load_tl(&tl_file)?;

    let mut file = BufWriter::new(File::create(Path::new(&out_dir).join("generated.rs"))?);

    generate_rust_code(&mut file, &definitions, cfg!(feature = "bots-only-api"))?;

    file.flush()?;

    Ok(())
}
