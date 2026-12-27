#!/usr/bin/env bash
# The marks for security fixes that a release of the panel carries in its signed SHA256SUMS:
#
#   security-releases.sh check           stops when a line of the list is not complete
#   security-releases.sh marks <tag>     the same, then prints the marks for the release <tag>
#   security-releases.sh notes <tag>     what the notes of the release <tag> say about them, if it closes any
#   security-releases.sh fits <file>     stops when a panel would not read this SHA256SUMS
#
# The list is security-releases.txt, or the file named last. The panel reads the marks in
# src/services/release_signature.rs.
set -euo pipefail

fail() { echo "::error::security-releases.txt: $1" >&2; exit 1; }

what=${1:-} tag=''
case $what in
    check) shift ;;
    marks | notes) tag=${2:?Name the tag of the release.}; shift 2 ;;
    fits)
        # MAX_SIGNED_BYTES in src/actions/panel_updates.rs
        bytes=$(wc -c <"${2:?Name the file.}")
        ((bytes <= 262144)) || fail "SHA256SUMS has $((bytes)) bytes, and panels read at most 262144."
        exit 0
        ;;
    *) echo "Usage: $0 check | marks <tag> [list] | notes <tag> [list] | fits <file>" >&2; exit 2 ;;
esac
list=${1:-$(dirname "$0")/security-releases.txt}
[[ -r $list ]] || fail "cannot read $list."

export LC_ALL=C
number='(0|[1-9][0-9]{0,8})'
version="v$number\\.$number\\.$number"
[[ -z $tag || $tag =~ ^$version(-[0-9A-Za-z.-]+)?$ ]] || fail "$tag is not the tag of a panel release."
line_form="^($version) since ($version): (.*)$"

# Whether version $1 comes before $2.
before() { [[ $1 != "$2" && $(printf '%s\n' "$1" "$2" | sort -V | head -n 1) == "$1" ]]; }

marks='' notes=''
while IFS= read -r line || [[ -n $line ]]; do
    [[ -n $line && $line != '#'* ]] || continue
    [[ $line =~ $line_form ]] || fail "'$line' is not complete. Write: v0.1.1 since v0.1.0: One plain sentence."
    fixed=${BASH_REMATCH[1]} since=${BASH_REMATCH[5]} about=${BASH_REMATCH[9]}
    before "$since" "$fixed" || fail "$fixed cannot close a problem that begins with $since."
    ((${#about} >= 20 && ${#about} <= 200)) || fail "the sentence for $fixed needs 20 to 200 letters."
    [[ $about != *[!\ -~]* ]] || fail "the sentence for $fixed may have only plain letters and signs."
    [[ $about == [A-Z]*. && $about != *[.!?]\ * ]] ||
        fail "write one sentence for $fixed, with a capital letter at the start and a full stop at the end."
    if [[ -n $tag ]] && before "${tag%%-*}" "$fixed"; then
        fail "$fixed comes after $tag. Raise the version in Cargo.toml, or correct the line."
    fi
    if [[ $fixed == "$tag" ]]; then
        echo "::notice::$tag is a security release, for panels since $since: $about" >&2
        notes+="- $about This is in every version from $since on, until this one."$'\n'
    fi
    marks+="# Security $line"$'\n'
done <"$list"
case $what in
    marks) printf '%s' "$marks" ;;
    notes) [[ -z $notes ]] || printf '## Security fixes\n\n%s\n' "$notes" ;;
esac
