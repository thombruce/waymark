-- SSH keys linked to accounts, so a visitor is signed in over SSH by key
-- (`Site::ssh_identity`). `key` is the OpenSSH form without its comment
-- (`ssh-ed25519 AAAA…`), as sherwood::SshKey normalises it. A key belongs
-- to one account, by its fingerprint (`SHA256:…`, as `ssh-keygen -l` shows
-- it, and how the keys page lists it): unique, and looked up by, as a long
-- RSA key is past what an index on the key itself can hold. Deleting an
-- account deletes its keys.
CREATE TABLE ssh_keys (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    key TEXT NOT NULL,
    fingerprint TEXT NOT NULL UNIQUE,
    added DATE NOT NULL DEFAULT CURRENT_DATE
);
CREATE INDEX ssh_keys_user ON ssh_keys (user_id);
