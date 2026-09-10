use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "modmgr", about = "Mod manager for Frostbite games on Linux")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Steam game detection.
    Games {
        #[command(subcommand)]
        action: GamesAction,
    },
    /// Inspect a `.fbmod` mod file.
    Mod {
        #[command(subcommand)]
        action: ModAction,
    },
}

#[derive(Subcommand)]
enum GamesAction {
    /// List installed Steam games known to run on the Frostbite engine.
    ///
    /// Filtered against a curated allowlist of Steam App IDs (see
    /// `modmgr_core::frostbite_games`) — it's a manually maintained
    /// snapshot, not a real engine detection, so it can miss newer/delisted
    /// titles. Use `--all` to see every installed Steam game unfiltered.
    List {
        /// Skip the Frostbite allowlist filter and list every installed
        /// Steam game.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum ModAction {
    /// Parse a .fbmod file and print what we can recover from it.
    Inspect { path: PathBuf },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Games { action } => match action {
            GamesAction::List { all } => games_list(all),
        },
        Command::Mod { action } => match action {
            ModAction::Inspect { path } => mod_inspect(&path),
        },
    }
}

fn games_list(all: bool) -> anyhow::Result<()> {
    let steam_root = modmgr_core::steam::default_steam_root()
        .context("could not find a Steam installation (checked ~/.steam/steam, ~/.local/share/Steam, Flatpak path)")?;
    println!("Steam root: {}", steam_root.display());

    let games = modmgr_core::steam::list_installed_games(&steam_root)
        .context("failed to scan Steam libraries")?;
    let games = if all {
        games
    } else {
        modmgr_core::frostbite_games::filter_frostbite_games(games)
    };

    if games.is_empty() {
        println!(
            "No {}games found.",
            if all { "" } else { "Frostbite-engine " }
        );
        return Ok(());
    }

    for game in games {
        println!(
            "{:>10}  {:<40}  {}",
            game.app_id,
            game.name,
            game.install_dir.display()
        );
    }
    Ok(())
}

fn mod_inspect(path: &PathBuf) -> anyhow::Result<()> {
    let manifest = match modmgr_core::fbmod::parse(path) {
        Ok(m) => m,
        Err(modmgr_core::fbmod::FbModError::InvalidMagic) => {
            bail!(
                "{} does not look like a .fbmod file (missing FROSTY magic)",
                path.display()
            )
        }
        Err(e) => return Err(e.into()),
    };

    println!(
        "profile:     {}",
        manifest.profile.as_deref().unwrap_or("<unknown>")
    );
    println!(
        "name:        {}",
        manifest.name.as_deref().unwrap_or("<unknown>")
    );
    println!(
        "category:    {}",
        manifest.category.as_deref().unwrap_or("<unknown>")
    );
    println!(
        "version:     {}",
        manifest.mod_version.as_deref().unwrap_or("<unknown>")
    );
    println!(
        "description: {}",
        manifest.description.as_deref().unwrap_or("<unknown>")
    );
    println!("asset paths ({}):", manifest.asset_paths.len());
    for p in &manifest.asset_paths {
        println!("  {p}");
    }
    Ok(())
}
