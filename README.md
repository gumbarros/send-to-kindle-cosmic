# Send to Kindle for COSMIC

<img src="assets/io.github.gumbarros.SendToKindle.svg" width="96" alt="Send to Kindle icon">

An unofficial Rust and libcosmic desktop app for sending personal documents to Kindle devices over Wi-Fi. Add files with the picker, drag them into the app, or open them from your file manager. Edit each document’s title and author, select the devices, and choose whether to keep a copy in your Kindle library.

## Install on Pop!_OS 26.04

Download the `amd64` Debian package from [GitHub Releases](https://github.com/gumbarros/send-to-kindle-cosmic/releases) and install it with APT.

```sh
sudo apt install ./send-to-kindle-cosmic_0.1.0_amd64.deb
```

Open **Send to Kindle for COSMIC** from the app launcher, or choose it in the file manager’s **Open With** menu. If another app or a debug build handles Kindle sign-in links, use the following command to select the installed app for your user.

```sh
xdg-mime default io.github.gumbarros.SendToKindle.desktop x-scheme-handler/sendtokindle
```

## Build and run

Use Rust 1.93 or later, a C toolchain, Make, Perl, and pkg-config. The app uses the COSMIC Wayland session, an XDG file chooser portal, a session D-Bus, a Secret Service provider and its `secret-tool` client, and `xdg-open`.

```sh
cargo run --locked -- /path/to/document.epub
```

To install the app and make it available in your file manager’s **Open With** menu, ensure `~/.local/bin` is on your desktop session’s PATH.

```sh
cargo build --release --locked
install -Dm755 target/release/send-to-kindle-cosmic ~/.local/bin/send-to-kindle-cosmic
install -Dm644 io.github.gumbarros.SendToKindle.desktop \
  ~/.local/share/applications/io.github.gumbarros.SendToKindle.desktop
install -Dm644 assets/io.github.gumbarros.SendToKindle.svg \
  ~/.local/share/icons/hicolor/scalable/apps/io.github.gumbarros.SendToKindle.svg
xdg-mime default io.github.gumbarros.SendToKindle.desktop x-scheme-handler/sendtokindle
```

## Debug sign-in

Build the app, then opt in to making the debug binary your current user's default for `sendtokindle://` links. Close any running release instance before launching the debug build.

```sh
cargo build --locked
python3 scripts/register-debug-handler.py
cargo run --locked
```

For an IDE or a custom Cargo target directory, pass the executable's path to the script. To switch back to the installed release, run the `xdg-mime default` command above.

The Debian package installs the release launcher under `/usr/share/applications`. The browser may ask before opening the app.

## Build a package and publish a release

Build on Pop!_OS or Ubuntu 26.04 with `dpkg-dev` and `desktop-file-utils` installed.

```sh
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release --locked
scripts/build-deb.sh target/release/send-to-kindle-cosmic 0.1.0 dist
```

Update the version in `Cargo.toml` and commit the refreshed `Cargo.lock` before tagging. Publish a GitHub release with a tag matching the Cargo version, such as `v0.1.0`. GitHub Actions builds and tests the tagged source on Ubuntu 26.04 and attaches the `amd64` package to the published release. Builds on `main` and pull requests also make the package available as a workflow artifact.

## Sign in and send

1. Click **Sign in to Amazon** and complete sign-in in the browser.
2. If the browser asks, allow it to open **Send to Kindle**. The open app receives the sign-in result automatically.
3. Select one or more devices, then send the queued documents.

Amazon receives the selected files and their delivery settings. The registered device credential is stored in your Linux keyring. **Disconnect** requests remote deregistration before clearing the credential.

An accepted submission means Amazon acknowledged the request. Check your device or library for the document. If a submission’s outcome is unknown, check for the document before retrying to avoid duplicates.

The app uses Amazon’s undocumented Kindle Docs service. Live sign-in, delivery, archiving and deregistration still need verification on a test account. The Rust delivery adapter was written against the protocol documented by [Max Johnson’s MIT-licensed stkclient 0.3.0](https://github.com/maxdjohnson/stkclient/tree/2bce04306ea95a04b459386129e6e00ac024227e).

The app icon uses the palette and circular frame from [CosmicZap](https://github.com/gumbarros/CosmicZap), distributed under the [MIT license](LICENSE-cosmiczap.txt).
