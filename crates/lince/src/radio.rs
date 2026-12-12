pub fn run(args: &[String]) -> std::io::Result<()> {
    let directory = std::env::var_os("LINCE_DATA_DIR")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(utils::config::lince_data_dir);
    lince_radio::run(args, directory)
}
