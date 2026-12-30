#!/bin/sh
# Copies the certificate from root's private directory $1 to $2, where only root writes and mysql reads.
set -eu
exec 2>&1
umask 027
mkdir -p "$2"
chown root:mysql "$2"
chmod 750 "$2"
trap 'rm -f "$2/.new"' EXIT

new=
copy() {
    if ! cmp -s "$1" "$2"; then
        install -m 640 -o root -g mysql "$1" "${2%/*}/.new"
        mv -f "${2%/*}/.new" "$2"
        new=new
    fi
}

copy "$1/pg-ca.pem" "$2/ca.pem"
copy "$1/mysql-server.key" "$2/server.key"
copy "$1/mysql-server.pem" "$2/server.pem"
echo "done $new"
