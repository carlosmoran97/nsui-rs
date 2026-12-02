fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = std::env::current_dir()
        .map_err(anyhow::Error::from)
        .and_then(|cwd| nsui_ctrtool::run(&args, &cwd));
    match result {
        Ok(message) => print!("{message}"),
        Err(error) => {
            eprintln!("ctrtool: {error:#}");
            std::process::exit(1);
        }
    }
}
