-- SSH keys linked to accounts, so a visitor is signed in over SSH by key
-- (`Site::ssh_identity`). `key` is the OpenSSH form without its comment
-- (`ssh-ed25519 AAAA…`), as sherwood::SshKey normalises it; a key belongs
-- to one account. Deleting an account deletes its keys.
CREATE TABLE ssh_keys (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    key TEXT NOT NULL UNIQUE,
    -- `SHA256:…`, as `ssh-keygen -l` shows it: how the keys page lists it.
    fingerprint TEXT NOT NULL,
    added DATE NOT NULL DEFAULT CURRENT_DATE
);
CREATE INDEX ssh_keys_user ON ssh_keys (user_id);
