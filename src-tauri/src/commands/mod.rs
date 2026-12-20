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
