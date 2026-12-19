//! Explicit build-script inputs across dependency preparation and ordinary builds.
use cargo_test_support::prelude::*;
use cargo_test_support::{Execs, Project, basic_manifest, project};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "testsuite/utils/ext.rs"]
mod ext;
use ext::CargoProjectExt;

fn fixture(dir: &str) -> Project {
    project()
        .at(dir)
        .file(
            "Cargo.toml",
            &format!(
                "{}\n[dependencies]\nprobe = {{ path = 'probe' }}",
                basic_manifest("consumer", "0.1.0")
            ),
        )
        .file("src/main.rs", "fn main(){println!(\"{}\",probe::value());}")
        .file("probe/Cargo.toml", &basic_manifest("probe", "0.1.0"))
        .file(
            "probe/src/lib.rs",
            r#"pub fn value() -> &'static str { env!("OBSERVED") }"#,
        )
        .file(
            "probe/build.rs",
            r#"
            use std::{fs, path::Path};
            fn main() {
                println!("cargo::rerun-if-changed=input");
                let input = Path::new("input");
                let value = if input.is_dir() {
                    let mut values = Vec::new();
                    for entry in fs::read_dir(input).unwrap() {
                        let path = entry.unwrap().path();
                        values.push(format!("{}-{}", path.file_name().unwrap().to_str().unwrap(),
                            fs::read_to_string(&path).unwrap()));
                    }
                    values.sort();
                    values.join(",")
                } else {
                    fs::read_to_string(input).expect("cannot read declared input")
                };
                println!("cargo::rustc-env=OBSERVED={value}");
            }
        "#,
        )
        .build()
}

fn build(p: &Project, release: bool) -> Execs {
    let mut cmd = p.cargo("build -v");
    if release {
        cmd.arg("--release");
    }
    cmd
}

fn output(p: &Project, release: bool, clean: bool) -> String {
    let mut cmd = build(p, release);
    let mut bin = if release {
        p.release_bin("consumer")
    } else {
        p.bin("consumer")
    };
    if clean {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = p.root().join(format!("reference-{index}"));
        cmd.arg("--target-dir").arg(&dir);
        bin = dir
            .join(if release { "release" } else { "debug" })
            .join(bin.file_name().unwrap());
    }
    cmd.run();
    let out = p.process(&bin).exec_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn prepare(p: &Project, release: bool, initial: &str) {
    build(p, release)
        .masquerade_as_nightly_cargo(&["dependencies-only"])
        .arg("-Zunstable-options")
        .arg("--dependencies-only")
        .run();
    assert_eq!(output(p, release, false), initial);
}

fn check(p: &Project, release: bool, expected: &str) {
    let cached = output(p, release, false);
    let clean = output(p, release, true);
    assert_eq!(clean, expected);
    assert_eq!(cached, clean, "cached consumer differs from clean build");
    build(p, release)
        .with_stderr_contains("[FRESH] probe v0.1.0 [..]")
        .with_stderr_does_not_contain("[COMPILING] probe [..]")
        .run();
}

fn old() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn write(path: &Path, value: &str, time: SystemTime) {
    fs::write(path, value).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[cargo_test]
fn declared_file_profiles() {
    for (dir, release) in [("debug-case", false), ("release-case", true)] {
        let p = fixture(dir);
        let input = p.root().join("probe/input");
        write(&input, "AA", old());
        prepare(&p, release, "AA");
        let earlier = old() - Duration::from_secs(60);
        for value in ["BB", "CC"] {
            write(&input, value, earlier);
            check(&p, release, value);
        }
    }
}

#[cfg(unix)]
fn directory(p: &Project) -> std::path::PathBuf {
    let dir = p.root().join("probe/input");
    fs::create_dir(&dir).unwrap();
    write(&dir.join("a"), "A", old());
    stamp_dir(&dir);
    prepare(p, false, "a-A");
    dir
}

#[cfg(unix)]
fn stamp_dir(dir: &Path) {
    fs::File::open(dir).unwrap().set_modified(old()).unwrap();
}

#[cfg(unix)]
#[cargo_test]
fn declared_directory_members() {
    let p = fixture("members");
    let dir = directory(&p);
    fs::rename(dir.join("a"), dir.join("b")).unwrap();
    stamp_dir(&dir);
    check(&p, false, "b-A");
    write(&dir.join("c"), "C", old());
    stamp_dir(&dir);
    check(&p, false, "b-A,c-C");
    fs::remove_file(dir.join("b")).unwrap();
    stamp_dir(&dir);
    check(&p, false, "c-C");
}

#[cfg(unix)]
#[cargo_test]
fn declared_directory_equal_time() {
    let p = fixture("addition");
    let dir = directory(&p);
    write(&dir.join("b"), "B", old());
    stamp_dir(&dir);
    check(&p, false, "a-A,b-B");
}

#[cfg(unix)]
fn redirect(p: &Project, time: SystemTime) {
    let dir = p.root().join("probe");
    let input = dir.join("input");
    write(&dir.join("first"), "A", old());
    write(&dir.join("second"), "B", time);
    std::os::unix::fs::symlink("first", &input).unwrap();
    prepare(p, false, "A");
    fs::remove_file(&input).unwrap();
    std::os::unix::fs::symlink("second", &input).unwrap();
    check(p, false, "B");
}

#[cfg(unix)]
#[cargo_test]
fn declared_link_equal_metadata() {
    redirect(&fixture("link-equal"), old());
}

#[cfg(unix)]
#[cargo_test]
fn declared_link_repair() {
    let p = fixture("link-repair");
    redirect(&p, old() - Duration::from_secs(60));
    let target = p.root().join("probe/second");
    fs::remove_file(&target).unwrap();
    for dir in ["target", "broken-reference"] {
        build(&p, false)
            .arg("--target-dir")
            .arg(dir)
            .with_status(101)
            .with_stderr_contains("[..]cannot read declared input[..]")
            .run();
    }
    write(&target, "C", old());
    check(&p, false, "C");
}
