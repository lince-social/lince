use std::path::PathBuf;

pub fn laboratory_worker() -> PathBuf {
    if std::env::var_os("LINCE_TEST_SIBLING_WORKER").as_deref() == Some(std::ffi::OsStr::new("1")) {
        std::env::current_exe()
            .expect("Laboratory test executable")
            .with_file_name("lince-laboratory-worker")
    } else {
        env!("CARGO_BIN_EXE_lince-laboratory-worker").into()
    }
}
