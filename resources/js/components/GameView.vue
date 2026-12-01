<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue';
import AtomsMark from './AtomsMark.vue';
import MancalaBoard from './MancalaBoard.vue';
import { applyDrop, beginAnimatedMove, eventFromFrame } from '../game-state.js';
import { csrfToken } from '../csrf.js';

const props = defineProps({
  gameId: { type: String, required: true },
  mode: { type: String, default: 'player' },
  stoneDropMs: { type: Number, default: 220 },
  reconnectMs: { type: Number, default: 1200 },
  reconnectMaxMs: { type: Number, default: 15000 },
});

// Snapshots are always replaced wholesale, never mutated in place, so they stay
// shallow: a deep ref would hand structuredClone() a reactive Proxy, which the
// structured clone algorithm refuses to copy.
const state = shallowRef(null);
const displayState = shallowRef(null);
const role = ref('connecting');
const seat = ref(null);
const connection = ref('connecting');
const message = ref('Connecting to game…');
const animating = ref(false);
const dropTarget = ref('');
const copied = ref(false);
const manualCopy = ref(false);
let socket;
let reconnectTimer;
let manuallyClosed = false;
let attemptId = 0;
let failures = 0;
let eventQueue = Promise.resolve();

const shareUrl = computed(() => `${window.location.origin}/games/${props.gameId}`);
const statusTitle = computed(() => {
  if (!state.value) return 'Loading game…';
  if (state.value.status === 'missing') return 'Game not found';
  if (state.value.status === 'waiting') return 'Waiting for Player 2';
  if (state.value.status === 'expired') return 'Game expired';
  if (state.value.status === 'finished') {
    if (state.value.winner === -1) return 'Draw';
    return `Player ${state.value.winner + 1} wins`;
  }
  if (role.value === 'observer') return `Player ${state.value.turn + 1} to move`;
  return state.value.turn === seat.value ? 'Your turn' : `Player ${state.value.turn + 1}’s turn`;
});

// A ticket expires about a minute after it is minted, so every attempt asks for
// a fresh one rather than reusing the last, which may have aged out while the
// socket was down. Laravel signs the seat key into the ticket and returns the
// socket URL built around it.
async function openingUrl() {
  const query = props.mode === 'observe' ? '?observe=1' : '';
  const response = await fetch(`/api/games/${encodeURIComponent(props.gameId)}/ticket${query}`, {
    method: 'POST',
    headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
  });
  // 419 is an expired session, and no amount of retrying revives one.
  if (response.status === 419) throw Object.assign(new Error('stale page'), { stale: true });
  if (!response.ok) throw new Error(`ticket mint failed: ${response.status}`);
  const { url } = await response.json();
  if (typeof url !== 'string' || url === '') throw new Error('ticket mint returned no url');
  return url;
}

function retryLater(text) {
  connection.value = 'offline';
  message.value = text;
  if (manuallyClosed || state.value?.status === 'expired') return;
  // Doubling, because each attempt costs a request to Laravel. A flat retry
  // would exhaust the per-session mint limit and turn every later attempt
  // into a 429.
  const delay = Math.min(props.reconnectMs * 2 ** failures, props.reconnectMaxMs);
  failures++;
  window.clearTimeout(reconnectTimer);
  reconnectTimer = window.setTimeout(connect, delay);
}

async function connect() {
  if (manuallyClosed) return;

  // Each attempt claims a number. Anything an older attempt does after this
  // point is ignored, so a superseded mint cannot open a second socket and a
  // superseded socket cannot schedule a reconnect.
  const attempt = ++attemptId;
  connection.value = 'connecting';

  let url;
  try {
    url = await openingUrl();
  } catch (problem) {
    if (attempt !== attemptId || manuallyClosed) return;
    if (problem.stale) {
      connection.value = 'offline';
      message.value = 'This page has been open too long. Reload to rejoin the table.';
      return;
    }
    retryLater('Could not reach the table. Trying again…');
    return;
  }

  // The component can unmount while the mint is in flight; opening a socket
  // after that would leak one nothing ever closes.
  if (attempt !== attemptId || manuallyClosed) return;

  socket = new WebSocket(url);
  socket.addEventListener('message', ({ data }) => {
    const frame = eventFromFrame(JSON.parse(data));
    // Keep the chain alive: a rejected queue would silently drop every later frame.
    eventQueue = eventQueue.then(() => handleFrame(frame)).catch((error) => {
      console.error('Could not apply game frame', frame.kind, error);
      animating.value = false;
      dropTarget.value = '';
    });
  });
  socket.addEventListener('close', (event) => {
    if (attempt !== attemptId) return;
    connection.value = 'offline';
    if (event.code === 4404 || event.code === 4408) {
      endGame(event.code === 4404 ? 'game_not_found' : 'game_expired');
      return;
    }
    if (state.value?.status === 'expired' || state.value?.status === 'missing') return;
    retryLater('Connection lost. Rejoining the table…');
  });
  socket.addEventListener('error', () => { message.value = 'Connection failed.'; });
}

