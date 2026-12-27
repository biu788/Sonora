<p align="center">
  <img src="assets/sonora.svg" width="96" height="96" alt="Sonora">
</p>

<h1 align="center">Sonora</h1>

<p align="center">
  <strong>Host your own voice server for game night.</strong><br>
  Portable Windows client and server · Rust + GPUI · No accounts
</p>

<p align="center">
  <a href="https://github.com/biu788/Sonora/releases/latest"><img src="https://img.shields.io/github/v/release/biu788/Sonora?label=release&color=526bea" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPLv3-108979" alt="AGPL-3.0-only"></a>
</p>

<p align="center"><a href="README.md">简体中文</a> · <strong>English</strong></p>

<p align="center">
  <a href="https://github.com/biu788/Sonora/releases/download/v0.8.3/Sonora.0.8.3.zip"><strong>Download client</strong></a> ·
  <a href="https://github.com/biu788/Sonora/releases/download/v0.8.3/Sonora.Server.0.8.3.zip"><strong>Download server</strong></a> ·
  <a href="docs/guide.md">Guide (Chinese)</a> ·
  <a href="https://github.com/biu788/Sonora/releases">Releases</a> ·
  <a href="https://github.com/biu788/Sonora/issues">Issues</a>
</p>

<p align="center">
  <img src="docs/images/dark.png" width="46%" alt="Two members in a voice channel in dark mode">
  &nbsp;
  <img src="docs/images/light.png" width="46%" alt="Voice settings in light mode">
</p>

## Your first call

The Windows x64 client and server come in separate ZIPs. Players only need the client. To host and join on the same PC, extract both archives to writable folders.

1. **Host a server.** Start `Sonora Server\Sonora Server.exe`. The tray icon opens the server menu. On first launch, Sonora generates `server.json` and `identity.json`. The server listens on UDP **2303** and allows 128 members by default.
2. **Create a channel.** On the host PC, open `Sonora\Sonora.exe` and enter `127.0.0.1`. Expand **Admin login** and paste the `admin_key` from `server.json`. Connect, select the server name and open **Info** to create a channel. Set a server password before making it reachable from the Internet.
3. **Invite friends.** Share the reachable server address and password, keeping the admin key private. On the same LAN, use the host's LAN IP. Each guest enters a nickname and clicks **Connect**.
4. **Join the same channel.** Everyone starts in a text-only waiting area. Double-click a channel, then hold <kbd>V</kbd> to talk. Double-click **Waiting area** to leave voice while staying connected.

> [!IMPORTANT]
> QUIC and TLS 1.3 encrypt transport between each client and the server. The server relays traffic and can access it. There is no end-to-end encryption. **The client stores messages you send and receive, including private chats, in plain text on your PC.**

## Features

- Choose push-to-talk, voice activation or an open mic. Pick input and output devices and monitor the microphone locally.
- Right-click a member to adjust their volume from 0% to 500%. The default is 100%. Use the mouse wheel for 1% steps.
- Drag channels to reorder them. Configure nested channels, passwords, limits and Opus bitrates of 16, 64, 128 or 192 kbps. New channels default to 64 kbps.
- Switch between server, channel and private chat tabs. Bookmark a server to reconnect at startup.
- Switch themes and crop custom PNG, JPEG, WebP or GIF avatars up to 5 MB. Animated GIFs retain their frame timing.

## Portable data

Data lives beside each executable. No database is required. The client closes to the tray by default.

- The client saves sent and received messages in daily plain-text files under `logs/YYYY-MM-DD.log`.
- `client.json` holds preferences, bookmarks, certificate pins and an identity ID. Saved credentials use Windows DPAPI. Enter them again after changing PCs or Windows accounts. IDs associate avatars with users and do not authenticate them.
- `server.json` contains plaintext passwords and the admin key. `identity.json` holds the server private key. Keep those files, `logs/` and `avatars/` private. Give guests a fresh release archive.

## Build from source

On Windows x64, install stable Rust (MSVC), Visual Studio C++ Build Tools, a Windows SDK with `fxc.exe`, CMake and Ninja. The client requires Direct3D 11. Open the **x64 Native Tools Command Prompt** for Visual Studio and run the following commands.

```bat
git clone https://github.com/biu788/Sonora.git
cd Sonora
cargo build --release --locked
```

Find `client.exe` and `server.exe` in `target/release/`. To create portable releases, run `cargo run --release --locked --example package` from the project root. The tool generates icons, runs tests, builds both applications, verifies the embedded notices and uses Windows’ built-in `tar.exe` to create `Sonora 0.8.3.zip` and `Sonora Server 0.8.3.zip`.

To prepare the next patch release, run `git fetch --tags` followed by `cargo dist`. This updates the version and documentation using the latest tag in the current release series, then builds both ZIPs. Repeating the command before tagging the release keeps the same version.

## Contributing

[Issues](https://github.com/biu788/Sonora/issues) and pull requests are welcome. Include your Windows and Sonora versions and steps to reproduce the issue. Remove IP addresses, keys and messages before sharing screenshots. Keep configuration files and raw logs private.

## License

© 2026 [biu788](https://github.com/biu788). Sonora is licensed under the [GNU Affero General Public License, version 3 only](LICENSE) (`AGPL-3.0-only`). Third-party components retain their own licenses. [View the source for this release](https://github.com/biu788/Sonora/tree/v0.8.3). To read the embedded notices, run `Sonora.exe --licenses | more` or `"Sonora Server.exe" --licenses | more` in Command Prompt from the respective folder.
