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
    /// Install every enabled mod in a profile into its game's
    /// `ModData/Default/patch/` layer (replacing whatever mod layer - ours
    /// or Frosty's - was there before). Pass a profile with no mods to
    /// regenerate an all-placeholder layer (a clean uninstall).
    Apply {
        /// Path to a profile TOML (see `modmgr_core::profile::Profile`).
        profile: PathBuf,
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
        Command::Apply { profile } => apply_profile(&profile),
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

fn apply_profile(profile_path: &PathBuf) -> anyhow::Result<()> {
    let profile = modmgr_core::profile::Profile::load(profile_path)
        .with_context(|| format!("failed to load profile {}", profile_path.display()))?;

    let mut mods = Vec::new();
    for entry in profile.active_mods_in_order() {
        let manifest = modmgr_core::fbmod::parse(&entry.source)
            .with_context(|| format!("failed to parse {}", entry.source.display()))?;
        mods.push(modmgr_core::install::ModSource {
            fbmod_path: entry.source.clone(),
            name: manifest.name.unwrap_or_else(|| entry.id.clone()),
            version: manifest.mod_version.unwrap_or_default(),
            category: manifest.category.unwrap_or_default(),
            link: String::new(),
        });
    }

    println!(
        "Installing {} mod(s) into {}...",
        mods.len(),
        profile.game.path.display()
    );
    let report = modmgr_core::install::install_mods(&profile.game.path, &mods)
        .context("install_mods failed")?;

    println!(
        "Patched {} asset(s) across {} superbundle(s):",
        report.assets_patched,
        report.superbundles_patched.len()
    );
    for sb in &report.superbundles_patched {
        println!("  {sb}");
    }
    println!("Wrote {} cas file(s):", report.cas_files_written.len());
    for path in &report.cas_files_written {
        println!("  {}", path.display());
    }
    if !report.content_unresolved.is_empty() {
        println!(
            "Left {} asset(s) untouched (still vanilla) - not yet installable by this tool (new content the mod adds, or a mod-content match this engine couldn't resolve; see InstallReport::content_unresolved's docs):",
            report.content_unresolved.len()
        );
        for path in &report.content_unresolved {
            println!("  {path}");
        }
    }
    Ok(())
}
