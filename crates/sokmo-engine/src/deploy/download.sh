echo "Downloading the artifact"
scheme='{scheme}'
src="${tmp:?}/.source"
(umask 077; cat > "$src")

# --next resets the transfer options, including the protocol limits and the private URL.
# --retry alone does not count a connection that breaks in the middle.
get() {
  from=$1
  limit=$2
  count=$3
  report=${4:-'%{http_code}\n'}
  set --
  [ "$count" -eq 1 ] || set -- --parallel --parallel-immediate
  chunk=$(( (limit - from + count - 1) / count ))
  i=0
  while [ "$i" -lt "$count" ]; do
    [ "$i" -eq 0 ] || set -- "$@" --next
    [ "$count" -eq 1 ] || set -- "$@" --http1.1
    out="$tmp/.part$i"
    [ "$from" -ne 0 ] || out="$tmp/.artifact"
    if [ "$limit" -gt 0 ]; then
      to=$((from + chunk - 1))
      [ "$to" -lt "$limit" ] || to=$((limit - 1))
      set -- "$@" --range "$from-$to"
      from=$((to + 1))
    fi
    set -- "$@" --fail --location --globoff --proto "$scheme" --proto-redir "$scheme" --retry 3 --retry-all-errors \
      --connect-timeout 15 \
      --config "$src" --output "$out" --write-out "$report"
    i=$((i + 1))
  done
  failed=0
  reply=$(nice -n 10 curl --disable --silent --show-error --fail-early "$@") || failed=$?
  while read -r code _; do
    case "$code:$scheme" in
      200:*|206:*|000:=file) ;;
      :*|000:*) [ "$failed" -ne 0 ] || failed=1 ;;
      *) fail "The artifact store returned HTTP $code. Try the deploy again." ;;
    esac
  done <<EOF
$reply
EOF
  # curl says only that it could not write. A write of our own says why, before the parts are removed.
  [ "$failed" -ne 23 ] || LC_ALL=C head -c 1048576 /dev/zero > "$tmp/.room" || true
  [ "$failed" -eq 0 ] || fail "A part of the artifact download failed. Try the deploy again."
}

get_rest() {
  # At 1 MiB/s the first 256 KiB take a quarter second after the first byte.
  per=$probe
  if LC_ALL=C awk -v total="$total" -v start="$start" '
    BEGIN { exit (int((total - start) * 1000000 + 0.5) > 250000) }
  '; then
    per=$((64 * 1024 * 1024))
  fi
  rest=$(( (size - first + per - 1) / per ))
  [ "$rest" -le 32 ] || rest=32
  parts=$((rest + 1))
  get "$first" "$size" "$rest"
  set --
  i=0
  while [ "$i" -lt "$rest" ]; do
    set -- "$@" "$tmp/.part$i"
    i=$((i + 1))
  done
  nice -n 10 cat "$@" >> "$tmp/.artifact"
  rm -f -- "$@"
}

probe=262144
if [ "$scheme" = '=file' ]; then
  get 0 0 1
else
  get 0 "$probe" 1 '%{http_code} %{time_total} %{time_starttransfer} %header{content-range}'
fi
read -r status total start unit range <<EOF
$reply
EOF
parts=1
if [ "$status" = 206 ]; then
  case "$range" in
    */\*) size= ;;
    */*) size=${range##*/} ;;
    *) size= ;;
  esac
  # Leave room for rounding up in signed shell arithmetic.
  case "$size" in
    0*|*[!0-9]*) fail "The store gave an invalid artifact size. Check the build." ;;
  esac
  [ "${#size}" -le 18 ] || fail "The store gave an invalid artifact size. Check the build."
  case "$unit $range" in
    [Bb][Yy][Tt][Ee][Ss]' 0-'*) ;;
    *) range= ;;
  esac
  if [ -z "$size" ] || [ -z "$range" ]; then
    get 0 0 1
  else
    first=$probe
    [ "$size" -ge "$first" ] || first=$size
    [ "$range" = "0-$((first - 1))/$size" ] && [ "$(wc -c < "$tmp/.artifact")" -eq "$first" ] ||
      fail "The first part had the wrong size. Try the deploy again."
    if [ "$size" -gt "$first" ]; then get_rest; fi
  fi
  [ -z "$size" ] || [ "$(wc -c < "$tmp/.artifact")" -eq "$size" ] ||
    fail "The artifact download came back with the wrong size. Try the deploy again."
fi
rm -f -- "$src"
if [ "$parts" -eq 1 ]; then
  echo "The artifact arrived in 1 part"
else
  echo "The artifact arrived in $parts parts"
fi
