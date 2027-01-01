//! Shared preferences. UI state and recording data stay outside the preferences file.
use crate::{export, recorder};
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Both,
    SaiOnly,
    Ask,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Launcher {
    pub sai: PathBuf,
    pub mode: Mode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub directory: PathBuf,
    pub launcher: Launcher,
    pub recording: recorder::Config,
    pub export: export::Options,
    #[serde(skip_serializing_if = "toml::Table::is_empty")]
    pub gui: toml::Table,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            directory: PathBuf::from("recordings"),
            launcher: Default::default(),
            recording: Default::default(),
            export: Default::default(),
            gui: Default::default(),
        }
    }
}

pub fn path() -> io::Result<PathBuf> {
    let base = env::var_os("APPDATA")
        .or_else(|| env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or_else(|| io::Error::other("无法定位用户配置目录"))?;
    Ok(base.join("timelapse4sai2/config.toml"))
}

impl Preferences {
    pub fn validate(&self) -> io::Result<()> {
        if self.directory.as_os_str().is_empty() || self.directory.is_file() {
            return Err(io::Error::other("录制目录无效"));
        }
        if let Some(size) = self.gui.get("font_size") {
            if !size
                .as_float()
                .or_else(|| size.as_integer().map(|v| v as f64))
                .is_some_and(|n| (8.0..=40.0).contains(&n))
            {
                return Err(io::Error::other("GUI 字号应在 8–40 之间"));
            }
        }
        self.recording
            .clone()
            .with_args(&[])
            .map_err(io::Error::other)?;
        self.export
            .clone()
            .with_args(&[])
            .map_err(io::Error::other)?;
        Ok(())
    }
    fn read(file: &Path) -> io::Result<Self> {
        let mut cfg: Self = toml::from_str(&fs::read_to_string(file)?).map_err(io::Error::other)?;
        if cfg.directory.as_os_str().is_empty() {
            return Err(io::Error::other("录制目录不能为空"));
        }
        cfg.directory = if cfg.directory.is_absolute() {
            cfg.directory
        } else {
            file.parent().unwrap().join(cfg.directory)
        };
        cfg.validate()?;
        Ok(cfg)
    }
    fn write(&self, file: &Path) -> io::Result<()> {
        self.validate()?;
        let data = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(tmp, file)
    }
    fn lock(file: &Path) -> io::Result<fs::File> {
        fs::create_dir_all(file.parent().unwrap())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(file.with_extension("lock"))?;
        lock.lock()?;
        Ok(lock)
    }
    fn load_at(file: &Path) -> io::Result<Self> {
        if file.try_exists()? {
            return Self::read(file);
        }
        let _lock = Self::lock(file)?;
        if file.try_exists()? {
            return Self::read(file);
        }
        let mut cfg = Self::default();
        let legacy = file.with_file_name("tui-directory.json");
        if legacy.try_exists()? {
            cfg.directory = serde_json::from_slice(&fs::read(legacy)?)?
        }
        cfg.directory = std::path::absolute(&cfg.directory)?;
        let legacy = file.with_file_name("launcher.json");
        if legacy.try_exists()? {
            cfg.launcher = serde_json::from_slice(&fs::read(legacy)?)?
        }
        cfg.write(file)?;
        Ok(cfg)
    }
    pub fn load() -> io::Result<Self> {
        let file = path()?;
        Self::load_at(&file).map_err(|e| io::Error::other(format!("{}  {e}", file.display())))
    }
    /// Merge only edited fields so an older GUI cannot reset newer TUI changes.
    pub fn save_changes(&self, previous: &Self) -> io::Result<Self> {
        self.merge_at(previous, &path()?)
    }
    fn merge_at(&self, previous: &Self, file: &Path) -> io::Result<Self> {
        self.validate()?;
        let _lock = Self::lock(file)?;
        let latest = Self::read(file)?;
        let table = |cfg: &Self| toml::Table::try_from(cfg).map_err(io::Error::other);
        let mut merged = table(&latest)?;
        patch(&mut merged, &table(previous)?, table(self)?);
        let result: Self = merged.try_into().map_err(io::Error::other)?;
        if result != latest {
            result.write(file)?
        }
        Ok(result)
    }
}

fn patch(dest: &mut toml::Table, old: &toml::Table, new: toml::Table) {
    for key in old.keys() {
        if !new.contains_key(key) {
            dest.remove(key);
        }
    }
    for (key, value) in new {
        if old.get(&key) == Some(&value) {
            continue;
        }
        if let (Some(before), Some(after), Some(current)) = (
            old.get(&key).and_then(|v| v.as_table()),
            value.as_table(),
            dest.get_mut(&key).and_then(|v| v.as_table_mut()),
        ) {
            patch(current, before, after.clone());
        } else {
            dest.insert(key, value);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_once_merge_edits_and_preserve_invalid_file() -> io::Result<()> {
        let root = env::temp_dir().join(format!(
            "sai2-shared-{}-{}",
            std::process::id(),
            recorder::timestamp()
        ));
        fs::create_dir(&root)?;
        let file = root.join("config.toml");
        let dir = root.join("录制 测试");
        let legacy = root.join("tui-directory.json");
        fs::write(&legacy, serde_json::to_vec(&dir)?)?;
        fs::write(
            root.join("launcher.json"),
            r#"{"sai":"sai2.exe","mode":"ask"}"#,
        )?;
        let old = Preferences::load_at(&file)?;
        assert_eq!(old.directory, dir);
        assert_eq!(old.launcher.mode, Mode::Ask);
        fs::write(legacy, "invalid")?;
        let mut first = old.clone();
        first.export.size = export::Size::Percent(67);
        first.recording.zstd_level = 6;
        first.merge_at(&old, &file)?;
        let mut second = old.clone();
        second.export.pace = 10.;
        second
            .gui
            .insert("theme".into(), toml::Value::String("Dark".into()));
        second.merge_at(&old, &file)?;
        let merged = Preferences::load_at(&file)?;
        assert_eq!(merged.recording.zstd_level, 6);
        assert_eq!(merged.export.size, export::Size::Percent(67));
        assert_eq!(merged.export.pace, 10.);
        let invalid = "[export]\nfps = 0";
        fs::write(&file, invalid)?;
        assert!(Preferences::load_at(&file).is_err());
        assert!(first.merge_at(&old, &file).is_err());
        assert_eq!(fs::read_to_string(file)?, invalid);
        fs::remove_dir_all(root)
    }

    #[test]
    fn command_overrides_preserve_other_fields_and_never_persist_permissions() {
        let mut cfg = Preferences::default();
        cfg.recording.no_input_watch = true;
        cfg.recording.max_active_gap_ms = 900;
        cfg.export.skip_provisional = true;
        cfg.export.fps = 48;
        cfg.recording = cfg
            .recording
            .with_args(&["--input-watch".into(), "--allow-canvas-mismatch".into()])
            .unwrap();
        cfg.export = cfg
            .export
            .with_args(&["--include-provisional".into(), "--overwrite".into()])
            .unwrap();
        let back: Preferences = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert!(!back.recording.no_input_watch && !back.export.skip_provisional);
        assert!(!back.export.overwrite && !back.recording.allow_canvas_mismatch);
        assert_eq!(back.export.fps, 48);
        assert_eq!(back.recording.max_active_gap_ms, 900);
    }
}
