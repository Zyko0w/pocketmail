#!/usr/bin/env bash
# Démarre un Dovecot jetable (Linux, root) pour les tests d'intégration et la démo.
#   dovecot.sh start DIR   |   dovecot.sh stop DIR
set -euo pipefail
dir=$(realpath -m "$2")
if [ "$1" = stop ]; then doveadm -c "$dir/dovecot.conf" stop; exit; fi
mkdir -p "$dir/run" "$dir/mail"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=localhost \
  -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
printf 'alice@test.fr:{PLAIN}secret-a\nbob@test.fr:{PLAIN}secret-b\ncarole@test.fr:{PLAIN}secret-c\ndavid@test.fr:{PLAIN}secret-d\nerin@test.fr:{PLAIN}secret-e\nfred@test.fr:{PLAIN}secret-f\n' > "$dir/users"
chown -R mail:mail "$dir/mail"
chmod 755 "$dir"; chmod 644 "$dir/users"
cat > "$dir/dovecot.conf" <<C
base_dir = $dir/run
log_path = $dir/log
protocols = imap
listen = 127.0.0.1
ssl = yes
ssl_cert = <$dir/cert.pem
ssl_key = <$dir/key.pem
disable_plaintext_auth = no
first_valid_uid = 1
mail_location = maildir:$dir/mail/%u
mail_uid = mail
mail_gid = mail
passdb {
  driver = passwd-file
  args = $dir/users
}
userdb {
  driver = static
  args = uid=mail gid=mail home=$dir/mail/%u
}
namespace inbox {
  inbox = yes
  separator = /
  mailbox Trash {
    special_use = \Trash
    auto = subscribe
  }
  mailbox Sent {
    special_use = \Sent
    auto = subscribe
  }
  mailbox Drafts {
    special_use = \Drafts
    auto = subscribe
  }
  mailbox Junk {
    special_use = \Junk
    auto = subscribe
  }
}
service imap-login {
  inet_listener imap {
    port = 11143
  }
  inet_listener imaps {
    port = 11993
    ssl = yes
  }
}
C
dovecot -c "$dir/dovecot.conf"
