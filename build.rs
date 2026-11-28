use std::env;
use std::process::Command;

fn main() {
    tdlib::build::build(None);
    tdlib_version_cfg();
}

/// Sets `cfg(tdlib_1_8_69)` when the bindings are generated from the schema
/// of TDLib 1.8.69 or newer, for the code that builds TDLib objects field by
/// field (the fields differ between the schemas). tdlib-rs takes the schema
/// of the system TDLib (pkg-config) or the one forced by `TDLIB_RS_TL_FILE`;
/// a downloaded TDLib comes with an older schema.
fn tdlib_version_cfg() {
    println!("cargo::rustc-check-cfg=cfg(tdlib_1_8_69)");
    println!("cargo:rerun-if-env-changed=TDLIB_RS_TL_FILE");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");

    let version = if let Ok(file) = env::var("TDLIB_RS_TL_FILE") {
        file.rsplit_once("api_")
            .and_then(|(_, name)| name.strip_suffix(".tl"))
            .map(str::to_owned)
    } else if env::var_os("CARGO_FEATURE_PKG_CONFIG").is_some() {
        let pkg_config = env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".into());
        Command::new(pkg_config)
            .args(["--modversion", "tdjson"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|version| version.trim().to_owned())
    } else {
        None
    };

    let version: Option<Vec<u32>> = version.map(|version| {
        version
            .split('.')
            .filter_map(|part| part.parse().ok())
            .collect()
    });
    if version.is_some_and(|version| version >= vec![1, 8, 69]) {
        println!("cargo::rustc-cfg=tdlib_1_8_69");
    }
}
