//! Safe ZIP archive importer for song and chart packages (`package.toml`).
//!
//! Supports single-package archives (`<song_dir>/package.toml`), flat package archives
//! (`package.toml` at archive root), and multi-package packs (`<pack>/<song_a>/package.toml`,
//! `<pack>/<song_b>/package.toml`), while enforcing path-traversal, symlink, and zip-bomb guards.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;
use zip::ZipArchive;

use crate::core::package::{
    resolve_package_relative_path, validate_id_segment, PackageManifest, PACKAGE_MANIFEST_FILENAME,
};

/// Maximum number of entries permitted inside a single imported ZIP archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 4_096;

/// Maximum uncompressed byte size permitted for a `package.toml` manifest (1 MiB).
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Maximum uncompressed byte size permitted for a single file inside a ZIP archive (512 MiB).
pub const MAX_SINGLE_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// Maximum cumulative uncompressed bytes extracted from a single ZIP archive (2 GiB).
pub const MAX_TOTAL_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors that can occur while importing song packages from a ZIP archive.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ZipImportError {
    #[error("Failed to open ZIP archive '{path}': {reason}")]
    OpenFailed { path: PathBuf, reason: String },

    #[error("Invalid ZIP archive '{path}': {reason}")]
    ArchiveInvalid { path: PathBuf, reason: String },

    #[error("Unsafe path '{entry}' inside ZIP archive: path traversal and absolute paths are prohibited")]
    UnsafeArchivePath { entry: String },

    #[error("Symlink entry '{entry}' inside ZIP archive is prohibited")]
    SymlinkNotAllowed { entry: String },

    #[error("ZIP archive exceeds safety limit: {reason}")]
    ResourceLimitExceeded { reason: String },

    #[error("No song packages ('{PACKAGE_MANIFEST_FILENAME}') found in ZIP archive '{path}'")]
    NoPackagesFound { path: PathBuf },

    #[error("Invalid package manifest '{entry}' in ZIP archive: {reason}")]
    InvalidManifest { entry: String, reason: String },

    #[error("I/O error at '{path}': {reason}")]
    IoError { path: PathBuf, reason: String },
}

/// Summary metadata for a single newly imported song/chart package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPackageInfo {
    pub package_id: String,
    pub package_name: Option<String>,
    pub dest_dir: PathBuf,
    pub song_count: usize,
    pub chart_count: usize,
}

/// Outcome report of importing one or more song package ZIP archives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZipImportReport {
    /// Newly extracted packages added to `songs_root`.
    pub imported: Vec<ImportedPackageInfo>,
    /// Package IDs skipped because a package with the same `package.id` already exists.
    pub skipped_existing: Vec<String>,
}

impl ZipImportReport {
    /// Number of newly imported packages.
    pub fn imported_count(&self) -> usize {
        self.imported.len()
    }

    /// Number of duplicate packages skipped without overwriting existing data.
    pub fn skipped_count(&self) -> usize {
        self.skipped_existing.len()
    }

    /// Appends another report's counts and entries into `self`.
    pub fn merge(&mut self, other: ZipImportReport) {
        self.imported.extend(other.imported);
        self.skipped_existing.extend(other.skipped_existing);
    }

    /// Formats a concise human-readable status message describing the import result.
    pub fn summary_message(&self) -> String {
        match (self.imported_count(), self.skipped_count()) {
            (0, 0) => "No packages imported".to_string(),
            (imp, 0) => format!("Imported {} package(s)", imp),
            (0, skip) => format!("Skipped {} existing package(s)", skip),
            (imp, skip) => format!("Imported {} package(s), skipped {} existing", imp, skip),
        }
    }
}

/// RAII guard that removes the temporary staging directory on drop.
struct StagingDirGuard {
    path: PathBuf,
}

impl StagingDirGuard {
    fn create_in(songs_root: &Path) -> Result<Self, ZipImportError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir_name = format!(".emmg_import_staging_{}_{}_{}", pid, nanos, seq);
        let path = songs_root.join(dir_name);
        fs::create_dir_all(&path).map_err(|e| ZipImportError::IoError {
            path: path.clone(),
            reason: e.to_string(),
        })?;
        Ok(Self { path })
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug)]
struct IndexedEntry {
    archive_index: usize,
    clean_path: PathBuf,
}

