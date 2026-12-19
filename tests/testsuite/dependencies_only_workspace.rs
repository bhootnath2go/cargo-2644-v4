//! Dependency preparation for workspace libraries reached from selected binaries.

use cargo_test_support::{Execs, Project, basic_manifest, project};

use crate::prelude::*;

const SCRIPT: &str = r#"fn main() { println!("cargo:rustc-env=VALUE={}", helper::value()); }"#;

fn workspace(indirect: bool, script: bool) -> Project {
    let dependency = if indirect { "middle" } else { "shared" };
    let mut p = project()
        .file("Cargo.toml", "[workspace]\nmembers=['app','shared','unused']\nexclude=['middle','helper','broken']\nresolver='3'")
        .file("app/Cargo.toml", &format!("[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\n{dependency}.path='../{dependency}'"))
        .file("app/src/main.rs", &format!("fn main() {{ println!(\"{{}}\", {dependency}::value()); }}"))
        .file("middle/Cargo.toml", "[package]\nname='middle'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nshared.path='../shared'")
        .file("middle/src/lib.rs", "pub use shared::value;")
        .file("shared/Cargo.toml", "[package]\nname='shared'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nhelper.path='../helper'")
        .file("shared/src/lib.rs", "pub fn value() -> &'static str { option_env!(\"VALUE\").unwrap_or(\"missing\") }")
        .file("helper/Cargo.toml", "[package]\nname='helper'\nversion='0.1.0'\nedition='2024'")
        .file("helper/src/lib.rs", "pub fn value() -> &'static str { \"ready\" }")
        .file("unused/Cargo.toml", "[package]\nname='unused'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nbroken.path='../broken'")
        .file("unused/src/lib.rs", "compile_error!(\"unreachable library\");")
        .file("broken/Cargo.toml", "[package]\nname='broken'\nversion='0.1.0'\nedition='2024'")
        .file("broken/src/lib.rs", "compile_error!(\"unreachable helper\");");
    if script {
        p = p.file("shared/build.rs", SCRIPT);
    }
    let p = p.build();
    p.cargo("generate-lockfile").run();
    p
}

fn build(p: &Project, prepare: bool) -> Execs {
    let mut cmd = p.cargo("build -Zunstable-options --workspace --bins --locked -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only"]);
    if prepare {
        cmd.arg("--dependencies-only");
    }
    cmd
}

fn check_missing(indirect: bool) {
    let p = workspace(indirect, false);
    let output = build(&p, true).build_command().output().unwrap();
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(101), "{error}");
    assert!(
        error.contains("package `shared` declares build dependencies but has no `build.rs`")
            && error.contains("Copy the real `build.rs`"),
        "{error}"
    );
    assert!(
        !error.contains("placeholder") && !error.contains("fn main()"),
        "{error}"
    );
    p.change_file("shared/build.rs", SCRIPT);
    build(&p, true)
        .with_stderr_contains("[COMPILING] helper v0.1.0 [..]")
        .run();
    build(&p, true).run();
}

fn compare(p: &Project, release: bool) {
    let mut cached = build(p, false);
    let mut clean = build(p, false);
    let bin = if release {
        cached
            .arg("--release")
            .with_stderr_contains("[COMPILING] shared v0.1.0 [..]");
        clean.arg("--release");
        p.release_bin("app")
    } else {
        cached
            .with_stderr_contains("[FRESH] shared v0.1.0 [..]")
            .with_stderr_contains("[FRESH] helper v0.1.0 [..]");
        p.bin("app")
    };
    cached.run();
    clean.args(&["--target-dir", "clean"]).run();
    let control = p
        .root()
        .join("clean")
        .join(if release { "release" } else { "debug" })
        .join(bin.file_name().unwrap());
    let expected = p.process(control).exec_with_output().unwrap();
    let actual = p.process(bin).exec_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&expected.stdout).trim(), "ready");
    assert_eq!(actual.stdout, expected.stdout);
}

fn check_reuse(indirect: bool) {
    let p = workspace(indirect, true);
    let output = build(&p, true).build_command().output().unwrap();
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{log}");
    assert!(
        log.contains("Compiling shared v0.1.0") && log.contains("Compiling helper v0.1.0"),
        "{log}"
    );
    assert!(
        !log.contains("Compiling broken")
            && !log.contains("Compiling app")
            && !p.bin("app").exists(),
        "{log}"
    );
    build(&p, true)
        .with_stderr_contains("[FRESH] shared v0.1.0 [..]")
        .run();
    compare(&p, false);
    if indirect {
        compare(&p, true);
    }
}

#[cargo_test]
fn dependencies_only_workspace_direct_missing() {
    check_missing(false);
}

#[cargo_test]
fn dependencies_only_workspace_indirect_missing() {
    check_missing(true);
}

#[cargo_test]
fn dependencies_only_workspace_direct_reuse() {
    check_reuse(false);
}

#[cargo_test]
fn dependencies_only_workspace_indirect_reuse() {
    check_reuse(true);
}

#[cargo_test]
fn dependencies_only_workspace_unreachable() {
    let p = project()
        .file("Cargo.toml", "[workspace]\nmembers=['app','unused']\nexclude=['broken']\nresolver='3'")
        .file("app/Cargo.toml", &basic_manifest("app", "0.1.0"))
        .file("app/src/main.rs", "compile_error!(\"selected binary\");")
        .file("unused/Cargo.toml", "[package]\nname='unused'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nbroken.path='../broken'")
        .file("unused/src/lib.rs", "compile_error!(\"unreachable library\");")
        .file("broken/Cargo.toml", &basic_manifest("broken", "0.1.0"))
        .file("broken/src/lib.rs", "compile_error!(\"unreachable helper\");")
        .build();
    p.cargo("generate-lockfile").run();
    build(&p, true).run();
    assert!(!p.bin("app").exists());
}
