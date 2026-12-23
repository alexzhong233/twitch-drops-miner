<p align="center">
  <img src="frontend/src/assets/twitch-drops-miner-logo.svg" width="128" alt="Twitch Drops Miner logo">
</p>

<h1 align="center">Twitch Drops Miner</h1>

<p align="center">Mine timed Twitch Drops without streaming video or audio.</p>

> [!NOTE]
> **Fork (`alexzhong233/twitch-drops-miner`)**: Maintained fork of [ohne-b/twitch-drops-miner](https://github.com/ohne-b/twitch-drops-miner) keeping the lightweight Rust + React + Device-Code architecture (~20 MB RAM on ARM64) while integrating selected features from [rangermix/TwitchDropsMiner](https://github.com/rangermix/TwitchDropsMiner):
> - Simplified Chinese (`简体中文`) & English UI with automatic locale detection and manual switcher
> - Light / Dark / System theme switcher (`Settings → Appearance` & sidebar toggle) with theme-aware contrast
> - Server-persisted custom background image (`DATA_DIR`, up to 10 MiB upload or HTTPS URL) with frosted-glass panels, opacity, blur & fit controls
> - Multi-account live status indicators, quick activity filter reset, and route-level JS code splitting
> - Starred high-priority games with fast live probing and deadline-guarded preemption (`Settings → Mining`)
> - Discord Embed & Generic JSON Webhook notifications (`Settings → Notifications`)
> - Daily Mining Hours (local timezone schedule, including overnight ranges) & Timed Quick Pause (`10m` / `1h` / `Tomorrow` / `Manual`)
> - Prefer Followed Channels, Auto-Skip Banned Channels, & Sitewide Open Reward Campaigns
> - Exponential reconnect/playback backoff hardening for unstable proxy/network links
> - BuildKit-cached multi-arch Docker image (`linux/amd64`, `linux/arm64`): `ghcr.io/alexzhong233/twitch-drops-miner:latest` (version update checks continue tracking upstream `ohne-b/twitch-drops-miner`)

<p align="center">
  <a href="https://github.com/ohne-b/twitch-drops-miner?tab=License-1-ov-file"><img src="https://img.shields.io/badge/license-PolyForm_Noncommercial-9146ff" alt="License: PolyForm Noncommercial"></a>
</p>

![Drops Miner on desktop and mobile with account switching, reward progress, channels and queued campaigns](.github/assets/dashboard-mining.webp)

## Get started

Download the [desktop app](https://github.com/ohne-b/twitch-drops-miner/releases) or follow the
[Docker setup](https://github.com/ohne-b/twitch-drops-miner/wiki/Installation#docker).

See the [wiki](https://github.com/ohne-b/twitch-drops-miner/wiki) for setup, accounts,
Telegram, HTTPS and troubleshooting.

> [!NOTE]
> This is a personal project for use on your own hardware and home network. VPS/cloud
> hosting and services for other users aren't supported. Twitch changes can break compatibility.
> Not affiliated with Twitch in any way.

## Support and more projects

[See all my projects](https://ohne-b.github.io/)

<details>
<summary>Support Twitch Drops Miner with Monero (XMR)</summary>

![Donate with XMR on Monero](https://raw.githubusercontent.com/ohne-b/crosshair-rs/11638d439e4b44b76ffb50af5f5bc0bf87fcd95c/website/public/assets/donate-xmr-monero.svg)

`841qM7QZEutVqxLPwMf2iqPUoGxDVUWpKPQYETyqnRChTRfPFkkxL3vZCc38dvzZHZEkSUVV3hHfgAMtHcZcEKnPU4An1Eg`

</details>

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development, testing and review requirements.
Report bugs through [GitHub issues](https://github.com/ohne-b/twitch-drops-miner/issues)
with your version, installation method and redacted logs. Never share credentials or device codes.

> [!NOTE]
> English only for now, no translations needed.

## License and credits

[PolyForm Noncommercial 1.0.0](https://github.com/ohne-b/twitch-drops-miner?tab=License-1-ov-file), copyright 2026 ohne-b (OhneB).
This is source-available software for noncommercial use, with permission to modify and
redistribute under the license's terms. Keep the license and required notices with copies.
Previously published copies retain their original license terms. Third-party components
retain their own licenses.

Based on [rangermix/TwitchDropsMiner](https://github.com/rangermix/TwitchDropsMiner),
which builds on [DevilXD/TwitchDropsMiner](https://github.com/DevilXD/TwitchDropsMiner),
and their contributors. The full upstream MIT license is preserved in [NOTICE.md](NOTICE.md).
Campaign data comes from the [SunkwiBOT public catalog](https://github.com/SunkwiBOT/twitch-drops-api).
Bundled font and icon notices are in
[frontend/public/assets/licenses](frontend/public/assets/licenses).
