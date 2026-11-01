# Raspberry Pi deployment

This deployment runs the Rust collector continuously and serves the compiled dashboard from the
same process. It retains the cumulative indicator checkpoint and each completed aggregate minute
in the active weekly session, so a browser connecting later receives the history collected while
it was closed.

## Hardware

- Raspberry Pi 5 with at least 4 GB RAM is recommended.
- Raspberry Pi 4 with 4 GB or 8 GB RAM should also be suitable, although compiling is slower.
- Use 64-bit Raspberry Pi OS Lite.
- Prefer wired Ethernet and an externally powered SSD or NVMe drive for continuous operation.
- Use active cooling on a Pi 5.

The running service is much lighter than the release build. The installer automatically limits
Rust compilation to one job on boards with less than 3 GB RAM.

An attached 512 GB drive is storage, not working memory. Check the two independently with:

```bash
free -h
lsblk -o NAME,SIZE,FSTYPE,MOUNTPOINTS
```

## Install

Install Rust 1.88 or newer, Node.js 22.13+ or 24+, a C/C++ build toolchain, `npm`, and `git`. Then copy
or clone this repository onto the Pi. From its root, run:

```bash
./scripts/install-raspberry-pi.sh /mnt/market-data
sudo loginctl enable-linger "$USER"
```

Replace `/mnt/market-data` with a directory on the SSD. If the argument is omitted, data goes in
the repository's `trade_data/` directory. The installer builds both applications, installs a user
systemd service, and starts it.

Open `http://<pi-hostname>.local:3000/` from another computer on the same LAN. The API uses port
3000, WebSocket updates use 3001, and Prometheus metrics use 9090. If a firewall is enabled, allow
those ports only from the trusted LAN.

This profile deliberately uses unencrypted HTTP on the private LAN. Do not port-forward it or
expose it directly to the internet. Use a VPN such as WireGuard/Tailscale or a TLS reverse proxy for
remote access.

## Operate it

```bash
journalctl --user -u bitcoin-market-observatory -f
systemctl --user status bitcoin-market-observatory
systemctl --user restart bitcoin-market-observatory
systemctl --user stop bitcoin-market-observatory
```

For a routine update, pull the reviewed repository state and rerun the installer:

```bash
cd ~/trading-app
git status --short
git pull --ff-only
CARGO_BUILD_JOBS=1 ./scripts/install-raspberry-pi.sh /mnt/market-data
systemctl --user status bitcoin-market-observatory --no-pager
```

The installer rebuilds the dashboard and backend and restarts/enables the same service definition.
It uses the repository lockfiles but does not upgrade Rust, Node.js, or npm; maintain those build
tools separately when required.

## Storage behavior

The Pi profile sets `persist_raw_trades = false`. Live trades from all configured exchanges still
feed aggregate spot CVD, perpetual CVD, and open interest for the selected chart in memory.
Rolling bands, anchored VWAPs, and the CVD z-score background are calculated in the frontend
from minute inputs; see the [indicator definitions](../../docs/indicators.md). The
completed aggregate minute rows and current cumulative checkpoint remain durable across restarts.

This compact mode avoids the large write rate and storage growth caused by retaining every Binance
trade. It also disables Binance's raw daily archive reconciliation. Historical minute inputs can be reconstructed from public exchange/archive sources for the
selected chart, subject to coverage and sampling limits; see
[historical availability](../../docs/indicators.md#historical-availability). Collection pauses when
no chart is selected.

The raw `/api/trades/*` archive will be empty in compact mode. That does not affect dashboard
candles or aggregate indicator history, which use the separate minute-history files.

Set `persist_raw_trades = true` in `config.toml` only if the raw Binance trade API/archive is needed.
Monitor drive use with `du -sh /mnt/market-data`. Use an SSD rather than a microSD card in that mode.
