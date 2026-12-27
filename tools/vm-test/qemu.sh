#!/bin/sh
# Runs inside the container. `qemu.sh` boots the disk; `offline` cuts it off; `install` adds the two discs.
set -e
cd /vm
rm -f run/qmp.sock run/tpm.sock
mkdir -p run disk/tpm
swtpm socket --tpm2 --tpmstate dir=/vm/disk/tpm --ctrl type=unixio,path=/vm/run/tpm.sock --terminate --daemon
cd_args=""
net=""
[ "$1" = offline ] && net=",restrict=on"  # no route out; the SSH forward still works
if [ "$1" = install ]; then
  cd_args="-drive if=none,id=win,media=cdrom,readonly=on,file=iso/win11.iso -device ide-cd,drive=win,bus=ide.1,bootindex=1
           -drive if=none,id=answer,media=cdrom,readonly=on,file=run/answer.iso -device ide-cd,drive=answer,bus=ide.2"
fi
# Everything is a device Windows has a driver for: AHCI disk, e1000e network, USB tablet.
exec qemu-system-x86_64 -enable-kvm \
  -machine q35,smm=on -cpu host,hv_relaxed,hv_vapic,hv_spinlocks=0x1fff,hv_time -smp 3,cores=3 -m 5120 \
  -global driver=cfi.pflash01,property=secure,value=on \
  -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.ms.fd \
  -drive if=pflash,format=raw,unit=1,file=disk/vars.fd \
  -chardev socket,id=tpm,path=/vm/run/tpm.sock -tpmdev emulator,id=tpm0,chardev=tpm -device tpm-crb,tpmdev=tpm0 \
  -drive if=none,id=hd,file=disk/win11.qcow2,format=qcow2,discard=unmap -device ide-hd,drive=hd,bus=ide.0,bootindex=2 \
  $cd_args \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22$net -device e1000e,netdev=net0 \
  -device qemu-xhci -device usb-tablet -vga std -display none \
  -qmp unix:run/qmp.sock,server=on,wait=off
