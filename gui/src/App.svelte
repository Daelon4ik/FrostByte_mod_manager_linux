<script lang="ts">
  import Breadcrumb from "./lib/Breadcrumb.svelte";
  import Home from "./lib/Home.svelte";
  import GameScreen from "./lib/GameScreen.svelte";
  import ProfileScreen from "./lib/ProfileScreen.svelte";
  import type { ProfileSummary, Route, SteamGame } from "./lib/types";

  let route: Route = { screen: "home" };

  function goHome() {
    route = { screen: "home" };
  }

  function goGame(game: SteamGame) {
    route = { screen: "game", game };
  }

  function goProfile(game: SteamGame, profile: ProfileSummary) {
    route = { screen: "profile", game, profile };
  }
</script>

<main>
  <Breadcrumb
    {route}
    onHome={goHome}
    onGame={() => route.screen !== "home" && goGame(route.game)}
  />

  <div class="content">
    {#if route.screen === "home"}
      <Home onSelect={goGame} />
    {:else if route.screen === "game"}
      {@const game = route.game}
      <GameScreen {game} onSelectProfile={(profile) => goProfile(game, profile)} />
    {:else}
      <ProfileScreen game={route.game} profile={route.profile} />
    {/if}
  </div>
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    height: 100vh;
    padding: 1rem 1.5rem;
    box-sizing: border-box;
    gap: 1rem;
  }
  .content {
    flex: 1;
    overflow: auto;
  }
</style>
