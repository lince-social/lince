#!/usr/bin/env bash
set -euo pipefail

compiler=$1
shift
name=
kind=
emit=
jobs=${LINCE_RUSTC_FRONTEND_JOBS:-4}
previous=
for argument; do
    case "$previous" in
        --crate-name) name=$argument ;;
        --crate-type) kind=$argument ;;
        --emit) emit=$argument ;;
    esac
    case "$argument" in
        --crate-name=*) name=${argument#*=} ;;
        --crate-type=*) kind=${argument#*=} ;;
        --emit=*) emit=${argument#*=} ;;
        --test|--jobs-frontend|--jobs-frontend=*|-Zthreads=*) jobs=1 ;;
    esac
    previous=$argument
done

if [[ -z "$name" ]]; then
    exec "$compiler" "$@"
fi
case "$name" in
    engine|lince_cell_services|cell|lince_interface)
        if [[ "$kind" == lib && ",$emit," == *,link,* && "$jobs" != 1 ]]; then
            set -- "$@" -Zunstable-options "--jobs-frontend=$jobs"
        fi
        ;;
esac
RUSTC_BOOTSTRAP="$name" exec "$compiler" "$@" -Zhigher-ranked-assumptions=yes
