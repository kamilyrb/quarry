//! Writing exports to a path the user picked (ADR-0025, ADR-0027). The data goes to a new private
//! (0600) file next to the target and replaces the target only when complete: a failed export
//! never leaves a partial file or destroys the file it was meant to replace, an existing file's
//! looser permissions are not inherited, and a symlink at the target is replaced, not written through.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub struct PrivateFile {
    tmp: PathBuf,
    target: PathBuf,
    file: Option<BufWriter<File>>,
}

impl PrivateFile {
    pub fn create(target: &Path) -> std::io::Result<Self> {
        let dir = target.parent().unwrap_or(Path::new("."));
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("export");
        let tmp = dir.join(format!(".{name}.{}.part", uuid::Uuid::new_v4()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = BufWriter::new(options.open(&tmp)?);
        Ok(PrivateFile {
            tmp,
            target: target.to_path_buf(),
            file: Some(file),
        })
    }

    /// Flushes and moves the finished file over the target.
    pub fn commit(mut self) -> std::io::Result<()> {
        let mut file = self.file.take().expect("committed once");
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        std::fs::rename(&self.tmp, &self.target)
    }
}

impl Drop for PrivateFile {
    /// Not committed: the partial data goes; the target is untouched.
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// For writers that need to seek back, such as the XLSX zip (ADR-0030).
impl Write for PrivateFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.file
            .as_mut()
            .expect("written before commit")
            .write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.as_mut().expect("written before commit").flush()
    }
}

impl Seek for PrivateFile {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.file.as_mut().expect("written before commit").seek(pos)
    }
}

/// Writes `contents` to `target` as a whole private file.
pub fn write_private(target: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut f = PrivateFile::create(target)?;
    f.write_all(contents)?;
    f.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("socviewer-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_failed_write_keeps_the_old_file_and_leaves_nothing_behind() {
        let d = dir();
        let target = d.join("customers.csv");
        std::fs::write(&target, "old").unwrap();
        {
            let mut f = PrivateFile::create(&target).unwrap();
            f.write_all(b"partial").unwrap();
            // dropped without commit
        }
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            1,
            "no temp file left"
        );
        std::fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_becomes_private_and_a_symlink_is_not_followed() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir();
        let target = d.join("out.csv");
        std::fs::write(&target, "old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&target, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let elsewhere = d.join("elsewhere.txt");
        std::fs::write(&elsewhere, "keep").unwrap();
        let link = d.join("link.csv");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        write_private(&link, b"data").unwrap();
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
        assert!(
            !std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        std::fs::remove_dir_all(d).ok();
    }
}
