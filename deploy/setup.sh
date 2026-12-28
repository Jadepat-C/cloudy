#!/usr/bin/env bash
# Writes .env with random secrets and creates the data folders. Never overwrites an existing .env.
set -euo pipefail
cd "$(dirname "$0")"
[ -e .env ] && { echo ".env already exists; nothing changed" >&2; exit 1; }
random() { od -An -tx1 -N"$1" /dev/urandom | tr -d ' \n'; }
read -rp "Web address people will use (e.g. https://cloud.example.com): " origin
echo "The files folder is closed to other accounts, so give Cloudy one of its own, not the top of a shared disk."
read -rp "Folder for files [./data]: " data
data=${data:-./data}
read -rp "Address for the document editor (e.g. https://office.example.com), blank for none: " office
mkdir -p "$data" db cache
code=$(random 8)
(umask 077; cat > .env <<END
PUBLIC_ORIGIN=${origin%/}
COOKIE_SECURE=$([[ $origin == https://* ]] && echo true || echo false)
CLOUDY_DATA=$data
PUID=$(id -u)
PGID=$(id -g)
POSTGRES_PASSWORD=$(random 24)
SECRET_KEY=$(random 32)
SETUP_CODE=$code
$([[ -n $office ]] && printf 'COMPOSE_PROFILES=office\nONLYOFFICE_URL=%s\nONLYOFFICE_JWT_SECRET=%s' "${office%/}" "$(random 32)")
# Email notifications:
# SMTP_URL=smtps://user:password@mail.example.com
# SMTP_FROM=Cloudy <cloud@example.com>
END
)
echo "Done. Setup code for the first account: $code"
echo "Next: docker compose up -d --build"
