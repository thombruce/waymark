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
  # CREATE [OR REPLACE] / DROP [IF EXISTS], any case, any whitespace (a
  # line break too: -z reads a file whole), the name quoted or not, with or
  # without `public.`, then its arguments, the end, or another name.
  pattern="(create([[:space:]]+or[[:space:]]+replace)?|drop)[[:space:]]+function[[:space:]]+(if[[:space:]]+exists[[:space:]]+)?(\"?public\"?\.)?\"?${name}\"?[[:space:]]*[(;,]"
  latest=$(grep -Ezil "$pattern" migrations/*.up.sql | sort | tail -n 1 || true)
  if [ -z "$latest" ]; then
    echo "$file: no migration creates ${name}" >&2
    status=1
  elif ! python3 -c 'import sys; sys.exit(open(sys.argv[1]).read() not in open(sys.argv[2]).read())' "$file" "$latest"; then
    echo "$file: not as in $latest (copy the file into a new migration, or remove it if ${name} is dropped)" >&2
    status=1
  fi
done
exit $status
