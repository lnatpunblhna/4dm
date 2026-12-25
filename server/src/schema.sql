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
CREATE INDEX IF NOT EXISTS session_user ON sessions(user);
CREATE INDEX IF NOT EXISTS session_expiry ON sessions(expires);

CREATE TABLE IF NOT EXISTS servers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    invite TEXT NOT NULL UNIQUE
);
-- A shared link must never start pointing at a different community.
CREATE TABLE IF NOT EXISTS retired_invites (
    invite TEXT PRIMARY KEY,
    server INTEGER NOT NULL REFERENCES servers ON DELETE CASCADE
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

-- Missing rows allow all features, including for channels created before this table.
CREATE TABLE IF NOT EXISTS voice_restrictions (
    channel INTEGER PRIMARY KEY REFERENCES channels ON DELETE CASCADE,
    disabled INTEGER NOT NULL CHECK(disabled BETWEEN 0 AND 7)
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
-- Keep both directions in chronological order for history and context pages.
-- Directional reads (e.g. unread counts) still use dm_history.
CREATE INDEX IF NOT EXISTS dm_conversation ON messages(min(sender,recipient),max(sender,recipient),id)
    WHERE recipient IS NOT NULL;
-- A lost acknowledgement can be retried even after a server restart.
-- Keep a short-lived tombstone on deletion so retries never recreate a post.
CREATE TABLE IF NOT EXISTS send_receipts (
    sender INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    nonce BLOB NOT NULL,
    fingerprint BLOB NOT NULL,
    message INTEGER REFERENCES messages ON DELETE SET NULL,
    expires INTEGER NOT NULL DEFAULT(unixepoch()+86400),
    PRIMARY KEY(sender,nonce)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS receipt_expiry ON send_receipts(expires);
CREATE INDEX IF NOT EXISTS receipt_message ON send_receipts(message);
-- Store only the reference. Edits and deletions must also affect quotations.
CREATE TABLE IF NOT EXISTS message_replies (
    message INTEGER PRIMARY KEY REFERENCES messages ON DELETE CASCADE,
    parent INTEGER REFERENCES messages ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS replies_by_parent ON message_replies(parent);
CREATE TABLE IF NOT EXISTS message_edits (
    message INTEGER PRIMARY KEY REFERENCES messages ON DELETE CASCADE,
    edited_at INTEGER NOT NULL
);

-- A deleted message must not reset a reader's position.
CREATE TABLE IF NOT EXISTS channel_reads (
    reader INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    channel INTEGER NOT NULL REFERENCES channels ON DELETE CASCADE,
    last_id INTEGER NOT NULL,
    PRIMARY KEY(reader,channel)
);
CREATE TABLE IF NOT EXISTS dm_reads (
    reader INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    peer INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    last_id INTEGER NOT NULL,
    PRIMARY KEY(reader,peer)
);
CREATE INDEX IF NOT EXISTS channel_activity ON messages(channel,id,sender) WHERE channel IS NOT NULL;

-- These are references to live messages, never copies of text or attachments.
CREATE TABLE IF NOT EXISTS message_reactions (
    message INTEGER NOT NULL REFERENCES messages ON DELETE CASCADE,
    emoji TEXT NOT NULL,
    actor INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    PRIMARY KEY(message,emoji,actor)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bookmarks (
    reader INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    message INTEGER NOT NULL REFERENCES messages ON DELETE CASCADE,
    PRIMARY KEY(reader,message)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS bookmarks_by_message ON bookmarks(message);
CREATE TABLE IF NOT EXISTS message_pins (
    message INTEGER PRIMARY KEY REFERENCES messages ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS inbox_files ON messages(id) WHERE filename IS NOT NULL;
CREATE INDEX IF NOT EXISTS channel_files ON messages(channel,id) WHERE filename IS NOT NULL;

CREATE TABLE IF NOT EXISTS avatars (
    user INTEGER PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    revision TEXT NOT NULL,
    pixels BLOB NOT NULL CHECK(length(pixels)=36864)
);

CREATE TABLE IF NOT EXISTS role_groups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    server INTEGER NOT NULL REFERENCES servers ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    permissions INTEGER NOT NULL CHECK(permissions BETWEEN 0 AND 2047),
    UNIQUE(server,name),
    UNIQUE(server,id)
);
CREATE TABLE IF NOT EXISTS assigned_groups (
    server INTEGER NOT NULL,
    user INTEGER NOT NULL,
    group_id INTEGER NOT NULL,
    PRIMARY KEY(server,user),
    FOREIGN KEY(server,user) REFERENCES memberships(server,user) ON DELETE CASCADE,
    FOREIGN KEY(server,group_id) REFERENCES role_groups(server,id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS group_members ON assigned_groups(server,group_id);
