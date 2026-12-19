use cargo_test_support::cross_compile::alternate;
use cargo_test_support::prelude::*;
use cargo_test_support::{Execs, Project, project};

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

fn optional(mode: &str, cross: bool, inactive: bool) -> Project {
    let defaults = if mode == "default" {
        "['enable']"
    } else {
        "[]"
    };
    let table = if inactive {
        "target.'cfg(any())'.dependencies"
    } else {
        "dependencies"
    };
    let enabled = mode != "disabled" && !inactive;
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
            [package]
            name = "app"
            version = "0.1.0"
            edition = "2024"
            [features]
            default = {defaults}
            enable = ["dep:opt"]
            [dependencies.required]
            path = "required"
            [{table}]
            opt = {{ path = "opt", optional = true }}
        "#
            ),
        )
        .file("src/main.rs", "compile_error!(\"root compiled\");")
        .file(
            "required/Cargo.toml",
            &cargo_test_support::basic_manifest("required", "0.1.0"),
        )
        .file("required/src/lib.rs", "")
        .file(
            "opt/Cargo.toml",
            &cargo_test_support::basic_manifest("opt", "0.1.0"),
        )
        .file(
            "opt/src/lib.rs",
            if enabled {
                ""
            } else {
                "compile_error!(\"inactive\");"
            },
        )
        .build();
    let mut cmd = prepare(&p, cross);
    if mode == "explicit" {
        cmd.arg("--features=enable");
    }
    cmd.with_stderr_contains("[COMPILING] required v0.1.0 [..]");
    if enabled {
        cmd.with_stderr_contains("[COMPILING] opt v0.1.0 [..]");
    } else {
        cmd.with_stderr_does_not_contain("[COMPILING] opt [..]");
    }
    cmd.run();
    p
}

#[cargo_test]
fn dependencies_only_disabled_native() {
    optional("disabled", false, false);
}

#[cargo_test]
fn dependencies_only_disabled_cross() {
    if cross_compile::disabled() {
        return;
    }
    optional("disabled", true, false);
}

#[cargo_test]
fn dependencies_only_default_native() {
    optional("default", false, false);
}

#[cargo_test]
fn dependencies_only_default_cross() {
    if cross_compile::disabled() {
        return;
    }
    optional("default", true, false);
}

#[cargo_test]
fn dependencies_only_explicit_native() {
    optional("explicit", false, false);
}

#[cargo_test]
fn dependencies_only_explicit_cross() {
    if cross_compile::disabled() {
        return;
    }
    optional("explicit", true, false);
}

#[cargo_test]
fn dependencies_only_default_inactive() {
    if cross_compile::disabled() {
        return;
    }
    optional("default", true, true);
}

#[cargo_test]
fn dependencies_only_explicit_inactive() {
    if cross_compile::disabled() {
        return;
    }
    optional("explicit", true, true);
}

#[cargo_test]
fn dependencies_only_repeat_default() {
    if cross_compile::disabled() {
        return;
    }
    let p = optional("default", true, false);
    prepare(&p, true)
        .with_stderr_contains("[FRESH] opt v0.1.0 [..]")
        .with_stderr_does_not_contain("[COMPILING] opt [..]")
        .run();
}

