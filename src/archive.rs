use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use anyhow::{Context, Result, bail, ensure};
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration,
    encoder_options::{AesEncoderOptions, Lzma2Options},
};

#[derive(Default)]
pub struct Progress {
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub cancelled: AtomicBool,
}

impl Progress {
    fn check_cancelled(&self) -> Result<()> {
        ensure!(
            !self.cancelled.load(Ordering::Relaxed),
            "Compression stopped."
        );
        Ok(())
    }
}

/// Streams files into an AES-256 7z with an encrypted header (including filenames).
/// Publication is atomic and
/// never replaces an existing path. The temporary archive is removed on errors.
pub fn create_archive(
    files: &[PathBuf],
    output: &Path,
    password: &str,
    progress: &Progress,
) -> Result<()> {
    ensure!(!files.is_empty(), "Add at least one file.");
    ensure!(!password.is_empty(), "Enter a password.");
    ensure!(
        output
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("7z")),
        "Choose an output filename ending in .7z."
    );
    match fs::symlink_metadata(output) {
        Ok(_) => bail!("That output already exists. Choose a new archive filename."),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("Cannot access the output location"),
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(parent.is_dir(), "The output folder does not exist.");

    let mut names = HashSet::new();
    let mut entries = Vec::with_capacity(files.len());
    let mut total = 0_u64;
    for path in files {
        progress.check_cancelled()?;
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("Cannot access {}", path.display()))?;
        ensure!(
            metadata.is_file() && !metadata.is_symlink(),
            "Add individual files, not folders or links: {}",
            path.display()
        );
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("A filename contains unsupported text")?
            .to_owned();
        ensure!(
            names.insert(name.to_lowercase()),
            "Two selected files have the same name: {name}. Rename one before adding both."
        );
        total = total
            .checked_add(metadata.len())
            .context("The selected files are too large")?;
        entries.push((path, name));
    }
    progress.bytes_total.store(total, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);
    progress.check_cancelled()?;

    let mut temporary = tempfile::Builder::new()
        .prefix(".secure-zip-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .context("Cannot create a file in the output folder")?;
    {
        let buffered = BufWriter::new(temporary.as_file_mut());
        let mut archive = ArchiveWriter::new(buffered).context("Cannot start the archive")?;
        archive.set_encrypt_header(true);
        for (path, name) in entries {
            progress.check_cancelled()?;
            let source =
                open_source(path).with_context(|| format!("Cannot read {}", path.display()))?;
            // Each stream gets its own random salt and IV.
            archive.set_content_methods(encrypted_methods(password));
            let entry = ArchiveEntry::from_path(path, name);
            let source = ProgressReader { source, progress };
            archive
                .push_archive_entry(entry, Some(source))
                .with_context(|| {
                    format!(
                        "Cannot archive {}; check file access and disk space",
                        path.display()
                    )
                })?;
        }
        progress.check_cancelled()?;
        // The writer uses its current methods for the header. Give the header
        // fresh encryption parameters instead of reusing the last file's IV/key.
        archive.set_content_methods(encrypted_methods(password));
        archive
            .finish()
            .context("Cannot finish the archive")?
            .flush()
            .context("Cannot flush the archive to disk")?;
    }
    temporary
        .as_file()
        .sync_all()
        .context("Cannot save the archive to disk")?;
    progress.check_cancelled()?;
    temporary.persist_noclobber(output).map_err(|e| {
        anyhow::anyhow!(
            "Cannot save the archive (the destination may already exist): {}",
            e.error
        )
    })?;
    Ok(())
}

fn encrypted_methods(password: &str) -> Vec<EncoderConfiguration> {
    let mut aes = AesEncoderOptions::new(password.into());
    // Match the standard 7-Zip work factor, rather than this crate's low default.
    aes.num_cycles_power = 19;
    vec![aes.into(), Lzma2Options::from_level(3).into()]
}

struct ProgressReader<'a> {
    source: File,
    progress: &'a Progress,
}

impl Read for ProgressReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.progress.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Compression stopped."));
        }
        let count = self.source.read(buffer)?;
        self.progress
            .bytes_done
            .fetch_add(count as u64, Ordering::Relaxed);
        Ok(count)
    }
}

fn open_source(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
    // Keep other processes from modifying or deleting an input while it is read.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ
    }
    options.open(path)
}
