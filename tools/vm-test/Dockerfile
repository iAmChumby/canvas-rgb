# QEMU, firmware and a software TPM from Debian's own packages. Nothing else runs on the host.
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    qemu-system-x86 qemu-utils ovmf swtpm xorriso openssh-client sshpass python3-minimal libpython3-stdlib ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# The container runs as the server user's uid, and the ssh client refuses a uid without a name.
ARG UID=1000
RUN echo "vm:x:$UID:$UID::/tmp:/bin/sh" >> /etc/passwd
