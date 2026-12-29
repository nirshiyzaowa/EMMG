//! Cross-platform application data directory resolution for songs and settings.

use std::path::{Path, PathBuf};

/// Application directory name inside the OS-standard data directory.
pub const APP_DIR_NAME: &str = "EMMG";

/// Subdirectory name for song packages inside the application data directory.
pub const SONGS_DIR_NAME: &str = "songs";

/// File name for persisted user settings.
pub const SETTINGS_FILENAME: &str = "settings.json";

/// Target operating system for resolving standard application data directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    /// Returns the platform of the current compilation target.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Snapshot of environment variables used to resolve application directories deterministically.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PathEnv {
    pub home: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub userprofile: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
}

impl PathEnv {
    /// Captures relevant environment variables from the current process.
    pub fn from_process_env() -> Self {
        Self {
            home: non_empty_env("HOME"),
            appdata: non_empty_env("APPDATA"),
            userprofile: non_empty_env("USERPROFILE"),
            xdg_data_home: non_empty_env("XDG_DATA_HOME"),
        }
    }
}

/// Resolved directory and file paths for EMMG runtime data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// OS-standard application data directory:
    /// - macOS: `~/Library/Application Support/EMMG`
    /// - Windows: `%APPDATA%\EMMG`
    /// - Linux: `$XDG_DATA_HOME/EMMG` or `~/.local/share/EMMG`
    pub data_dir: PathBuf,
    /// Directory containing song packages (`assets/songs` in dev builds, `<data_dir>/songs` otherwise).
    pub songs_dir: PathBuf,
    /// File path for persisted user settings (`<data_dir>/settings.json`).
    pub settings_path: PathBuf,
    /// `true` when `songs_dir` points to the OS application data directory rather than dev `assets/songs`.
    pub uses_app_data_songs: bool,
}

impl AppPaths {
    /// Resolves application paths for the current platform, environment, and build profile.
    ///
    /// Dev builds (`cfg!(debug_assertions)`) resolve songs from the repository's `assets/songs`,
    /// while release builds resolve songs from the OS application data directory.
    /// Settings are always persisted under the OS application data directory.
    pub fn resolve_current() -> Self {
        let env = PathEnv::from_process_env();
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::resolve_with(Platform::current(), &env, &cwd, cfg!(debug_assertions))
    }

    /// Deterministically resolves application paths for a given platform, environment, working directory,
    /// and build mode.
    pub fn resolve_with(
        platform: Platform,
        env: &PathEnv,
        cwd: &Path,
        is_dev_build: bool,
    ) -> Self {
        let data_dir = resolve_app_data_dir(platform, env, cwd);
        let settings_path = data_dir.join(SETTINGS_FILENAME);
        let (songs_dir, uses_app_data_songs) = if is_dev_build {
            (find_dev_assets_dir(cwd).join(SONGS_DIR_NAME), false)
        } else {
            (data_dir.join(SONGS_DIR_NAME), true)
        };

        Self {
            data_dir,
            songs_dir,
            settings_path,
            uses_app_data_songs,
        }
    }

    /// Creates the required directories under the OS application data directory if they do not exist.
    ///
    /// Always ensures `data_dir` exists for persisting settings, and creates an empty `songs_dir`
    /// when `uses_app_data_songs` is `true` (release builds) without copying any bundled assets.
    pub fn ensure_directories(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        if self.uses_app_data_songs {
            std::fs::create_dir_all(&self.songs_dir)?;
        }
        Ok(())
    }
}

/// Resolves the OS-standard application data directory for EMMG.
pub fn resolve_app_data_dir(platform: Platform, env: &PathEnv, fallback_cwd: &Path) -> PathBuf {
    match platform {
        Platform::MacOs => {
            if let Some(home) = non_empty_path(env.home.as_deref()) {
                return home
                    .join("Library")
                    .join("Application Support")
                    .join(APP_DIR_NAME);
            }
        }
        Platform::Windows => {
            if let Some(appdata) = non_empty_path(env.appdata.as_deref()) {
                return appdata.join(APP_DIR_NAME);
            }
            if let Some(profile) = non_empty_path(env.userprofile.as_deref()) {
                return profile
                    .join("AppData")
                    .join("Roaming")
                    .join(APP_DIR_NAME);
            }
        }
        Platform::Linux => {
            // Per XDG Base Directory Specification, relative XDG_DATA_HOME paths must be ignored.
            if let Some(xdg) = non_empty_path(env.xdg_data_home.as_deref()) {
                if xdg.is_absolute() {
                    return xdg.join(APP_DIR_NAME);
                }
            }
            if let Some(home) = non_empty_path(env.home.as_deref()) {
                return home.join(".local").join("share").join(APP_DIR_NAME);
            }
        }
    }

    fallback_cwd.join(APP_DIR_NAME)
}

/// Locates the local `assets` directory for development builds (`cwd/assets` or `../assets`).
pub fn find_dev_assets_dir(cwd: &Path) -> PathBuf {
    let candidates = [cwd.join("assets"), cwd.join("../assets")];
    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }
    cwd.join("assets")
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

