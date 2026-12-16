#!/usr/bin/env bash
# Keep machine-specific paths out of panic locations and generated sources.
# Encoded flags preserve spaces in a developer's home or checkout directory.
spotilyrics_release_paths() {
    local root path dest sep=$'\x1f' encoded flag
    local -a flags
    root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
    encoded=${CARGO_ENCODED_RUSTFLAGS:-}
    if [[ -z $encoded && -n ${RUSTFLAGS:-} ]]; then
        read -r -a flags <<< "$RUSTFLAGS"
        for flag in "${flags[@]}"; do
            encoded+="${encoded:+$sep}$flag"
        done
    fi
    for dest in home cargo source; do
        case "$dest" in
            home) path=${HOME:-} ;;
            cargo) path=${CARGO_HOME:-${HOME:-}/.cargo} ;;
            source) path=$root ;;
        esac
        [[ -n $path && $path != / ]] || continue
        case "$OSTYPE" in
            msys*|cygwin*)
                encoded+="${encoded:+$sep}--remap-path-prefix=$(cygpath -w "$path")=/build/$dest"
                path=$(cygpath -m "$path")
                ;;
        esac
        encoded+="${encoded:+$sep}--remap-path-prefix=$path=/build/$dest"
    done
    for flag in "$@"; do
        encoded+="${encoded:+$sep}$flag"
    done
    export CARGO_ENCODED_RUSTFLAGS="$encoded"
}
