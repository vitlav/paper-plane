//! Detection of the version and of the TL schema of a TDLib installed in a local prefix.
//!
//! This file is shared by `build.rs` of the crate and by the `build` module.

use std::collections::HashMap;
use std::path::Path;

/// What is known about the TDLib installed in `LOCAL_TDLIB_PATH`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LocalTdlibInfo {
    /// The version of TDLib, if it can be found in the prefix.
    pub version: Option<String>,
    /// The `tl_schema` variable of `lib/pkgconfig/tdjson.pc`, if it is set.
    pub tl_schema: Option<String>,
}

/// Parse the contents of a pkg-config file: returns the version and the `tl_schema` variable.
fn parse_pc(contents: &str) -> LocalTdlibInfo {
    let mut vars: HashMap<String, String> = HashMap::new();
    let mut version = None;
    let expand = |value: &str, vars: &HashMap<String, String>| {
        let mut value = value.trim().to_string();
        for _ in 0..8 {
            let mut changed = false;
            for (name, replacement) in vars {
                let pattern = format!("${{{name}}}");
                if value.contains(&pattern) {
                    value = value.replace(&pattern, replacement);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        value
    };
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("Version:") {
            version = Some(expand(rest, &vars));
        } else if let Some((name, value)) = line.split_once('=')
            && !name.is_empty()
            && !name.contains(char::is_whitespace)
        {
            let value = expand(value, &vars);
            vars.insert(name.to_string(), value);
        }
    }
    LocalTdlibInfo {
        version: version.filter(|v| !v.is_empty()),
        tl_schema: vars.remove("tl_schema").filter(|v| !v.is_empty()),
    }
}

/// Find the version in the contents of `TdConfigVersion.cmake`.
fn parse_cmake_version(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("set(PACKAGE_VERSION")?;
        let version = rest.trim().trim_end_matches(')').trim().trim_matches('"');
        (!version.is_empty()).then(|| version.to_string())
    })
}

/// Detect the version and the TL schema of the TDLib installed in `prefix`.
///
/// The information is taken from `lib/pkgconfig/tdjson.pc` (`Version` and the `tl_schema`
/// variable), or, for the version, from `lib/cmake/Td/TdConfigVersion.cmake`.
pub fn detect(prefix: &Path) -> LocalTdlibInfo {
    let mut info = LocalTdlibInfo::default();
    for dir in ["lib", "lib64"] {
        if let Ok(contents) = std::fs::read_to_string(prefix.join(dir).join("pkgconfig/tdjson.pc"))
        {
            info = parse_pc(&contents);
            break;
        }
    }
    if info.version.is_none() {
        for dir in ["lib", "lib64"] {
            if let Ok(contents) =
                std::fs::read_to_string(prefix.join(dir).join("cmake/Td/TdConfigVersion.cmake"))
            {
                info.version = parse_cmake_version(&contents);
                break;
            }
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pc_with_schema() {
        let pc =
            "prefix=/opt/td\ntl_schema=${prefix}/share/td_api.tl\nName: TDLib\nVersion: 1.8.69\n";
        let info = parse_pc(pc);
        assert_eq!(info.version.as_deref(), Some("1.8.69"));
        assert_eq!(info.tl_schema.as_deref(), Some("/opt/td/share/td_api.tl"));
    }

    #[test]
    fn pc_without_schema() {
        let info = parse_pc("Name: TDLib\nVersion: 1.8.69\n");
        assert_eq!(info.version.as_deref(), Some("1.8.69"));
        assert_eq!(info.tl_schema, None);
    }

    #[test]
    fn cmake_version() {
        let cmake = "set(PACKAGE_VERSION \"1.8.69\")\nif(PACKAGE_VERSION VERSION_LESS 1)\n";
        assert_eq!(parse_cmake_version(cmake).as_deref(), Some("1.8.69"));
    }
}
