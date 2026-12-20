#!/usr/bin/env bash
# Each file must work on its own when piped to bash over SSH.
set -eu
cd "$(dirname "$0")"
start='# BEGIN UBUNTU CHECK'
end='# END UBUNTU CHECK'
check=$(sed -n "/^$start$/,/^$end$/p" provision/01-connect.sh)
[[ $check == "$start"*"$end" ]]
for file in install.sh provision/0[2-8]-*.sh; do
    script=$(cat "$file")
    [[ $script == *"$start"*"$end"* ]]
    printf '%s%s%s\n' "${script%%"$start"*}" "$check" "${script#*"$end"}" > "$file"
done
