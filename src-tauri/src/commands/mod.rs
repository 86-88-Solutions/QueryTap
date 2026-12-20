//! Tauri commands, one module per feature. Add a feature's commands in its own file and list it
//! here and in the handler list in `lib.rs`.

pub mod askai;
pub mod audit;
pub mod autoexplain;
pub mod ca;
pub mod explain;
pub mod export;
pub mod indexes;
pub mod listeners;
pub mod masking;
pub mod planhistory;
pub mod queries;
pub mod replay;
pub mod rules;
pub mod stats;
pub mod storage;
pub mod timeline;
pub mod tuning;

pub(crate) type CmdResult<T> = Result<T, String>;

pub(crate) fn err(e: impl ToString) -> String {
    e.to_string()
}

/// Where an export goes: the Downloads folder, or the home folder when there is none. With a
/// password the file becomes an AES-256 ZIP, so `.zip` is added to the name.
pub(crate) fn export_path(
    app: &tauri::AppHandle,
    file_name: &str,
    password: Option<&str>,
) -> CmdResult<std::path::PathBuf> {
    use tauri::Manager;
    let name = std::path::Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "..")
        .ok_or("Enter a file name without folders.")?;
    let name = match password {
        Some(password) => {
            querytap_store::check_export_password(password).map_err(err)?;
            querytap_store::zip_name(name)
        }
        None => name.to_owned(),
    };
    let paths = app.path();
    Ok(paths
        .download_dir()
        .or_else(|_| paths.home_dir())
        .map_err(err)?
        .join(name))
}

/// Writes an export, inside an AES-256 ZIP when there is a password.
pub(crate) fn write_export(
    path: &std::path::Path,
    data: &[u8],
    password: Option<&str>,
) -> CmdResult<()> {
    match password {
        Some(password) => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("export");
            let zip = querytap_store::encrypt_zip(name, data, password).map_err(err)?;
            std::fs::write(path, zip).map_err(err)
        }
        None => std::fs::write(path, data).map_err(err),
    }
}

/// An empty password field means no password.
pub(crate) fn export_password(password: &Option<String>) -> Option<&str> {
    password.as_deref().filter(|p| !p.is_empty())
}
