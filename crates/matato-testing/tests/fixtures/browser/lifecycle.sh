#!/bin/sh
set -eu
case "$1" in
    start|partial-start)
        printf '%s' "$MATATO_TARGET" > "owned-$MATATO_RUN_ID"
        if [ "$1" = partial-start ]; then exit 17; fi
        ;;
    ready)
        test -f "owned-$MATATO_RUN_ID"
        ;;
    stop|slow-stop)
        rm -f -- "owned-$MATATO_RUN_ID"
        printf '%s\n' stopped >> "stops-$MATATO_RUN_ID"
        if [ "$1" = slow-stop ]; then exec sleep 10; fi
        ;;
    hang)
        printf '%s' "$$" > "hanging-$MATATO_RUN_ID"
        exec sleep 10
        ;;
    hold-stdout)
        sleep 10 &
        printf '%s' "$!" > "descendant-$MATATO_RUN_ID"
        ;;
    *) exit 18 ;;
esac
