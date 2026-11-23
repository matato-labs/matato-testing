#!/bin/sh
set -eu

id=$1
mode=$2
result="{\"version\":1,\"scenario_id\":\"$id\",\"status\":\"pass\"}"
case "$mode" in
    timeout) exec sleep 30 ;;
    runtime-start) mkdir runtime-owned; printf 'fixture-private-stderr' >&2; exit 0 ;;
    runtime-unready) printf 'fixture-private-stderr' >&2; exit 3 ;;
    runtime-stop) rmdir runtime-owned; printf 'fixture-private-stderr' >&2; exit 0 ;;
    noisy)
        # Overflow stderr before completing a valid stdout envelope.
        printf '%s%131072s' 'fixture-private-stderr' '' >&2
        printf '%s' "$result"
        exit 0 ;;
    signal) kill -KILL "$$" ;;
    empty) exit 0 ;;
    malformed) printf '{'; exit 0 ;;
    non-utf8) printf '\377'; exit 0 ;;
    wrong-id) printf '%s' '{"version":1,"scenario_id":"other","status":"pass"}'; exit 0 ;;
    wrong-version) printf '%s' "{\"version\":2,\"scenario_id\":\"$id\",\"status\":\"pass\"}"; exit 0 ;;
    missing-detail) printf '%s' "{\"version\":1,\"scenario_id\":\"$id\",\"status\":\"blocked\"}"; exit 2 ;;
    mismatch) printf '%s' "$result"; exit 1 ;;
    extra) printf '%s%s' "$result" "$result"; exit 0 ;;
    limit|overflow)
        bytes=65536
        if [ "$mode" = overflow ]; then bytes=65537; fi
        printf '%s%*s' "$result" "$((bytes - ${#result}))" ''
        exit 0 ;;
esac

# These checks make changes to the invocation observable as protocol failures.
[ "$#" -eq 4 ] && [ "$3" = 'literal $HOME; echo split' ] && [ -z "$4" ]
[ "$MATATO_TARGET" = 'disposable fixture' ] && [ "$MATATO_RUN_ID" = 'replay-test' ]
[ -f cwd-marker ]

mkdir owned-fixture
trap 'rm -r owned-fixture' EXIT
printf '%s\n' "$id" > owned-fixture/order
printf '%s\n' "$id" >> invocations
case "$mode" in
    blocked)
        printf '%s' "{\"version\":1,\"scenario_id\":\"$id\",\"status\":\"blocked\",\"detail\":\"Missing payment fixture\"}"
        exit 2 ;;
    fail)
        printf '%s' "{\"version\":1,\"scenario_id\":\"$id\",\"status\":\"fail\",\"failing_step\":\"verify-rejection\",\"expected\":\"declined\",\"actual\":\"confirmed\"}"
        exit 1 ;;
    pass) printf '\n%s\n' "$result" ;;
    *) exit 3 ;;
esac