#[derive(Debug)]
struct CandidatePackage {
    prefix: PathBuf,
    manifest_entry: String,
    manifest: PackageManifest,
}

/// Sanitizes a raw ZIP entry name, normalizing `\` separators to `/`, rejecting
/// absolute paths, drive prefixes, null bytes, and parent-directory traversal (`..`),
/// and filtering out OS metadata artifacts (`__MACOSX`, `.DS_Store`, `Thumbs.db`, `._*`).
///
/// Returns `Ok(None)` when the entry is an empty root `./` or an ignored OS metadata file.
pub fn sanitize_zip_entry_path(raw: &str) -> Result<Option<PathBuf>, ZipImportError> {
    if raw.contains('\0') {
        return Err(ZipImportError::UnsafeArchivePath {
            entry: raw.to_string(),
        });
    }

    let normalized_slashes = raw.replace('\\', "/");
    if normalized_slashes.starts_with('/') {
        return Err(ZipImportError::UnsafeArchivePath {
            entry: raw.to_string(),
        });
    }

    let mut clean = PathBuf::new();
    for segment in normalized_slashes.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(ZipImportError::UnsafeArchivePath {
                entry: raw.to_string(),
            });
        }
        // Reject Windows drive prefixes (e.g. "C:", "./C:") and NTFS alternate data stream colons.
        if segment.contains(':') {
            return Err(ZipImportError::UnsafeArchivePath {
                entry: raw.to_string(),
            });
        }
        // Verify `Path` treats this strictly as a single `Component::Normal`.
        let mut comps = Path::new(segment).components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(part)), None) => clean.push(part),
            _ => {
                return Err(ZipImportError::UnsafeArchivePath {
                    entry: raw.to_string(),
                });
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Ok(None);
    }

    if is_ignored_os_metadata(&clean) {
        return Ok(None);
    }

    Ok(Some(clean))
}

fn is_ignored_os_metadata(path: &Path) -> bool {
    for comp in path.components() {
        if let Component::Normal(os) = comp {
            let s = os.to_string_lossy();
            if s == "__MACOSX" || s == ".DS_Store" || s.eq_ignore_ascii_case("Thumbs.db") {
                return true;
            }
        }
    }
    if let Some(fname) = path.file_name().map(|f| f.to_string_lossy()) {
        if fname.starts_with("._") {
            return true;
        }
    }
    false
}

/// Validates all package-relative asset paths referenced inside a parsed `PackageManifest`.
fn validate_manifest_asset_paths(
    manifest: &PackageManifest,
    manifest_entry: &str,
) -> Result<(), ZipImportError> {
    let dummy_root = Path::new("package_root");
    for song in &manifest.songs {
        validate_id_segment(&song.id, "songs.id").map_err(|e| ZipImportError::InvalidManifest {
            entry: manifest_entry.to_string(),
            reason: e.to_string(),
        })?;
        resolve_package_relative_path(dummy_root, &song.audio).map_err(|e| {
            ZipImportError::InvalidManifest {
                entry: manifest_entry.to_string(),
                reason: e.to_string(),
            }
        })?;
        if let Some(ref jacket) = song.jacket {
            if !jacket.is_empty() {
                resolve_package_relative_path(dummy_root, jacket).map_err(|e| {
                    ZipImportError::InvalidManifest {
                        entry: manifest_entry.to_string(),
                        reason: e.to_string(),
                    }
                })?;
            }
        }
    }

    for chart in &manifest.charts {
        validate_id_segment(&chart.id, "charts.id").map_err(|e| {
            ZipImportError::InvalidManifest {
                entry: manifest_entry.to_string(),
                reason: e.to_string(),
            }
        })?;
        resolve_package_relative_path(dummy_root, &chart.file).map_err(|e| {
            ZipImportError::InvalidManifest {
                entry: manifest_entry.to_string(),
                reason: e.to_string(),
            }
        })?;
        if let Some(ref jacket) = chart.jacket {
            if !jacket.is_empty() {
                resolve_package_relative_path(dummy_root, jacket).map_err(|e| {
                    ZipImportError::InvalidManifest {
                        entry: manifest_entry.to_string(),
                        reason: e.to_string(),
                    }
                })?;
            }
        }
    }
    Ok(())
}

