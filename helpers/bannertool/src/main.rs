fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = std::env::current_dir()
        .map_err(anyhow::Error::from)
        .and_then(|dir| nsui_bannertool::run(&args, &dir));
    match result {
        Ok(message) => print!("{message}"),
        Err(error) => {
            eprintln!("bannertool: {error:#}");
            std::process::exit(1);
        }
    }
}
