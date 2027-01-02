-- An account's currency, a code ('GBP'): every amount in the account is in
-- it (todos' and events' `amount`, minor units). Changing it relabels the
-- amounts, doesn't convert them.
ALTER TABLE users ADD COLUMN currency TEXT NOT NULL DEFAULT 'GBP'
    CHECK (currency ~ '^[A-Z]{3}$');