/// Collects all `package.id` values already present in immediate subdirectories of `songs_root`.
fn collect_existing_package_ids(songs_root: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(read_dir) = fs::read_dir(songs_root) else {
        return ids;
    };
    for entry in read_dir.flatten() {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let manifest_path = dir_path.join(PACKAGE_MANIFEST_FILENAME);
        if !manifest_path.is_file() {
            continue;
        }
        if let Ok(manifest) = PackageManifest::load_from_file(&manifest_path) {
            ids.insert(manifest.package.id);
        }
    }
    ids
}

/// Selects a non-colliding destination directory under `songs_root` for a newly imported package.
fn choose_destination_dir(songs_root: &Path, prefix: &Path, package_id: &str) -> PathBuf {
    if let Some(Component::Normal(folder_os)) = prefix.components().next_back() {
        let folder_str = folder_os.to_string_lossy();
        if !folder_str.is_empty() && !folder_str.starts_with('.') {
            let candidate = songs_root.join(folder_os);
            if !candidate.exists() {
                return candidate;
            }
        }
    }

    let base_name = if package_id.starts_with('.') {
        format!("pkg_{}", package_id.trim_start_matches('.'))
    } else {
        package_id.to_string()
    };

    let primary = songs_root.join(&base_name);
    if !primary.exists() {
        return primary;
    }

    let mut suffix = 1usize;
    loop {
        let candidate = songs_root.join(format!("{}_{}", base_name, suffix));
        if !candidate.exists() {
            return candidate;
        }
        suffix += 1;
    }
}

