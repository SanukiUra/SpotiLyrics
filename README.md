<p align="center">
  <img src="assets/banner.svg" alt="SpotiLyrics" width="100%">
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="README.en.md">English</a>
</p>

## 简介

**SpotiLyrics** 让歌词跟着本机播放器走。用你常用的音乐应用播放一首歌，就能在独立窗口里看逐字歌词和译文，也可以把当前一句悬浮在桌面上。支持 Windows、macOS、Linux 和 Android。

- **跟唱与浏览**　逐字高亮、长音光晕和间奏圆点跟随歌曲进度。滚动时所有歌词恢复清晰，停手约 3.5 秒后回到当前行。
- **本地播放控制**　点封面暂停或继续，点歌词跳到对应时间。可固定播放器，切歌、定位、随机和循环取决于播放器提供的能力。
- **歌词与翻译**　支持 LRC、LYS、LYL、YRC、QRC、KRC 和 TTML。可导入本地文件，或从 QQ 音乐、网易云音乐、酷狗音乐、Musixmatch 和 LRCLIB 匹配。选错时可手动搜索并记住结果。
- **外观**　西文与中日韩字体可分别设置。桌面歌词可选择模糊歌曲封面或窗口后方，并独立调节背景不透明度。窗口后方模糊受系统支持情况限制。

SpotiLyrics 通过本机媒体会话控制播放，可搭配 **Spotify**、**网易云音乐**、**QQ 音乐** 等支持系统媒体控制的播放器使用。

无需在 SpotiLyrics 内登录 Spotify，应用也不提供云端播放。在线匹配默认开启，会用曲目信息查询歌词并加载封面。

## 安装

从项目的 **[Releases](https://github.com/SanukiUra/SpotiLyrics/releases)** 选择与设备对应的安装包。目前提供 **Debian x64**（`.deb`）、**Apple Silicon Mac**（`.dmg`）、**Android arm64-v8a**（`.apk`）和 **Windows x64**（`.exe`）版本。其他操作系统或架构请[自行从源码构建](#构建)。

[使用指南与快捷键](docs/usage.md) · [平台支持](docs/platform-traits.md) · [测试记录](docs/spotilyrics-validation.md)

## 构建

使用 Rust 1.93 或兼容版本。在含有 `Cargo.toml` 的项目根目录执行。第一次构建需要下载依赖。

```sh
cargo run --locked -- --demo --offline
```

| 构建目标 | 前置条件 | 命令 |
| --- | --- | --- |
| Linux x86_64 | C 工具链、pkg-config、Fontconfig、XKB、X11 / Wayland、Vulkan 驱动。生成 DEB 还需 dpkg 和 binutils。 | `bash tools/build-linux.sh`<br>`bash tools/package-linux.sh` |
| Windows x64 | MSVC、Windows SDK、Git Bash 和支持 amd64-unicode 的 [NSIS 3.10+](https://packages.msys2.org/packages/mingw-w64-ucrt-x86_64-nsis) | `bash tools/build-windows.sh`<br>`bash tools/package-windows.sh` |
| macOS arm64 | Apple Silicon Mac、Xcode 命令行工具 | `bash tools/build-macos.sh` |
| Android arm64-v8a | Linux 或 macOS、JDK 17 或 21、Android SDK 35、Build Tools 35.0.0、NDK 27.2.12479018。设置 `ANDROID_HOME`。 | `rustup target add aarch64-linux-android`<br>`bash tools/build-android.sh --preview` |

安装包输出到 `dist/`。运行以下命令检查代码，四端环境配置见 [GitHub Actions](.github/workflows/spotilyrics.yml)。

```sh
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --locked --all-features --all-targets -- -D warnings
```

## Demo

**Windows · Spotify 桌面版**　韩文逐字高亮与中文译文

![Windows 实机播放界面](assets/screens/windows.png)

<table>
  <tr>
    <td width="62%" align="center" valign="top">
      <strong>macOS · Apple Silicon</strong><br>
      <img src="assets/screens/macos.png" alt="macOS 真机横屏歌词" width="100%"><br>
      <strong>Linux · Wayland</strong> · <a href="assets/screens/linux-portrait.png">竖屏</a><br>
      <img src="assets/screens/linux.png" alt="Linux 真机横屏歌词" width="100%">
    </td>
    <td width="38%" align="center" valign="top">
      <strong>Android · 竖屏</strong><br>
      <img src="assets/screens/android.png" alt="Android 手机上的逐字歌词与翻译" width="100%">
    </td>
  </tr>
</table>

## 许可证

SpotiLyrics 的原创代码采用 [Apache License 2.0](LICENSE)。上游组件保留各自的版权与许可声明，详见[歌词处理](licenses/LICENSE-Lyrics.txt)、[背景渲染](licenses/LICENSE-Backgrounds.txt)和 [OpenCC 词典](crates/spotilyrics-lyrics/data/opencc/NOTICE)。截图中的音乐、歌词、封面及商标归各自权利人所有。
