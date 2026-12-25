#!/bin/sh
# Makes the first data of MariaDB $1, as its package does. Root of the database is root of the server from
# the first moment, and no program that anybody could reach runs. A package of an
# older version sees in the name of the empty file that this data is not for it.
touch "/var/lib/mysql/debian-$1.flag"
TMPDIR='' mariadb-install-db --rpm --cross-bootstrap --user=mysql --disable-log-bin --skip-test-db \
    --auth-root-authentication-method=socket --auth-root-socket-user=root
