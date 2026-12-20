//! Publish files from a private workspace on the destination filesystem.
//! Back up replacements first so a failed rename can be rolled back.
use anyhow::{ensure, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn publish(staged: &Path, destination: &Path, obsolete: Vec<PathBuf>) -> Result<()> {
    let files = fs::read_dir(staged)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let backup = tempfile::tempdir_in(destination)?;
    let mut originals = Vec::new();
    let mut written = Vec::new();
    let result = (|| -> Result<()> {
        for target in obsolete.into_iter().chain(files.iter().map(|name| destination.join(name))) {
            if target.try_exists()? || target.is_symlink() {
                ensure!(target.is_file() && !target.is_symlink(), "refusing to replace {}", target.display());
                let saved = backup.path().join(target.file_name().context("missing file name")?);
                fs::rename(&target, &saved).with_context(|| format!("backing up {}", target.display()))?;
                originals.push((target, saved));
            }
        }
        for name in files {
            let target = destination.join(&name);
            fs::rename(staged.join(name), &target).with_context(|| format!("publishing {}", target.display()))?;
            written.push(target);
        }
        Ok(())
    })();
    if let Err(error) = result {
        for path in written {
            let _ = fs::remove_file(path);
        }
        let mut failed = false;
        for (target, saved) in originals {
            failed |= fs::rename(saved, target).is_err();
        }
        if failed {
            return Err(error.context(format!("recover previous files from {}", backup.keep().display())));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_publication_restores_previous_output() -> Result<()> {
        let out = tempfile::tempdir()?;
        let staged = tempfile::tempdir_in(out.path())?;
        let old = out.path().join("frame_0001.txt");
        fs::write(&old, "original")?;
        fs::create_dir(out.path().join("details.toml"))?;
        fs::write(staged.path().join("details.toml"), "new")?;
        assert!(publish(staged.path(), out.path(), vec![old.clone()]).is_err());
        assert_eq!(fs::read_to_string(old)?, "original");
        Ok(())
    }
}
