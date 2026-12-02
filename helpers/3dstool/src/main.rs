fn main() -> anyhow::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    print!("{}", nsui_3dstool::run(&args, &std::env::current_dir()?)?);
    Ok(())
}
