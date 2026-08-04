# Raspberry Pi deployment runbook

Target: Raspberry Pi 4 Model B with 4 GB RAM, 64-bit Raspberry Pi OS Lite, and an SSD mounted at
`/mnt/ssd`. The collector requires NordVPN for Binance connectivity in the intended deployment
region.

## Filesystem layout

```text
/mnt/ssd/trading-app/    Git checkout and release binary
/mnt/ssd/market-data/    Runtime JSONL data and metric checkpoints
```

Keeping runtime data outside the checkout makes updates and repository inspection predictable.

## Base system

Flash Raspberry Pi OS Lite (64-bit), enable SSH, and install the build dependencies:

```bash
sudo apt update
sudo apt upgrade -y
sudo apt install -y build-essential curl git pkg-config libssl-dev nginx
```

### SSD initialization

The following formatting command destroys the existing contents of `/dev/sda1`. Confirm the
device with `lsblk` before running it.

```bash
lsblk -o NAME,FSTYPE,SIZE,MOUNTPOINT
sudo mkfs.ext4 /dev/sda1
sudo mkdir -p /mnt/ssd
echo '/dev/sda1 /mnt/ssd ext4 defaults,noatime 0 2' | sudo tee -a /etc/fstab
sudo mount -a
sudo chown -R pi:pi /mnt/ssd
mkdir -p /mnt/ssd/market-data
```

## Toolchains and checkout

Install Rust 1.85 or newer and Node.js 22 or newer. Then clone and build from the workspace root:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"

cd /mnt/ssd
git clone git@github.com:tannerhoalst/trading-app.git
cd trading-app
cargo build --profile release-pi -p backend

cd frontend
npm ci
npm run build
```

Review `backend/config.toml` before deployment. For LAN access behind nginx, set the server host
deliberately and treat nginx or Tailscale as the ingress boundary:

```toml
[server]
host = "0.0.0.0"

[security]
allow_insecure_http = true
```

The systemd service below overrides `storage.data_dir` with `/mnt/ssd/market-data`.

## NordVPN

Install the NordVPN Linux client, then authenticate with the project token and use NordLynx:

```bash
sh <(curl -sSf https://downloads.nordcdn.com/apps/linux/install.sh)
sudo usermod -aG nordvpn "$USER"
newgrp nordvpn

nordvpn login --token "e9f2ab6cf8dafc324041f868c6dcfe17f36e780b4b898a2868e345710dd21884"
nordvpn set technology nordlynx
nordvpn set killswitch off
nordvpn set autoconnect on
nordvpn connect Mexico
nordvpn status
```

The kill switch remains off so a VPN failure does not lock out SSH. Verify that Binance is
reachable before enabling the service:

```bash
curl --fail --silent --show-error https://api.binance.com/api/v3/ping
curl --fail --silent --show-error https://fapi.binance.com/fapi/v1/ping
```

## Collector service

Create `/etc/systemd/system/market-observatory.service`:

```ini
[Unit]
Description=Bitcoin Market Observatory collector
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=pi
WorkingDirectory=/mnt/ssd/trading-app
Environment=CONFIG_PATH=/mnt/ssd/trading-app/backend/config.toml
Environment=TRADING_DATA_DIR=/mnt/ssd/market-data
ExecStart=/mnt/ssd/trading-app/target/release-pi/backend
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
```

Enable it and inspect its health:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now market-observatory
sudo systemctl status market-observatory
sudo journalctl -u market-observatory -f

curl --fail http://127.0.0.1:3000/health
curl --fail http://127.0.0.1:3000/api/status
```

## Static dashboard

Serve `/mnt/ssd/trading-app/frontend/build` with nginx. The browser connects to WebSocket port
`3001` on the same host unless `VITE_WS_URL` was supplied during the frontend build. If the
dashboard is exposed beyond the trusted LAN, terminate TLS and proxy both the API and WebSocket
through the same authenticated ingress.

## Updating

```bash
cd /mnt/ssd/trading-app
git pull --ff-only
cargo test --workspace --all-features --locked
cargo build --profile release-pi -p backend

cd frontend
npm ci
npm run lint
npm test
npm run build

sudo systemctl restart market-observatory
sudo systemctl status market-observatory
```

Do not delete `/mnt/ssd/market-data` during an application update. Data retention should be an
explicit operational decision, separate from deployment.
