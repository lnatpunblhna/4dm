PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
    digest BLOB PRIMARY KEY,
    user INTEGER NOT NULL REFERENCES users,
    expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS session_expiry ON sessions(expires);

CREATE TABLE IF NOT EXISTS servers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    invite TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS memberships (
    server INTEGER NOT NULL REFERENCES servers ON DELETE CASCADE,
    user INTEGER NOT NULL REFERENCES users,
    role TEXT NOT NULL CHECK(role IN ('owner','admin','member')),
    PRIMARY KEY (server,user)
);
CREATE UNIQUE INDEX IF NOT EXISTS one_owner ON memberships(server) WHERE role='owner';
CREATE INDEX IF NOT EXISTS user_servers ON memberships(user,server);
CREATE TABLE IF NOT EXISTS channels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server INTEGER NOT NULL REFERENCES servers ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    kind TEXT NOT NULL CHECK(kind IN ('text','voice')),
    UNIQUE(server,name,kind)
);

CREATE TABLE IF NOT EXISTS friends (
    sender INTEGER NOT NULL REFERENCES users,
    recipient INTEGER NOT NULL REFERENCES users,
    accepted INTEGER NOT NULL DEFAULT 0,
    CHECK(sender!=recipient),
    PRIMARY KEY(sender,recipient)
);
CREATE UNIQUE INDEX IF NOT EXISTS friend_pair ON friends(min(sender,recipient),max(sender,recipient));
CREATE INDEX IF NOT EXISTS incoming_friend ON friends(recipient);

-- The message ID is also the file handle. The same scope check protects both.
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sender INTEGER NOT NULL REFERENCES users,
    recipient INTEGER REFERENCES users,
    channel INTEGER REFERENCES channels ON DELETE CASCADE,
    body TEXT NOT NULL,
    sent_at INTEGER NOT NULL DEFAULT(unixepoch()),
    filename TEXT,
    payload BLOB,
    CHECK((recipient IS NULL) != (channel IS NULL)),
    CHECK((filename IS NULL) = (payload IS NULL))
);
CREATE INDEX IF NOT EXISTS channel_history ON messages(channel,id);
CREATE INDEX IF NOT EXISTS dm_history ON messages(sender,recipient,id);
PRAGMA user_version=1;
