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
if [[ ${1:-} == --update ]]; then
  shift
  sudo apt-get "${options[@]}" update
fi
sudo apt-get "${options[@]}" install -y --no-install-recommends "$@"
