#!/usr/bin/env bash
# Each file must work on its own when piped to bash over SSH, so some lines are in more than one. This copies them:
# the check for Ubuntu from step 1, and to the installer the check for a PostgreSQL from step 5.
set -eu
cd "$(dirname "$0")"
# copy <name of the block> <from> <to>…
copy() {
    local start="# BEGIN $1" end="# END $1" block script file
    block=$(sed -n "/^$start\$/,/^$end\$/p" "$2")
    [[ $block == "$start"*"$end" ]]
    shift 2
    for file in "$@"; do
        script=$(cat "$file")
        [[ $script == *"$start"*"$end"* ]]
        printf '%s%s%s\n' "${script%%"$start"*}" "$block" "${script#*"$end"}" > "$file"
    done
}
copy 'UBUNTU CHECK' provision/01-connect.sh install.sh provision/0[2-8]-*.sh
copy 'FOREIGN CHECK' provision/05-postgresql.sh install.sh
