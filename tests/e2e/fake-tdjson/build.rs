// The application links libtdjson.so.<version> (the SONAME of the real
// TDLib), so the fake has the same SONAME and replaces it through
// LD_LIBRARY_PATH. The version is the one of the TL schema the types are
// generated from (TDLIB_RS_TL_FILE, see .cargo/config.toml), unless
// FAKE_TDJSON_SONAME_VERSION says otherwise.
fn main() {
    println!("cargo:rerun-if-env-changed=TDLIB_RS_TL_FILE");
    println!("cargo:rerun-if-env-changed=FAKE_TDJSON_SONAME_VERSION");
    println!("cargo::rustc-check-cfg=cfg(tdlib_1_8_69)");
    println!("cargo::rustc-check-cfg=cfg(tdlib_1_8_71)");

    let schema_version = std::env::var("TDLIB_RS_TL_FILE").ok().and_then(|file| {
        file.rsplit_once("api_")
            .and_then(|(_, name)| name.strip_suffix(".tl"))
            .map(str::to_owned)
    });
    let version = std::env::var("FAKE_TDJSON_SONAME_VERSION")
        .ok()
        .or_else(|| schema_version.clone())
        .unwrap_or_else(|| "1.8.65".into());
    println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libtdjson.so.{version}");

    // The fields of the TDLib objects the scenarios build differ between
    // the schemas, as in the application (its build.rs).
    let parsed: Vec<u32> = schema_version
        .unwrap_or_default()
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect();
    if parsed >= vec![1, 8, 69] {
        println!("cargo::rustc-cfg=tdlib_1_8_69");
    }
    if parsed >= vec![1, 8, 71] {
        println!("cargo::rustc-cfg=tdlib_1_8_71");
    }
}
