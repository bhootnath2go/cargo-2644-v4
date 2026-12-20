//! Historical cache compatibility on Linux. Run with --include-ignored and
//! CARGO_UPGRADE_FIXTURES pointing to a directory containing pr, v1, v2 and v3
//! Cargo binaries built from the original PR and its three archived revisions.
//! Use the same nightly rustc for all producers and consumers.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};
use tempfile::{TempDir, tempdir};

const CARGO: &str = env!("CARGO_BIN_EXE_cargo");
const OLD: &str = r#"fn main(){println!("cargo:rustc-env=VALUE=old");}"#;
const NEW: &str = r#"fn main(){println!("cargo:rustc-env=VALUE=new");}"#;

fn producer(version: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("CARGO_UPGRADE_FIXTURES").expect("historical Cargo binaries"))
        .join(version)
}

fn backdate(path: &Path) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
}

struct Cache {
    dir: TempDir,
    checksum: bool,
}

impl Cache {
    fn new(checksum: bool) -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path();
        for (file, contents) in [
            (
                "Cargo.toml",
                "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\ndep={path='dep'}\n",
            ),
            (
                "dep/Cargo.toml",
                "[package]\nname='dep'\nversion='0.1.0'\nedition='2021'\n",
            ),
            ("src/main.rs", r#"fn main(){println!("{}",dep::value());}"#),
            (
                "dep/src/lib.rs",
                r#"pub fn value()->&'static str{env!("VALUE")}"#,
            ),
            ("dep/build.rs", OLD),
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        Self { dir, checksum }
    }

    fn path(&self, file: &str) -> PathBuf {
        self.dir.path().join(file)
    }

    fn command(&self, cargo: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(cargo.as_ref());
        cmd.current_dir(self.dir.path())
            .env_remove("CARGO_TARGET_DIR")
            .env("__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS", "nightly")
            .env("CARGO_INCREMENTAL", "0")
            .args(["build", "--offline", "-v"]);
        if self.checksum {
            cmd.args([
                "-Zchecksum-freshness",
                "--config",
                "build.fingerprint=\"content\"",
            ]);
        }
        cmd
    }

    fn prepare(&self, cargo: impl AsRef<Path>) -> Command {
        let mut cmd = self.command(cargo);
        cmd.args(["-Zunstable-options", "--dependencies-only"]);
        cmd
    }

    fn output(&self) -> String {
        let out = Command::new(self.path("target/debug/app"))
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }

    fn verify(&self, expected: &str) {
        run(self.command(CARGO));
        assert_eq!(self.output(), expected);
        let log = run(self.command(CARGO));
        assert!(log.contains("Fresh dep "), "{log}");
        assert_eq!(self.output(), expected);
    }

    fn redirect(&self, version: &str) {
        let script = self.path("dep/build.rs");
        fs::rename(&script, self.path("dep/old.rs")).unwrap();
        let new = self.path("dep/new.rs");
        fs::write(&new, NEW).unwrap();
        backdate(&new);
        symlink("old.rs", &script).unwrap();
        run(self.prepare(producer(version)));
        fs::remove_file(&script).unwrap();
        symlink("new.rs", script).unwrap();
    }
}

fn run(mut cmd: Command) -> String {
    let out = cmd.output().unwrap();
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{log}");
    log
}

#[test]
#[ignore = "requires archived Cargo binaries"]
fn v2_script_upgrade() {
    for link in [false, true] {
        let cache = Cache::new(false);
        if link {
            cache.redirect("v2");
        } else {
            run(cache.prepare(producer("v2")));
            let script = cache.path("dep/build.rs");
            fs::write(&script, NEW).unwrap();
            backdate(&script);
        }
        cache.verify("new\n");
    }
}

#[test]
#[ignore = "requires archived Cargo binaries"]
fn historical_cache_matrix() {
    for version in ["pr", "v1", "v2", "v3"] {
        for checksum in [false, true] {
            let cache = Cache::new(checksum);
            cache.redirect(version);
            if version == "v3" {
                cache.verify("new\n");
            } else if version != "v2" || checksum {
                // Ordinary Cargo also follows the old dep-info path in this control.
                run(cache.command(CARGO));
                assert_eq!(cache.output(), "old\n");
            }
            run(cache.prepare(CARGO));
            cache.verify("new\n");
            fs::rename(cache.path("target"), cache.path("previous")).unwrap();
            run(cache.command(CARGO));
            assert_eq!(cache.output(), "new\n");
        }
    }
}

#[test]
#[ignore = "requires archived Cargo binaries"]
fn checksum_script_upgrade() {
    let cache = Cache::new(true);
    let script = cache.path("dep/build.rs");
    let time = script.metadata().unwrap().modified().unwrap();
    run(cache.prepare(producer("v3")));
    fs::write(&script, NEW).unwrap();
    fs::File::options()
        .write(true)
        .open(script)
        .unwrap()
        .set_modified(time)
        .unwrap();
    cache.verify("new\n");
}

#[test]
#[ignore = "requires archived Cargo binaries"]
fn v3_digest_upgrade() {
    for checksum in [false, true] {
        for mediated in [true, false] {
            let c = Cache::new(checksum);
            fs::remove_file(c.path("dep/build.rs")).unwrap();
            fs::write(
                c.path("dep/src/lib.rs"),
                r#"pub fn value()->&'static str{include_str!("my file")}"#,
            )
            .unwrap();
            fs::write(c.path("dep/src/my file"), "stale").unwrap();
            fs::write(c.path("swap"), "ready").unwrap();
            backdate(&c.path("swap"));
            let wrapper = c.path("swap.sh");
            fs::write(
                &wrapper,
                r#"#!/bin/sh
set -eu
"$@"
if [ "$2" = --crate-name ] && [ "$3" = dep ] && [ -f "$ROOT/swap" ]; then
    mv "$ROOT/swap" "$ROOT/dep/src/my file"
fi
"#,
            )
            .unwrap();
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
            let mut cmd = c.prepare(producer("v3"));
            cmd.env("RUSTC_WRAPPER", wrapper).env("ROOT", c.dir.path());
            run(cmd);
            assert_eq!(
                fs::read_to_string(c.path("dep/src/my file")).unwrap(),
                "ready"
            );
            if mediated {
                run(c.prepare(CARGO));
            }
            c.verify("ready\n");
        }
    }
}

#[test]
fn interrupted_upgrade() {
    for retry in [false, true] {
        let c = Cache::new(false);
        fs::create_dir_all(c.path("base/src")).unwrap();
        fs::write(
            c.path("base/Cargo.toml"),
            "[package]\nname='base'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        fs::write(c.path("base/src/lib.rs"), "pub const V:u32=1;").unwrap();
        let manifest = c.path("dep/Cargo.toml");
        let mut text = fs::read_to_string(&manifest).unwrap();
        text.push_str("[dependencies]\nbase={path='../base'}\n");
        fs::write(manifest, text).unwrap();
        run(c.prepare(CARGO));
        fs::write(c.path("base/src/lib.rs"), "pub const V:u32=2;").unwrap();
        let lib = c.path("dep/src/lib.rs");
        fs::write(&lib, "pub fn value()->u32{base::V}").unwrap();
        let wrapper = c.path("interrupt.sh");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
if [ "$2" = --crate-name ] && [ "$3" = dep ]; then
    echo "interrupted after base" >&2
    exit 1
fi
exec "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let out = c
            .prepare(CARGO)
            .env("RUSTC_WRAPPER", wrapper)
            .output()
            .unwrap();
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(
            !out.status.success()
                && log.contains("Compiling base ")
                && log.contains("interrupted after base"),
            "{log}"
        );
        backdate(&lib);
        if retry {
            run(c.prepare(CARGO));
        }
        c.verify("2\n");
    }
}

#[test]
#[ignore = "requires archived Cargo binaries"]
fn ordinary_compatibility() {
    for checksum in [false, true] {
        let c = Cache::new(checksum);
        let observe = |binary: &Path| {
            let log = run(c.command(binary));
            let flags: Vec<_> = log
                .lines()
                .filter(|s| s.contains("--crate-name"))
                .map(|s| s.to_owned())
                .collect();
            assert!(!flags.is_empty());
            let before = c.output();
            fs::write(c.path("dep/build.rs"), NEW).unwrap();
            backdate(&c.path("dep/build.rs"));
            run(c.command(binary));
            let stale_control = c.output();
            fs::write(c.path("src/main.rs"), "fn main(){missing();}").unwrap();
            let out = c.command(binary).output().unwrap();
            assert!(!out.status.success());
            let diagnostic = String::from_utf8(out.stderr)
                .unwrap()
                .lines()
                .filter(|s| s.starts_with("error"))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert!(diagnostic.iter().any(|s| s.contains("missing")));
            (flags, before, stale_control, diagnostic, out.status.code())
        };
        let reference = observe(&producer("pr"));
        fs::rename(c.path("target"), c.path("original")).unwrap();
        fs::write(c.path("dep/build.rs"), OLD).unwrap();
        fs::write(
            c.path("src/main.rs"),
            r#"fn main(){println!("{}",dep::value());}"#,
        )
        .unwrap();
        let actual = observe(Path::new(CARGO));
        assert_eq!(actual, reference);
    }
}

#[test]
fn cache_recovery_guidance() {
    let book = include_str!("../doc/book/src/reference/unstable.md");
    let section = book
        .split_once("## dependencies-only\n")
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let prose = section.split_whitespace().collect::<Vec<_>>().join(" ");
    for term in [
        "indistinguishable",
        "real build script",
        "placeholder",
        "cargo clean",
        "re-run",
        "--dependencies-only",
        "checksum",
        "ordinary",
    ] {
        assert!(prose.contains(term), "missing upgrade guidance: {term}");
    }
}
