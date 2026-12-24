#!/bin/sh
# Makes the first data of MySQL, as its package does. Root of the database is root of the server before
# anybody can connect: the program with the empty password runs only this file, without a port and
# with its socket in a folder that nobody else can open.
mysqld --initialize-insecure --user=mysql
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
chown mysql:mysql "$folder"
file=/var/lib/mysql-files/sokmo-first.sql
rm -f "$file"
install -m 0600 -o mysql -g mysql /dev/null "$file"
cat >"$file" <<'SQL'
INSTALL PLUGIN auth_socket SONAME 'auth_socket.so';
ALTER USER 'root'@'localhost' IDENTIFIED WITH auth_socket;
SHUTDOWN;
SQL
result=0
mysqld --user=mysql --init-file="$file" --skip-networking --socket="$folder/mysqld.sock" \
    --pid-file="$folder/mysqld.pid" || result=$?
rm -f "$file"
exit "$result"
