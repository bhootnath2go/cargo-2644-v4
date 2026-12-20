//! Ordinary builds use Cargo's mtime checks even for inputs that cannot be hashed.
#![cfg(target_os = "linux")]

use std::fs;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};
use tempfile::{TempDir, tempdir};

struct Fixture(TempDir);

impl Fixture {
    fn new(fifo: bool) -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("dep/src")).unwrap();
        for (path, contents) in [
            (
                "Cargo.toml",
                "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\ndep={path='dep'}",
            ),
            ("src/main.rs", r#"fn main(){print!("{}",dep::VALUE);}"#),
            (
                "dep/Cargo.toml",
                "[package]\nname='dep'\nversion='0.1.0'\nedition='2021'",
            ),
            ("dep/src/lib.rs", r#"pub const VALUE:&str=env!("VALUE");"#),
            (
                "dep/build.rs",
                r#"
                use std::io::Write;
                fn main() {
                    println!("cargo:rerun-if-changed=watched");
                    let path = std::path::Path::new("watched");
                    let value = if path.is_file() { std::fs::read_to_string(path).unwrap() }
                                else { String::from("pipe") };
                    println!("cargo:rustc-env=VALUE={value}");
                    std::fs::OpenOptions::new().create(true).append(true)
                        .open("runs").unwrap().write_all(b"x").unwrap();
                }
            "#,
            ),
        ] {
            fs::write(root.join(path), contents).unwrap();
        }
        let input = root.join("dep/watched");
        if fifo {
            assert!(
                Command::new("mkfifo")
                    .arg(input)
                    .status()
                    .unwrap()
                    .success()
            );
        } else {
            fs::write(input, "old").unwrap();
        }
        Self(dir)
    }

    fn build(&self, prepare: bool, runs: usize, expected: &str) {
        // Bound a regression that tries to open the FIFO for reading.
        let mut cmd = Command::new("timeout");
        cmd.current_dir(self.0.path())
            .env_remove("CARGO_TARGET_DIR")
            .env("__CARGO_TEST_CHANNEL_OVERRIDE_DO_NOT_USE_THIS", "nightly")
            .args([
                "60",
                env!("CARGO_BIN_EXE_cargo"),
                "build",
                "--offline",
                "-v",
            ]);
        if prepare {
            cmd.args(["-Zunstable-options", "--dependencies-only"]);
        }
        let out = cmd.output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{log}");
        assert_eq!(
            fs::read(self.0.path().join("dep/runs")).unwrap().len(),
            runs,
            "{log}"
        );
        if !prepare {
            let app = Command::new(self.0.path().join("target/debug/app"))
                .output()
                .unwrap();
            assert!(app.status.success());
            assert_eq!(app.stdout, expected.as_bytes());
        }
    }

    fn warm(&self, runs: usize, expected: &str) {
        let binary = self.0.path().join("target/debug/app");
        let before = fs::metadata(&binary).unwrap().modified().unwrap();
        self.build(false, runs, expected);
        assert_eq!(fs::metadata(binary).unwrap().modified().unwrap(), before);
    }
}

#[test]
fn unchanged_fifo() {
    let f = Fixture::new(true);
    f.build(false, 1, "pipe");
    f.warm(1, "pipe");
    f.warm(1, "pipe");
}

#[test]
fn ordinary_file_freshness() {
    let f = Fixture::new(false);
    f.build(false, 1, "old");
    f.warm(1, "old");
    std::thread::sleep(Duration::from_secs(1));
    fs::write(f.0.path().join("dep/watched"), "new").unwrap();
    f.build(false, 2, "new");
    f.warm(2, "new");
}

#[test]
fn prepared_script_freshness() {
    let f = Fixture::new(false);
    f.build(true, 1, "");
    f.build(false, 1, "old");
    let path = f.0.path().join("dep/watched");
    fs::write(&path, "new").unwrap();
    fs::File::open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    f.build(false, 2, "new");
    f.warm(2, "new");
}

#[test]
fn prepared_fifo_is_unverified() {
    let f = Fixture::new(true);
    f.build(true, 1, "");
    f.build(false, 2, "pipe");
}