fn non_empty_path(path: Option<&Path>) -> Option<&Path> {
    path.filter(|p| !p.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_macos_release_paths_use_application_support() {
        let env = PathEnv {
            home: Some(PathBuf::from("/Users/tester")),
            ..Default::default()
        };
        let cwd = Path::new("/Applications");
        let paths = AppPaths::resolve_with(Platform::MacOs, &env, cwd, false);

        assert_eq!(
            paths.data_dir,
            PathBuf::from("/Users/tester/Library/Application Support/EMMG")
        );
        assert_eq!(
            paths.songs_dir,
            PathBuf::from("/Users/tester/Library/Application Support/EMMG/songs")
        );
        assert_eq!(
            paths.settings_path,
            PathBuf::from("/Users/tester/Library/Application Support/EMMG/settings.json")
        );
        assert!(paths.uses_app_data_songs);
    }

    #[test]
    fn test_macos_dev_paths_use_assets_songs_and_app_support_settings() {
        let env = PathEnv {
            home: Some(PathBuf::from("/Users/tester")),
            ..Default::default()
        };
        let cwd = Path::new("/Users/tester/repo");
        let paths = AppPaths::resolve_with(Platform::MacOs, &env, cwd, true);

        assert_eq!(
            paths.data_dir,
            PathBuf::from("/Users/tester/Library/Application Support/EMMG")
        );
        assert_eq!(paths.songs_dir, PathBuf::from("/Users/tester/repo/assets/songs"));
        assert_eq!(
            paths.settings_path,
            PathBuf::from("/Users/tester/Library/Application Support/EMMG/settings.json")
        );
        assert!(!paths.uses_app_data_songs);
    }

    #[test]
    fn test_windows_release_paths_use_appdata() {
        let env = PathEnv {
            appdata: Some(PathBuf::from(r"C:\Users\tester\AppData\Roaming")),
            userprofile: Some(PathBuf::from(r"C:\Users\tester")),
            ..Default::default()
        };
        let cwd = Path::new(r"C:\Program Files\EMMG");
        let paths = AppPaths::resolve_with(Platform::Windows, &env, cwd, false);

        assert_eq!(
            paths.data_dir,
            PathBuf::from(r"C:\Users\tester\AppData\Roaming").join("EMMG")
        );
        assert_eq!(
            paths.songs_dir,
            PathBuf::from(r"C:\Users\tester\AppData\Roaming")
                .join("EMMG")
                .join("songs")
        );
        assert_eq!(
            paths.settings_path,
            PathBuf::from(r"C:\Users\tester\AppData\Roaming")
                .join("EMMG")
                .join("settings.json")
        );
        assert!(paths.uses_app_data_songs);
    }

    #[test]
    fn test_windows_fallback_to_userprofile_when_appdata_missing() {
        let env = PathEnv {
            appdata: Some(PathBuf::from("")),
            userprofile: Some(PathBuf::from(r"C:\Users\tester")),
            ..Default::default()
        };
        let cwd = Path::new(r"C:\EMMG");
        let data_dir = resolve_app_data_dir(Platform::Windows, &env, cwd);

        assert_eq!(
            data_dir,
            PathBuf::from(r"C:\Users\tester")
                .join("AppData")
                .join("Roaming")
                .join("EMMG")
        );
    }

    #[test]
    fn test_linux_paths_prefer_absolute_xdg_data_home() {
        let env = PathEnv {
            home: Some(PathBuf::from("/home/tester")),
            xdg_data_home: Some(PathBuf::from("/custom/data")),
            ..Default::default()
        };
        let cwd = Path::new("/opt/emmg");
        let paths = AppPaths::resolve_with(Platform::Linux, &env, cwd, false);

        assert_eq!(paths.data_dir, PathBuf::from("/custom/data/EMMG"));
        assert_eq!(paths.songs_dir, PathBuf::from("/custom/data/EMMG/songs"));
        assert_eq!(
            paths.settings_path,
            PathBuf::from("/custom/data/EMMG/settings.json")
        );
    }

    #[test]
    fn test_linux_ignores_relative_xdg_data_home_and_falls_back_to_home() {
        let env = PathEnv {
            home: Some(PathBuf::from("/home/tester")),
            xdg_data_home: Some(PathBuf::from("relative/path")),
            ..Default::default()
        };
        let cwd = Path::new("/opt/emmg");
        let data_dir = resolve_app_data_dir(Platform::Linux, &env, cwd);

        assert_eq!(data_dir, PathBuf::from("/home/tester/.local/share/EMMG"));
    }

    #[test]
    fn test_fallback_to_cwd_when_all_env_vars_missing() {
        let env = PathEnv::default();
        let cwd = Path::new("/fallback/work");

        assert_eq!(
            resolve_app_data_dir(Platform::MacOs, &env, cwd),
            PathBuf::from("/fallback/work/EMMG")
        );
        assert_eq!(
            resolve_app_data_dir(Platform::Windows, &env, cwd),
            PathBuf::from("/fallback/work/EMMG")
        );
        assert_eq!(
            resolve_app_data_dir(Platform::Linux, &env, cwd),
            PathBuf::from("/fallback/work/EMMG")
        );
    }

    #[test]
    fn test_ensure_directories_creates_empty_songs_dir_for_release() {
        let tmp = tempfile::tempdir().unwrap();
        let env = PathEnv {
            home: Some(tmp.path().to_path_buf()),
            ..Default::default()
        };
        let paths = AppPaths::resolve_with(Platform::MacOs, &env, tmp.path(), false);
        paths.ensure_directories().unwrap();

        assert!(paths.data_dir.is_dir());
        assert!(paths.songs_dir.is_dir());
        // Must remain empty (no auto-copy)
        assert_eq!(std::fs::read_dir(&paths.songs_dir).unwrap().count(), 0);
    }

    #[test]
    fn test_ensure_directories_does_not_create_dev_songs_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("workspace");
        let env = PathEnv {
            home: Some(tmp.path().join("home")),
            ..Default::default()
        };
        let paths = AppPaths::resolve_with(Platform::MacOs, &env, &cwd, true);
        paths.ensure_directories().unwrap();

        assert!(paths.data_dir.is_dir());
        assert!(!paths.songs_dir.exists());
    }
}
