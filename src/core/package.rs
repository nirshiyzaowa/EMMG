//! Package manifest (`package.toml`), content ID references (`package_id/item_id`),
//! and cross-package song/chart catalog resolution.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::core::chart::{Chart, ChartValidationError};

/// Standard manifest filename inside every song/chart package directory.
pub const PACKAGE_MANIFEST_FILENAME: &str = "package.toml";

/// Default preview loop duration in milliseconds when omitted from a song manifest entry.
const DEFAULT_PREVIEW_DURATION_MS: f64 = 10000.0;

/// Errors that can occur when parsing content IDs, manifests, or package paths.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum PackageError {
    #[error("Invalid content ID '{raw}': expected '<package_id>/<item_id>'")]
    InvalidContentIdFormat { raw: String },

    #[error("Invalid ID segment '{segment}' in {context}: must be non-empty ASCII [A-Za-z0-9._-] and not '.' or '..'")]
    InvalidIdSegment { segment: String, context: String },

    #[error("Unsafe relative path '{path}': absolute paths and parent traversal ('..') are not allowed")]
    UnsafeRelativePath { path: String },

    #[error("Failed to read manifest at '{path}': {reason}")]
    ManifestReadError { path: PathBuf, reason: String },

    #[error("Failed to parse manifest at '{path}': {reason}")]
    ManifestParseError { path: PathBuf, reason: String },
}

/// Non-fatal diagnostic emitted while scanning a directory of packages.
#[derive(Debug, Clone, PartialEq)]
pub enum PackageDiagnostic {
    ManifestReadError {
        package_dir: PathBuf,
        reason: String,
    },
    ManifestParseError {
        manifest_path: PathBuf,
        reason: String,
    },
    InvalidPackageId {
        manifest_path: PathBuf,
        package_id: String,
        reason: String,
    },
    DuplicatePackageId {
        package_id: String,
        package_dir: PathBuf,
    },
    InvalidSongEntry {
        package_id: String,
        song_id: String,
        reason: String,
    },
    DuplicateSongId {
        song_id: ContentId,
    },
    InvalidChartEntry {
        package_id: String,
        chart_id: String,
        reason: String,
    },
    DuplicateChartId {
        chart_id: ContentId,
    },
    UnresolvedSongReference {
        chart_id: ContentId,
        song_ref: String,
    },
    ChartLoadError {
        chart_id: ContentId,
        chart_path: PathBuf,
        reason: String,
    },
    ChartValidationFailed {
        chart_id: ContentId,
        chart_path: PathBuf,
        error: ChartValidationError,
    },
}

/// Validates a single identifier segment (`package_id` or `item_id`).
pub fn validate_id_segment(segment: &str, context: &str) -> Result<(), PackageError> {
    if segment.is_empty() || segment == "." || segment == ".." {
        return Err(PackageError::InvalidIdSegment {
            segment: segment.to_string(),
            context: context.to_string(),
        });
    }
    let valid_chars = segment
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    if !valid_chars {
        return Err(PackageError::InvalidIdSegment {
            segment: segment.to_string(),
            context: context.to_string(),
        });
    }
    Ok(())
}

/// Canonical identifier for a song or chart resource: `<package_id>/<item_id>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId {
    package_id: String,
    item_id: String,
}

impl ContentId {
    /// Creates a validated `ContentId` from `package_id` and `item_id`.
    pub fn new(
        package_id: impl Into<String>,
        item_id: impl Into<String>,
    ) -> Result<Self, PackageError> {
        let package_id = package_id.into();
        let item_id = item_id.into();
        validate_id_segment(&package_id, "package_id")?;
        validate_id_segment(&item_id, "item_id")?;
        Ok(Self {
            package_id,
            item_id,
        })
    }

    /// Parses a canonical `<package_id>/<item_id>` string.
    pub fn parse(raw: &str) -> Result<Self, PackageError> {
        let mut parts = raw.split('/');
        let pkg = parts.next();
        let item = parts.next();
        let extra = parts.next();
        match (pkg, item, extra) {
            (Some(p), Some(i), None) => Self::new(p, i),
            _ => Err(PackageError::InvalidContentIdFormat {
                raw: raw.to_string(),
            }),
        }
    }

