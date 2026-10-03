# Complete Raspberry Pi setup

This guide configures a Raspberry Pi 4 as an always-on Bitcoin Market Observatory collector without
a monitor or keyboard. The examples assume these values from the Raspberry Pi Imager setup:

- Hostname: `trading-pi`
- Pi username: `thoalst`
- Repository: `https://github.com/tannerhoalst/trading-app.git`

Commands marked **on your computer** run on the regular desktop or laptop. Commands marked **on the
Pi** run after connecting through SSH.

## Hardware reference

The always-on collector uses this hardware:

- Raspberry Pi 4 Model B (2019), quad-core 64-bit, Wi-Fi/Bluetooth, 4 GB RAM
- GeeekPi X862 V2.0 M.2 NGFF SATA expansion board, Key-B 2280, connected over USB 3.1
- TEAMGROUP MS30 512 GB M.2 2280 SATA III SSD, model `TM8PS7512G0C101`
- SSD specifications: 3D NAND TLC with SLC cache, rated up to 530 MB/s read and 430 MB/s write

Raspberry Pi OS runs from the microSD card. The SSD appears as `/dev/sda1` and is mounted at
`/mnt/market-data` for the observatory's persistent indicator history and checkpoints.

## 1. Connect to the Pi from your computer

NordVPN on the computer must permit local-network traffic. If `trading-pi.local` does not resolve
while NordVPN is connected, run this on your computer:

```bash
nordvpn set lan-discovery enable
```

Connect using the password created in Raspberry Pi Imager. No SSH key is required:

```bash
ssh thoalst@trading-pi.local
```

These commands should confirm that this is the expected 64-bit Pi:

```bash
hostname
uname -m
free -h
lsblk -o NAME,SIZE,FSTYPE,MOUNTPOINTS,MODEL
```

The architecture should be `aarch64`. The storage containing `/` is where data will be written when
the project installer is run without a data-directory argument.

## 2. Prepare and mount the 512 GB data drive

First confirm that `/dev/sda1` is the approximately 477 GB ext4 partition shown by `lsblk`. These
commands mount it at `/mnt/market-data`, give the Pi user ownership, and display its capacity and
filesystem UUID:

```bash
sudo mkdir -p /mnt/market-data
sudo mount /dev/sda1 /mnt/market-data
sudo chown "$USER":"$USER" /mnt/market-data
df -h /mnt/market-data
sudo blkid /dev/sda1
```

Make the mount survive reboots. Back up `fstab`, read the drive UUID, and add the mount only if it is
not already configured:

```bash
sudo cp /etc/fstab /etc/fstab.backup
SSD_UUID="$(sudo blkid -s UUID -o value /dev/sda1)"
grep -qF "UUID=$SSD_UUID /mnt/market-data " /etc/fstab || printf 'UUID=%s /mnt/market-data ext4 defaults,nofail,x-systemd.device-timeout=10 0 2\n' "$SSD_UUID" | sudo tee -a /etc/fstab
sudo mount -a
findmnt /mnt/market-data
```

`findmnt` should show `/dev/sda1` mounted at `/mnt/market-data`. Do not continue if `sudo mount -a`
reports an error; restore the backup with `sudo cp /etc/fstab.backup /etc/fstab` and check the UUID.

## 3. Update Raspberry Pi OS

Run on the Pi:

```bash
sudo apt update
sudo apt full-upgrade -y
sudo apt install -y build-essential pkg-config libssl-dev ca-certificates curl git
sudo reboot
```

The SSH session closes during reboot. Wait approximately two minutes, then reconnect from the
computer:

```bash
ssh thoalst@trading-pi.local
```

## 4. Clone the private GitHub repository without an SSH key

GitHub does not accept an account password for private Git operations over HTTPS. Create a
fine-grained personal access token following the
[official GitHub instructions](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens):

