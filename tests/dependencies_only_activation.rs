use cargo_test_support::cross_compile::alternate;
use cargo_test_support::prelude::*;
use cargo_test_support::{Execs, Project, project};

#[allow(dead_code)]
#[path = "testsuite/utils/cross_compile.rs"]
mod cross_compile;
#[allow(dead_code)]
#[path = "testsuite/utils/ext.rs"]
mod ext;
// The shared cross-compilation probe imports CargoProjectExt from crate::prelude.
use ext as prelude;
use ext::CargoProjectExt;

fn prepare(p: &Project, cross: bool) -> Execs {
    let mut cmd = p.cargo("build -Zunstable-options --dependencies-only -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only"]);
    if cross {
        cmd.arg("--target").arg(alternate());
    }
    cmd
}

#[cargo_test]
fn dependencies_only_host_script_missing() {
    if cross_compile::disabled() {
        return;
    }
    let p = project()
        .file(
            "Cargo.toml",
            "[workspace]\nmembers=['app','shared']\nexclude=['helper']\nresolver='3'",
        )
        .file(
            "app/Cargo.toml",
            r#"
            [package]
            name = "app"
            version = "0.1.0"
            edition = "2024"
            [dependencies]
            shared.path = "../shared"
            [build-dependencies]
            shared = { path = "../shared", features = ["host"] }
        "#,
        )
        .file("app/src/main.rs", "fn main() {}")
        .file("app/build.rs", "fn main() {}")
        .file(
            "shared/Cargo.toml",
            r#"
            [package]
            name = "shared"
            version = "0.1.0"
            edition = "2024"
            [features]
            host = ["dep:helper"]
            [build-dependencies]
            helper = { path = "../helper", optional = true }
        "#,
        )
        .file("shared/src/lib.rs", "")
        .file(
            "helper/Cargo.toml",
            &cargo_test_support::basic_manifest("helper", "0.1.0"),
        )
        .file("helper/src/lib.rs", "")
        .build();
    let out = prepare(&p, true)
        .args(&["--workspace", "--bins"])
        .build_command()
        .output()
        .unwrap();
    let log = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(101), "{log}");
    assert!(
        log.contains("package `shared` declares build dependencies but has no `build.rs`")
            && log.contains("Copy the real `build.rs`")
            && !log.contains("placeholder"),
        "{log}"
    );
    p.change_file("shared/build.rs", "fn main() {}");
    prepare(&p, true)
        .args(&["--workspace", "--bins"])
        .with_stderr_contains("[COMPILING] helper v0.1.0 [..]")
        .run();
}