/// Imports song/chart package directories from a `.zip` file into `songs_root`.
///
/// - Discovers every `package.toml` inside the archive (single directory, multi-song pack, or flat root).
/// - Validates all archive entry paths and manifests before modifying `songs_root`.
/// - Skips packages whose `package.id` already exists in `songs_root` (or appeared earlier in the same archive),
///   leaving existing packages untouched.
/// - Extracts each new package into a temporary staging directory and atomically renames it into `songs_root`.
pub fn import_song_packages_from_zip(
    zip_path: &Path,
    songs_root: &Path,
) -> Result<ZipImportReport, ZipImportError> {
    let file = File::open(zip_path).map_err(|e| ZipImportError::OpenFailed {
        path: zip_path.to_path_buf(),
        reason: e.to_string(),
    })?;

    let mut archive = ZipArchive::new(file).map_err(|e| ZipImportError::ArchiveInvalid {
        path: zip_path.to_path_buf(),
        reason: e.to_string(),
    })?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(ZipImportError::ResourceLimitExceeded {
            reason: format!(
                "archive contains {} entries (maximum allowed is {})",
                archive.len(),
                MAX_ARCHIVE_ENTRIES
            ),
        });
    }

    // Pass 1: Validate all entry paths, reject symlinks/duplicates, and parse all `package.toml` manifests.
    let mut indexed_files: Vec<IndexedEntry> = Vec::new();
    let mut seen_clean_paths: HashSet<PathBuf> = HashSet::new();
    let mut candidates: Vec<CandidatePackage> = Vec::new();

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| ZipImportError::ArchiveInvalid {
                path: zip_path.to_path_buf(),
                reason: e.to_string(),
            })?;

        let raw_name = entry.name().to_string();
        if entry.is_symlink() {
            return Err(ZipImportError::SymlinkNotAllowed { entry: raw_name });
        }

        let Some(clean_path) = sanitize_zip_entry_path(&raw_name)? else {
            continue;
        };

        if entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }

        if entry.size() > MAX_SINGLE_FILE_BYTES {
            return Err(ZipImportError::ResourceLimitExceeded {
                reason: format!(
                    "entry '{}' declared size {} exceeds single-file limit ({} bytes)",
                    raw_name,
                    entry.size(),
                    MAX_SINGLE_FILE_BYTES
                ),
            });
        }

        if !seen_clean_paths.insert(clean_path.clone()) {
            return Err(ZipImportError::ArchiveInvalid {
                path: zip_path.to_path_buf(),
                reason: format!(
                    "duplicate normalized file path '{}' in archive",
                    clean_path.display()
                ),
            });
        }

        if clean_path.file_name() == Some(OsStr::new(PACKAGE_MANIFEST_FILENAME)) {
            let mut manifest_bytes = Vec::new();
            (&mut entry)
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_end(&mut manifest_bytes)
                .map_err(|e| ZipImportError::ArchiveInvalid {
                    path: zip_path.to_path_buf(),
                    reason: e.to_string(),
                })?;

            if manifest_bytes.len() as u64 > MAX_MANIFEST_BYTES {
                return Err(ZipImportError::ResourceLimitExceeded {
                    reason: format!(
                        "manifest '{}' exceeds {} bytes",
                        raw_name, MAX_MANIFEST_BYTES
                    ),
                });
            }

            let manifest_str = String::from_utf8(manifest_bytes).map_err(|e| {
                ZipImportError::InvalidManifest {
                    entry: raw_name.clone(),
                    reason: format!("manifest is not valid UTF-8: {}", e),
                }
            })?;

            let manifest = PackageManifest::from_toml_str(&manifest_str).map_err(|e| {
                ZipImportError::InvalidManifest {
                    entry: raw_name.clone(),
                    reason: e.to_string(),
                }
            })?;

            validate_id_segment(&manifest.package.id, "package.id").map_err(|e| {
                ZipImportError::InvalidManifest {
                    entry: raw_name.clone(),
                    reason: e.to_string(),
                }
            })?;

            validate_manifest_asset_paths(&manifest, &raw_name)?;

            let prefix = clean_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();

            candidates.push(CandidatePackage {
                prefix,
                manifest_entry: raw_name,
                manifest,
            });
        }

        indexed_files.push(IndexedEntry {
            archive_index: idx,
            clean_path,
        });
    }

    if candidates.is_empty() {
        return Err(ZipImportError::NoPackagesFound {
            path: zip_path.to_path_buf(),
        });
    }

    // Sort candidates deterministically by prefix path.
    candidates.sort_by(|a, b| {
        a.prefix
            .cmp(&b.prefix)
            .then_with(|| a.manifest_entry.cmp(&b.manifest_entry))
    });

    // Map each file entry to the deepest matching candidate package prefix.
    let mut package_files: Vec<Vec<(usize, PathBuf)>> = vec![Vec::new(); candidates.len()];
    for item in &indexed_files {
        let mut best_match: Option<(usize, usize)> = None;
        for (cand_idx, cand) in candidates.iter().enumerate() {
            if item.clean_path.starts_with(&cand.prefix) {
                let depth = cand.prefix.components().count();
                if best_match.is_none_or(|(_, best_depth)| depth > best_depth) {
                    best_match = Some((cand_idx, depth));
                }
            }
        }
        if let Some((cand_idx, _)) = best_match {
            if let Ok(rel_in_pkg) = item.clean_path.strip_prefix(&candidates[cand_idx].prefix) {
                if !rel_in_pkg.as_os_str().is_empty() {
                    package_files[cand_idx].push((item.archive_index, rel_in_pkg.to_path_buf()));
                }
            }
        }
    }

    fs::create_dir_all(songs_root).map_err(|e| ZipImportError::IoError {
        path: songs_root.to_path_buf(),
        reason: e.to_string(),
    })?;

    let mut known_package_ids = collect_existing_package_ids(songs_root);
    let staging = StagingDirGuard::create_in(songs_root)?;
    let mut total_extracted_bytes: u64 = 0;
    let mut report = ZipImportReport::default();
    let mut copy_buf = vec![0u8; 64 * 1024];

    // Pass 2A: Stage and verify all new packages inside `staging.path` before touching `songs_root`.
    struct StagedPackage {
        staging_dir: PathBuf,
        prefix: PathBuf,
        package_id: String,
        package_name: Option<String>,
        song_count: usize,
        chart_count: usize,
    }

    let mut staged_packages: Vec<StagedPackage> = Vec::new();

    for (cand_idx, cand) in candidates.into_iter().enumerate() {
        let pkg_id = cand.manifest.package.id.clone();
        if !known_package_ids.insert(pkg_id.clone()) {
            report.skipped_existing.push(pkg_id);
            continue;
        }

        let staging_pkg_dir = staging.path.join(format!("pkg_{}", cand_idx));
        fs::create_dir_all(&staging_pkg_dir).map_err(|e| ZipImportError::IoError {
            path: staging_pkg_dir.clone(),
            reason: e.to_string(),
        })?;

        for (archive_index, rel_in_pkg) in &package_files[cand_idx] {
            let out_path = staging_pkg_dir.join(rel_in_pkg);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| ZipImportError::IoError {
                    path: parent.to_path_buf(),
                    reason: e.to_string(),
                })?;
            }

            let mut entry =
                archive
                    .by_index(*archive_index)
                    .map_err(|e| ZipImportError::ArchiveInvalid {
                        path: zip_path.to_path_buf(),
                        reason: e.to_string(),
                    })?;

            let mut out_file = File::create(&out_path).map_err(|e| ZipImportError::IoError {
                path: out_path.clone(),
                reason: e.to_string(),
            })?;

            let mut file_bytes: u64 = 0;
            loop {
                let n = entry
                    .read(&mut copy_buf)
                    .map_err(|e| ZipImportError::ArchiveInvalid {
                        path: zip_path.to_path_buf(),
                        reason: e.to_string(),
                    })?;
                if n == 0 {
                    break;
                }
                file_bytes = file_bytes.saturating_add(n as u64);
                total_extracted_bytes = total_extracted_bytes.saturating_add(n as u64);

                if file_bytes > MAX_SINGLE_FILE_BYTES {
                    return Err(ZipImportError::ResourceLimitExceeded {
                        reason: format!(
                            "extracted file '{}' exceeded single-file limit ({} bytes)",
                            rel_in_pkg.display(),
                            MAX_SINGLE_FILE_BYTES
                        ),
                    });
                }
                if total_extracted_bytes > MAX_TOTAL_EXTRACTED_BYTES {
                    return Err(ZipImportError::ResourceLimitExceeded {
                        reason: format!(
                            "archive exceeded total extraction limit ({} bytes)",
                            MAX_TOTAL_EXTRACTED_BYTES
                        ),
                    });
                }

                out_file
                    .write_all(&copy_buf[..n])
                    .map_err(|e| ZipImportError::IoError {
                        path: out_path.clone(),
                        reason: e.to_string(),
                    })?;
            }
            out_file.flush().map_err(|e| ZipImportError::IoError {
                path: out_path.clone(),
                reason: e.to_string(),
            })?;
        }

        staged_packages.push(StagedPackage {
            staging_dir: staging_pkg_dir,
            prefix: cand.prefix,
            package_id: pkg_id,
            package_name: cand.manifest.package.name,
            song_count: cand.manifest.songs.len(),
            chart_count: cand.manifest.charts.len(),
        });
    }

    // Pass 2B: Commit all verified staged packages into `songs_root`, rolling back on rename failure.
    let mut committed_dirs: Vec<PathBuf> = Vec::with_capacity(staged_packages.len());
    for staged in staged_packages {
        let dest_dir = choose_destination_dir(songs_root, &staged.prefix, &staged.package_id);
        if let Err(e) = fs::rename(&staged.staging_dir, &dest_dir) {
            for dir in &committed_dirs {
                let _ = fs::remove_dir_all(dir);
            }
            return Err(ZipImportError::IoError {
                path: dest_dir,
                reason: e.to_string(),
            });
        }
        committed_dirs.push(dest_dir.clone());
        report.imported.push(ImportedPackageInfo {
            package_id: staged.package_id,
            package_name: staged.package_name,
            dest_dir,
            song_count: staged.song_count,
            chart_count: staged.chart_count,
        });
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_zip_file(dir: &Path, zip_name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let zip_path = dir.join(zip_name);
        let file = File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, opts).unwrap();
            } else {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap();
        zip_path
    }

    fn sample_manifest_toml(pkg_id: &str, title: &str) -> String {
        format!(
            r#"[package]
id = "{pkg_id}"
name = "{title} Pack"

[[songs]]
id = "main"
title = "{title}"
artist = "Test Artist"
bpm = 140.0
audio = "audio.wav"

[[charts]]
id = "4k_normal"
song = "main"
file = "chart_4k.json"
difficulty_name = "Normal"
difficulty_level = 5
mode = "4K"
"#
        )
    }

    #[test]
    fn test_sanitize_zip_entry_path_blocks_traversal_and_ignores_macos_metadata() {
        assert!(matches!(
            sanitize_zip_entry_path("../evil/package.toml"),
            Err(ZipImportError::UnsafeArchivePath { .. })
        ));
        assert!(matches!(
            sanitize_zip_entry_path("song/../../evil.txt"),
            Err(ZipImportError::UnsafeArchivePath { .. })
        ));
        assert!(matches!(
            sanitize_zip_entry_path("/etc/passwd"),
            Err(ZipImportError::UnsafeArchivePath { .. })
        ));
        assert!(matches!(
            sanitize_zip_entry_path("C:\\Windows\\system.ini"),
            Err(ZipImportError::UnsafeArchivePath { .. })
        ));
        assert_eq!(
            sanitize_zip_entry_path("__MACOSX/my_song/._package.toml").unwrap(),
            None
        );
        assert_eq!(
            sanitize_zip_entry_path("my_song/.DS_Store").unwrap(),
            None
        );
        assert_eq!(
            sanitize_zip_entry_path("./my_song\\charts\\4k.json").unwrap(),
            Some(PathBuf::from("my_song/charts/4k.json"))
        );
        let _ = Cursor::new(Vec::<u8>::new());
    }

    #[test]
    fn test_import_single_song_directory_and_skip_duplicate() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_root = tmp.path().join("songs");
        let manifest = sample_manifest_toml("alpha_song", "Alpha");

        let zip_path = build_zip_file(
            tmp.path(),
            "alpha.zip",
            &[
                ("alpha_dir/", b""),
                ("alpha_dir/package.toml", manifest.as_bytes()),
                ("alpha_dir/audio.wav", b"RIFF_DUMMY"),
                ("alpha_dir/chart_4k.json", b"{}"),
                ("__MACOSX/alpha_dir/._package.toml", b"\x00\x05\x16\x07"),
            ],
        );

        let first = import_song_packages_from_zip(&zip_path, &songs_root).unwrap();
        assert_eq!(first.imported_count(), 1);
        assert_eq!(first.skipped_count(), 0);
        assert_eq!(first.imported[0].package_id, "alpha_song");
        assert_eq!(first.imported[0].dest_dir, songs_root.join("alpha_dir"));
        assert!(songs_root.join("alpha_dir/package.toml").is_file());
        assert!(!songs_root.join("__MACOSX").exists());

        // Modify file in existing package to verify re-importing skips without overwriting.
        fs::write(songs_root.join("alpha_dir/audio.wav"), b"ORIGINAL_UNTOUCHED").unwrap();

        let second = import_song_packages_from_zip(&zip_path, &songs_root).unwrap();
        assert_eq!(second.imported_count(), 0);
        assert_eq!(second.skipped_existing, vec!["alpha_song".to_string()]);
        assert_eq!(
            fs::read(songs_root.join("alpha_dir/audio.wav")).unwrap(),
            b"ORIGINAL_UNTOUCHED"
        );
    }

    #[test]
    fn test_import_multi_package_zip_and_flat_root_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_root = tmp.path().join("songs");
        let m1 = sample_manifest_toml("pack_one", "One");
        let m2 = sample_manifest_toml("pack_two", "Two");

        let pack_zip = build_zip_file(
            tmp.path(),
            "bundle.zip",
            &[
                ("bundle_v1/README.txt", b"pack readme"),
                ("bundle_v1/one/package.toml", m1.as_bytes()),
                ("bundle_v1/one/audio.wav", b"1"),
                ("bundle_v1/one/chart_4k.json", b"{}"),
                ("bundle_v1/two/package.toml", m2.as_bytes()),
                ("bundle_v1/two/audio.wav", b"2"),
                ("bundle_v1/two/chart_4k.json", b"{}"),
            ],
        );

        let rep = import_song_packages_from_zip(&pack_zip, &songs_root).unwrap();
        assert_eq!(rep.imported_count(), 2);
        assert!(songs_root.join("one/package.toml").is_file());
        assert!(songs_root.join("two/package.toml").is_file());

        // Flat root zip (no enclosing folder inside archive)
        let m3 = sample_manifest_toml("flat_pkg", "Flat");
        let flat_zip = build_zip_file(
            tmp.path(),
            "flat.zip",
            &[
                ("package.toml", m3.as_bytes()),
                ("audio.wav", b"3"),
                ("chart_4k.json", b"{}"),
            ],
        );

        let rep_flat = import_song_packages_from_zip(&flat_zip, &songs_root).unwrap();
        assert_eq!(rep_flat.imported_count(), 1);
        assert_eq!(rep_flat.imported[0].dest_dir, songs_root.join("flat_pkg"));
        assert!(songs_root.join("flat_pkg/package.toml").is_file());
    }
}
