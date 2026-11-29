use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

/// The TDLib that tdlib-rs downloads (download-tdlib) and the schema of its
/// `tl/api.tl`.
const TDLIB_RS_TDLIB_VERSION: &str = "1.8.71";

/// The TDLib versions whose schemas change the fields of the TDLib objects
/// that the code builds field by field: `cfg(tdlib_1_8_69)` and so on.
const CFG_VERSIONS: [&str; 2] = ["1.8.69", "1.8.71"];

fn main() {
    tdlib::build::build(None);
    tdlib_version_cfg();
}

/// Sets `cfg(tdlib_X_Y_Z)` for every version of [`CFG_VERSIONS`] that the
/// TDLib the bindings are generated for has reached. tdlib-rs takes the
/// schema of the TDLib it links: the system one (pkg-config), the one in
/// `LOCAL_TDLIB_PATH` (local-tdlib), or its own `tl/api.tl` for the
/// downloaded TDLib, unless `TDLIB_RS_TL_FILE` forces one.
fn tdlib_version_cfg() {
    for version in CFG_VERSIONS {
        println!("cargo::rustc-check-cfg=cfg({})", cfg_name(version));
    }
    println!("cargo:rerun-if-env-changed=TDLIB_RS_TL_FILE");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=LOCAL_TDLIB_PATH");

    let Some(version) = tdlib_version() else {
        return;
    };
    let version = parse_version(&version);
    for cfg_version in CFG_VERSIONS {
        if version >= parse_version(cfg_version) {
            println!("cargo::rustc-cfg={}", cfg_name(cfg_version));
        }
    }
}

fn tdlib_version() -> Option<String> {
    if let Ok(file) = env::var("TDLIB_RS_TL_FILE") {
        let name = Path::new(&file).file_name()?.to_str()?.to_owned();
        if name == "api.tl" {
            return Some(TDLIB_RS_TDLIB_VERSION.into());
        }
        return name
            .strip_prefix("api_")
            .and_then(|name| name.strip_suffix(".tl"))
            .map(str::to_owned);
    }
    if env::var_os("CARGO_FEATURE_PKG_CONFIG").is_some() {
        let pkg_config = env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".into());
        return Command::new(pkg_config)
            .args(["--modversion", "tdjson"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|version| version.trim().to_owned());
    }
    if env::var_os("CARGO_FEATURE_LOCAL_TDLIB").is_some() {
        return local_tdlib_version(Path::new(&env::var("LOCAL_TDLIB_PATH").ok()?));
    }
    if env::var_os("CARGO_FEATURE_DOWNLOAD_TDLIB").is_some() {
        return Some(TDLIB_RS_TDLIB_VERSION.into());
    }
    None
}

/// The version of the TDLib installed into `prefix`, as tdlib-rs finds it:
/// from `lib/pkgconfig/tdjson.pc`, else from `TdConfigVersion.cmake`.
fn local_tdlib_version(prefix: &Path) -> Option<String> {
    let pc = prefix.join("lib/pkgconfig/tdjson.pc");
    let cmake = prefix.join("lib/cmake/Td/TdConfigVersion.cmake");
    println!("cargo:rerun-if-changed={}", pc.display());
    println!("cargo:rerun-if-changed={}", cmake.display());
    let from_pc = fs::read_to_string(&pc).ok().and_then(|pc| {
        pc.lines()
            .find_map(|line| line.strip_prefix("Version:"))
            .map(|version| version.trim().to_owned())
    });
    from_pc.or_else(|| {
        fs::read_to_string(&cmake).ok()?.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("set(PACKAGE_VERSION")?;
            Some(
                rest.trim()
                    .trim_end_matches(')')
                    .trim()
                    .trim_matches('"')
                    .to_owned(),
            )
        })
    })
}

fn parse_version(version: &str) -> Vec<u32> {
    version
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn cfg_name(version: &str) -> String {
    format!("tdlib_{}", version.replace('.', "_"))
}
