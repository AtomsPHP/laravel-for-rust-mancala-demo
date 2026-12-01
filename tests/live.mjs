// Run with the local app and Worker listening. This test drains the demo queue itself.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { hkdfSync, randomBytes } from 'node:crypto';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';

process.loadEnvFile('.env');
const app = new URL(process.env.APP_URL);
const worker = new URL(process.env.ATOMS_ENDPOINT);
for (const url of [app, worker]) assert.equal(url.hostname, '127.0.0.1', 'Live tests require a local stack');
const key = Buffer.from(process.env.ATOMS_SHARED_SECRET, 'base64');
const bearer = Buffer.from(hkdfSync('sha256', key, '', 'atoms/bearer/v1', 32)).toString('base64');
const directory = 'public-mancala-lobby';
const owned = new Set();
async function request(path, options = {}) {
  const response = await fetch(new URL(path, worker), { ...options, headers: {
    Authorization: 'Bearer ' + bearer, 'Content-Type': 'application/json',
  } });
  const frame = await response.json();
  assert.ok(response.ok, JSON.stringify(frame.error));
  return frame;
}
async function invoke(type, id, method, args = []) {
  return (await request(`/invoke/${type}/${id}/${method}`, { method: 'POST', body: JSON.stringify({ args }) })).result;
}
const listing = () => invoke('GameDirectory', directory, 'randomActive', [1000]);
const snapshot = id => invoke('MancalaGame', id, 'snapshot');
const info = async id => (await request(`/debug/MancalaGame/${id}/info`)).info;
function drain() {
  return execFileSync(resolve(process.env.CARGO_TARGET_DIR ?? 'target', 'debug/mancala'),
    ['queue:work', '--stop-when-empty'], {encoding:'utf8', timeout:30000, stdio:['ignore','pipe','pipe']});
}
async function until(check, message, timeout = 9000) {
  const start = Date.now();
  do {
    const result = await check();
    if (result) return result;
    await delay(50);
  } while (Date.now() - start < timeout);
  throw new Error(message);
}

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_PATH || undefined,
});
async function tab(context) {
  const page = await context.newPage();
  const frames = [];
  const faults = [];
  page.on('pageerror', e => faults.push(e.message));
  page.on('websocket', socket => {
    socket.on('framereceived', ({payload}) => {
      const frame = JSON.parse(payload);
      frames.push(frame.kind === 'broadcast' ? frame.payload : frame);
    });
  });
  // Retain a reference to the real browser socket so the test can close it,
  // submit stale moves and observe how the unmodified app reconnects.
  await page.addInitScript(() => {
    const Native = window.WebSocket;
    window.WebSocket = class extends Native {
      constructor(...args) {super(...args); window.testSocket = this;}
    };
  });
  return {
    page, frames, faults,
    welcome: () => until(() => frames.findLast(f=>f.kind==='welcome'), 'No welcome'),
    move: rev => until(() => frames.find(f=>f.kind==='moved' && f.state.revision===rev), 'No revision ' + rev),
    error: code => until(() => frames.find(f=>f.kind==='error' && f.code===code), 'No error ' + code),
    send: frame => page.evaluate(f=>window.testSocket.send(JSON.stringify(f)), frame),
  };
}

