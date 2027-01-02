#!/bin/sh
# This script runs exclusively under the test's private bubblewrap mounts.
set -eu
test "$HOME" = /client
test -f /client/isolated
umask 077
mkdir -p /etc/ssl/certs
cp /usr/share/ca-certificates/mozilla/ISRG_Root_X1.crt /etc/ssl/certs/ca-certificates.crt
mkdir -p /home/fixture/.ssh /run/sshd /etc/ssh
printf '%s\n' 'fixture:x:1000:1000:Test:/home/fixture:/bin/sh' 'sshd:x:101:101:sshd:/run/sshd:/bin/false' > /etc/passwd
printf '%s\n' 'fixture:x:1000:' 'sshd:x:101:' > /etc/group
printf '%s\n' '127.0.0.1 localhost' > /etc/hosts
ssh-keygen -q -t ed25519 -N '' -f /client/login
ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/host
cp /client/login.pub /home/fixture/.ssh/authorized_keys
printf '[127.0.0.1]:2222 %s\n' "$(cat /etc/ssh/host.pub)" > /client/known
cat >/etc/ssh/sshd_config <<'CONFIG'
ListenAddress 127.0.0.1:2222
HostKey /etc/ssh/host
PidFile /run/sshd.pid
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
PermitUserRC no
AllowUsers fixture
PermitTTY no
AllowTcpForwarding no
X11Forwarding no
AllowAgentForwarding yes
AcceptEnv OPENAI_API_KEY SHEPRD_PROVIDER_PROFILE
ForceCommand /bin/sh /etc/check-client
CONFIG
cat >/etc/ssh/ssh_config <<'CONFIG'
Host approved
 HostName 127.0.0.1
 User fixture
 Port 2222
 UserKnownHostsFile /client/known
 GlobalKnownHostsFile /dev/null
 IdentitiesOnly yes
 IdentityFile /client/login
 StrictHostKeyChecking yes
 BatchMode yes
CONFIG
# Deliberately opt into agent and environment forwarding on the profile
# the provider client resolves. Its private connection must suppress both.
cp /etc/ssh/ssh_config /client/chat_config
cat >>/etc/ssh/ssh_config <<'CONFIG'
 ForwardAgent yes
 SendEnv OPENAI_API_KEY SHEPRD_PROVIDER_PROFILE
CONFIG
cat >/etc/check-client <<'CHECK'
set -eu
if [ -n "${SSH_AUTH_SOCK-}${OPENAI_API_KEY-}${SHEPRD_PROVIDER_PROFILE-}" ]; then
    exit 90
fi
exec /bin/sh -c "$SSH_ORIGINAL_COMMAND"
CHECK
export OPENAI_API_KEY=fixture-local-only SHEPRD_PROVIDER_PROFILE=invalid-client
exec ssh-agent /suite --exact approved_ssh_stream --ignored --nocapture
