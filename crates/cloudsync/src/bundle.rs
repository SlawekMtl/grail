use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::CLOUDSYNC_VERSION;
use crate::error::Error;

static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const CLOUDSYNC_BUNDLE_REVISION: &str = "anarlog-bounded-send-2";

const CLOUDSYNC_TARGET: &str = "windows/x86_64";
const CLOUDSYNC_FILE_NAME: &str = "cloudsync.dll";
const BUNDLED_CLOUDSYNC_BYTES: &[u8] =
    include_bytes!("../vendor/cloudsync/windows/x86_64/cloudsync.dll");

pub fn bundled_extension_path() -> Result<PathBuf, Error> {
    let base_dir = dirs::cache_dir()
        .ok_or(Error::MissingCacheDir)?
        .join("char")
        .join("cloudsync")
        .join(CLOUDSYNC_VERSION)
        .join(CLOUDSYNC_BUNDLE_REVISION)
        .join(CLOUDSYNC_TARGET);

    fs::create_dir_all(&base_dir)?;

    let extension_path = base_dir.join(CLOUDSYNC_FILE_NAME);
    let needs_write = match fs::metadata(&extension_path) {
        Ok(metadata) => metadata.len() != BUNDLED_CLOUDSYNC_BYTES.len() as u64,
        Err(_) => true,
    };

    if needs_write {
        let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let tmp_path = base_dir.join(format!(
            "{CLOUDSYNC_FILE_NAME}.{}.{sequence}.tmp",
            std::process::id()
        ));
        fs::write(&tmp_path, BUNDLED_CLOUDSYNC_BYTES)?;

        match fs::rename(&tmp_path, &extension_path) {
            Ok(()) => {}
            Err(error) if extension_path.exists() => {
                let _ = fs::remove_file(&tmp_path);

                if fs::metadata(&extension_path)?.len() != BUNDLED_CLOUDSYNC_BYTES.len() as u64 {
                    return Err(error.into());
                }
            }
            Err(error) => return Err(error.into()),
        }
    }

    Ok(extension_path)
}
