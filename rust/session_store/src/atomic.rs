use crate::error::{Result, StoreError};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    // 1. Ensure parent directory exists
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // 2. Create a temporary file in the same directory to ensure atomic rename is on the same volume
    let temp_path = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp_path)?;

    // 3. Write data to the temp file
    file.write_all(data)?;
    file.flush()?;

    // 4. FS sync to ensure data is physically written to disk
    file.sync_all()?;

    // 5. Explicitly drop the file before renaming to avoid locking issues on some operating systems
    drop(file);

    // 6. Rename the temp file to the final path (atomic operation in POSIX/Linux)
    std::fs::rename(&temp_path, path).map_err(|e| StoreError::AtomicWriteFailed(e.to_string()))?;

    Ok(())
}
