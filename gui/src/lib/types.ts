// IPC contract with `gui/src-tauri/src/lib.rs`. Field names are the Rust
// structs' (snake_case, serde default); command *arguments* are camelCase
// on the JS side (Tauri's default conversion).

export interface SteamGame {
  app_id: string;
  name: string;
  install_dir: string;
}

/** `list_games` result: a detected Frostbite game. */
export interface GameInfo extends SteamGame {
  /** Whether the install-engine supports this game (currently NFS Heat only). */
  install_supported: boolean;
}

/** `game_art` result: paths of Steam's cached artwork (pass to `convertFileSrc`). */
export interface GameArt {
  cover: string | null;
  hero: string | null;
  logo: string | null;
}

export interface ProfileSummary {
  name: string;
  path: string;
}

export interface GameRef {
  id: string;
  path: string;
}

/** One mod of a profile, enriched with what the `.fbmod` header says. */
export interface ModView {
  /** Index in the profile's `mods` array — pass this to mutation commands. */
  index: number;
  id: string;
  source: string;
  enabled: boolean;
  order: number;
  /** False if the `.fbmod` file is gone — applying will fail until fixed. */
  file_exists: boolean;
  name: string | null;
  version: string | null;
  category: string | null;
  description: string | null;
  /** Number of game assets the mod replaces. */
  asset_count: number;
  /** Set if the file exists but couldn't be read as a `.fbmod`. */
  parse_error: string | null;
  /**
   * Display names (`name ?? id`) of other *enabled* mods that touch at least
   * one of the same assets. Empty for disabled mods.
   */
  conflicts_with: string[];
  /**
   * How many of this mod's assets are overridden by a later-loading enabled
   * mod (later in order wins). 0 for disabled mods.
   */
  overridden_assets: number;
}

export interface ProfileView {
  name: string;
  path: string;
  game: GameRef;
  /** Sorted by load order (ascending: later rows win conflicts). */
  mods: ModView[];
  /** Fingerprint of the enabled mod set; equals `AppliedState.fingerprint` when this exact set is what's installed. */
  fingerprint: string;
}

/** What the launcher last installed into the game's mod layer. */
export interface AppliedState {
  profile_path: string;
  profile_name: string;
  fingerprint: string;
  /** Unix seconds. */
  applied_at: number;
  /** Display names of the applied mods, in load order. */
  mods: string[];
  assets_patched: number;
  superbundles_patched: string[];
  /** Assets the mods target that were left vanilla (see install engine docs). */
  content_unresolved: string[];
}

export interface GameStatus {
  install_supported: boolean;
  /** The game process is running — applying/removing the layer is refused. */
  running: boolean;
  /** `ModData/Default` exists in the game folder. */
  layer_present: boolean;
  /** Our record of the installed layer; null if none, or if the layer was changed by something else. */
  applied: AppliedState | null;
  /** A layer exists but wasn't written by this launcher (e.g. Frosty), or was modified since. */
  foreign_layer: boolean;
}

export interface ApplyReport {
  /** True if the layer already matched this mod set and nothing was rewritten. */
  skipped: boolean;
  state: AppliedState;
}

/** Payload of the `apply-progress` event, emitted while `apply_profile` runs. */
export interface ApplyProgress {
  /** Human-readable (Russian) stage label. */
  stage: string;
  current: number;
  total: number;
  detail: string | null;
}

export type Route =
  | { screen: "home" }
  | { screen: "game"; game: GameInfo }
  | { screen: "profile"; game: GameInfo; profile: ProfileSummary };
