<p align="center">
  <img src="assets/banner.svg" alt="SpotiLyrics" width="100%">
</p>

<p align="center">
  <a href="README.md">简体中文</a> · <strong>English</strong>
</p>

## Introduction

**SpotiLyrics** follows the music playing on your device. Play a song in your usual music app to see word-by-word lyrics and translations in a separate window, or float the current line over your desktop. It runs on Windows, macOS, Linux and Android.

- **Follow the song.** Words light up as they are sung. Sustained notes glow, and three dots mark instrumental breaks. Scroll to browse without blur. After about 3.5 seconds, the view returns to the current line.
- **Control your player.** Click the cover to pause or resume. Click a line to jump to it. You can also pin a specific player. Seeking, skipping, shuffle and repeat depend on the controls it exposes.
- **Find lyrics.** Open LRC, LYS, LYL, YRC, QRC, KRC or TTML files. Search QQ Music, NetEase Cloud Music, Kugou, Musixmatch or LRCLIB. If the automatic match is wrong, choose another result and SpotiLyrics will remember it.
- **Customize the view.** Choose separate Latin and CJK fonts. Floating lyrics have a transparent background. Choose the text and outline colors, adjust the outline width and blur the view behind the window on supported systems.

SpotiLyrics controls playback through local media sessions. It works with **Spotify**, **NetEase Cloud Music**, **QQ Music** and other players that support system media controls.

You don’t need to sign in to Spotify in SpotiLyrics, and there’s no cloud playback. Online matching is enabled by default. It uses track information to find lyrics and load cover art.

## Installation

Choose the installer for your device on the project’s **[Releases](https://github.com/SanukiUra/SpotiLyrics/releases)** page. Packages are available for **Debian x64** (`.deb`), **Macs with Apple silicon** (`.dmg`), **Android arm64-v8a** (`.apk`) and **Windows x64** (`.exe`). For other operating systems or architectures, [build from source](#building).

[Usage and shortcuts](docs/usage.en.md) · [Platform details (中文)](docs/platform-traits.md) · [Test results (中文)](docs/spotilyrics-validation.md)

## Building

Use Rust 1.93 or a compatible toolchain. Run these commands in the project directory containing `Cargo.toml`. The first build downloads dependencies.

```sh
cargo run --locked -- --demo --offline
```

| Target | Requirements | Commands |
| --- | --- | --- |
| Linux x86_64 | C toolchain, pkg-config, Fontconfig, XKB, X11 / Wayland, Vulkan driver. Packaging also needs dpkg and binutils. | `bash tools/build-linux.sh`<br>`bash tools/package-linux.sh` |
| Windows x64 | MSVC, Windows SDK, Git Bash and [NSIS 3.10+](https://packages.msys2.org/packages/mingw-w64-ucrt-x86_64-nsis) with amd64-unicode support | `bash tools/build-windows.sh`<br>`bash tools/package-windows.sh` |
| macOS arm64 | Apple Silicon Mac with Xcode Command Line Tools | `bash tools/build-macos.sh` |
| Android arm64-v8a | Linux or macOS, JDK 17 or 21, Android SDK 35, Build Tools 35.0.0, NDK 27.2.12479018. Set `ANDROID_HOME`. | `rustup target add aarch64-linux-android`<br>`bash tools/build-android.sh --preview` |

Packages are written to `dist/`. Run the checks below or see the [GitHub Actions workflow](.github/workflows/spotilyrics.yml) for all four environments.

```sh
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --locked --all-features --all-targets -- -D warnings
```

## Demo

**Windows · Spotify desktop** with word-level highlighting in Korean and a Chinese translation

![SpotiLyrics running on Windows](assets/screens/windows.png)

<table>
  <tr>
    <td width="62%" align="center" valign="top">
      <strong>macOS · Apple Silicon</strong><br>
      <img src="assets/screens/macos.png" alt="Landscape lyrics on a Mac" width="100%"><br>
      <strong>Linux · Wayland</strong> · <a href="assets/screens/linux-portrait.png">Portrait view</a><br>
      <img src="assets/screens/linux.png" alt="Landscape lyrics on Linux" width="100%">
    </td>
    <td width="38%" align="center" valign="top">
      <strong>Android · Portrait</strong><br>
      <img src="assets/screens/android.png" alt="Synchronized lyrics with translation on an Android phone" width="100%">
    </td>
  </tr>
</table>

## License

Original contributions to SpotiLyrics are licensed under the [Apache License 2.0](LICENSE). Upstream copyrights and licenses are preserved for [lyric processing](licenses/LICENSE-Lyrics.txt), [background rendering](licenses/LICENSE-Backgrounds.txt) and the [OpenCC dictionaries](crates/spotilyrics-lyrics/data/opencc/NOTICE). Music, lyrics, cover art and trademarks shown in screenshots belong to their respective owners.
