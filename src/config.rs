use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub fn dir() -> Result<PathBuf> {
    if let Some(base) = env::var_os("XDG_CONFIG_HOME").filter(|base| !base.is_empty()) {
        return Ok(PathBuf::from(base).join("muxlo"));
    }

    let home = env::var_os("HOME").context("neither XDG_CONFIG_HOME nor HOME is set")?;

    Ok(PathBuf::from(home).join(".config").join("muxlo"))
}

pub fn read<T: DeserializeOwned + Default>(file: &str) -> Result<T> {
    let path = dir()?.join(file);

    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()));
        }
    };

    toml::from_str(&text).with_context(|| format!("could not read {}", path.display()))
}

pub fn write<T: Serialize>(file: &str, value: &T) -> Result<()> {
    let directory = dir()?;

    fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;

    let text = toml::to_string_pretty(value).with_context(|| format!("could not write {file}"))?;

    let path = directory.join(file);
    let pending = directory.join(format!("{file}.pending"));

    fs::write(&pending, text).with_context(|| format!("could not write {}", pending.display()))?;
    fs::rename(&pending, &path)
        .with_context(|| format!("could not put {} in place", path.display()))?;

    Ok(())
}