async function handleFrame(frame) {
  if (frame.kind === 'welcome') {
    connection.value = 'live';
    failures = 0;
    role.value = frame.role;
    seat.value = frame.seat;
    setState(frame.state);
    message.value = frame.state.status === 'waiting' ? 'Share the game link with the second player.' : '';
    return;
  }
  if (frame.kind === 'started') {
    setState(frame.state);
    message.value = seat.value === 0 ? 'Player 2 joined. Your turn.' : 'Player 1 moves first.';
    return;
  }
  if (frame.kind === 'moved') {
    await animateMove(frame);
    return;
  }
  if (frame.kind === 'expired') {
    endGame('game_expired');
    socket?.close();
    return;
  }
  if (frame.kind === 'error') {
    if (frame.state) setState(frame.state);
    if (frame.code === 'game_expired' || frame.code === 'game_not_found') {
      endGame(frame.code);
      return;
    }
    message.value = errorMessage(frame.code);
  }
}

function endGame(code) {
  setState({ status: code === 'game_expired' ? 'expired' : 'missing', pits: [], stores: [0, 0] });
  connection.value = 'offline';
  message.value = errorMessage(code);
}

async function animateMove(event) {
  state.value = structuredClone(event.state);
  const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (reduceMotion) {
    displayState.value = structuredClone(event.state);
    announceMove(event);
    return;
  }

  animating.value = true;
  displayState.value = beginAnimatedMove(displayState.value, event.source_pit);
  for (const destination of event.path) {
    dropTarget.value = destination.kind === 'pit' ? `pit-${destination.index}` : `store-${destination.player}`;
    displayState.value = applyDrop(displayState.value, destination);
    await nextTick();
    await new Promise((resolve) => window.setTimeout(resolve, props.stoneDropMs));
  }
  dropTarget.value = '';
  displayState.value = structuredClone(event.state);
  animating.value = false;
  announceMove(event);
}

function announceMove(event) {
  if (event.state.status === 'finished') message.value = statusTitle.value;
  else if (event.capture) message.value = `Player ${event.actor + 1} captured ${event.capture.stones} stones.`;
  else if (event.extra_turn) message.value = `Player ${event.actor + 1} earned another turn.`;
  else message.value = `Player ${event.actor + 1} moved.`;
}

function setState(value) {
  state.value = structuredClone(value);
  displayState.value = structuredClone(value);
}

function makeMove(pit) {
  if (socket?.readyState !== WebSocket.OPEN || animating.value) return;
  socket.send(JSON.stringify({ kind: 'move', pit, revision: state.value.revision }));
}

async function copyLink() {
  try {
    await navigator.clipboard.writeText(shareUrl.value);
    copied.value = true;
    window.setTimeout(() => { copied.value = false; }, 1400);
  } catch {
    manualCopy.value = true;
  }
}

function errorMessage(code) {
  return ({
    stale_revision: 'The board changed. The current position is shown.',
    not_your_turn: 'It is the other player’s turn.',
    pit_not_owned: 'Choose a bowl on your side.',
    pit_empty: 'That bowl is empty.',
    observer_cannot_move: 'Observers can watch, but cannot move stones.',
    game_expired: 'This game has expired.',
    game_not_found: 'That game could not be found.',
  })[code] ?? 'That move could not be played.';
}

onMounted(connect);
onBeforeUnmount(() => {
  manuallyClosed = true;
  attemptId++;
  window.clearTimeout(reconnectTimer);
  socket?.close();
});
</script>

<template>
  <div class="site-shell game-page">
    <header class="site-header">
      <AtomsMark />
      <div class="connection-pill" :class="connection"><i></i>{{ connection === 'live' ? 'Connected' : connection }}</div>
    </header>

    <main class="game-main">
      <section class="game-heading">
        <div>
          <p class="eyebrow">Game {{ gameId.slice(0, 6) }}</p>
          <h1>{{ statusTitle }}</h1>
          <p v-if="role === 'observer'" class="role-note">You are watching live.</p>
          <p v-else-if="seat !== null" class="role-note">You are Player {{ seat + 1 }}.</p>
        </div>
        <div v-if="state && !['expired', 'missing'].includes(state.status)" class="share-box">
          <span>{{ state.status === 'waiting' ? 'Invite a second player' : 'Share this game' }}</span>
          <button @click="copyLink">{{ copied ? 'Copied' : 'Copy game link' }}</button>
          <input v-if="manualCopy" :value="shareUrl" readonly aria-label="Game link" @focus="$event.target.select()">
        </div>
      </section>

      <div class="announcement" aria-live="polite">{{ message }}</div>

      <MancalaBoard
        v-if="displayState && displayState.pits?.length === 12"
        :state="displayState"
        :seat="connection === 'live' ? seat : null"
        :animating="animating"
        :drop-target="dropTarget"
        @move="makeMove"
      />
      <div v-else-if="state?.status === 'expired' || state?.status === 'missing'" class="game-placeholder expired">
        <a href="/">Return to lobby</a>
      </div>
      <div v-else class="game-placeholder">
        <span></span><h2>Loading board…</h2>
      </div>

      <section class="how-to-play">
        <p class="eyebrow">Rules</p>
        <div><p>Choose a nonempty pit on your side. Drop one stone in each pit counterclockwise, skipping the other player’s store.</p></div>
        <div><p>If your last stone lands in your store, take another turn.</p></div>
        <div><p>If your last stone lands in an empty pit on your side, move it and any stones in the opposite pit into your store. The opposite pit must contain stones.</p></div>
        <div><p>When one side is empty, move the remaining stones into their owner’s store. The player with more stones wins.</p></div>
      </section>
    </main>
  </div>
</template>
