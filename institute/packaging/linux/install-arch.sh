#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

[[ $(uname -m) == x86_64 ]] || fail 'The native Lince release requires x86-64.'
command -v pacman >/dev/null || fail 'This installer requires Arch Linux package management.'

if (( EUID != 0 )); then
    # sudo may replace PATH, so check for the caller's Lince before elevating.
    installer_args=()
    if type -P lince >/dev/null; then
        installer_args+=(--skip-path-link)
    fi
    exec sudo -- "$(realpath -- "$0")" "${installer_args[@]}"
fi

release=https://github.com/lince-social/lince/releases/download/main-binary
archive=lince-x86_64-unknown-linux-gnu.tar.gz
destination=/opt/lince
path_link=/usr/local/bin/lince
session=/usr/share/wayland-sessions/lince.desktop
local_session=/usr/local/share/wayland-sessions/lince.desktop
session_template=share/wayland-sessions/lince.desktop
receipt=.release-sha256

exec 9>/run/lock/lince-install-arch.lock
flock 9

if [[ -L $destination || ( -e $destination && ! -d $destination ) ]]; then
    fail "$destination must be a regular installation directory."
fi
if [[ -d $destination && ! -f $destination/$receipt && ! -f $destination/build-info.json ]]; then
    fail "Could not identify the existing $destination as a Lince release."
fi

dependencies=(curl diffutils tar gzip alsa-lib dbus libinput libpipewire libxkbcommon
    mesa seatd vulkan-icd-loader vulkan-driver xorg-xwayland xdg-utils glib2)
if missing=$(pacman -T "${dependencies[@]}"); then
    printf '%s\n' 'Arch dependencies are installed.'
else
    [[ -n $missing ]] || fail 'Could not check Arch dependencies.'
    mapfile -t missing_packages <<< "$missing"
    pacman -S --needed "${missing_packages[@]}"
fi

download=(curl --fail --silent --show-error --location --retry 3)
checksum=$("${download[@]}" "$release/$archive.sha256")
read -r digest filename <<< "$checksum"
[[ $digest =~ ^[0-9a-f]{64}$ && $filename == "$archive" ]] || fail 'Invalid release checksum.'

installed_digest=
if [[ -f $destination/$receipt ]]; then
    installed_digest=$(<"$destination/$receipt")
fi

if [[ $installed_digest == "$digest" && -x $destination/bin/lince &&
      -f $destination/$session_template ]]; then
    printf '%s\n' 'Lince is up to date.'
else
    staging=$(mktemp -d /opt/.lince-install.XXXXXXXX)
    trap 'rm -rf -- "$staging"' EXIT

    "${download[@]}" --no-silent --progress-bar --output "$staging/$archive" "$release/$archive"
    printf '%s  %s\n' "$digest" "$staging/$archive" | sha256sum --check --status ||
        fail 'The archive checksum does not match the published release. Try again.'
    tar --extract --gzip --file "$staging/$archive" --directory "$staging" --no-same-owner

    candidate=$staging/lince
    [[ -x $candidate/bin/lince &&
       -f $candidate/$session_template ]] || fail 'The release is missing Park files.'
    timeout 10 "$candidate/bin/lince" --build-info >/dev/null
    printf '%s\n' "$digest" > "$candidate/$receipt"

    if [[ ! -d $destination ]]; then
        mv --no-copy -T -- "$candidate" "$destination"
        printf '%s\n' "Installed Lince in $destination."
    elif diff -qr --exclude="$receipt" -- "$candidate" "$destination" >/dev/null; then
        mv --no-copy -T -- "$candidate/$receipt" "$destination/$receipt"
        printf '%s\n' 'Lince is up to date.'
    else
        mv --exchange --no-copy -T -- "$candidate" "$destination"
        printf '%s\n' "Updated Lince in $destination."
    fi
fi

if [[ -f $session && ! -L $session ]] && grep -Fxq "Exec=$destination/bin/lince-park-session" "$session"; then
    sed -i "s|^Exec=.*|Exec=dbus-run-session -- $destination/bin/lince --park|" "$session"
elif [[ -e $session || -L $session || -e $local_session || -L $local_session ]]; then
    printf '%s\n' 'The Lince session entry already exists.'
else
    sed "s|^Exec=.*|Exec=dbus-run-session -- $destination/bin/lince --park|" "$destination/$session_template" |
        install -Dm644 /dev/stdin "$session"
    printf '%s\n' 'Added Lince (Park) to the Wayland session chooser.'
fi

if [[ ${1:-} != --skip-path-link && ! -e $path_link && ! -L $path_link ]] &&
   ! type -P lince >/dev/null; then
    mkdir -p -- "${path_link%/*}"
    ln -sT -- "$destination/bin/lince" "$path_link"
    printf '%s\n' "Added $path_link."
fi
