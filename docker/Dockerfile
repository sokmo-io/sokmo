# Sokmo to try on your own computer. What the release archive holds, with PostgreSQL beside it:
#
#   docker build --build-context release=<folder> --tag sokmo docker
#   docker run --rm -p 127.0.0.1:8000:8000 -e SOKMO_DEMO=true sokmo
#
# <folder> has one folder per kind of machine, amd64 or arm64, each with sokmo, public/, resources/ and ops/.
# Debian 13, because the release is built on Ubuntu 24.04 and needs its glibc or a newer one.
FROM postgres:18-trixie

ARG TARGETARCH
RUN useradd --system --user-group --no-create-home --home-dir /nonexistent sokmo
WORKDIR /app
COPY --from=release /${TARGETARCH}/ .
COPY demo/fresh.sql /app/demo/fresh.sql
COPY start.sh /usr/local/bin/start-sokmo
RUN install -d -o sokmo -g sokmo /app/storage

# The socket lets each user of the machine in only as itself, so the database has no password and no port.
ENV APP_NAME=Sokmo APP_ENV=production APP_DEBUG=false APP_URL=http://localhost:8000 \
    LOG_CHANNEL=stderr LOG_LEVEL=info MAIL_MAILER=log FILESYSTEM_DISK=local \
    DB_CONNECTION=postgres DATABASE_URL=postgres://sokmo@localhost/sokmo?host=/run/postgresql \
    SESSION_DRIVER=database CACHE_STORE=database QUEUE_CONNECTION=database

EXPOSE 8000
STOPSIGNAL SIGTERM
HEALTHCHECK --start-period=60s --start-interval=1s --interval=30s --timeout=5s CMD ["start-sokmo", "check"]
ENTRYPOINT ["start-sokmo"]
