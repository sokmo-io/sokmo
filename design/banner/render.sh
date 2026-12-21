#!/bin/sh
set -eu

if [ "$#" -eq 0 ]; then
    set -- light dark
elif [ "$#" -ne 1 ] || { [ "$1" != light ] && [ "$1" != dark ]; }; then
    echo "Usage: $0 [light|dark]" >&2
    exit 2
fi

cd "$(dirname "$0")"
mkdir -p ../../docs/images

export AGENT_BROWSER_SESSION="sokmo-banner-$$"
agent-browser --allow-file-access set viewport 2400 1200 1
trap 'agent-browser close >/dev/null' EXIT

for theme do
    agent-browser open "file://$PWD/banner.html?theme=$theme"
    agent-browser wait --fn 'Array.from(document.fonts).every(font => font.status === "loaded") &&
        Array.from(document.images).every(img => img.complete && img.naturalWidth > 0)'
    agent-browser screenshot "$PWD/../../docs/images/banner-$theme.png"
done
