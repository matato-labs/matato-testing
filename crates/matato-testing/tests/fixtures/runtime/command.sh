#!/bin/sh
set -eu
case "$1" in
    start|partial-start)
        printf '%s' "$MATATO_TARGET" > "owned-$MATATO_RUN_ID"
        if [ "$1" = partial-start ]; then exit 17; fi
        ;;
    ready)
        test -f "owned-$MATATO_RUN_ID" || test -f "$MATATO_TARGET"
        ;;
    stop|slow-stop)
        rm -f -- "owned-$MATATO_RUN_ID"
        printf '%s\n' stopped >> "stops-$MATATO_RUN_ID"
        if [ "$1" = slow-stop ]; then exec sleep 10; fi
        ;;
    hang)
        printf 'fixture: waiting for cancellation or timeout\n' >&2
        printf '%s' "$$" > "hanging-$MATATO_RUN_ID"
        exec sleep 10
        ;;
    hold-stdout)
        sleep 10 &
        printf '%s' "$!" > "descendant-$MATATO_RUN_ID"
        ;;
    assertion)
        printf '%s' 'business rejection'
        exit 1
        ;;
    overflow)
        if read -r unused; then exit 19; fi
        printf '%s\n' "$2"
        head -c 200000 /dev/zero
        ;;
    *) exit 18 ;;
esac
