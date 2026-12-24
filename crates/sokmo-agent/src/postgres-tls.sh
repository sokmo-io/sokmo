# Invoked under the configure lock, inside root's private Sokmo directory $1. $2 names the certificate:
# one for each program, all from the same authority.
set -eu
umask 077
cd "$1"
server=$2
shift 2
trap 'rm -f pg-key.new pg-cert.new' EXIT

key() {
    if [ ! -f "$1" ]; then
        openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:prime256v1 -out pg-key.new
        mv pg-key.new "$1"
    fi
    chmod 600 "$1"
}

# Never silently replace a lost signing key behind existing clients' backs.
[ ! -f pg-ca.pem ] || test -s pg-ca.key
key pg-ca.key
if [ ! -f pg-ca.pem ]; then
    openssl req -config /dev/null -new -x509 -sha256 -days 3650 -key pg-ca.key -subj '/CN=Sokmo PostgreSQL CA' \
        -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
        -addext 'keyUsage=critical,keyCertSign,cRLSign' -out pg-cert.new
    mv pg-cert.new pg-ca.pem
fi

matches() {
    cert=$1
    shift
    for ip do
        openssl verify -CAfile pg-ca.pem -purpose sslserver -verify_ip "$ip" "$cert" >/dev/null || return 1
    done
}

# Keep an existing key across renewal so replacing just the certificate is atomic.
if [ -s "$server.key" ] && [ -s "$server.pem" ] &&
    openssl x509 -in "$server.pem" -noout -checkend "$((90 * 86400))" >/dev/null &&
    matches "$server.pem" "$@"; then
    chmod 600 "$server.key"
    exit 0
fi

key "$server.key"
san=
for ip do
    san="${san:+$san,}IP:$ip"
done
openssl req -config /dev/null -new -x509 -sha256 -days 730 -key "$server.key" -subj '/CN=Sokmo database' \
    -CA pg-ca.pem -CAkey pg-ca.key -addext 'basicConstraints=critical,CA:FALSE' \
    -addext 'keyUsage=critical,digitalSignature' -addext 'extendedKeyUsage=serverAuth' \
    -addext "subjectAltName=$san" -out pg-cert.new
matches pg-cert.new "$@"
mv pg-cert.new "$server.pem"
