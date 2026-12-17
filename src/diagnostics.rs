//! Optional local validation trace; no logging or filesystem access by default.
pub fn trace(message: impl AsRef<str>) {
    use std::{io::Write, sync::OnceLock};
    static DESTINATION: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(path) = DESTINATION.get_or_init(|| std::env::var_os("RE_DIAGNOSTICS").map(Into::into))
    else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            file,
            "{:?} {}",
            std::time::SystemTime::now(),
            message.as_ref()
        );
    }
}
