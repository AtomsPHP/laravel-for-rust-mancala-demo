CREATE TABLE game (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    board TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'waiting',
    turn INTEGER DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    winner INTEGER,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%S+00:00', 'now')),
    expires_at TEXT NOT NULL CHECK (julianday(expires_at) IS NOT NULL)
);
CREATE TABLE players (seat INTEGER PRIMARY KEY CHECK (seat IN (0,1)), client_id TEXT NOT NULL UNIQUE);
CREATE TABLE connections (connection_id TEXT PRIMARY KEY, seat INTEGER NOT NULL REFERENCES players(seat));
