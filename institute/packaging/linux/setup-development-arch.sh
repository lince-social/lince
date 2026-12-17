#!/usr/bin/env bash
# Prepares an Arch machine to develop Lince, then proves it by compiling `engine`.
# The libraries, the linker and the compiler flags come from flake.nix (`.#interface`); this
# script only makes that shell usable. Safe to run again: it changes only what is missing.
#
#   setup-development-arch.sh             everything needed to build, run and test Lince
#   setup-development-arch.sh --ailuros   also KiCad, ngspice and USB access for real boards
set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}
step() { printf '\n==> %s\n' "$*"; }

ailuros=false
case ${1:-} in
    '') ;;
    --ailuros) ailuros=true ;;
    *) fail "Usage: ${0##*/} [--ailuros]" ;;
esac

[[ $(uname -m) == x86_64 ]] || fail 'This setup requires x86-64.'
command -v pacman >/dev/null || fail 'This setup requires Arch Linux package management.'
(( EUID != 0 )) || fail 'Run this as your own user. It asks for sudo only when it needs it.'

cd -- "$(dirname -- "$(realpath -- "$0")")/../../.."
[[ -f flake.nix && -f rust-toolchain.toml ]] || fail 'Could not find the Lince repository.'

step 'Arch packages'
dependencies=(git nix mesa vulkan-driver)
if missing=$(pacman -T "${dependencies[@]}"); then
    printf '%s\n' 'Installed.'
else
    [[ -n $missing ]] || fail 'Could not check Arch dependencies.'
    mapfile -t missing_packages <<< "$missing"
    sudo pacman -S --needed "${missing_packages[@]}"
fi

step 'Nix service'
if systemctl is-active --quiet nix-daemon.socket || systemctl is-active --quiet nix-daemon.service; then
    printf '%s\n' 'Running.'
else
    sudo systemctl enable --now nix-daemon.socket
fi

step 'Nix commands and flakes'
flakes_work() { [[ $(nix eval --expr 'builtins ? getFlake' 2>/dev/null) == true ]]; }
if flakes_work; then
    printf '%s\n' 'Enabled.'
else
    # Arch ships both switched off, and `nix develop` needs both.
    config=${XDG_CONFIG_HOME:-$HOME/.config}/nix/nix.conf
    mkdir -p -- "${config%/*}"
    printf '\n%s\n' 'extra-experimental-features = nix-command flakes' >> "$config"
    flakes_work || fail "Nix still refuses flakes after editing $config."
    printf '%s\n' "Enabled in $config."
fi

step 'Development shell and Rust toolchain'
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
[[ -n $channel ]] || fail 'Could not read the Rust version from rust-toolchain.toml.'
shell=(nix develop .#interface -c)
"${shell[@]}" rustup toolchain install "$channel" --profile minimal --component rustfmt --component clippy --no-self-update
version=$("${shell[@]}" rustc --version)
[[ $version == "rustc $channel "* ]] || fail "The shell uses '$version', but Lince pins $channel."
# shellcheck disable=SC2016 # expanded by the shell inside the development environment
"${shell[@]}" bash -c '[[ -x ${RUSTC_WORKSPACE_WRAPPER:-} ]]' ||
    fail 'The shell does not set the compiler wrapper that engine needs.'
printf '%s\n' "$version"

if $ailuros; then
    step 'Ailuros tools'
    nix develop .#ailuros-tools -c bash -c 'command -v kicad-cli ngspice iverilog espflash'
    if id -nG "$USER" | tr ' ' '\n' | grep -qx uucp; then
        printf '%s\n' 'USB access to boards: ready.'
    else
        sudo usermod -aG uucp "$USER"
        printf '%s\n' 'USB access to boards: added. Log out and in for it to apply.'
    fi
fi

step 'Compiling engine, the crate that fails when the setup is wrong'
"${shell[@]}" cargo check --locked -p engine

available=$(df --output=avail -BG . | tail -1 | tr -dc 0-9)
(( available >= 100 )) ||
    printf '\n%s\n' "Only ${available} GB free. Lince builds can fill target/ with over 100 GB; 'cargo clean' empties it."

printf '\n%s\n' 'Ready. Run cargo through the shell:
  nix develop .#interface -c cargo run
  nix develop .#interface -c cargo test -p <crate>'