1. Open [Fine-grained personal access tokens](https://github.com/settings/personal-access-tokens).
2. Name it `trading-pi` and choose an expiration period.
3. Select `tannerhoalst` as the resource owner.
4. Under repository access, select only `trading-app`.
5. Under repository permissions, give **Contents** read-only access.
6. Generate the token and copy it. GitHub displays it only once.

Run this on the Pi:

```bash
git config --global credential.helper store
git clone https://github.com/tannerhoalst/trading-app.git ~/trading-app
chmod 600 ~/.git-credentials
cd ~/trading-app
git branch --show-current
git log -1 --oneline
```

Git asks for these credentials:

```text
Username for 'https://github.com': tannerhoalst
Password for 'https://tannerhoalst@github.com': [GITHUB TOKEN HERE]
```

At the password prompt, paste the fine-grained GitHub token—not the Raspberry Pi password or GitHub
account password. The token is not displayed while being pasted. Do not place the token directly in
the clone URL because Git would save that URL in the repository configuration. Git's credential
helper saves it in `~/.git-credentials`, so later pulls do not prompt again.

The credential file is readable only by the Pi user but is not encrypted. This is an acceptable
tradeoff only for the dedicated Pi and the repository-scoped read-only token used here.

## 5. Install Rust

Install the current stable Rust toolchain using the
[official Rust installer](https://rust-lang.org/tools/install/):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustup update stable
rustc --version
cargo --version
```

The installer selects Rust's current stable toolchain, and `rustup update stable` also brings an
existing installation up to date when these commands are run again. The project requires Rust 1.85
or newer.

## 6. Install the latest Node.js 22 and compatible npm

Install NVM using its [official installation script](https://github.com/nvm-sh/nvm), then install
the newest Node.js 22 release and the newest npm version that supports it:

```bash
curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.7/install.sh | bash
export NVM_DIR="$HOME/.nvm"
source "$NVM_DIR/nvm.sh"
nvm install --latest-npm 22
nvm alias default 22
nvm --version
node --version
npm --version
```

The `--latest-npm` option prevents the bundled, older npm version from being left in place. An npm
update notice is informational rather than an installation failure; rerun `nvm install-latest-npm`
if a newer compatible npm release becomes available later.

## 7. Install and configure NordVPN

NordVPN officially supports Raspberry Pi OS. Install its command-line client using the
[official Linux installation command](https://support.nordvpn.com/hc/en-us/articles/20196094470929-How-to-install-the-NordVPN-app-on-Linux-distributions):

```bash
sh <(curl -sSf https://downloads.nordcdn.com/apps/linux/install.sh)
sudo usermod -aG nordvpn "$USER"
sudo reboot
```

Reconnect from the computer after the reboot:

```bash
ssh thoalst@trading-pi.local
```

Generate a token from the
[Nord Account access-token dashboard](https://my.nordaccount.com/dashboard/nordvpn/access-tokens/).
Choose **Create a token that will not expire**, not the temporary 30-day option. NordVPN recommends
enabling multi-factor authentication on the account when using a non-expiring token.
Then run this command by itself on the Pi:

```bash
read -rsp "NordVPN token: " NORD_TOKEN; echo
```

The terminal displays this prompt:

```text
NordVPN token: [PASTE NORDVPN TOKEN HERE]
```

Paste the generated token at that prompt and press Enter. The pasted token will not appear on the
screen. After the prompt finishes, run:

```bash
nordvpn login --token "$NORD_TOKEN"
unset NORD_TOKEN
```

The first command logs NordVPN in. The second removes only the short-lived `NORD_TOKEN` shell
variable; it does not revoke the Nord Account token or log the Pi out. The NordVPN login persists
across reboots, and auto-connect is enabled below.

Do not run `nordvpn logout`, because NordVPN invalidates the token when logging out. If a deliberate
logout is ever necessary and the token must remain reusable, run `nordvpn logout --persist-token`.

Enable LAN access **before connecting the VPN**. This is what keeps SSH and the dashboard reachable
from the home network:

```bash
nordvpn set technology nordlynx
nordvpn set lan-discovery enable
nordvpn set autoconnect on Mexico
nordvpn connect Mexico
nordvpn status
nordvpn settings
```

Both the immediate connection and automatic connections after future reboots are restricted to
NordVPN servers in Mexico.

Do not enable NordVPN's Kill Switch until SSH, dashboard access, and automatic reconnection have
all been tested. A misconfigured Kill Switch can make remote troubleshooting harder.

## 8. Build and install the observatory

Run on the Pi:

```bash
cd ~/trading-app
source "$HOME/.cargo/env"
export NVM_DIR="$HOME/.nvm"
source "$NVM_DIR/nvm.sh"
CARGO_BUILD_JOBS=1 ./scripts/install-raspberry-pi.sh /mnt/market-data
sudo loginctl enable-linger "$USER"
```

The first release build can take a while on a Raspberry Pi 4. `CARGO_BUILD_JOBS=1` keeps compilation
within the 4 GB memory budget. The installed service runs independently of Rust, Node.js, and the
SSH session after the build completes.

The installer deliberately uses the exact frontend and Rust dependency versions recorded in the
repository lockfiles. This keeps deployments reproducible instead of automatically accepting
unreviewed dependency upgrades. Pulling a repository update also pulls any dependency updates that
have been tested and committed to those lockfiles.

Data is stored on the 512 GB drive at `/mnt/market-data`. The compact Pi profile keeps cumulative
indicator checkpoints and completed aggregate minutes without retaining the much larger raw Binance
trade archive.

## 9. Verify everything

Run on the Pi:

```bash
systemctl --user status bitcoin-market-observatory --no-pager
journalctl --user -u bitcoin-market-observatory -n 100 --no-pager
curl --fail http://127.0.0.1:3000/api/status
curl --fail --silent http://127.0.0.1:9090/metrics | sed -n '1,10p'
nordvpn status
```

From the computer, open:

```text
http://trading-pi.local:3000/
```

The service uses these private-LAN ports:

- `3000`: dashboard and API
- `3001`: live WebSocket data
- `9090`: Prometheus metrics

Do not forward these ports from the internet. Use the VPN or another authenticated private-network
solution for remote access.

## 10. Pull and deploy future updates

From the computer:

```bash
ssh thoalst@trading-pi.local
```

Then run on the Pi:

```bash
cd ~/trading-app
git status --short
git pull --ff-only
CARGO_BUILD_JOBS=1 ./scripts/install-raspberry-pi.sh /mnt/market-data
systemctl --user status bitcoin-market-observatory --no-pager
```

The installer verifies that `cargo` and `npm` are available, installs the exact frontend dependencies
from `package-lock.json`, performs a locked Rust release build, updates the systemd service, and
restarts it. It does not change the installed Rust, Node.js, or npm versions. Git uses the saved
read-only credential for future pulls and prompts again only if the token expires or is revoked.

### Automatic dependency maintenance

The repository includes Dependabot configuration for the frontend (npm), backend (Cargo), and
GitHub Actions. Once these files are pushed to `main`, Dependabot checks npm and Cargo daily and
Actions weekly, proposing manifest and lockfile updates as pull requests. Security update PRs also
require enabling Dependabot security updates in GitHub settings.

Compatible npm/Cargo patch and minor updates can merge automatically **after** the required checks
pass. Major upgrades, pre-1.0 minor upgrades, unknown update types, GitHub Actions changes, and
changes outside dependency manifests/lockfiles remain manual. CI runs both projects' tests and
build checks; `dependency-audit` checks the entire frontend lockfile (including build tools) for high
or critical advisories on every PR, on pushes to `main`, and daily. This audit does not scan the Pi's
operating system or replace Rust's Dependabot alerts.

Before setup, check repository visibility and the owner's GitHub plan. Native auto-merge and
branch rulesets are available for public repositories on GitHub Free. For a private repository,
they require GitHub Pro for a personal account, or GitHub Team/Enterprise for an organization.
On GitHub Free with a private repository, Dependabot PRs and CI can still run, but this workflow
will not auto-merge them. Keep merging manually unless you choose a plan that supports these features.
See [GitHub's auto-merge availability](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-auto-merge-for-pull-requests-in-your-repository).

If **Allow auto-merge** is disabled, open **Why is this option disabled?** and read the specific
reason before changing settings. Confirm that your account has sufficient repository permissions.
If the control remains stuck on **Loading**, reload the page or try a private browser window to
check whether the settings page failed to load. A ruleset cannot remove a GitHub plan restriction.

One-time setup on GitHub after pushing these files:

1. Open [repository settings](https://github.com/tannerhoalst/trading-app/settings).
   Under **Advanced Security**, enable **Dependency graph**, **Dependabot alerts**, and
   **Dependabot security updates** where available.
2. Under **General → Pull Requests**, enable **Allow auto-merge** and **Allow squash merging**.
3. Under **Rules → Rulesets**, create an **active branch ruleset** targeting `main`.
   Enable **Require status checks to pass**, add `backend`, `frontend`, and `dependency-audit`,
   and select **Require branches to be up to date before merging**. Select GitHub Actions as the
   check source where offered. Keep the bypass list empty. Let the workflows run once if the
   check names are not yet offered by the settings UI.
4. If adding a pull-request requirement, leave required approvals at zero for unattended
   compatible dependency merges. Higher review requirements still apply and will pause auto-merge.
5. For an existing Dependabot PR, close/reopen it or ask Dependabot to rebase it to rerun the
   auto-merge workflow after setup.

The auto-merge workflow checks that the active ruleset requires all three checks before enabling
GitHub's auto-merge for a PR. Without those rules or repository auto-merge settings, it leaves
updates for review. It does not check out or execute PR code with its write token, does not approve
PRs, and does not bypass branch rules. Classic branch protection alone is not recognized by this
workflow; use the branch ruleset above. GitHub plan restrictions can affect ruleset availability;
if unavailable, update PRs and CI still work, with manual merging.

The Pi still receives merged fixes through the pull-and-install commands in section 10. This keeps
collector restarts under your control. Do not run `npm audit fix --force` in the Pi installer:
major dependency upgrades may require configuration or code changes. The installer continues to
use the tested lockfiles from Git. Raspberry Pi OS updates are managed separately through `apt`.

The October 2026 npm warnings were removed by updating `brace-expansion` and migrating the
frontend from Tailwind 3 to Tailwind 4's Vite integration. The local npm audit reported zero
vulnerabilities after this change. Tailwind 4 targets modern browsers (Safari 16.4+, Chrome 111+,
Firefox 128+); use a current browser for the dashboard.

References: [Dependabot security updates](https://docs.github.com/en/code-security/how-tos/secure-your-supply-chain/secure-your-dependencies/configure-security-updates),
[Dependabot auto-merge](https://github.com/dependabot/fetch-metadata#enabling-auto-merge),
[Tailwind upgrade guide](https://tailwindcss.com/docs/upgrade-guide).

## 11. Delete corrupted collected data

If collected data is known to be corrupted and a completely fresh indicator history is preferred,
run this command on the Pi:

```bash
mountpoint -q /mnt/market-data && systemctl --user stop bitcoin-market-observatory && find /mnt/market-data -mindepth 1 -delete && systemctl --user start bitcoin-market-observatory
```

This permanently deletes everything inside `/mnt/market-data`, including all historical aggregate
minutes and cumulative indicator checkpoints, while retaining the mounted data directory itself.
The collector restarts immediately and begins building a fresh history. This operation cannot be
undone unless the data was backed up separately.

Confirm that the fresh collector is running:

```bash
systemctl --user is-active bitcoin-market-observatory
curl --fail http://127.0.0.1:3000/api/status
```

## Troubleshooting

### Follow live service logs

```bash
journalctl --user -u bitcoin-market-observatory -f
```

## Four-exchange indicator update

The aggregate collectors use Binance, Bybit, OKX, and Hyperliquid. Liquidations use Binance,
Bybit, and OKX; Hyperliquid liquidations are excluded from the totals. See
[exchange coverage and indicator definitions](docs/indicators.md).

After the updated code is available in the repository, pull it on the Pi and rerun the installer
with `/mnt/market-data` as shown above. This builds both dashboard and backend and restarts the
service. Reload browser tabs afterward because the WebSocket protocol changed.

This release starts fresh aggregate CVD/band checkpoints and minute history to exclude the old
exchange set and volume-based weighting. Funding and aggregate price/bands now use each
minute's fresh exchange open interest; CVD, liquidations, and total OI remain sums. Older files remain on the SSD, and Binance price history remains available. New
aggregate observations persist across subsequent restarts.
