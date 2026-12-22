/// A temporary root spelled the way the app reports paths.
///
/// macOS temporary roots start with the `/var` symlink, which the app resolves,
/// so tests use the resolved root. Canonical Windows paths are verbatim
/// (`\\?\`), and joining onto them normalizes away the spellings tests pass,
/// so Windows keeps the native root.
pub fn tempdir() -> std::io::Result<tempfile::TempDir> {
    if cfg!(windows) {
        tempfile::tempdir()
    } else {
        tempfile::tempdir_in(std::env::temp_dir().canonicalize()?)
    }
}
