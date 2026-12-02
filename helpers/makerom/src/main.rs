fn main() {
    let result = std::env::current_dir()
        .map_err(anyhow::Error::from)
        .and_then(|directory| {
            nsui_makerom::run(&std::env::args().skip(1).collect::<Vec<_>>(), &directory)
        });
    match result {
        Ok(message) => print!("{message}"),
        Err(error) => {
            eprintln!("makerom: {error:#}");
            std::process::exit(1);
        }
    }
}