fn split(host_source: &str) -> Project {
    project()
        .file("Cargo.toml", &format!(r#"
            [package]
            name = "app"
            version = "0.1.0"
            edition = "2024"
            [build-dependencies]
            shared = {{ path = "shared", features = ["host"] }}
            [target.'{}'.dependencies]
            shared.path = "shared"
            target-only.path = "target-only"
        "#,alternate()))
        .file("build.rs", "fn main() {}")
        .file("src/lib.rs", "compile_error!(\"root compiled\");")
        .file("shared/Cargo.toml", r#"
            [package]
            name = "shared"
            version = "0.1.0"
            edition = "2024"
            [features]
            host = ["dep:host-only"]
            [dependencies]
            host-only = { path = "../host-only", optional = true }
        "#)
        .file("shared/src/lib.rs", r#"
            #[cfg(feature="host")]
            pub fn value() -> u32 { host_only::value() }
            #[cfg(not(feature="host"))]
            pub fn value() -> &'static str { "target" }
        "#)
        .file("host-only/Cargo.toml", &cargo_test_support::basic_manifest("host-only", "0.1.0"))
        .file("host-only/src/lib.rs",host_source)
        .file("target-only/Cargo.toml", "[package]\nname='target-only'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nshared.path='../shared'")
        .file("target-only/src/lib.rs", "pub fn target() -> &'static str { shared::value() }")
        .build()
}

#[cargo_test]
fn dependencies_only_host_failure() {
    if cross_compile::disabled() {
        return;
    }
    let p = split("compile_error!(\"broken host input\");");
    prepare(&p, true)
        .with_status(101)
        .with_stderr_contains("[ERROR] broken host input")
        .run();
}

#[cargo_test]
fn dependencies_only_host_target_split() {
    if cross_compile::disabled() {
        return;
    }
    let p = split("pub fn value() -> u32 { 1 }");
    prepare(&p, true)
        .with_stderr_contains("[COMPILING] host-only v0.1.0 [..]")
        .with_stderr_contains("[COMPILING] target-only v0.1.0 [..]")
        .run();
}

const SCRIPT: &str = r#"fn main() { println!("cargo:rustc-env=VALUE={}", helper::value()); }"#;

fn workspace(indirect: bool) -> Project {
    let dep = if indirect { "middle" } else { "shared" };
    let mut builder = project()
        .file("Cargo.toml", "[workspace]\nmembers=['app','shared','unused']\nexclude=['middle','helper']\nresolver='3'")
        .file("app/Cargo.toml", &format!("[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\n{dep}.path='../{dep}'"))
        .file("app/src/main.rs", &format!("fn main() {{ println!(\"{{}}\", {dep}::value()); }}"))
        .file("middle/Cargo.toml","[package]\nname='middle'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nshared.path='../shared'")
        .file("middle/src/lib.rs","pub use shared::value;")
        .file("shared/Cargo.toml","[package]\nname='shared'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nhelper.path='../helper'")
        .file("shared/src/lib.rs","pub fn value() -> &'static str { env!(\"VALUE\") }")
        .file("helper/Cargo.toml",&cargo_test_support::basic_manifest("helper","0.1.0"))
        .file("helper/src/lib.rs","pub fn value() -> &'static str { \"ready\" }")
        .file("unused/Cargo.toml","[package]\nname='unused'\nversion='0.1.0'\nedition='2024'\n[build-dependencies]\nhelper.path='../helper'")
        .file("unused/src/lib.rs","compile_error!(\"unreachable\");");
    if indirect {
        builder = builder.file("shared/build.rs", SCRIPT);
    }
    builder.build()
}

fn workspace_prepare(p: &Project) -> Execs {
    let mut cmd = prepare(p, true);
    cmd.args(&["--workspace", "--bins"]);
    cmd
}

#[cargo_test]
fn dependencies_only_workspace_cross_direct() {
    if cross_compile::disabled() {
        return;
    }
    let p = workspace(false);
    let out = workspace_prepare(&p).build_command().output().unwrap();
    let log = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(101), "{log}");
    assert!(
        log.contains("package `shared` declares build dependencies but has no `build.rs`")
            && log.contains("Copy the real `build.rs`")
            && !log.contains("placeholder"),
        "{log}"
    );
    p.change_file("shared/build.rs", SCRIPT);
    workspace_prepare(&p)
        .with_stderr_contains("[COMPILING] helper v0.1.0 [..]")
        .run();
}

#[cargo_test]
fn dependencies_only_workspace_cross_reuse() {
    if !cross_compile::can_run_on_host() {
        return;
    }
    let p = workspace(true);
    workspace_prepare(&p)
        .with_stderr_contains("[COMPILING] shared v0.1.0 [..]")
        .with_stderr_contains("[COMPILING] helper v0.1.0 [..]")
        .with_stderr_does_not_contain("[COMPILING] app [..]")
        .run();
    let build = "build -Zunstable-options -v --workspace --bins --target";
    p.cargo(build)
        .masquerade_as_nightly_cargo(&["dependencies-only"])
        .arg(alternate())
        .with_stderr_contains("[FRESH] shared v0.1.0 [..]")
        .with_stderr_contains("[FRESH] helper v0.1.0 [..]")
        .run();
    p.cargo(build)
        .masquerade_as_nightly_cargo(&["dependencies-only"])
        .arg(alternate())
        .args(&["--target-dir", "clean"])
        .run();
    let run = |dir: &str| {
        p.process(
            p.root()
                .join(dir)
                .join(alternate())
                .join("debug")
                .join(p.bin("app").file_name().unwrap()),
        )
        .exec_with_output()
        .unwrap()
        .stdout
    };
    let clean = run("clean");
    assert_eq!(String::from_utf8_lossy(&clean).trim(), "ready");
    assert_eq!(run("target"), clean);
}
