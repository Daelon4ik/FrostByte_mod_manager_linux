export interface SteamGame {
  app_id: string;
  name: string;
  install_dir: string;
}

export interface ProfileSummary {
  name: string;
  path: string;
}

export interface GameRef {
  id: string;
  path: string;
}

export interface ModEntry {
  id: string;
  source: string;
  enabled: boolean;
  order: number;
}

export interface Profile {
  game: GameRef;
  mods: ModEntry[];
}

export type Route =
  | { screen: "home" }
  | { screen: "game"; game: SteamGame }
  | { screen: "profile"; game: SteamGame; profile: ProfileSummary };
