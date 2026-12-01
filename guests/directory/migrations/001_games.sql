CREATE TABLE games (
    game_id TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('waiting','active','finished','expired')),
    expires_at TEXT NOT NULL CHECK (julianday(expires_at) IS NOT NULL)
);
