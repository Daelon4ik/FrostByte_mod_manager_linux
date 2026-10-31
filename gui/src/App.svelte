<script lang="ts">
  import Breadcrumb from "./lib/Breadcrumb.svelte";
  import Home from "./lib/Home.svelte";
  import GameScreen from "./lib/GameScreen.svelte";
  import ProfileScreen from "./lib/ProfileScreen.svelte";
  import type { GameInfo, ProfileSummary, Route } from "./lib/types";

  let route: Route = { screen: "home" };
  /** Set by ProfileScreen while an apply is running — navigation is locked. */
  let locked = false;

  function goHome() {
    route = { screen: "home" };
  }

  function goGame(game: GameInfo) {
    route = { screen: "game", game };
  }

  function goProfile(game: GameInfo, profile: ProfileSummary) {
    route = { screen: "profile", game, profile };
  }
</script>

<main>
  <Breadcrumb
    {route}
    {locked}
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
      <ProfileScreen
        game={route.game}
        profile={route.profile}
        onBusyChange={(busy) => (locked = busy)}
      />
    {/if}
  </div>
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    height: 100vh;
    padding: 0.75rem 1rem;
    gap: 0.75rem;
  }
  .content {
    flex: 1;
    overflow: auto;
    /* keep scrollbar off the content edge */
    padding-right: 0.25rem;
  }
</style>