async function mint(page, id, query='', data={}) {
  const csrf = await page.locator('meta[name=csrf-token]').getAttribute('content');
  return page.request.post(`/api/games/${id}/ticket${query}`, {
    headers: {'X-CSRF-TOKEN':csrf},
    data: {client_id:'browser-supplied-identity', ...data},
  });
}
const claims = url => JSON.parse(Buffer.from(new URL(url).searchParams.get('ticket').split('.')[1], 'base64url'));
const newSession = () => browser.newContext({baseURL:app.origin});
try {
  const firstSession = await newSession();
  const one = await tab(firstSession);
  await one.page.goto('/');
  await one.page.getByRole('tab',{name:'game/src/board.rs'}).click();
  assert.match(await one.page.locator('pre').innerText(),/pub struct Board/);
  assert.equal((await one.page.request.post('/api/games')).status(),419);
  // Capture the actual create response before its URL triggers navigation.
  let created;
  await one.page.route(app.origin+'/api/games', async route => {
    const response = await route.fetch();
    created = {status: response.status(), body: await response.json()};
    await route.fulfill({response});
  }, {times:1});
  await one.page.getByRole('button',{name:'Start a new game'}).click();
  await until(()=>created, 'No game creation response');
  assert.equal(created.status,201);
  const {id,url,state}=created.body;
  owned.add(id);
  assert.match(id,/^[a-f0-9]{32}$/);
  assert.equal(state.players,1);
  assert.equal(state.status,'waiting');
  const lifetime = Number(process.env.MANCALA_GAME_LIFETIME_HOURS || 24) * 3600000;
  const actual = Date.parse(state.expires_at) - Date.parse(state.created_at);
  assert.ok(Math.abs(actual-lifetime) < 3000, 'Configured lifetime differs from stored deadline');
  assert.equal((await one.welcome()).seat,0);
  const twin = await tab(firstSession);
  await twin.page.goto(url);
  assert.equal((await twin.welcome()).seat,0);

  const watcher = await tab(await newSession());
  await watcher.page.goto(url+'?observe=1');
  assert.equal((await watcher.welcome()).role,'observer');
  assert.equal((await snapshot(id)).players,1);

  const two = await tab(await newSession());
  await two.page.goto(url);
  assert.equal((await two.welcome()).seat,1);
  await until(()=>one.frames.some(f=>f.kind==='started'), 'Missing game start');

  const third = await tab(await newSession());
  await third.page.goto(url);
  assert.equal((await third.welcome()).role,'observer');
  await third.send({kind:'move',pit:0,revision:0});
  await third.error('observer_cannot_move');

  const signed = await mint(two.page,id,'?client_id=browser-supplied-identity');
  const {url: socketURL} = await signed.json();
  assert.deepEqual([...new URL(socketURL).searchParams.keys()], ['channels','mode','ticket']);
  const observing = await mint(two.page, id, '', {observe:true});
  assert.equal(new URL((await observing.json()).url).searchParams.get('mode'), 'observe');
  const ticket = claims(socketURL);
  assert.equal(ticket.i,id);
  assert.equal(ticket.t,'MancalaGame');
  assert.ok(ticket.exp > Date.now() && ticket.exp <= Date.now()+Number(process.env.MANCALA_TICKET_TTL_MS || 60000));
  assert.notEqual(ticket.claims.client_id,'browser-supplied-identity');
  assert.notEqual(ticket.claims.client_id,claims((await (await mint(one.page,id)).json()).url).claims.client_id);
  assert.equal((await two.page.request.post('/api/games/'+id+'/ticket')).status(),419);
  assert.equal((await mint(two.page,'bad')).status(),404);

  // With queue:work stopped, the signed callback has only enqueued the listing.
  assert.ok(!(await listing()).includes(id),'Stop the separate queue worker before this test');
  await until(async () => {drain(); return (await listing()).includes(id);}, 'Queued listing never applied');
  async function lobby() {return (await (await one.page.request.get('/api/games/in-progress')).json()).games;}
  assert.ok((await lobby()).some(g=>g.id===id && g.url.endsWith('?observe=1')));
  // A stale active entry pointing at a missing game is repaired during a lobby read.
  const absent=randomBytes(16).toString('hex');
  owned.add(absent);
  await invoke('GameDirectory',directory,'register',[absent,state.expires_at]);
  await invoke('GameDirectory',directory,'updateStatus',[absent,'active',null]);
  assert.ok((await listing()).includes(absent));
  assert.ok(!(await lobby()).some(g=>g.id===absent));
  assert.ok(!(await listing()).includes(absent));

  const peers = [one,two,watcher,twin,third];
  for (const {page} of peers) {
    await page.evaluate(() => {
      window.drops = [];
      const grid = document.querySelector('.mancala-board');
      new MutationObserver(() => {
        const el=grid.querySelector('.dropping');
        if (el && el !== window.lastDrop) window.drops.push(el.getAttribute('aria-label')?.split(',')[0] ?? el.classList[1]);
        window.lastDrop=el;
      }).observe(grid,{attributes:true,subtree:true,attributeFilter:['class']});
    });
  }
  await one.page.getByRole('button',{name:/Player 1 pit 3,/}).click();
  const move = await one.move(1);
  assert.deepEqual(move.path,[{kind:'pit',index:3},{kind:'pit',index:4},{kind:'pit',index:5},{kind:'store',player:0}]);
  assert.equal(move.extra_turn,true);
  for(const p of peers) {
    assert.deepEqual(await p.move(1),move);
    await until(()=>p.page.locator('.announcement').innerText().then(t=>t.includes('another turn')),'Animation did not finish');
    assert.deepEqual(await p.page.evaluate(()=>window.drops),['Player 1 pit 4','Player 1 pit 5','Player 1 pit 6','store-one']);
  }
  await two.send({kind:'move',pit:6,revision:0});
  assert.deepEqual((await two.error('stale_revision')).state,move.state);
  await two.send({kind:'move',pit:6,revision:1});
  await two.error('not_your_turn');

  const before = await info(id);
  // Leave the object entirely idle between probes. Local workerd schedules
  // hibernation and eviction separately; host load can delay either one.
  let cold;
  for (const idleMs of [16000, 25000, 35000]) {
    await delay(idleMs);
    cold = await info(id);
    if (cold.constructions > before.constructions) break;
  }
  assert.ok(cold.constructions>before.constructions,
    `No observed eviction (constructions ${before.constructions} → ${cold.constructions}, resident ${cold.resident_ms} ms)`);
  assert.equal(cold.rust_booted,false);
  await twin.page.getByRole('button',{name:/Player 1 pit 1,/}).click();
  const resumed = await twin.move(2);
  assert.equal(resumed.state.turn,1);
  for (const p of peers) assert.deepEqual(await p.move(2),resumed);
  assert.deepEqual(await snapshot(id),resumed.state);
  const awake = await info(id);
  assert.equal(awake.ws.connects_this_residency,0);
  assert.equal(awake.rust_booted,true);
  assert.equal(awake.php_booted,false);
  const previousTicket = await two.page.evaluate(()=>window.testSocket.url);
  await two.page.evaluate(()=>window.testSocket.close());
  await until(()=>two.frames.filter(f=>f.kind==='welcome').length===2,'No reconnect after the local close handshake',35000);
  assert.equal((await two.welcome()).seat,1);
  assert.deepEqual((await two.welcome()).state,resumed.state);
  assert.notEqual(await two.page.evaluate(()=>window.testSocket.url),previousTicket);
  await two.page.getByRole('button',{name:/Player 2 pit 1,/}).click();
  for (const p of peers) assert.deepEqual(await p.move(3),await two.move(3));
  console.log('Browser players, shared session, observers, signed tickets, queue, ordered animation, reconnect and eviction passed. Constructions', before.constructions,'→',cold.constructions);

  const expiring=randomBytes(16).toString('hex');
  owned.add(expiring);
  const deadline=new Date(Date.now()+7500).toISOString();
  await invoke('MancalaGame',expiring,'create',[ticket.claims.client_id,deadline]);
  await invoke('GameDirectory',directory,'register',[expiring,deadline]);
  const short=await tab(await newSession());
  await short.page.goto('/games/'+expiring);
  assert.equal((await short.welcome()).seat,1);
  await until(async()=>{drain();return (await listing()).includes(expiring);},'Short-lived game missing');
  await until(()=>short.frames.some(f=>f.kind==='expired'),'Timer did not broadcast',12000);
  const expired=await snapshot(expiring);
  assert.equal(expired.status,'expired');
  assert.equal(expired.players,0);
  assert.deepEqual(expired.pits,[]);
  const late=await tab(await newSession());
  await late.page.goto('/games/'+expiring);
  await late.error('game_expired');
  drain();
  assert.ok(!(await listing()).includes(expiring));
  assert.ok(!(await lobby()).some(g=>g.id===expiring));

  const limited=await tab(await newSession());
  await limited.page.goto('/');
  const quota=Number(process.env.MANCALA_TICKET_MINTS_PER_MINUTE || 30);
  for(let n=0;n<quota;n++) assert.equal((await mint(limited.page,id)).status(),200);
  const refused = await mint(limited.page,id);
  assert.equal(refused.status(),429);
  assert.equal(refused.headers()['x-ratelimit-remaining'],'0');
  assert.ok(Number(refused.headers()['retry-after']) > 0);
  assert.equal((await mint(one.page,id)).status(),200);
  for(const p of [...peers,short,late,limited]) assert.deepEqual(p.faults,[]);
  console.log('Timer broadcast, cleared seats, expired connection refusal, lobby cleanup and per-session throttling passed.');
} finally {
  await browser.close();
  for(const id of owned) {
    await invoke('GameDirectory',directory,'updateStatus',[id,'expired',null]);
    await request('/atoms/MancalaGame/'+id,{method:'DELETE'});
  }
  await listing();
}
