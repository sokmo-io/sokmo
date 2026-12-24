#!/bin/sh
# Managed by the sokmo-agent package. `php` runs the version of the site whose folder this is, and
# elsewhere the one in /etc/sokmo-php. Only shell builtins: this comes before every `php`.
# The names start with sokmo_ because PHP would get a changed value of a variable it was given.
sokmo_version=
sokmo_ini=
sokmo_here=$(pwd -P 2>/dev/null)
case $sokmo_here in
    /home/*/*)
        sokmo_rest=${sokmo_here#/home/*/}
        sokmo_name=${sokmo_rest%%/*}
        sokmo_site=${sokmo_here%"$sokmo_rest"}$sokmo_name
        sokmo_unit=/etc/systemd/system/$sokmo_name-web.service
        if [ -r "$sokmo_unit" ]; then
            sokmo_own=
            while read -r sokmo_line; do
                case $sokmo_line in
                    "WorkingDirectory=$sokmo_site") sokmo_own=yes ;;
                    # The site's own extensions.
                    "Environment=PHP_INI_SCAN_DIR=:/etc/sokmo-php.d/"*)
                        if [ -n "$sokmo_own" ]; then sokmo_ini=${sokmo_line#Environment=PHP_INI_SCAN_DIR=}; fi
                        ;;
                    # The unit of a site is the one place that names its version, also during a change.
                    "ExecStart=/usr/sbin/php-fpm"[0-9].[0-9]" "*)
                        sokmo_line=${sokmo_line#*php-fpm}
                        if [ -n "$sokmo_own" ]; then sokmo_version=${sokmo_line%% *}; fi
                        break
                        ;;
                esac
            done <"$sokmo_unit"
        fi
        ;;
esac
if [ -z "$sokmo_version" ] && [ -r /etc/sokmo-php ]; then
    read -r sokmo_version </etc/sokmo-php
fi
case $sokmo_version in
    [0-9].[0-9]) ;;
    *)
        echo "php: no PHP version is chosen for this server's terminal. A full name works, such as php8.5." >&2
        exit 127
        ;;
esac
if [ ! -x "/usr/bin/php$sokmo_version" ]; then
    echo "php: PHP $sokmo_version is not installed on this server." >&2
    exit 127
fi
# Someone's own value stays. One of Sokmo can come from another site or from before a change.
case ${PHP_INI_SCAN_DIR-:/etc/sokmo-php.d/} in
    :/etc/sokmo-php.d/* | :/usr/lib/sokmo-php-jobs)
        # A worker or the scheduler: what they start keeps their memory limit.
        case ${PHP_INI_SCAN_DIR-} in
            *:/usr/lib/sokmo-php-jobs) sokmo_ini=$sokmo_ini:/usr/lib/sokmo-php-jobs ;;
        esac
        unset PHP_INI_SCAN_DIR
        if [ -n "$sokmo_ini" ]; then export PHP_INI_SCAN_DIR="$sokmo_ini"; fi
        ;;
esac
exec "/usr/bin/php$sokmo_version" "$@"
