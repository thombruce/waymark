#!/usr/bin/env bash
# The database functions' current definitions, db/functions/NAME.sql, are
# the readable source; a migration changing one copies the file in whole.
# This checks the latest migration creating each function contains its
# file verbatim, so the file can't drift from what's deployed.
#
#   scripts/functions.sh      # from the repository's root; CI runs it
set -euo pipefail
cd "$(dirname "$0")/.."

status=0
for file in db/functions/*.sql; do
  name=$(basename "$file" .sql)
  latest=$(grep -l "CREATE FUNCTION ${name}(" migrations/*.up.sql | sort | tail -n 1)
  if [ -z "$latest" ]; then
    echo "$file: no migration creates ${name}" >&2
    status=1
  elif ! python3 -c 'import sys; sys.exit(open(sys.argv[1]).read() not in open(sys.argv[2]).read())' "$file" "$latest"; then
    echo "$file: not as in $latest (copy the file into a new migration)" >&2
    status=1
  fi
done
exit $status
