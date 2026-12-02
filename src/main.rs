mod gui;

use anyhow::Result;
use clap::{Parser, Subcommand};
use nsui::{
    build::{self, Runtime},
    catalog, container, import,
    project::Project,
    rom,
};
use std::{fs, path::PathBuf};

#[derive(Parser)]
#[command(
    version,
    about = "NSUI — native Rust injector for macOS. Launch without arguments for the desktop app."
)]
struct Cli {
    /// Resource root containing assets/.
    #[arg(long, global = true)]
    resources: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Commands>,
}
#[derive(Subcommand)]
enum Commands {
    /// Import a local NSUI EXE's data directly in Rust, without .NET or ILSpy.
    ImportResources {
        executable: PathBuf,
        #[arg(short, long, default_value = "assets")]
        output: PathBuf,
    },
    /// Inspect a ROM without changing it.
    Inspect {
        rom: PathBuf,
        #[arg(long)]
        platform: Option<String>,
    },
    /// Create an editable JSON project from a ROM.
    New {
        rom: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        engine: Option<String>,
    },
    /// Export a project as CIA. Existing outputs are preserved unless requested.
    Build {
        project: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        overwrite: bool,
    },
    /// Inspect a CIA and verify content and NCCH hashes.
    Verify { cia: PathBuf },
    /// Check linked Rust helpers and local resources.
    Doctor,
    /// List supported platforms and engine identifiers.
    Platforms,
    /// Open the desktop editor, optionally with a project or ROM.
    Gui { file: Option<PathBuf> },
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Commands::ImportResources { executable, output }) => {
            let manifest = import::import(&executable, &output)?;
            println!(
                "Imported {} data resources into {}",
                manifest.len(),
                output.display()
            );
        }
        Some(Commands::Inspect { rom, platform }) => println!(
            "{}",
            serde_json::to_string_pretty(&rom::inspect(&rom, platform.as_deref())?)?
        ),
        Some(Commands::New {
            rom,
            output,
            platform,
            engine,
        }) => {
            anyhow::ensure!(!output.exists(), "Project already exists");
            let mut p = Project::from_rom(&rom, platform.as_deref())?;
            if let Some(e) = engine {
                catalog::platform(&p.platform)?.engine(&e)?;
                p.engine = e;
            }
            p.save(&output)?;
            println!("Created {}", output.display());
        }
        Some(Commands::Build {
            project,
            output,
            overwrite,
        }) => {
            let p = Project::load(&project)?;
            let runtime = Runtime::discover(cli.resources)?;
            build::export(&p, &runtime, &output, overwrite, &mut |line| {
                eprintln!("{line}")
            })?;
        }
        Some(Commands::Verify { cia }) => println!(
            "{}",
            serde_json::to_string_pretty(&container::parse(&fs::read(cia)?, true)?)?
        ),
        Some(Commands::Doctor) => {
            let runtime = Runtime::discover(cli.resources)?;
            println!("Resources: {}", runtime.root.display());
            for line in runtime.doctor()? {
                println!("{line}");
            }
        }
        Some(Commands::Platforms) => {
            for p in catalog::PLATFORMS {
                println!("{} — {}", p.id, p.name);
                for e in p.engines {
                    println!(
                        "  {:18} {}{}",
                        e.id,
                        e.name,
                        e.bios.map(|b| format!(" [BIOS: {b}]")).unwrap_or_default()
                    );
                }
            }
        }
        Some(Commands::Gui { file }) => gui::launch(Runtime::discover(cli.resources)?, file)?,
        None => gui::launch(Runtime::discover(cli.resources)?, None)?,
    }
    Ok(())
}
