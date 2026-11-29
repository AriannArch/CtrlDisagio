#!/usr/bin/env bash
# Installazione di CtrlDisagio: binari, regola udev, servizio systemd.
# Uso: ./install.sh          (richiede sudo per i passi di sistema)
set -euo pipefail
cd "$(dirname "$0")"

BIN_DIR="/usr/local/bin"
RULE_DIR="/etc/udev/rules.d"
UNIT="/etc/systemd/system/ctrldisagio.service"
CFG_DIR="/etc/ctrldisagio"

echo "==> build release"
cargo build --release

echo "==> binari in $BIN_DIR"
sudo install -m755 target/release/ctrldisagio target/release/ctrldisagio-gui "$BIN_DIR"/

echo "==> regola udev"
sudo install -m644 99-ctrldisagio-virtual.rules "$RULE_DIR"/99-ctrldisagio-virtual.rules
sudo udevadm control --reload-rules

echo "==> configurazione in $CFG_DIR (non sovrascrive una config esistente)"
sudo install -d -m755 "$CFG_DIR"
if [ ! -f "$CFG_DIR/default.toml" ]; then
    sudo install -m644 config/default.toml "$CFG_DIR"/default.toml
fi

echo "==> servizio systemd"
sudo tee "$UNIT" >/dev/null <<EOF
[Unit]
Description=CtrlDisagio — remapper tastiere (evdev/uinput)
After=multi-user.target
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart=$BIN_DIR/ctrldisagio --config $CFG_DIR/default.toml
Restart=always
RestartSec=3
User=root
KillSignal=SIGTERM
TimeoutStopSec=5
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload

cat <<'FINE'

Installazione completata. Per avviare il servizio all'accensione:

    sudo systemctl enable --now ctrldisagio

Log: journalctl -u ctrldisagio -f
NOTA: il servizio usa la config in /etc/ctrldisagio/default.toml;
la GUI, installata in /usr/local/bin, la trova automaticamente.
FINE
