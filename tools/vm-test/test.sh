#!/usr/bin/env bash
# One clean-PC run: from `clean`, do it, copy the results here, leave the virtual PC stopped at `clean`.
#   bash tools/vm-test/test.sh <ssh-server> b1|b2|b5|c1|c2|d2|d3|d4|e1|e4 <setup file or URL> <sha256> [--with-runtime]
#   bash tools/vm-test/test.sh <ssh-server> b3|d1 <setup file or URL> <sha256> --sig <file or URL>
# Also: --version X.Y.Z (else read from the file name), --scale 100|125|150, --out <folder>. Exit 0 pass, 1 fail, 3 unknown.
set -euo pipefail
usage() { sed -n '2,5p' "$0" >&2; exit 2; }
[ $# -ge 4 ] || usage
server=$1 run=$2 setup=$3 sha=${4,,}
shift 4
sig='' version='' out='' extra='' scale=100 base_version=''
while [ $# -gt 0 ]; do
  case $1 in
    --sig) sig=$2; shift 2 ;;
    --version) version=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    --with-runtime) extra=--with-runtime; shift ;;
    --scale) scale=$2; shift 2 ;;
    --base-version) base_version=$2; shift 2 ;;
    *) usage ;;
  esac
done
case $run in b1|b2|b3|b5|c1|c2|d1|d2|d3|d4|e1|e4|ga|gb|gc|ge|gf) ;; *) usage ;; esac
[[ $sha =~ ^[0-9a-f]{64}$ ]] || { echo "that is not a SHA-256: $sha" >&2; exit 2; }
[ -n "$version" ] || version=$(basename "${setup%%\?*}" | sed -n 's/^canvas-rgb-setup-\(.*\)\.exe$/\1/p')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || { echo 'give --version' >&2; exit 2; }
case $run in b3) base_version=${base_version:-0.25.2} ;; d1|e1) base_version=${base_version:-0.25.3} ;; esac
case $run in b3|d1) [ -n "$sig" ] || { echo "$run needs --sig" >&2; exit 2; } ;; esac
here=$(cd "$(dirname "$0")" && pwd)
out=${out:-.build/vm-test/$run-$version-$(date +%Y%m%d-%H%M%S)}
[ ! -e "$out" ] || { echo "$out already exists" >&2; exit 2; }
release=https://github.com/iAmChumby/canvas-rgb/releases/download/v$base_version
name=canvas-rgb-setup-$version.exe
job='canvas-rgb-vm/share/job'
vm() { bash "$here/run.sh" "$server" "$@"; }

ssh "$server" bash -s <<'REMOTE'
set -euo pipefail
cd ~/canvas-rgb-vm
[ "$(df --output=avail -BG . | tail -1 | tr -dc 0-9)" -ge 35 ] || { echo 'under 35 GB free'; exit 1; }
[ "$(free -m | awk '/^Mem:/{print $7}')" -ge 8000 ] || { echo 'under 8 GB of memory available'; exit 1; }
if [ "$(docker inspect -f '{{.State.Running}}' canvas-rgb-vm)" = true ] &&
   docker exec canvas-rgb-vm sh -c 'grep -qa ^qemu-system /proc/[0-9]*/comm' 2>/dev/null; then
  echo 'the virtual PC is already running: another run, or one that was cut off (run.sh <server> stop)'; exit 1
fi
rm -rf share/job && mkdir -p share/job/result bin
REMOTE
scp -q "$here"/{qemu.sh,qmp.py,drive.py,observe.ps1,collect.ps1} "$server:canvas-rgb-vm/bin/"

if [ "$scale" -ge 150 ]; then  # the copy just sent to the server, so the next run is back to 1280x800
  ssh "$server" "sed -i 's/-vga std /-vga std -global VGA.xres=1920 -global VGA.yres=1080 /' canvas-rgb-vm/bin/qemu.sh"
fi

fetch() { # <file or URL> <name in the job folder>
  if [[ $1 == https://* ]]; then
    ssh "$server" "curl -sSfL --retry 3 -o $job/$2 $(printf '%q' "$1")"
  else
    scp -q "$1" "$server:$job/$2"
  fi
}
fetch "$setup" "$name"
got=$(ssh "$server" "sha256sum $job/$name" | cut -d' ' -f1)
[ "$got" = "$sha" ] || { echo "SHA-256 of the setup file is $got, not $sha" >&2; exit 1; }
[ -z "$sig" ] || fetch "$sig" "$name.sig"
if [ "$run" = b3 ] || [ -n "$extra" ]; then
  fetch https://aka.ms/vs/17/release/vc_redist.x64.exe vc_redist.x64.exe
fi
base_args=''
if [ "$run" = b3 ] || [ "$run" = d1 ] || [ "$run" = e1 ]; then
  base=canvas-rgb-setup-$base_version.exe
  # A run of a release onto itself (to check this script) uses the one file for both.
  [ "$name" = "$base" ] || fetch "$release/$base" "$base"
  [ "$name" = "$base" ] || ssh "$server" "cd $job && curl -sSfL $release/$base.sha256 | sha256sum -c -"
  base_args="--base $base --base-version $base_version"
fi

finish() { vm stop || true; vm revert clean >/dev/null || echo 'COULD NOT REVERT to clean' >&2; }
vm revert clean >/dev/null
trap finish EXIT
if [ "$run" = c1 ]; then vm start offline; else vm start; fi
code=0
ssh "$server" "docker exec canvas-rgb-vm timeout -k 10 3600 python3 -u /vm/bin/drive.py $run --setup $name --version $version --scale $scale $base_args $extra" || code=$?
mkdir -p "$(dirname "$out")"
scp -qr "$server:$job/result" "$out"
printf 'setup=%s\nsha256=%s\nversion=%s\n' "$name" "$sha" "$version" > "$out/input.txt"
echo "results: $out"
exit "$code"
