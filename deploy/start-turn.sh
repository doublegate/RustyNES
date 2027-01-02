#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Starts coturn, if the relay has a secret that the operator made (v3.8.4).
#
# docker-compose.yml refuses a missing TURN_SECRET, but it cannot tell a real one from the
# sample value of some template, which everybody knows. This stands in front of the image's
# own entry point and gets the same arguments. It never prints the secret.
#
# Tested by crates/rustynes-netplay/tests/deploy_bundle.rs.
set -eu
export LC_ALL=C # so that A-Z below are those letters and no others

refuse() {
    {
        echo "TURN relay not started: $1"
        echo "Make a secret of your own, for example with"
        echo "    openssl rand -hex 32"
        echo "set it as TURN_SECRET, and start the stack again. Clients need the same value."
    } >&2
    exit 78 # EX_CONFIG
}

check() {
    [ -n "$1" ] || refuse "TURN_SECRET is empty."
    [ "${#1}" -ge 24 ] || refuse "TURN_SECRET is shorter than 24 characters."
    # Whatever the case, and whatever stands between the letters.
    plain=$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr -cd '[:alnum:]')
    case "$plain" in
        *changeme* | *changethis* | *changeit* | *replaceme* | *replacethis* | \
            *secret* | *password* | *passw0rd* | *passphrase* | *placeholder* | \
            *example* | *default* | *letmein* | *qwerty* | *rustynes*)
            refuse "TURN_SECRET is a sample value, or made from one."
            ;;
    esac
    kinds=$(printf '%s\n' "$1" | fold -w 1 | sort -u | wc -l)
    [ "$kinds" -ge 6 ] || refuse "TURN_SECRET repeats a few characters."
}

found=
for argument in "$@"; do
    # The image's entry point has a shell read each argument once more.
    case "$argument" in
        --user=*[!A-Za-z0-9+/=._@:%,!-]* | --realm=*[!A-Za-z0-9+/=._@:%,!-]* | \
            --static-auth-secret=*[!A-Za-z0-9+/=._@:%,!-]*)
            refuse "TURN_USER, TURN_SECRET or TURN_REALM has a character that a shell would change."
            ;;
        *[!A-Za-z0-9+/=._@:%,!-]*)
            refuse "an option has a character that a shell would change: ${argument%%=*}"
            ;;
    esac
    case "$argument" in
        --user=:*) refuse "TURN_USER is empty." ;;
        --user=*:*)
            secret=${argument#--user=}
            # coturn too ends the name at the first colon.
            check "${secret#*:}"
            found=yes
            ;;
        --static-auth-secret=*)
            check "${argument#--static-auth-secret=}"
            found=yes
            ;;
    esac
done
[ -n "$found" ] || refuse "no TURN_SECRET was given."

exec docker-entrypoint.sh "$@"
