//! Validate the Linux arm64 Image before starting the VM.

use std::io::Read;
use std::path::Path;

pub fn check_guest(path: &Path) -> Result<(), String> {
    let mut header = [0; 0x3c];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if &header[0x38..] != b"ARM\x64" {
        return Err(format!(
            "{}: the VM requires an arm64 Linux kernel",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_arm64_image_can_boot() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Image");
        assert!(check_guest(&path).is_err());
        std::fs::write(&path, b"short")?;
        assert!(check_guest(&path).is_err());

        let mut header = [0; 64];
        std::fs::write(&path, header)?;
        assert!(matches!(check_guest(&path), Err(e) if e.contains("arm64 Linux kernel")));

        header[0x38..0x3c].copy_from_slice(b"ARM\x64");
        std::fs::write(&path, header)?;
        check_guest(&path)?;
        Ok(())
    }
}
