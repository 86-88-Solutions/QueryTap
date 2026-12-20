//! Password-protected exports: the export goes inside a ZIP file encrypted with AES-256
//! (the WinZip AES format), which common archive tools open after asking for the password.

use std::io::{Cursor, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use crate::{Error, Result};

/// The shortest password an encrypted export accepts.
pub const MIN_EXPORT_PASSWORD: usize = 12;

/// Refuses passwords too short to protect an export.
pub fn check_export_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_EXPORT_PASSWORD {
        return Err(Error::Invalid(format!(
            "Use an export password of at least {MIN_EXPORT_PASSWORD} characters."
        )));
    }
    Ok(())
}

/// The ZIP's own name for an export: `log.csv` becomes `log.csv.zip`, so the name inside stays
/// recognisable.
pub fn zip_name(name: &str) -> String {
    if Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        name.to_owned()
    } else {
        format!("{name}.zip")
    }
}

/// Puts `data` in an AES-256 ZIP as a file called `name` (any `.zip` ending dropped).
pub fn encrypt_zip(name: &str, data: &[u8], password: &str) -> Result<Vec<u8>> {
    check_export_password(password)?;
    let inner = name
        .strip_suffix(".zip")
        .or_else(|| name.strip_suffix(".ZIP"))
        .unwrap_or(name);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .with_aes_encryption(AesMode::Aes256, password);
    let failed = |e: zip::result::ZipError| Error::Invalid(format!("Could not write the ZIP: {e}"));
    zip.start_file(inner, options).map_err(failed)?;
    zip.write_all(data)?;
    Ok(zip.finish().map_err(failed)?.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn opens_with_the_password_only() {
        let data = b"select 1;\n".repeat(100);
        let bytes = encrypt_zip("log.sql.zip", &data, "correct horse battery").unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(zip.len(), 1);
        assert!(zip.by_index_decrypt(0, b"wrong password!").is_err());
        let mut file = zip.by_index_decrypt(0, b"correct horse battery").unwrap();
        assert_eq!(file.name().unwrap(), "log.sql");
        let mut out = Vec::new();
        file.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn needs_a_long_password() {
        assert!(encrypt_zip("a.csv", b"x", "short").is_err());
        assert_eq!(zip_name("a.csv"), "a.csv.zip");
        assert_eq!(zip_name("a.ZIP"), "a.ZIP");
    }
}
