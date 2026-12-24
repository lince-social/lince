use std::{
    env::{split_paths, var_os},
    path::{Path, PathBuf},
};

pub const BINARY_ENV: &str = "LINCE_FIOTE_BIN";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FioteBinary {
    pub path: PathBuf,
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Environment,
    Path,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Path => "path",
        }
    }
}

pub fn locate(_workspace_root: &Path) -> Result<FioteBinary, String> {
    if let Some(raw) = var_os(BINARY_ENV) {
        let path = PathBuf::from(raw);
        if !path.is_file() {
            return Err(format!(
                "{BINARY_ENV} points at `{}`, which is not a file",
                path.display()
            ));
        }
        return Ok(FioteBinary {
            path,
            origin: Origin::Environment,
        });
    }
    let path = var_os("PATH")
        .and_then(|raw| {
            split_paths(&raw)
                .map(|directory| directory.join("fiote"))
                .find(|candidate| candidate.is_file())
        })
        .ok_or_else(|| format!("no Fiote agent binary: set {BINARY_ENV} or put `fiote` on PATH"))?;
    Ok(FioteBinary {
        path,
        origin: Origin::Path,
    })
}