    /// Resolves either a canonical `<package_id>/<item_id>` reference or a local
    /// `<item_id>` shorthand against `default_package_id`.
    pub fn resolve(raw: &str, default_package_id: &str) -> Result<Self, PackageError> {
        if raw.contains('/') {
            Self::parse(raw)
        } else {
            Self::new(default_package_id, raw)
        }
    }

    /// Returns the package ID component.
    pub fn package_id(&self) -> &str {
        &self.package_id
    }

    /// Returns the package-local item ID component.
    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    /// Returns the canonical `<package_id>/<item_id>` representation.
    pub fn as_canonical(&self) -> String {
        format!("{}/{}", self.package_id, self.item_id)
    }
}

impl fmt::Display for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.package_id, self.item_id)
    }
}

impl FromStr for ContentId {
    type Err = PackageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for ContentId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_canonical())
    }
}

impl<'de> Deserialize<'de> for ContentId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        ContentId::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Resolves a manifest-declared relative path within `package_dir`, rejecting
/// absolute paths and parent-directory traversal (`..`).
pub fn resolve_package_relative_path(
    package_dir: &Path,
    relative: &str,
) -> Result<PathBuf, PackageError> {
    if relative.is_empty() || relative.contains('\\') || relative.contains('\0') {
        return Err(PackageError::UnsafeRelativePath {
            path: relative.to_string(),
        });
    }
    let rel_path = Path::new(relative);
    if rel_path.is_absolute() {
        return Err(PackageError::UnsafeRelativePath {
            path: relative.to_string(),
        });
    }
    let mut normalized = PathBuf::new();
    for component in rel_path.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PackageError::UnsafeRelativePath {
                    path: relative.to_string(),
                });
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(PackageError::UnsafeRelativePath {
            path: relative.to_string(),
        });
    }
    Ok(package_dir.join(normalized))
}

/// Root schema of a `package.toml` manifest file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageManifest {
    /// Package-level metadata.
    pub package: PackageMetadata,
    /// Songs bundled in this package (may be empty for chart-only packages).
    #[serde(default)]
    pub songs: Vec<SongManifestEntry>,
    /// Charts bundled in this package (may be empty for song-only packages).
    #[serde(default)]
    pub charts: Vec<ChartManifestEntry>,
}

impl PackageManifest {
    /// Parses a `PackageManifest` from a TOML string.
    pub fn from_toml_str(content: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(content)
    }

    /// Serializes this manifest into a pretty-printed TOML string.
    pub fn to_toml_string(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Loads and parses a `package.toml` file from disk.
    pub fn load_from_file(path: &Path) -> Result<Self, PackageError> {
        let content = std::fs::read_to_string(path).map_err(|e| PackageError::ManifestReadError {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
        Self::from_toml_str(&content).map_err(|e| PackageError::ManifestParseError {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })
    }
}

/// Package-level metadata in `[package]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageMetadata {
    /// Globally unique package identifier (used as `<package_id>/<item_id>` prefix).
    pub id: String,
    /// Human-readable display name for the package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional semantic version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional package author or pack creator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Optional package description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Song asset entry declared under `[[songs]]` in `package.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SongManifestEntry {
    /// Package-local song identifier (canonical ID: `<package_id>/<id>`).
    pub id: String,
    /// Song title.
    pub title: String,
    /// Song artist / composer.
    pub artist: String,
    /// Optional song source / album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Optional display / base BPM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    /// Package-relative path to audio file (e.g. `"audio.wav"` or `"audio/track.ogg"`).
    pub audio: String,
    /// Optional package-relative path to jacket image (e.g. `"jacket.png"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jacket: Option<String>,
    /// Optional preview start timestamp in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_start_ms: Option<f64>,
    /// Optional preview loop duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_duration_ms: Option<f64>,
    /// Optional song audio offset in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_offset_ms: Option<f64>,
}

/// Chart entry declared under `[[charts]]` in `package.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartManifestEntry {
    /// Package-local chart identifier (canonical ID: `<package_id>/<id>`).
    pub id: String,
    /// Song reference: either `"<other_pkg>/<song_id>"` or local shorthand `"<song_id>"`.
    pub song: String,
    /// Package-relative path to chart JSON file (e.g. `"chart_4k.json"` or `"charts/4k.json"`).
    pub file: String,
    /// Optional charter name override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charter: Option<String>,
    /// Optional difficulty display name override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty_name: Option<String>,
    /// Optional difficulty level override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty_level: Option<u32>,
    /// Optional game mode override (`"4K"` or `"7K"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Optional package-relative jacket image override specific to this chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jacket: Option<String>,
}

/// Loaded package metadata and its registered content IDs.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedPackage {
    pub id: String,
    pub dir_path: PathBuf,
    pub manifest_path: PathBuf,
    pub metadata: PackageMetadata,
    pub song_ids: Vec<ContentId>,
    pub chart_ids: Vec<ContentId>,
}

