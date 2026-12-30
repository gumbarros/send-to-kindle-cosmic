<p align="center">
  <img src="assets/io.github.gumbarros.SendToKindle.svg" alt="Send to Kindle icon" width="88" height="88">
</p>

<h1 align="center">Send to Kindle for COSMIC</h1>

<p align="center">An unofficial <a href="https://github.com/pop-os/libcosmic">libcosmic</a> app for sending personal documents to Kindle over Wi-Fi.</p>

<img src="docs/screenshot.png" alt="Send to Kindle for COSMIC showing two sample documents in the queue">

## Install

Download the `amd64` package for Pop!_OS 26.04 from [GitHub Releases](https://github.com/gumbarros/send-to-kindle-cosmic/releases) and install it.

```sh
sudo apt install ./send-to-kindle-cosmic_0.1.0_amd64.deb
```

## Send a document

1. Open the app and click **Sign in to Amazon**. Finish in your browser and allow it to reopen the app.
2. Add files with the picker, drag and drop, or use **Open With** in your file manager. Edit titles and authors as needed.
3. Select your Kindle devices, choose whether to keep a copy in your Kindle library, and send.

If another app opens the sign-in link, run `xdg-mime default io.github.gumbarros.SendToKindle.desktop x-scheme-handler/sendtokindle`.

The app uses Amazon’s undocumented Kindle Docs service. Live sign-in, delivery, archiving, and deregistration still need verification on a test account. The app stores its registered device credential in your Linux keyring.

## Build from source

On Pop!_OS or Ubuntu 26.04, install the build dependencies and use [rustup](https://rustup.rs/) to pick up the pinned toolchain.

```sh
sudo apt install build-essential cmake perl pkg-config libxkbcommon-dev libwayland-dev
cargo run --locked -- /path/to/document.epub
```

For sign-in from a debug build, run `cargo build --locked` and `python3 scripts/register-debug-handler.py` before launching it. Close any installed instance first.

GitHub Actions attaches the Debian package when you publish a release with a tag matching the Cargo version, such as `v0.1.0`.

## Credits

- Delivery protocol based on Max Johnson’s [stkclient 0.3.0](https://github.com/maxdjohnson/stkclient/tree/2bce04306ea95a04b459386129e6e00ac024227e).
- Icon palette and circular frame from [CosmicZap](https://github.com/gumbarros/CosmicZap).

[Third-party license notices](THIRD-PARTY-NOTICES.txt).
