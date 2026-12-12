#![forbid(unsafe_code)]

fn main() -> std::io::Result<()> {
    lince_radio::run(&std::env::args().skip(1).collect::<Vec<_>>(), None)
}