/// Resolved song asset indexed by its canonical `<package_id>/<song_id>`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSong {
    pub id: ContentId,
    pub package_id: String,
    pub package_dir: PathBuf,
    pub title: String,
    pub artist: String,
    pub source: Option<String>,
    pub bpm: Option<f64>,
    pub audio_file: String,
    pub audio_path: PathBuf,
    pub jacket_file: Option<String>,
    pub jacket_path: Option<PathBuf>,
    pub preview_start_ms: Option<f64>,
    pub preview_duration_ms: Option<f64>,
    pub song_offset_ms: Option<f64>,
}

/// Resolved playable chart linked to its (same-package or cross-package) song asset.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedChart {
    pub id: ContentId,
    pub package_id: String,
    pub package_dir: PathBuf,
    pub song_id: ContentId,
    pub chart_file: String,
    pub chart_path: PathBuf,
    pub audio_path: PathBuf,
    pub jacket_path: PathBuf,
    pub chart: Chart,
}

/// Catalog of all discovered packages, songs, and resolved charts under a songs root.
#[derive(Debug, Clone, Default)]
pub struct PackageCatalog {
    packages: BTreeMap<String, LoadedPackage>,
    songs: BTreeMap<ContentId, ResolvedSong>,
    charts: BTreeMap<ContentId, ResolvedChart>,
    diagnostics: Vec<PackageDiagnostic>,
}

struct PendingPackage {
    dir_path: PathBuf,
    manifest: PackageManifest,
}

