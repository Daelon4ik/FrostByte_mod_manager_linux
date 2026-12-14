use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use modmgr_core::profile::Profile;
use std::path::{Path, PathBuf};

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
    ///
    /// Skipped when the layer already holds exactly this mod set (same
    /// files, same order, same game version) unless `--force` is given.
    Apply {
        /// Path to a profile TOML (see `modmgr_core::profile::Profile`).
        profile: PathBuf,
        /// Re-install even if the layer looks up to date.
        #[arg(long)]
        force: bool,
    },
    /// Show what is installed in a game's mod layer and whether the game runs.
    Status {
        /// Game install folder (the one containing `Data/` and `Patch/`).
        game: PathBuf,
    },
    /// Apply a profile (if needed) and launch its game through Steam with
    /// `-dataPath ModData/Default`, so the game actually reads the layer.
    Launch {
        profile: PathBuf,
        /// Launch the game without mods (plain Steam launch; the layer on
        /// disk is left alone and ignored by the game).
        #[arg(long)]
        vanilla: bool,
    },
    /// Delete a game's whole mod layer (`ModData/Default`) — rollback to
    /// vanilla on disk. Symlinked game files are not touched.
    Reset {
        /// Game install folder.
        game: PathBuf,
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
        Command::Apply { profile, force } => apply_profile(&profile, force).map(|_| ()),
        Command::Status { game } => status(&game),
        Command::Launch { profile, vanilla } => launch(&profile, vanilla),
        Command::Reset { game } => {
            modmgr_core::applied::remove_layer(&game)?;
            println!("Mod layer removed from {}", game.display());
            Ok(())
        }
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

fn load_profile(profile_path: &Path) -> anyhow::Result<Profile> {
    Profile::load(profile_path).with_context(|| format!("failed to load profile {}", profile_path.display()))
}

fn apply_profile(profile_path: &Path, force: bool) -> anyhow::Result<Profile> {
    let profile = load_profile(profile_path)?;
    println!(
        "Applying {} mod(s) into {}...",
        profile.active_mods_in_order().len(),
        profile.game.path.display()
    );
    let outcome = modmgr_core::applied::apply_profile(&profile, profile_path, force, |p| {
        use modmgr_core::install::InstallProgress as P;
        match p {
            P::ParsingMod { index, total, name } => eprintln!("  [{}/{total}] parsing {name}", index + 1),
            P::LocatingAssets { assets } => eprintln!("  locating {assets} asset(s) in game data"),
            P::WritingSuperbundle { index, total, name } => eprintln!("  [{}/{total}] writing {name}", index + 1),
            P::WritingLayer => eprintln!("  writing layer files"),
            P::LinkingGameFiles => eprintln!("  linking untouched game files"),
        }
    })?;
    if outcome.skipped {
        println!("Mod layer is already up to date (use --force to re-install).");
    }
    print_state(&outcome.state);
    Ok(profile)
}

fn print_state(state: &modmgr_core::applied::AppliedState) {
    println!("Profile: {} ({})", state.profile_name, state.profile_path.display());
    println!("Mods ({}): {}", state.mods.len(), state.mods.join(", "));
    println!(
        "Patched {} asset(s) across {} superbundle(s)",
        state.assets_patched,
        state.superbundles_patched.len()
    );
    if !state.content_unresolved.is_empty() {
        println!(
            "Left {} asset(s) untouched (still vanilla) - new content the mod adds, or a mod-content match this engine couldn't resolve (see InstallReport::content_unresolved's docs):",
            state.content_unresolved.len()
        );
        for path in &state.content_unresolved {
            println!("  {path}");
        }
    }
}

fn status(game: &Path) -> anyhow::Result<()> {
    use modmgr_core::applied::LayerStatus;
    match modmgr_core::applied::layer_status(game) {
        LayerStatus::None => println!("No mod layer installed."),
        LayerStatus::Foreign => {
            println!("A mod layer exists but wasn't written by modmgr (e.g. Frosty), or was changed since.")
        }
        LayerStatus::Ours(state) => print_state(&state),
    }
    let pids = modmgr_core::launch::running_game_processes(game);
    if !pids.is_empty() {
        println!("Game is running (pid {:?}).", pids);
    }
    Ok(())
}

fn launch(profile_path: &Path, vanilla: bool) -> anyhow::Result<()> {
    let profile = if vanilla {
        load_profile(profile_path)?
    } else {
        apply_profile(profile_path, false)?
    };
    if !vanilla {
        let game = profile.game.path.as_path();
        let bypass = modmgr_core::proton::ensure_signature_bypass(game, &profile.game.id)?;
        if bypass.dll_installed {
            println!("Installed CryptBase.dll (signature bypass) into the game folder");
        }
        if bypass.override_added {
            println!("Enabled the CryptBase.dll override in the game's Proton prefix");
        }
    }
    modmgr_core::launch::launch_via_steam(&profile.game.id, !vanilla)?;
    println!(
        "Launching Steam app {}{}",
        profile.game.id,
        if vanilla { " (vanilla)" } else { " with -dataPath ModData/Default" }
    );
    Ok(())
}
