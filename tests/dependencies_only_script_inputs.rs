//! Prepared script and source inputs across replacement and redirection.
use cargo_test_support::prelude::*;
use cargo_test_support::{Execs, Project, basic_manifest, project};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "testsuite/utils/ext.rs"]
mod ext;
use ext::CargoProjectExt;

fn fixture(dir: &str, lib: &str) -> Project {
    project()
        .at(dir)
        .file(
            "Cargo.toml",
            &format!(
                "{}\n[dependencies]\ncache-dep = {{ path = 'dep' }}\n",
                basic_manifest("cache-root", "0.1.0")
            ),
        )
        .file(
            "src/main.rs",
            r#"fn main(){println!("{}",cache_dep::value());}"#,
        )
        .file("dep/Cargo.toml", &basic_manifest("cache-dep", "0.1.0"))
        .file("dep/anchor", "fixed")
        .file("dep/src/lib.rs", lib)
        .build()
}

fn build(p: &Project, prepare: bool, checksum: bool) -> Execs {
    let mut cmd = p.cargo("build -v");
    cmd.masquerade_as_nightly_cargo(&["dependencies-only", "checksum-freshness"]);
    if prepare {
        cmd.arg("-Zunstable-options").arg("--dependencies-only");
    }
    if checksum {
        cmd.arg("-Zchecksum-freshness")
            .env("CARGO_BUILD_FINGERPRINT", "content");
    }
    cmd
}

fn stamp(file: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn run(p: &Project, bin: &Path) -> String {
    let output = p.process(bin).exec_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn warm(p: &Project, checksum: bool) {
    build(p, false, checksum)
        .with_stderr_contains("[FRESH] cache-dep v0.1.0 [..]")
        .with_stderr_does_not_contain("[COMPILING] cache-dep [..]")
        .run();
}

#[cargo_test]
fn dependencies_only_script_cycles() {
    let p = fixture("cycles", r#"pub fn value()->&'static str{env!("VERSION")}"#);
    let script = p.root().join("dep/build.rs");
    let source = |v| {
        format!(
            r#"fn main(){{
        println!("cargo::rerun-if-changed=anchor");
        println!("cargo::rustc-env=VERSION={v}");
    }}"#
        )
    };
    let t = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::write(&script, source("A")).unwrap();
    stamp(&script, t);
    build(&p, true, false).run();
    build(&p, false, false).run();
    let cached = p.bin("cache-root");
    assert_eq!(run(&p, &cached), "A");
    for (i, (v, mtime)) in [
        ("B", t - Duration::from_secs(60)),
        ("C", t - Duration::from_secs(60)),
        ("A", t),
    ]
    .into_iter()
    .enumerate()
    {
        let replacement = source(v);
        assert_eq!(replacement.len(), fs::read(&script).unwrap().len());
        fs::write(&script, replacement).unwrap();
        stamp(&script, mtime);
        if i == 1 {
            build(&p, true, false).run();
        }
        build(&p, false, false).run();
        let target = p.root().join(format!("clean-{i}"));
        build(&p, false, false)
            .arg("--target-dir")
            .arg(&target)
            .run();
        let clean = target.join("debug").join(cached.file_name().unwrap());
        assert_eq!(run(&p, &clean), v);
        assert_eq!(run(&p, &cached), run(&p, &clean));
        warm(&p, false);
    }
    // A fresh build with a complete input record has verified these exact bytes.
    let original = fs::read(&script).unwrap();
    let later = SystemTime::now() + Duration::from_secs(10);
    stamp(&script, later);
    assert!(fs::metadata(&script).unwrap().modified().unwrap() > t);
    assert_eq!(fs::read(&script).unwrap(), original);
    warm(&p, false);
    assert_eq!(run(&p, &cached), "A");
}

// Each input contributes independently so a missed change is visible in the binary.
fn inputs(p: &Project, dir: &str) -> String {
    let root = p.root().join(dir);
    for name in [
        "direct.rs",
        "direct text",
        "direct bytes",
        "nested.rs",
        "nested text",
        "nested bytes",
    ] {
        for v in ["1", "2"] {
            let path = root.join(format!("{name}.{v}"));
            fs::write(&path, v).unwrap();
            if v == "2" {
                stamp(&path, UNIX_EPOCH + Duration::from_secs(1_000_000_000));
            }
        }
        p.symlink(root.join(format!("{name}.1")), root.join(name));
    }
    fs::write(root.join("inner.rs"),r#"include!("nested.rs") + (include_str!("nested text").as_bytes()[0]-b'0') + (include_bytes!("nested bytes")[0]-b'0')"#).unwrap();
    r#"include!("direct.rs") + (include_str!("direct text").as_bytes()[0]-b'0') + (include_bytes!("direct bytes")[0]-b'0') + include!("inner.rs")"#.to_owned()
}

#[cargo_test(nightly, reason = "checksum freshness control")]
fn dependencies_only_redirected_inputs() {
    for checksum in [false, true] {
        let p = fixture(if checksum { "checksum" } else { "default" }, "");
        let library = inputs(&p, "dep/src");
        let script = inputs(&p, "dep");
        fs::write(
            p.root().join("dep/src/lib.rs"),
            format!(
                r#"
            pub fn value()->u8{{env!("SCRIPT").parse::<u8>().unwrap()+{library}}}
        "#
            ),
        )
        .unwrap();
        for version in [1, 2] {
            let path = p.root().join(format!("dep/build{version}.rs"));
            fs::write(
                &path,
                format!(
                    r#"fn main(){{
                println!("cargo::rerun-if-changed=anchor");
                let value:u8={version}+{script};
                println!("cargo::rustc-env=SCRIPT={{value}}");
            }}"#
                ),
            )
            .unwrap();
            if version == 2 {
                stamp(&path, UNIX_EPOCH + Duration::from_secs(1_000_000_000));
            }
        }
        p.symlink("dep/build1.rs", "dep/build.rs");
        build(&p, true, checksum).run();
        build(&p, false, checksum).run();
        let bin = p.bin("cache-root");
        assert_eq!(run(&p, &bin), "13");
        fs::remove_file(p.root().join("dep/build.rs")).unwrap();
        p.symlink("dep/build2.rs", "dep/build.rs");
        assert!(p.root().join("dep/build1.rs").exists());
        build(&p, false, checksum).run();
        assert_eq!(
            run(&p, &bin),
            "14",
            "redirected script, checksum={checksum}"
        );
        let mut expected = 14;
        for dir in ["dep", "dep/src"] {
            for name in [
                "direct.rs",
                "direct text",
                "direct bytes",
                "nested.rs",
                "nested text",
                "nested bytes",
            ] {
                let root = p.root().join(dir);
                fs::remove_file(root.join(name)).unwrap();
                p.symlink(root.join(format!("{name}.2")), root.join(name));
                assert!(root.join(format!("{name}.1")).exists());
                expected += 1;
                build(&p, false, checksum).run();
                assert_eq!(
                    run(&p, &bin),
                    expected.to_string(),
                    "{dir}/{name}, checksum={checksum}"
                );
            }
        }
        warm(&p, checksum);
        assert_eq!(run(&p, &bin), "26");
    }
}