impl PackageCatalog {
    /// Scans `songs_root` for subdirectories containing `package.toml`,
    /// indexes all packages and songs in Pass 1, and resolves all charts
    /// (including cross-package song references) in Pass 2.
    pub fn scan_directory(songs_root: &Path) -> Self {
        let mut catalog = Self::default();
        let read_dir = match std::fs::read_dir(songs_root) {
            Ok(rd) => rd,
            Err(_) => return catalog,
        };

        let mut dirs: Vec<PathBuf> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();

        // Pass 1: Load manifests and register packages + songs
        let mut pending: Vec<PendingPackage> = Vec::new();
        for dir_path in dirs {
            let manifest_path = dir_path.join(PACKAGE_MANIFEST_FILENAME);
            if !manifest_path.exists() {
                continue;
            }

            let manifest = match PackageManifest::load_from_file(&manifest_path) {
                Ok(m) => m,
                Err(PackageError::ManifestReadError { reason, .. }) => {
                    catalog.diagnostics.push(PackageDiagnostic::ManifestReadError {
                        package_dir: dir_path,
                        reason,
                    });
                    continue;
                }
                Err(PackageError::ManifestParseError { reason, .. }) => {
                    catalog.diagnostics.push(PackageDiagnostic::ManifestParseError {
                        manifest_path,
                        reason,
                    });
                    continue;
                }
                Err(e) => {
                    catalog.diagnostics.push(PackageDiagnostic::ManifestParseError {
                        manifest_path,
                        reason: e.to_string(),
                    });
                    continue;
                }
            };

            let pkg_id = manifest.package.id.clone();
            if let Err(e) = validate_id_segment(&pkg_id, "package.id") {
                catalog.diagnostics.push(PackageDiagnostic::InvalidPackageId {
                    manifest_path,
                    package_id: pkg_id,
                    reason: e.to_string(),
                });
                continue;
            }

            if catalog.packages.contains_key(&pkg_id) {
                catalog.diagnostics.push(PackageDiagnostic::DuplicatePackageId {
                    package_id: pkg_id,
                    package_dir: dir_path,
                });
                continue;
            }

            let mut song_ids = Vec::new();
            for song_entry in &manifest.songs {
                let song_id = match ContentId::new(&pkg_id, &song_entry.id) {
                    Ok(id) => id,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::InvalidSongEntry {
                            package_id: pkg_id.clone(),
                            song_id: song_entry.id.clone(),
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                if catalog.songs.contains_key(&song_id) {
                    catalog
                        .diagnostics
                        .push(PackageDiagnostic::DuplicateSongId { song_id });
                    continue;
                }

                if let Err(reason) = validate_song_manifest_floats(song_entry) {
                    catalog.diagnostics.push(PackageDiagnostic::InvalidSongEntry {
                        package_id: pkg_id.clone(),
                        song_id: song_entry.id.clone(),
                        reason,
                    });
                    continue;
                }

                let audio_path = match resolve_package_relative_path(&dir_path, &song_entry.audio) {
                    Ok(p) => p,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::InvalidSongEntry {
                            package_id: pkg_id.clone(),
                            song_id: song_entry.id.clone(),
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                let jacket_path = match &song_entry.jacket {
                    Some(j) if !j.is_empty() => {
                        match resolve_package_relative_path(&dir_path, j) {
                            Ok(p) => Some(p),
                            Err(e) => {
                                catalog.diagnostics.push(PackageDiagnostic::InvalidSongEntry {
                                    package_id: pkg_id.clone(),
                                    song_id: song_entry.id.clone(),
                                    reason: e.to_string(),
                                });
                                continue;
                            }
                        }
                    }
                    _ => None,
                };

                let resolved_song = ResolvedSong {
                    id: song_id.clone(),
                    package_id: pkg_id.clone(),
                    package_dir: dir_path.clone(),
                    title: song_entry.title.clone(),
                    artist: song_entry.artist.clone(),
                    source: song_entry.source.clone(),
                    bpm: song_entry.bpm,
                    audio_file: song_entry.audio.clone(),
                    audio_path,
                    jacket_file: song_entry.jacket.clone(),
                    jacket_path,
                    preview_start_ms: song_entry.preview_start_ms,
                    preview_duration_ms: song_entry.preview_duration_ms,
                    song_offset_ms: song_entry.song_offset_ms,
                };

                catalog.songs.insert(song_id.clone(), resolved_song);
                song_ids.push(song_id);
            }

            catalog.packages.insert(
                pkg_id.clone(),
                LoadedPackage {
                    id: pkg_id,
                    dir_path: dir_path.clone(),
                    manifest_path,
                    metadata: manifest.package.clone(),
                    song_ids,
                    chart_ids: Vec::new(),
                },
            );

            pending.push(PendingPackage { dir_path, manifest });
        }

        // Pass 2: Resolve chart entries and link to songs (same-package or cross-package)
        for pkg in pending {
            let pkg_id = pkg.manifest.package.id.clone();
            let mut chart_ids = Vec::new();

            for chart_entry in &pkg.manifest.charts {
                let chart_id = match ContentId::new(&pkg_id, &chart_entry.id) {
                    Ok(id) => id,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::InvalidChartEntry {
                            package_id: pkg_id.clone(),
                            chart_id: chart_entry.id.clone(),
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                if catalog.charts.contains_key(&chart_id) {
                    catalog
                        .diagnostics
                        .push(PackageDiagnostic::DuplicateChartId { chart_id });
                    continue;
                }

                let song_id = match ContentId::resolve(&chart_entry.song, &pkg_id) {
                    Ok(id) => id,
                    Err(_) => {
                        catalog
                            .diagnostics
                            .push(PackageDiagnostic::UnresolvedSongReference {
                                chart_id,
                                song_ref: chart_entry.song.clone(),
                            });
                        continue;
                    }
                };

                let resolved_song = match catalog.songs.get(&song_id) {
                    Some(s) => s.clone(),
                    None => {
                        catalog
                            .diagnostics
                            .push(PackageDiagnostic::UnresolvedSongReference {
                                chart_id,
                                song_ref: chart_entry.song.clone(),
                            });
                        continue;
                    }
                };

                let chart_path = match resolve_package_relative_path(&pkg.dir_path, &chart_entry.file)
                {
                    Ok(p) => p,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::InvalidChartEntry {
                            package_id: pkg_id.clone(),
                            chart_id: chart_entry.id.clone(),
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                let jacket_override = match &chart_entry.jacket {
                    Some(j) if !j.is_empty() => {
                        match resolve_package_relative_path(&pkg.dir_path, j) {
                            Ok(p) => Some((j.clone(), p)),
                            Err(e) => {
                                catalog.diagnostics.push(PackageDiagnostic::InvalidChartEntry {
                                    package_id: pkg_id.clone(),
                                    chart_id: chart_entry.id.clone(),
                                    reason: e.to_string(),
                                });
                                continue;
                            }
                        }
                    }
                    _ => None,
                };

                let content = match std::fs::read_to_string(&chart_path) {
                    Ok(c) => c,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::ChartLoadError {
                            chart_id,
                            chart_path,
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                let mut chart: Chart = match serde_json::from_str(&content) {
                    Ok(c) => c,
                    Err(e) => {
                        catalog.diagnostics.push(PackageDiagnostic::ChartLoadError {
                            chart_id,
                            chart_path,
                            reason: e.to_string(),
                        });
                        continue;
                    }
                };

                // Merge resolved song metadata and chart manifest overrides into Chart
                apply_resolved_metadata(
                    &mut chart,
                    &resolved_song,
                    chart_entry,
                    jacket_override.as_ref().map(|(f, _)| f.as_str()),
                );

                if let Err(error) = chart.validate() {
                    catalog
                        .diagnostics
                        .push(PackageDiagnostic::ChartValidationFailed {
                            chart_id,
                            chart_path,
                            error,
                        });
                    continue;
                }

                let jacket_path = jacket_override
                    .map(|(_, p)| p)
                    .or_else(|| resolved_song.jacket_path.clone())
                    .unwrap_or_default();

                let resolved_chart = ResolvedChart {
                    id: chart_id.clone(),
                    package_id: pkg_id.clone(),
                    package_dir: pkg.dir_path.clone(),
                    song_id,
                    chart_file: chart_entry.file.clone(),
                    chart_path,
                    audio_path: resolved_song.audio_path.clone(),
                    jacket_path,
                    chart,
                };

                catalog.charts.insert(chart_id.clone(), resolved_chart);
                chart_ids.push(chart_id);
            }

            if let Some(loaded_pkg) = catalog.packages.get_mut(&pkg_id) {
                loaded_pkg.chart_ids = chart_ids;
            }
        }

        catalog
    }

    /// Looks up a loaded package by its package ID.
    pub fn get_package(&self, package_id: &str) -> Option<&LoadedPackage> {
        self.packages.get(package_id)
    }

    /// Looks up a resolved song by canonical `"<package_id>/<song_id>"` string.
    pub fn get_song(&self, song_ref: &str) -> Option<&ResolvedSong> {
        let id = ContentId::parse(song_ref).ok()?;
        self.songs.get(&id)
    }

    /// Looks up a resolved song by `ContentId`.
    pub fn get_song_by_id(&self, id: &ContentId) -> Option<&ResolvedSong> {
        self.songs.get(id)
    }

    /// Looks up a resolved chart by canonical `"<package_id>/<chart_id>"` string.
    pub fn get_chart(&self, chart_ref: &str) -> Option<&ResolvedChart> {
        let id = ContentId::parse(chart_ref).ok()?;
        self.charts.get(&id)
    }

    /// Looks up a resolved chart by `ContentId`.
    pub fn get_chart_by_id(&self, id: &ContentId) -> Option<&ResolvedChart> {
        self.charts.get(id)
    }

    /// Returns all resolved charts (across all packages) that reference the given song ID.
    pub fn charts_for_song(&self, song_ref: &str) -> Vec<&ResolvedChart> {
        let Ok(target) = ContentId::parse(song_ref) else {
            return Vec::new();
        };
        self.charts
            .values()
            .filter(|c| c.song_id == target)
            .collect()
    }

    /// Iterates over all loaded packages in deterministic ID order.
    pub fn packages(&self) -> impl Iterator<Item = &LoadedPackage> {
        self.packages.values()
    }

    /// Iterates over all resolved songs in deterministic `ContentId` order.
    pub fn songs(&self) -> impl Iterator<Item = &ResolvedSong> {
        self.songs.values()
    }

    /// Iterates over all resolved charts in deterministic `ContentId` order.
    pub fn charts(&self) -> impl Iterator<Item = &ResolvedChart> {
        self.charts.values()
    }

    /// Returns all non-fatal diagnostics collected during scanning.
    pub fn diagnostics(&self) -> &[PackageDiagnostic] {
        &self.diagnostics
    }

    /// Finds a resolved chart in this catalog matching the given on-disk `chart_path`.
    pub fn find_chart_by_path(&self, chart_path: &Path) -> Option<&ResolvedChart> {
        let canonical_target = std::fs::canonicalize(chart_path).ok();
        self.charts.values().find(|rc| {
            rc.chart_path == chart_path
                || canonical_target
                    .as_ref()
                    .and_then(|ct| {
                        std::fs::canonicalize(&rc.chart_path)
                            .ok()
                            .map(|rcp| rcp == *ct)
                    })
                    .unwrap_or(false)
        })
    }
}

/// Locates an ancestor package directory containing `package.toml` for `chart_path`,
/// scans its parent songs directory, and returns the matching `ResolvedChart` if present.
pub fn resolve_chart_from_path(chart_path: &Path) -> Option<ResolvedChart> {
    let mut cursor = chart_path.parent();
    while let Some(dir) = cursor {
        if dir.join(PACKAGE_MANIFEST_FILENAME).exists() {
            let songs_root = dir.parent()?;
            let catalog = PackageCatalog::scan_directory(songs_root);
            return catalog.find_chart_by_path(chart_path).cloned();
        }
        cursor = dir.parent();
    }
    None
}

fn validate_song_manifest_floats(entry: &SongManifestEntry) -> Result<(), String> {
    if let Some(bpm) = entry.bpm {
        if !bpm.is_finite() || bpm <= 0.0 {
            return Err(format!(
                "Invalid song BPM {}: must be finite and strictly positive (> 0.0)",
                bpm
            ));
        }
    }
    if let Some(preview_start) = entry.preview_start_ms {
        if !preview_start.is_finite() || preview_start < 0.0 {
            return Err(format!(
                "Invalid preview_start_ms {}: must be finite and non-negative (>= 0.0)",
                preview_start
            ));
        }
    }
    if let Some(preview_dur) = entry.preview_duration_ms {
        if !preview_dur.is_finite() || preview_dur <= 0.0 {
            return Err(format!(
                "Invalid preview_duration_ms {}: must be finite and strictly positive (> 0.0)",
                preview_dur
            ));
        }
    }
    if let Some(offset) = entry.song_offset_ms {
        if !offset.is_finite() {
            return Err(format!(
                "Invalid song_offset_ms {}: must be finite",
                offset
            ));
        }
    }
    Ok(())
}

fn apply_resolved_metadata(
    chart: &mut Chart,
    song: &ResolvedSong,
    chart_entry: &ChartManifestEntry,
    jacket_override: Option<&str>,
) {
    chart.metadata.title = song.title.clone();
    chart.metadata.artist = song.artist.clone();
    if let Some(ref source) = song.source {
        chart.metadata.source = Some(source.clone());
    }
    if let Some(bpm) = song.bpm {
        chart.metadata.bpm = bpm;
    }
    chart.metadata.audio_file = song.audio_file.clone();
    if let Some(jacket) = jacket_override {
        chart.metadata.jacket_file = jacket.to_string();
    } else if let Some(ref jacket) = song.jacket_file {
        chart.metadata.jacket_file = jacket.clone();
    } else {
        chart.metadata.jacket_file.clear();
    }
    if let Some(preview_start) = song.preview_start_ms {
        chart.metadata.preview_start_ms = preview_start;
    }
    if let Some(preview_dur) = song.preview_duration_ms {
        chart.metadata.preview_duration_ms = preview_dur;
    } else if chart.metadata.preview_duration_ms <= 0.0 {
        chart.metadata.preview_duration_ms = DEFAULT_PREVIEW_DURATION_MS;
    }
    if let Some(offset) = song.song_offset_ms {
        chart.metadata.song_offset_ms = offset;
    }

    if let Some(ref charter) = chart_entry.charter {
        chart.metadata.charter = charter.clone();
    }
    if let Some(ref diff_name) = chart_entry.difficulty_name {
        chart.metadata.difficulty_name = diff_name.clone();
    }
    if let Some(diff_level) = chart_entry.difficulty_level {
        chart.metadata.difficulty_level = diff_level;
    }
    if let Some(ref mode) = chart_entry.mode {
        chart.metadata.mode = mode.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::chart::{Note, NoteType, SongMetadata};
    use crate::core::timing::TimingPoint;
    use tempfile::TempDir;

    fn sample_chart_json(mode: &str, diff_name: &str, level: u32) -> String {
        let chart = Chart {
            schema_version: "1.0.0".to_string(),
            metadata: SongMetadata {
                title: "Placeholder".to_string(),
                artist: "Placeholder".to_string(),
                charter: "Charter".to_string(),
                source: None,
                bpm: 120.0,
                audio_file: "audio.wav".to_string(),
                jacket_file: "jacket.png".to_string(),
                preview_start_ms: 0.0,
                preview_duration_ms: 10000.0,
                song_offset_ms: 0.0,
                difficulty_name: diff_name.to_string(),
                difficulty_level: level,
                mode: mode.to_string(),
            },
            timing_points: vec![TimingPoint {
                time_ms: 0.0,
                bpm: 120.0,
                time_signature: (4, 4),
                scroll_speed: 1.0,
            }],
            notes: vec![Note {
                id: 1,
                lane: 0,
                time_ms: 500.0,
                note_type: NoteType::Tap,
                sound_effect: None,
            }],
        };
        serde_json::to_string_pretty(&chart).unwrap()
    }

    #[test]
    fn test_content_id_parse_and_resolve() {
        let id = ContentId::parse("music_pack/track_01").unwrap();
        assert_eq!(id.package_id(), "music_pack");
        assert_eq!(id.item_id(), "track_01");
        assert_eq!(id.to_string(), "music_pack/track_01");

        let local = ContentId::resolve("track_01", "music_pack").unwrap();
        assert_eq!(local, id);

        let cross = ContentId::resolve("other_pkg/song_a", "music_pack").unwrap();
        assert_eq!(cross.package_id(), "other_pkg");
        assert_eq!(cross.item_id(), "song_a");

        assert!(ContentId::parse("no_slash").is_err());
        assert!(ContentId::parse("a/b/c").is_err());
        assert!(ContentId::parse("../evil").is_err());
        assert!(ContentId::parse("pkg/bad id").is_err());
    }

    #[test]
    fn test_relative_path_traversal_rejected() {
        let base = Path::new("/tmp/pkg");
        assert!(resolve_package_relative_path(base, "audio/song.wav").is_ok());
        assert!(resolve_package_relative_path(base, "../secret.wav").is_err());
        assert!(resolve_package_relative_path(base, r"..\secret.wav").is_err());
        assert!(resolve_package_relative_path(base, "audio\\song.wav").is_err());
        assert!(resolve_package_relative_path(base, "/etc/passwd").is_err());
        assert!(resolve_package_relative_path(base, "").is_err());
    }

    #[test]
    fn test_non_finite_and_invalid_song_floats_rejected() {
        let tmp = TempDir::new().unwrap();
        let pkg_dir = tmp.path().join("bad_floats");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("package.toml"),
            r#"
[package]
id = "bad_floats"

[[songs]]
id = "nan_bpm"
title = "NaN BPM"
artist = "A"
bpm = nan
audio = "a.wav"

[[songs]]
id = "inf_offset"
title = "Inf Offset"
artist = "A"
song_offset_ms = inf
audio = "a.wav"

[[songs]]
id = "neg_preview"
title = "Neg Preview"
artist = "A"
preview_start_ms = -5.0
audio = "a.wav"

[[songs]]
id = "zero_dur"
title = "Zero Dur"
artist = "A"
preview_duration_ms = 0.0
audio = "a.wav"
"#,
        )
        .unwrap();

        let catalog = PackageCatalog::scan_directory(tmp.path());
        assert_eq!(catalog.songs().count(), 0);
        assert_eq!(catalog.diagnostics().len(), 4);
    }

    #[test]
    fn test_song_only_and_chart_only_cross_package_reference() {
        let tmp = TempDir::new().unwrap();

        // Package 1: Song-only package
        let music_dir = tmp.path().join("ost_pack");
        std::fs::create_dir_all(music_dir.join("tracks")).unwrap();
        std::fs::write(music_dir.join("tracks/theme.wav"), b"RIFF").unwrap();
        std::fs::write(music_dir.join("cover.png"), b"PNG").unwrap();
        std::fs::write(
            music_dir.join("package.toml"),
            r#"
[package]
id = "ost_pack"
name = "Original Soundtrack Pack"

[[songs]]
id = "main_theme"
title = "Main Theme"
artist = "Composer A"
bpm = 140.0
audio = "tracks/theme.wav"
jacket = "cover.png"
preview_start_ms = 2000.0
preview_duration_ms = 8000.0
"#,
        )
        .unwrap();

        // Package 2: Chart-only package referencing ost_pack/main_theme
        let chart_dir = tmp.path().join("community_charts");
        std::fs::create_dir_all(chart_dir.join("charts")).unwrap();
        std::fs::write(
            chart_dir.join("charts/4k_hard.json"),
            sample_chart_json("4K", "Hard", 12),
        )
        .unwrap();
        std::fs::write(
            chart_dir.join("package.toml"),
            r#"
[package]
id = "community_charts"
name = "Community Charts"

[[charts]]
id = "theme_4k_hard"
song = "ost_pack/main_theme"
file = "charts/4k_hard.json"
charter = "CommunityMapper"
difficulty_name = "Expert"
difficulty_level = 14
"#,
        )
        .unwrap();

        let catalog = PackageCatalog::scan_directory(tmp.path());
        assert!(catalog.diagnostics().is_empty(), "{:?}", catalog.diagnostics());
        assert_eq!(catalog.packages().count(), 2);
        assert_eq!(catalog.songs().count(), 1);
        assert_eq!(catalog.charts().count(), 1);

        // Song-only package lookup by "pkg_id/song_id"
        let song = catalog.get_song("ost_pack/main_theme").unwrap();
        assert_eq!(song.title, "Main Theme");
        assert_eq!(song.audio_path, music_dir.join("tracks/theme.wav"));
        assert_eq!(song.jacket_path, Some(music_dir.join("cover.png")));

        // Chart-only package lookup by "pkg_id/chart_id"
        let chart = catalog.get_chart("community_charts/theme_4k_hard").unwrap();
        assert_eq!(chart.song_id.to_string(), "ost_pack/main_theme");
        assert_eq!(chart.audio_path, music_dir.join("tracks/theme.wav"));
        assert_eq!(chart.jacket_path, music_dir.join("cover.png"));
        assert_eq!(chart.chart.metadata.title, "Main Theme");
        assert_eq!(chart.chart.metadata.artist, "Composer A");
        assert_eq!(chart.chart.metadata.bpm, 140.0);
        assert_eq!(chart.chart.metadata.charter, "CommunityMapper");
        assert_eq!(chart.chart.metadata.difficulty_name, "Expert");
        assert_eq!(chart.chart.metadata.difficulty_level, 14);

        // Reverse lookup: charts referencing song
        let linked = catalog.charts_for_song("ost_pack/main_theme");
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].id.to_string(), "community_charts/theme_4k_hard");
    }

    #[test]
    fn test_unresolved_cross_package_reference_records_diagnostic() {
        let tmp = TempDir::new().unwrap();
        let pkg_dir = tmp.path().join("orphan_charts");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("chart.json"),
            sample_chart_json("4K", "Normal", 5),
        )
        .unwrap();
        std::fs::write(
            pkg_dir.join("package.toml"),
            r#"
[package]
id = "orphan_charts"

[[charts]]
id = "missing_song_chart"
song = "nonexistent_pkg/missing_song"
file = "chart.json"
"#,
        )
        .unwrap();

        let catalog = PackageCatalog::scan_directory(tmp.path());
        assert_eq!(catalog.packages().count(), 1);
        assert_eq!(catalog.charts().count(), 0);
        assert!(catalog.diagnostics().iter().any(|d| matches!(
            d,
            PackageDiagnostic::UnresolvedSongReference { song_ref, .. }
            if song_ref == "nonexistent_pkg/missing_song"
        )));
    }
}
