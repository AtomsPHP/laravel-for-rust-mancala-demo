<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue';
import AtomsMark from './AtomsMark.vue';
import SiteHeader from './SiteHeader.vue';
import SourcePanel from './SourcePanel.vue';
import { csrfToken } from '../csrf.js';

const props = defineProps({
  lobbyRefreshMs: { type: Number, default: 15000 },
  gameLifetimeHours: { type: Number, default: 24 },
});
const games = ref([]);
const loadingGames = ref(true);
let refreshing = false;
const creating = ref(false);
const lobbyError = ref('');
const createError = ref('');
let refreshTimer;

async function loadGames() {
  if (refreshing) return;
  refreshing = true;
  try {
    const response = await fetch('/api/games/in-progress', { headers: { Accept: 'application/json' } });
    if (!response.ok) throw new Error();
    games.value = (await response.json()).games ?? [];
    lobbyError.value = '';
  } catch {
    lobbyError.value = 'Could not refresh the list of games.';
  } finally {
    refreshing = false;
    loadingGames.value = false;
  }
}

async function createGame() {
  creating.value = true;
  createError.value = '';
  try {
    // No body: the creator's seat comes from the Laravel session, not the browser.
    const response = await fetch('/api/games', {
      method: 'POST',
      headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
    });
    if (response.status === 419) {
      createError.value = 'Your session expired. Reload the page to start a game.';
      creating.value = false;
      return;
    }
    if (!response.ok) throw new Error();
    window.location.assign((await response.json()).url);
  } catch {
    createError.value = 'Could not create a game. Try again.';
    creating.value = false;
  }
}

function score(game) {
  return `${game.stores?.[0] ?? 0}–${game.stores?.[1] ?? 0}`;
}

onMounted(() => {
  loadGames();
  refreshTimer = window.setInterval(loadGames, props.lobbyRefreshMs);
});
onBeforeUnmount(() => window.clearInterval(refreshTimer));
</script>

<template>
  <div class="site-shell home-page">
    <SiteHeader><a class="quiet-link" href="#source">See the code</a></SiteHeader>

    <main>
      <section class="hero">
        <div class="hero-copy">
          <h1>Mancala</h1>
          <p class="hero-lede">Start a game and share its link with another player. Others can open the same link to watch.</p>
          <div class="hero-actions">
            <button class="primary-button" :disabled="creating" @click="createGame">
              <span>{{ creating ? 'Creating game…' : 'Start a new game' }}</span><span aria-hidden="true">→</span>
            </button>
            <span class="lifetime-note">Games expire in {{ gameLifetimeHours }} hours</span>
          </div>
          <p v-if="createError" class="error-note" role="alert">{{ createError }}</p>
        </div>

        <div class="hero-art" aria-hidden="true">
          <div class="sun-shape"></div>
          <div class="mini-board">
            <div class="mini-store"></div>
            <div class="mini-pits"><i v-for="n in 12" :key="n"><b v-for="s in (n % 4) + 1" :key="s"></b></i></div>
            <div class="mini-store"></div>
          </div>
          <span class="paint-stroke stroke-one"></span><span class="paint-stroke stroke-two"></span>
        </div>
      </section>

      <section class="watch-section" aria-labelledby="watch-title">
        <div class="section-heading">
          <div><h2 id="watch-title">Watch a game</h2></div>
          <button class="text-button" :disabled="loadingGames" @click="loadGames">Refresh games</button>
        </div>
        <p v-if="lobbyError" class="error-note" role="alert">{{ lobbyError }}</p>
        <div v-if="loadingGames" class="game-grid" aria-label="Loading live games">
          <div v-for="n in 3" :key="n" class="game-card skeleton"></div>
        </div>
        <div v-else-if="games.length" class="game-grid">
          <a v-for="game in games" :key="game.id" class="game-card" :href="game.url">
            <span class="card-number">Game {{ game.id.slice(0, 6) }}</span>
            <div class="card-score"><b>{{ score(game) }}</b><span>Player {{ game.turn + 1 }} to move</span></div>
            <span class="watch-link">Watch live <b>↗</b></span>
          </a>
        </div>
        <div v-else-if="!lobbyError" class="empty-lobby">
          <span class="empty-stone"></span>
          <div><h3>No active games</h3><p>Games appear here when both players have joined.</p></div>
        </div>
      </section>

      <section id="source" class="source-section" aria-labelledby="source-title">
        <div class="source-intro">
          <h2 id="source-title">Atom source</h2>
          <p>MancalaGame stores the board and seats in its own SQLite database. Players send moves to the game over WebSockets. GameDirectory lists active games.</p>
        </div>
        <SourcePanel />
      </section>
    </main>

    <footer><AtomsMark /><a href="https://atomsphp.dev">atomsphp.dev ↗</a></footer>
  </div>
</template>
