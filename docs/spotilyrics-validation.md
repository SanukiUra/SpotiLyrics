# SpotiLyrics 0.1.0 测试记录

2026 年 12 月 16 日。下表区分用户手测、自动回归和兼容层测试。README 中的五张图片均来自物理设备的应用窗口或渲染表面。四端 CI 状态见 [GitHub Actions](https://github.com/SanukiUra/SpotiLyrics/actions/workflows/spotilyrics.yml)。

## 各端结果

| 平台 | 已验证 | 覆盖范围之外 |
| --- | --- | --- |
| Linux x86_64 · R2 | 在 NVIDIA 显卡的 GNOME Wayland 会话采集[横屏](../assets/screens/linux.png)和[竖屏](../assets/screens/linux-portrait.png)。在隔离会话中测试 VLC、MPRIS、窗口生命周期与系统音频监听。 | 其他发行版、桌面合成器和显卡驱动的组合 |
| Windows x64 · W5 | W4 在 Windows 上手测通过，保留了 [Spotify 桌面版播放截图](../assets/screens/windows.png)。W5 使用 MinGW 交叉编译，另在 Wine 中做自动化回归。 | W5 未在 Windows 真机单独复测。透过率测量在兼容环境中完成。 |
| macOS arm64 · M3 | 在 Apple Silicon、macOS 27.3 上使用系统 SDK 原生编译、测试、Clippy、签名校验和 DMG 校验。直接从应用程序目录验证主窗口和桌面歌词同时显示并干净退出，识别到本机 Spotify。见 [Metal 渲染画面](../assets/screens/macos.png)。 | 未向用户正在播放的 Spotify 发送暂停、切歌、定位等控制指令。未做 Developer ID 签名或公证。 |
| Android arm64-v8a · 版本码 4 | PLQ110 真机，API 37。使用独立测试包名，应用的 classes.dex 和原生库与对应版本的安装包按字节核对。通过 PixelCopy 采集[手机默认屏幕上应用自身的画面](../assets/screens/android.png)。用户另已手测基本功能。 | 自动化未在手机上授予通知、系统悬浮窗或音频捕获权限，未覆盖不同厂商后台管理策略。 |

W5、M3 和 Android 版本码 4 使用与 R2 一致的本地文件格式标识和独立存储逻辑。程序只读写自身配置与缓存目录，保留用户指定的歌词文件。

## 播放、渲染和窗口

- 在 Linux 用两路本机会话复现暂停时浏览器开始播放的场景，检查恢复播放仍指向原播放器。用真实 VLC 播放静音样本，验证暂停、跳至 18 秒与恢复。
- X11 回归覆盖启动、六次调整大小、横竖切换、拖动进度、开关悬浮窗和退出。Wayland 另测 10 轮零尺寸、恢复、关闭并重开悬浮窗，逐轮确认主窗口继续绘制。
- 在 Windows 兼容测试中，双窗口运行 10 轮。交替使用 D 和右键关闭，第 1、5、10 轮最小化并恢复。用两种纯色背景测量窗口透过率。背景不透明度设为 0%、50%、100% 时，实测透过率分别为 100%、49.9%、0%。透明时仍能看到歌词。
- macOS 在 Metal 上连续开关桌面歌词 10 次，主窗口保持刷新。本地 Spotify 快照含歌名、歌手、时长和封面，两个快照之间实测进度增加 2317 毫秒，墙钟经过 2301 毫秒。
- Android 的独立表面测试在 432×864 和 1120×720 间切换 10 轮，共回读 160 帧，每轮添加和销毁悬浮渲染表面。另在私有显示器上用 Kotlin 界面验证进度条触摸、填充变化与关闭。真机后台测试曾暂停后继续，最终完成所有轮次。API 35 的系统悬浮窗和 Activity 回归属于补充测试。
- GPU 用例回读实际的逐字扫光、模糊、封面、流体背景和透明窗口像素。音频测试使用隔离的 PipeWire 默认输出和间歇性 80 Hz 信号。独立 GNOME 50.1 会话另测扩展的置顶、后方模糊和关闭清理。

## 歌词、字体与间奏

- 本地对照覆盖 10 组基础样例、11 组补充样例以及背景的 289 个网格顶点和 1536 个索引。LYS、LYL 使用简短格式标识，对照时只对齐这两个来源名。已知差异包括一种无命名空间的嵌套 TTML，本实现可以导入。
- 在线样例《Yellow》在 QQ 音乐、网易云音乐和酷狗音乐均取得 40 行逐字歌词及对应译文。LRCLIB 取得 37 行，未返回逐字时间或译文。Musixmatch 访客接口返回 HTTP 401，本轮未验证成功。另测手动修正、离线缓存复用与日文原字形保留。
- 五组字体环境覆盖两族均缺失、分别缺失、两族均存在和仅有单个字重。验证不可选提示、系统回退、设置持久化及悬浮窗跟随。间奏测试覆盖前行失焦、圆点独占一行、下一句接管与跨间奏跳转。
- 以《Yellow》38.3 秒作同设备对照。1120×720 横屏的首个高亮行中心在两版均约为 199.8 逻辑像素。1080×2160、密度 2.5 的竖屏测得参考值约 198.9，本版约 197.8。这些检查不能证明所有字形、折行和动画时序逐帧一致。

## 复测

先按 [构建说明](../README.md#构建) 编译。Linux 下的窗口测试需要 Xvfb、xauth、xdotool、D-Bus、VLC、Python GI、Pillow 和可用的 Vulkan 驱动。Wayland 使用 Weston。音频回环使用 PipeWire、WirePlumber 和 PulseAudio 工具。

```sh
bash tools/build-linux.sh
bash tools/x11.sh smoke interactions fonts interlude stress
bash tools/wayland.sh
bash tools/bass.sh
```

需要联网验证匹配时单独执行 `bash tools/x11.sh matching`。设置 `SPOTILYRICS_REQUIRE_GPU=1` 可以要求 GPU 测试在无可用适配器时失败。发布源码包使用 Python 3.11 或以上版本执行 `python3 tools/package-source.py`。
