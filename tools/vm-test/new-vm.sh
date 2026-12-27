#!/usr/bin/env bash
# Builds the clean Windows 11 virtual PC on a Linux server with KVM and Docker, and starts its
# unattended install. Everything lives in ~/canvas-rgb-vm and the container canvas-rgb-vm.
#   bash tools/vm-test/new-vm.sh <ssh-server>
set -euo pipefail
server=${1:?usage: new-vm.sh <ssh-server>}
here=$(cd "$(dirname "$0")" && pwd)

ssh "$server" 'mkdir -p ~/canvas-rgb-vm/{image,bin,iso,disk,run,share,shots}'
scp -q "$here/Dockerfile" "$server:canvas-rgb-vm/image/"
scp -q "$here"/{qemu.sh,qmp.py,autounattend.xml,first-logon.ps1,drive.py,observe.ps1,collect.ps1} "$server:canvas-rgb-vm/bin/"

ssh "$server" bash -s <<'REMOTE'
set -euo pipefail
cd ~/canvas-rgb-vm
free_gb=$(df --output=avail -BG . | tail -1 | tr -dc 0-9)
avail_mb=$(free -m | awk '/^Mem:/{print $7}')
[ "$free_gb" -ge 70 ] || [ -f disk/win11.qcow2 ] || { echo "only ${free_gb} GB free"; exit 1; }
[ "$avail_mb" -ge 8000 ] || { echo "only ${avail_mb} MB of memory available"; exit 1; }
docker build -q --build-arg UID="$(id -u)" -t canvas-rgb-vm image
if [ ! -f iso/win11.iso.sha256 ]; then
  # Microsoft's evaluation centre, "Windows 11 Enterprise ISO 64-bit (en-US)". No form.
  curl -sSfL --retry 5 -C - -o iso/win11.iso 'https://go.microsoft.com/fwlink/?linkid=2382600&clcid=0x409&culture=en-us&country=us'
  (cd iso && sha256sum win11.iso | tee win11.iso.sha256)
fi
[ -s password ] || { (umask 077; printf 'Vm-%s-7q' "$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')" > password); }
docker container inspect canvas-rgb-vm >/dev/null 2>&1 || docker create --name canvas-rgb-vm --init \
  --device /dev/kvm --group-add "$(getent group kvm | cut -d: -f3)" --user "$(id -u):$(id -g)" \
  --cpus 3 --memory 6g --memory-swap 6g --cpu-shares 256 --restart no \
  -v "$HOME/canvas-rgb-vm:/vm" canvas-rgb-vm sleep infinity >/dev/null
docker start canvas-rgb-vm >/dev/null
docker exec canvas-rgb-vm sh -ec '
  cd /vm
  [ -f disk/win11.qcow2 ] && { echo "disk/win11.qcow2 exists; delete it to install again"; exit 1; }
  qemu-img create -q -f qcow2 disk/win11.qcow2 64G
  cp /usr/share/OVMF/OVMF_VARS_4M.ms.fd disk/vars.fd
  rm -rf run/answer && mkdir -p run/answer
  sed "s/@PASSWORD@/$(cat password)/g" bin/autounattend.xml > run/answer/autounattend.xml
  cp bin/first-logon.ps1 run/answer/
  xorriso -as mkisofs -quiet -J -r -V ANSWER -o run/answer.iso run/answer
  rm -rf run/answer'
docker exec -d canvas-rgb-vm sh -c 'sh /vm/bin/qemu.sh install > /vm/run/qemu.log 2>&1'
# "Press any key to boot from CD or DVD" waits about five seconds.
sleep 2
for _ in $(seq 12); do docker exec canvas-rgb-vm python3 /vm/bin/qmp.py key ret; sleep 1; done
REMOTE
echo "Installing. Watch with: bash tools/vm-test/run.sh $server shot <name>"
