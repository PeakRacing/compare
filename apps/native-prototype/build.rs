fn main() {
    sql_languages();
    for language in ["jinja", "liquid"] {
        let dir = std::path::Path::new("vendor").join(format!("tree-sitter-{language}"));
        println!("cargo:rerun-if-changed={}", dir.display());
        cc::Build::new()
            .std("c11")
            .include(&dir)
            .file(dir.join("parser.c"))
            .file(dir.join("scanner.c"))
            .compile(language);
    }
    println!("cargo:rerun-if-changed=sass-syntax");
    cc::Build::new()
        .include("sass-syntax")
        .file("sass-syntax/parser.c")
        .file("sass-syntax/scanner.c")
        .compile("ccmp_sass");
    println!("cargo:rerun-if-changed=wast-syntax/parser.c");
    cc::Build::new()
        .include("sql-syntax")
        .file("wast-syntax/parser.c")
        .compile("ccmp_wast");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=src/bidi_windows.cpp");
        cc::Build::new()
            .cpp(true)
            .std("c++17")
            .file("src/bidi_windows.cpp")
            .compile("ccmp_bidi_windows");
    }
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

fn sql_languages() {
    println!("cargo:rerun-if-changed=sql-syntax/parser.c");
    println!("cargo:rerun-if-changed=sql-syntax/scanner.c");
    println!("cargo:rerun-if-changed=sql-syntax/tree_sitter/parser.h");
    for dialect in ["sql", "cql", "pls"] {
        let mut build = cc::Build::new();
        build
            .include("sql-syntax")
            .file("sql-syntax/parser.c")
            .file("sql-syntax/scanner.c")
            .define("SQL_CQL", if dialect == "cql" { "1" } else { "0" })
            .define("SQL_PLS", if dialect == "pls" { "1" } else { "0" });
        if dialect != "sql" {
            for suffix in [
                "",
                "_external_scanner_create",
                "_external_scanner_destroy",
                "_external_scanner_scan",
                "_external_scanner_serialize",
                "_external_scanner_deserialize",
            ] {
                build.define(
                    format!("tree_sitter_ccmp_sql{suffix}").as_str(),
                    format!("tree_sitter_ccmp_{dialect}{suffix}").as_str(),
                );
            }
        }
        build.compile(&format!("ccmp_{dialect}"));
    }
}

#[cfg(windows)]
fn windows_resources() {
    use std::{env, fs, path::PathBuf};

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("../desktop/src-tauri/icons/icon.ico");
    let icon = icon.display().to_string().replace('\\', "/");
    println!("cargo:rerun-if-changed={icon}");
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.rc");
    let version = env!("CARGO_PKG_VERSION");
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let minor = env!("CARGO_PKG_VERSION_MINOR");
    let patch = env!("CARGO_PKG_VERSION_PATCH");
    fs::write(
        &resource,
        format!(
            r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
 FILEVERSION {major},{minor},{patch},0
 PRODUCTVERSION {major},{minor},{patch},0
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x0L
 FILEOS 0x40004L
 FILETYPE 0x1L
 FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "CodeComparison\0"
            VALUE "FileDescription", "CodeComparison Native Preview\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "ccmp-native-preview\0"
            VALUE "OriginalFilename", "ccmp-native-preview.exe\0"
            VALUE "ProductName", "CodeComparison Native Preview\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
        ),
    )
    .expect("write Windows executable resource");
    embed_resource::compile_for(resource, ["ccmp-native-preview"], embed_resource::NONE)
        .manifest_required()
        .expect("compile Windows executable icon and version information");
}
