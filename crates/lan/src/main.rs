#![forbid(unsafe_code)]

fn main() -> std::io::Result<()> {
    lince_lan::run(&std::env::args().skip(1).collect::<Vec<_>>())
}
