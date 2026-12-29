-- Looking up a kind's places (the map, for todos at a kind): the primary
-- key leads with place_id, so this one leads with kind_id.
CREATE INDEX place_kinds_kind ON place_kinds (kind_id);
