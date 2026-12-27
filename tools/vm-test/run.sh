#!/usr/bin/env bash
# Drives the virtual PC that new-vm.sh built.   bash tools/vm-test/run.sh <ssh-server> <command>
#   start [offline] | stop       boot the disk (offline: no internet); shut Windows down and stop the container
#   save <name> | revert <name>  snapshot or restore disk, firmware variables and TPM (stopped VM)
#   shot <name> [folder]         screenshot, copied into folder (default .)
#   key <chord>...               for example: key meta_l-r    key alt-y    key ret
#   type <text> | click <x> <y>
#   ps <powershell>              run in the virtual PC over SSH (elevated, not on the desktop)
#   get <windows-path> <folder>  copy a file out
set -euo pipefail
server=${1:?usage: run.sh <ssh-server> <command>}
command=${2:?usage: run.sh <ssh-server> <command>}
shift 2
box=canvas-rgb-vm
guest="-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=20"

# The server's login shell may be zsh, so every remote script goes to bash.
remote() { ssh "$server" bash -s; }
quoted() { printf '%q ' "$@"; }
qmp() { echo "docker exec $box python3 /vm/bin/qmp.py $(quoted "$@")" | remote; }

case $command in
  start)
    mode=${1:-}; [ -z "$mode" ] || [ "$mode" = offline ] || { echo "start [offline]" >&2; exit 2; }
    echo "docker start $box >/dev/null && docker exec -d $box sh -c 'sh /vm/bin/qemu.sh $mode > /vm/run/qemu.log 2>&1'" | remote ;;
  stop)
    remote <<REMOTE
if [ "\$(docker inspect -f '{{.State.Running}}' $box)" = true ]; then
  docker exec $box python3 /vm/bin/qmp.py powerdown 2>/dev/null || true
  for _ in \$(seq 60); do docker exec $box sh -c 'grep -qa ^qemu-system /proc/[0-9]*/comm' 2>/dev/null || break; sleep 3; done
  docker stop $box >/dev/null
fi
REMOTE
    ;;
  save|revert)
    name=${1:?snapshot name}
    remote <<REMOTE
set -euo pipefail
docker start $box >/dev/null
if docker exec $box sh -c 'grep -qa ^qemu-system /proc/[0-9]*/comm' 2>/dev/null; then echo 'stop the virtual PC first'; exit 1; fi
docker exec $box sh -ec '
  cd /vm/disk
  if [ $command = save ]; then
    qemu-img snapshot -c $name win11.qcow2
    rm -rf snap-$name && mkdir snap-$name && cp -a vars.fd tpm snap-$name/
  else
    qemu-img snapshot -a $name win11.qcow2
    rm -rf tpm && cp -a snap-$name/vars.fd snap-$name/tpm .
  fi
  qemu-img snapshot -l win11.qcow2'
docker stop $box >/dev/null
REMOTE
    ;;
  shot)
    name=${1:?picture name}; folder=${2:-.}
    qmp shot "$name"
    scp -q "$server:canvas-rgb-vm/shots/$name.png" "$folder/" ;;
  key|type|click) qmp "$command" "$@" ;;
  ps)
    encoded=$(printf '%s' "\$ProgressPreference='SilentlyContinue'; $1" | iconv -t UTF-16LE | base64 -w0)
    echo "docker exec $box sshpass -f /vm/password ssh $guest -p 2222 tester@127.0.0.1 powershell -NoProfile -EncodedCommand $encoded </dev/null" | remote ;;
  get)
    file=${1:?windows path}; folder=${2:?local folder}; base=${file##*[\\/]}
    echo "docker exec $box sshpass -f /vm/password scp $guest -P 2222 $(quoted "tester@127.0.0.1:${file//\\//}" /vm/share/) </dev/null" | remote
    scp -q "$server:canvas-rgb-vm/share/$base" "$folder/" ;;
  *) echo "unknown command $command" >&2; exit 2 ;;
esac
