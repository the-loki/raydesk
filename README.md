<p align="center">
  <img src="web/logo.svg" width="88" alt="">
</p>

<h1 align="center">Raydesk</h1>

<p align="center">
  Control Linux and Windows computers from a desktop app or a browser,<br>
  through a server of your own.
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/the-loki/raydesk/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/the-loki/raydesk?color=141416&label=release"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-141416"></a>
  <img alt="Linux and Windows" src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-141416">
</p>

<p align="center">
  <a href="https://github.com/the-loki/raydesk/releases/latest">Download</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#platforms">Platforms</a> ·
  <a href="#security">Security</a> ·
  <a href="#documentation">Documentation</a>
</p>

![Raydesk on KDE Plasma, controlling another Plasma desktop. The session menu is open beside the floating button, and a line at the top shows delay, frame rate and bitrate.](docs/images/session.webp)

## Highlights

- **No account needed.** Every computer has a number. Its number and its password are enough to connect.
- **One click to your own computers.** Sign in, add them once, and open them from anywhere without a password.
- **Nothing to install for the other side.** Chromium and Firefox control a computer too, also on a phone.
- **Direct and encrypted.** Both ends connect directly whenever the network allows it. Otherwise the relay in the server passes on packets that it cannot read.
- **Fast.** Hardware encoding with NVENC and VA-API, software encoding everywhere else, and up to 120 frames per second.
- **One clipboard.** Copy text, pictures or files on one computer and paste them on the other. Drop files on the picture to send them.
- **One small server.** A single program brings the web page, the accounts and the relay. Its data is one SQLite file.
- **No telemetry.** Raydesk talks to your server and to the computers you connect to, and to nobody else.

![The main window on KDE Plasma: this computer with its switch, number and password on the left, the other computers on the right.](docs/images/home.webp)

## Getting started

### 1. Run a server

To try Raydesk, install the `raydesk-server` package from the [releases](https://github.com/the-loki/raydesk/releases/latest) and start it:

```sh
raydesk-server
```

Then open <http://localhost:9120>. The server only listens on this computer and keeps its data in `raydesk.db` in the current folder.

For other computers in a network that you trust, give it an address and a key of your choice:

```sh
RAYDESK_LISTEN=192.0.2.10:9120 RAYDESK_SERVER_KEY=choose-a-long-key raydesk-server
```

On the internet, run it with Docker Compose, which also sets up HTTPS. You need a domain and a public IPv4 address, and the ports 80, 443 and 3478 over TCP and 443 and 3478 over UDP:

```sh
git clone https://github.com/the-loki/raydesk.git && cd raydesk
deploy/build.sh
deploy/init.sh desk.example.com 203.0.113.5
cd deploy && docker compose up -d --no-build
```

`deploy/.env` now contains the server key, which everyone who uses this server has to enter once.

### 2. Install the app

| System | Install |
| --- | --- |
| Arch Linux | `sudo pacman -U ./raydesk-*.pkg.tar.zst` |
| Debian 12 and 13 | `sudo apt install ./raydesk_*.deb` |
| Windows x86-64 | Unpack the zip file and start `raydesk.exe`. It is not signed, so SmartScreen asks first. |

Every release comes with `SHA256SUMS` and a build attestation: `gh attestation verify FILE --repo the-loki/raydesk`.

### 3. Connect

1. Start Raydesk on the computer that you want to control, enter the address of the server, and turn on **Share this computer**.
2. Press **Copy and send** and pass on the text. It contains the number, the password and a link.
3. On the other side, open the link in a browser, or paste the whole text into Raydesk.

To reach your own computers without a password, sign in on each of them and choose **Add a computer**.

A computer without a window for Raydesk shares itself from the terminal:

```sh
raydesk run --server https://desk.example.com
```

If the server has a key, put it into `~/.config/raydesk/settings.json` first: `{"key": "the-server-key"}`.

![Another computer, controlled in a browser on KDE Plasma.](docs/images/browser.webp)

## Platforms

| | Control | Be controlled |
| --- | --- | --- |
| Linux, X11 | Yes | Yes. Tested with Xfce and MATE. |
| Linux, Wayland | Yes | GNOME and KDE Plasma through the desktop portal, Sway through wlroots. |
| Windows x86-64 | Experimental | Experimental. Releases are built, scanned and started, but nobody has tried them on a real desktop yet. |
| Chromium, Firefox | Yes, on computers and phones | – |

Sound, the login screen and elevated windows of Windows (UAC) are not supported. A shared computer needs someone to be signed in to its desktop.

## Security

- The shared computer checks the password itself. The server passes it on and does not store it.
- The random password changes every 24 hours, or after each use if you prefer that. A permanent password is off until you choose one. After five wrong tries, the computer takes no password for a minute.
- The desktop app encrypts picture, input and files end to end with X25519 and ChaCha20-Poly1305. The browser uses WebRTC.
- The server introduces both ends to each other and delivers the web page, so its administrator has to be someone you trust. Use HTTPS outside of a trusted network.

Only connect to computers that you may operate. Whoever connects can use the desktop, the clipboard and the files in its inbox. [Permissions and where data goes](docs/trust.md) has the details, and the [security review](docs/security-review.md) lists what was checked and what is still open.

## Performance

With 1080p at 60 frames per second and NVENC, a key press showed on the controlling screen after 5.3 ms (median, 95th percentile 11.9 ms) in the desktop app, and after 22.4 ms in Chromium. Both ends ran on one machine, so the time of a network and of a real monitor comes on top. The numbers are from version 0.1.0. See [how they were measured](docs/performance.md).

## Documentation

The documents are in Chinese.

- [Guide](docs/start.md): connecting, passwords, clipboard and files, picture settings, terminal
- [Running a server](docs/deploy.md): Docker Compose, reverse proxies, environment variables, backups
- [Permissions and where data goes](docs/trust.md) and the [security review](docs/security-review.md)
- [Performance](docs/performance.md) and [how to repeat the tests](docs/validation.md)
- [Glossary](GLOSSARY.md) and design decisions: [access](docs/adr/0001-session-boundary.md), [media](docs/adr/0002-media.md), [packet loss](docs/adr/0003-repair.md), [relay](docs/adr/0004-embedded-relay.md)

## Building from source

Everything builds and runs in containers, so Docker is all you need:

```sh
./dev image                # the image with all tools
./dev cargo build --release --locked --workspace
./dev tests/linux.sh       # the test suite
deploy/packages.sh 13      # packages: 12 and 13 for Debian, arch, windows
```

| Crate | |
| --- | --- |
| `crates/client` | Capture, encoding, transport, clipboard and files |
| `crates/desktop` | The `raydesk` program, with [GPUI](https://www.gpui.rs) |
| `crates/server` | The `raydesk-server` program, with the page from `web/` |
| `crates/shared` | What both of them exchange |

## License

[MIT](LICENSE). The typeface is [Aileron](https://dotcolon.net/fonts/aileron/), which its author released under CC0 1.0. Packages include the licenses of all other components.
