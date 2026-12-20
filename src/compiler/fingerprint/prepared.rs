//! Additional evidence for local rustc units opted into dependency preparation.
//! The build lock serializes writers. An empty marker means an unfinished refresh.
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use cargo_util::{Sha256, collections::HashMap, paths};

use super::dep_info::{Checksum, ChecksumAlgo, EncodedDepInfo, parse_dep_info};
use super::{BuildRunner, CargoResult, Fingerprint, FingerprintMethod, LocalFingerprint, Unit};

pub(crate) struct Record {
    marker: PathBuf,
    short: PathBuf,
    dep: PathBuf,
}

impl Record {
    pub(crate) fn for_unit(runner: &BuildRunner<'_, '_>, unit: &Unit) -> Option<Self> {
        if !unit.is_local()
            || unit.mode.is_run_custom_build()
            || unit.mode.is_doc()
            || unit.mode.is_doc_scrape()
            || unit.mode.is_doc_test()
        {
            return None;
        }
        let short = runner.files().fingerprint_file_path(unit, "");
        let marker = short.with_extension("prepared");
        let dep = runner.files().fingerprint_file_path(unit, "dep-");
        if !runner.bcx.build_config.dependencies_only
            && !marker.exists()
            && !runner
                .files()
                .fingerprint_file_path(unit, "prepared-")
                .exists()
            && !(unit.target.is_custom_build() && Self::has_legacy_script_checksum(&short, &dep))
        {
            return None;
        }
        // V3's prepared- prefix and V2's script checksum establish provenance
        // only. Without a current seal, valid() forces a fresh compilation.
        Some(Self { marker, short, dep })
    }

    // V2 saved a script checksum even for timestamp-based preparation. Use
    // the saved mode, since the new invocation can change freshness settings.
    // The old path can be a resolved symlink target, so never open it to
    // decide whether the script at the current path is fresh.
    fn has_legacy_script_checksum(short: &Path, dep: &Path) -> bool {
        let Some(info) = fs::read(dep)
            .ok()
            .and_then(|bytes| EncodedDepInfo::parse(&bytes))
        else {
            return false;
        };
        if !info.files.iter().any(|(_, _, checksum)| checksum.is_some()) {
            return false;
        }
        let Some(old) = fs::read(short.with_extension("json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Fingerprint>(&bytes).ok())
        else {
            return false;
        };
        // Ordinary checksum builds and explicit rustc checksum flags can
        // produce the same dep-info. Keep those on Cargo's ordinary path.
        !old.rustflags
            .iter()
            .any(|flag| flag.contains("checksum-hash-algorithm"))
            && matches!(
                old.local.lock().unwrap().as_slice(),
                [LocalFingerprint::CheckDepInfo {
                    fingerprint: FingerprintMethod::Mtime,
                    ..
                }]
            )
    }

    /// An earlier ordinary build may have only timestamp evidence. Do not
    /// fingerprint the placeholders or disturb the executable during preparation.
    /// An empty marker makes the next normal build establish fresh evidence.
    pub(crate) fn mark_skipped(&self) -> CargoResult<()> {
        if self.short.try_exists()? {
            // Concurrent preparations must never truncate a published record.
            match File::create_new(&self.marker) {
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    fn seal(&self) -> CargoResult<String> {
        let hash = |path: &Path| -> CargoResult<String> {
            Ok(Sha256::new().update_path(path)?.finish_hex())
        };
        Ok(format!(
            // v1 stored resolved symlink targets and cannot prove current inputs.
            "v2:{}:{}:{}",
            hash(&self.short)?,
            hash(&self.short.with_extension("json"))?,
            hash(&self.dep)?
        ))
    }

    pub(super) fn valid(&self) -> bool {
        fs::read_to_string(&self.marker)
            .is_ok_and(|saved| !saved.is_empty() && self.seal().is_ok_and(|actual| actual == saved))
    }

    pub(super) fn invalidate(&self) -> CargoResult<()> {
        paths::write(&self.marker, b"")?;
        Ok(())
    }

    pub(super) fn publish(&self) -> CargoResult<()> {
        if self.dep.is_file() {
            paths::write_atomic(&self.marker, self.seal()?.as_bytes())?;
        }
        Ok(())
    }

    // Previous dep-info supplies candidate paths only, never trusted digests.
    // A newly discovered input without a compiler checksum stays unverified
    // until a build that could observe it before rustc started.
    pub(crate) fn capture(
        &self,
        source: Option<&Path>,
        pkg: &Path,
        build: &Path,
        ws: &Path,
    ) -> CargoResult<HashMap<PathBuf, (u64, Checksum)>> {
        let mut files = parse_dep_info(pkg, build, ws, &self.dep)?
            .unwrap_or_default()
            .files;
        if let Some(source) = source {
            files.insert(source.to_owned(), None);
        }
        let mut before = HashMap::default();
        for path in files.into_keys() {
            // Opening follows the link, but the key must remain the path
            // rustc reports, even if several paths currently alias one file.
            if let Ok(file) = File::open(&path)
                && let Ok(meta) = file.metadata()
                && meta.is_file()
                && let Ok(sum) = Checksum::compute(ChecksumAlgo::Blake3, file)
            {
                before.insert(path, (meta.len(), sum));
            }
        }
        // A successful process that emitted no dep-info must not inherit old evidence.
        if self.dep.exists() {
            paths::remove_file(&self.dep)?;
        }
        Ok(before)
    }
}
