#!/usr/bin/env bash
# These runners need only signed Ubuntu packages. Optional vendor feeds
# on the hosted image can independently return 403 during apt-get update.
set -euo pipefail
sources=/etc/apt/sources.list.d/ubuntu.sources
if [[ ! -s "$sources" ]]; then
  sources=/etc/apt/sources.list
fi
[[ -s "$sources" ]] || { echo 'Missing Ubuntu package sources' >&2; exit 1; }
options=(-o "Dir::Etc::sourcelist=$sources" -o 'Dir::Etc::sourceparts=-' -o 'Acquire::Retries=3')
if [[ ${1:-} == --mirror-fallback ]]; then
  shift
  # Some hosted runners get a trickle of data from the Azure mirror,
  # which resets apt's inactivity timeout indefinitely. Limit only the
  # fetch phase. Never interrupt dpkg while it is installing packages.
  if ! sudo timeout --kill-after=30s 3m apt-get "${options[@]}" update ||
     ! sudo timeout --kill-after=30s 5m apt-get "${options[@]}" \
          install -y --no-install-recommends --download-only "$@"; then
    temporary=$(mktemp -d)
    trap 'rm -rf -- "$temporary"' EXIT
    alternate="$temporary/${sources##*/}"
    sed -E \
      -e 's|://azure\.archive\.ubuntu\.com/|://archive.ubuntu.com/|g' \
      -e 's#(^|[[:space:]])mirror\+file:/+etc/apt/apt-mirrors\.txt/?([[:space:]]|$)#\1https://archive.ubuntu.com/ubuntu/\2#g' \
      "$sources" >"$alternate"
    if cmp -s "$sources" "$alternate"; then
      echo 'The Ubuntu package fetch failed and no supported alternate source was found.' >&2
      exit 1
    fi
    echo 'Retrying the package fetch from archive.ubuntu.com' >&2
    options[1]="Dir::Etc::sourcelist=$alternate"
    sudo timeout --kill-after=30s 3m apt-get "${options[@]}" update
    sudo timeout --kill-after=30s 8m apt-get "${options[@]}" \
      install -y --no-install-recommends --download-only "$@"
  fi
  options+=(--no-download)
elif [[ ${1:-} == --update ]]; then
  shift
  sudo apt-get "${options[@]}" update
fi
sudo apt-get "${options[@]}" install -y --no-install-recommends "$@"
