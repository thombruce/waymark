#!/usr/bin/env bash
# The database functions' current definitions, db/functions/NAME.sql, are
# the readable source; a migration changing one copies the file in whole.
# This checks the latest migration that creates or drops each function
# contains its file verbatim, so the file can't drift from what's deployed
# (and a function dropped since is caught: its file would describe
# something gone).
#
#   scripts/functions.sh      # CI runs it
set -euo pipefail
cd "$(dirname "$0")/.."

status=0
for file in db/functions/*.sql; do
  name=$(basename "$file" .sql)
  # Any spelling: CREATE [OR REPLACE] / DROP, in any case, with or
  # without a schema.
  pattern="(create( or replace)?|drop) function (if exists )?(public\.)?${name}\("
  latest=$(grep -Eil "$pattern" migrations/*.up.sql | sort | tail -n 1 || true)
  if [ -z "$latest" ]; then
    echo "$file: no migration creates ${name}" >&2
    status=1
  elif ! python3 -c 'import sys; sys.exit(open(sys.argv[1]).read() not in open(sys.argv[2]).read())' "$file" "$latest"; then
    echo "$file: not as in $latest (copy the file into a new migration, or remove it if ${name} is dropped)" >&2
    status=1
  fi
done
exit $status
