# Atoms Mancala for Laravel Rust

[Play Mancala](https://mancala-rust.atomsphp.dev/) with another browser session or watch a game in progress. The Laravel Rust application handles sessions, issues signed WebSocket tickets, and runs the queue. Two Rust Atoms run in a Cloudflare Worker. Each game owns a SQLite database for its board and seats. A directory Atom indexes games for the lobby.

The Vue board and game rules are adapted from the [Atoms Laravel Mancala demo](https://github.com/AtomsPHP/laravel-mancala-demo/tree/c9cd08019dee9806d040645840e3d3601e83d8ff). The in-app source viewer shows the Rust code used to build the game. See the [MIT license](LICENSE) for attribution.

## Set up

Use Bash, rustup, a native C toolchain with SQLite development headers, Node.js 24 or later, npm, PHP CLI 8.3–8.6, and Composer 2. The project uses Laravel Rust 0.1.1 and Atoms 0.12.1. Run these commands from the demo root. Local play requires no Cloudflare account. The [Laravel Rust installation guide](https://laravel.com/rust/docs/installation) covers the framework prerequisites.

```sh
rustup toolchain install 1.100.1 --profile minimal --target wasm32-unknown-unknown
cargo install --locked --version 0.12.1 atoms-packager
composer install
npm ci
scripts/scaffold-worker
cargo build --locked -p mancala
scripts/build-atoms
npm run build
```

The scaffold script installs the matching Worker template and its pinned Wrangler. The build script compiles both Atom guests to WebAssembly, packs them into `.atoms/`, and validates them. Make sure the Cargo install directory (normally `~/.cargo/bin`) is on your path.

Initialize the application once.

```sh
test -f .env || cp .env.example .env
cargo run --locked -p mancala -- key:generate
cargo run --locked -p mancala -- migrate
```

## Start and play

Start the Worker first. On first launch it writes the shared Atoms secret to the demo's `.env`. Wait for Wrangler to report that it is listening on port 18787.

```sh
scripts/worker dev
```

In two more terminals, start the web application and the queue consumer.

```sh
cargo run --locked -p mancala -- serve --host 127.0.0.1 --port 18080
```

```sh
cargo run --locked -p mancala -- queue:work --sleep=1
```

Open [Mancala](http://127.0.0.1:18080) and start a game. Open the game link in a different browser profile to join as Player 2. Tabs in one profile share a seat. A third profile can watch through the game link, and the lobby's watch link always opens in spectator mode.

Keep `.env` across restarts to preserve encrypted sessions and the keys used for tickets and callbacks. The application stores queue and replay records in `database/app.sqlite`, and sessions in `storage/`. Local game databases live under `atoms-worker/.wrangler/`.

## How a turn works

- The host creates a game, reserves a seat for the session's player ID, and registers its deadline with the directory. Each browser requests a ticket before opening a WebSocket to the game Atom.
- The player sends the selected pit and expected revision. The game Atom verifies the seat and turn, applies the Mancala rules, persists the new state, and broadcasts the move's ordered drops and any capture. Every connected browser animates the same move.
- A signed callback enqueues `UpdateGameListing` when a game starts, finishes or expires. The queue consumer updates the directory. The lobby checks each candidate against the game before displaying it. An alarm expires each game at its deadline, which defaults to 24 hours.

The native application's routes are in [app/src/main.rs](app/src/main.rs). The [game](guests/game/src/lib.rs), [board rules](guests/game/src/board.rs), and [directory](guests/directory/src/lib.rs) run inside the Worker. The [Laravel for Rust quickstart](https://docs.atomsphp.dev/getting-started/laravel-rust/) and [Rust Atom guide](https://docs.atomsphp.dev/guides/rust-atoms/) describe the host and guest APIs.

## Production

Laravel Cloud serves the native app and runs `mancala queue:work --sleep=1`. MySQL stores queued jobs, callback nonces and ticket limits. Each game still stores its board and seats in its own Cloudflare Durable Object.

Build the Vue assets with `npm ci --include=dev && npm run build` and the native server with `cargo build --locked --release -p mancala` from the workspace root. The server needs the generated `public/build/` directory at runtime. Run `mancala migrate --force` before switching traffic. The health endpoint is `/up`.

Set `APP_URL` to the public HTTPS origin, `ATOMS_ENDPOINT` to the Worker's HTTPS origin, and `ATOMS_SHARED_SECRET` to the same secret on both services. Keep a persistent `APP_KEY` for encrypted cookies. After changing a guest, run `scripts/build-atoms`, then `scripts/worker dry-run production` and `scripts/worker deploy`. The production Worker and callback URL are defined in [atoms.json](atoms.json).

## Development

After editing a guest, run `scripts/build-atoms` and restart the Worker. Run `npm run build` to update the source viewer. For Vue changes, `npm run dev` rebuilds the frontend as you edit. Reload the page to see changes.

Override these settings in `.env`, then restart the application. Lifetime changes apply to newly created games.

| Setting | Default |
| --- | ---: |
| `MANCALA_GAME_LIFETIME_HOURS` | 24 |
| `MANCALA_DISCOVERY_LIMIT` | 5 |
| `MANCALA_DISCOVERY_CANDIDATES` | 20 |
| `MANCALA_LOBBY_REFRESH_MS` | 15000 |
| `MANCALA_STONE_DROP_MS` | 220 |
| `MANCALA_RECONNECT_MS` | 1200 |
| `MANCALA_RECONNECT_MAX_MS` | 15000 |
| `MANCALA_TICKET_MINTS_PER_MINUTE` | 30 |
| `MANCALA_TICKET_TTL_MS` | 60000 |

## Tests

```sh
cargo test --workspace --locked
npm test
npm run build
```

For the live suite, use a dedicated local demo database with the default discovery limits. Leave the Worker and application running and stop the standalone queue consumer. The test drains the queue itself to check delivery of the signed listing callback. It also exercises independent player and spectator sessions, reconnects, hibernation and expiry with a real Worker.

```sh
./node_modules/.bin/playwright install chromium
npm run test:live
```

To use an installed Chromium browser, set `CHROMIUM_PATH` to its executable. With the Worker stopped, run `scripts/worker dry-run` to verify production packaging locally.
