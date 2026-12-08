use std::env;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub const DIRECTORY_MODE: u32 = 0o700;
pub const SOCKET_MODE: u32 = 0o600;

const FILE: &str = "daemon.sock";
const MAX_PATH: usize = 103;

pub fn directory() -> Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .filter(|runtime| !runtime.is_empty())
        .context("XDG_RUNTIME_DIR is not set, so there is nowhere private to put the socket")?;

    Ok(PathBuf::from(runtime).join("muxlo"))
}

pub fn path() -> Result<PathBuf> {
    let path = directory()?.join(FILE);
    let length = path.as_os_str().len();

    if length > MAX_PATH {
        bail!(
            "the socket path {} is {length} bytes, over the {MAX_PATH} byte limit a unix socket allows; \
             point XDG_RUNTIME_DIR somewhere shorter",
            path.display()
        );
    }

    Ok(path)
}

pub fn prepare() -> Result<PathBuf> {
    let path = path()?;
    let directory = directory()?;

    match fs::create_dir(&directory) {
        Ok(()) => fs::set_permissions(&directory, fs::Permissions::from_mode(DIRECTORY_MODE))
            .with_context(|| format!("could not lock down {}", directory.display()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => check(&directory)?,
        Err(error) => {
            return Err(error).with_context(|| format!("could not create {}", directory.display()));
        }
    }

    Ok(path)
}

fn check(directory: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(directory)
        .with_context(|| format!("could not inspect {}", directory.display()))?;

    if !metadata.is_dir() {
        bail!("{} is not a directory", directory.display());
    }

    if metadata.permissions().mode() & 0o077 != 0 {
        bail!("{} is reachable by other users", directory.display());
    }

    Ok(())
}
