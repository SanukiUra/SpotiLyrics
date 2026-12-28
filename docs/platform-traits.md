# SpotiLyrics 平台与运行时

[共享接口](../crates/spotilyrics-platform/src/lib.rs) 定义本机媒体会话、系统输出、桌面歌词和路径。跨平台状态位于 [客户端](../crates/spotilyrics-client/src/player.rs)。宿主只将快照、手势、权限状态与窗口生命周期交给它。播放器能力由当前会话提供。

| 宿主 | 媒体会话 | 低音输入 | 桌面歌词 | 持久化 |
| --- | --- | --- | --- | --- |
| [Linux](../crates/spotilyrics-platform-linux/src/lib.rs) | MPRIS2，支持标准及兼容整数时长 | 默认输出的 Pulse monitor，可用 pipewire-pulse | X11 或 Wayland，KDE 模糊协议，可选 GNOME 50 扩展 | XDG 配置与缓存目录下的 spotilyrics |
| [Windows](../crates/spotilyrics-platform-windows/src/lib.rs) | WinRT GSMTC，命令前重读状态 | WASAPI loopback | Win32 置顶窗口，Windows Composition 提供可调高斯模糊 | %APPDATA% 和 %LOCALAPPDATA% 下的 SpotiLyrics |
| [macOS](../crates/spotilyrics-platform-macos/src/lib.rs) | 通过 [Apple Events](../crates/spotilyrics-platform-macos/src/events.rs) 访问本机 Spotify 和音乐 App，兼容 Now Playing | Core Audio process tap，部署目标 14.2 | AppKit 悬浮窗，窗口模糊按系统能力开放 | 用户资源库的 Application Support 和 Caches |
| [Android](../apps/android/src/main/kotlin/app/spotilyrics/local/MainActivity.kt) | MediaSessionManager 与 TransportControls | 经授权的 AudioPlaybackCapture | WindowManager 悬浮窗，Android 12 起探测跨窗口模糊 | 应用私有文件与缓存目录 |

## 播放与歌词

- [本机选择](../crates/spotilyrics-client/src/media.rs) 优先保留正在播放的上次会话。在应用内主动暂停时记录播放器和曲目，收到确认前允许旧状态短暂返回。原会话暂时消失时禁用控制并等候 1.5 秒，避免把恢复播放发给浏览器。手选来源独立于自动排序。
- 播放器状态用单调时钟插值，暂停时冻结。用户拖动进度仅预览，松手后提交一次。上下首、定位、随机与循环按当前会话能力启用。Android 标准 TransportControls 没有统一的随机和循环写接口。
- [歌词请求](../crates/spotilyrics-lyrics/src/online/mod.rs) 与播放指令分开。按曲目创建异步任务，换曲时取消旧结果。可读取本地歌词、手选关联和缓存。联网匹配依次考虑标题、歌手、专辑、时长和逐字信息。启用离线模式后不请求网络歌词或封面。
- 系统输出采样只在用户开启低音律动后工作。音频回调提供有界的单声道浮点样本，工作线程计算频谱和包络。撤权或丢失输入时回到静止缩放。Android 是否允许采样由源应用和系统决定。

## 帧与窗口

[排版](../crates/spotilyrics-render/src/typography.rs) 按字体、字重、宽度和文本缓存字形。使用 Fontconfig、DirectWrite、Core Text 或 Android 字体接口选择系统回退。中日韩与西文分别记录用户偏好，不随包安装字体。换行保留原始 UTF-16 时间范围，逐字进度按字形簇计算，保留停顿、空格和连字边界。

[动效](../crates/spotilyrics-render/src/lyrics.rs) 分开处理播放时间与渲染时间。间奏圆点有独立位置，滚动浏览时停用远行模糊。文字采用亚像素覆盖率、柔和扫过和分离式高斯模糊。主窗口的背景网格使用预过滤的封面纹理。

[桌面歌词](../crates/spotilyrics-client/src/overlay.rs) 只绘制文字、描边与间奏圆点。文字填充与描边使用独立的覆盖率，逐字着色沿用原始时间轴。[取色盘](../crates/spotilyrics-client/src/ui/palette.rs) 与悬浮窗共享预览值，确认后将颜色保存为 24 位 sRGB。高斯模糊只作用于窗口后方，由宿主合成器提供。

[桌面宿主](../apps/desktop/src/lib.rs) 的主窗口与悬浮窗共享一个图形上下文。零尺寸或挂起先释放对应的渲染器，退出时先等待 GPU，再释放窗口与事件循环。Windows 在同一轮重绘中更新主窗口和悬浮窗，最小化后由仍可见的窗口继续刷新。[Windows Composition](../crates/spotilyrics-render/src/layered/composition.rs) 将高斯模糊放在文字图层下方，半径为零时隐藏模糊层。无法创建合成目标时使用[透明分层窗口](../crates/spotilyrics-render/src/layered.rs)。[Android 渲染线程](../apps/android/src/main/kotlin/app/spotilyrics/local/Engine.kt) 由 Choreographer 驱动，Surface 销毁前同步等待 detach，停止时再释放 JNI 状态。

GNOME 50 的 [可选扩展](../apps/gnome/spotilyrics@spotilyrics.local/extension.js) 只为匹配请求者身份、窗口类和标题的悬浮歌词处理置顶与模糊。应用等到悬浮窗首帧的回调再请求模糊，扩展在窗口完成映射后置顶。扩展不读屏、不联网。系统无法提供模糊时，悬浮窗保持透明。

## 验证边界

[自动构建配置](../.github/workflows/spotilyrics.yml) 为四个平台分别定义任务。实际完成的本地、兼容层、模拟器和交叉编译验证见 [测试记录](spotilyrics-validation.md)。macOS 的自动化权限按应用分别授予。未授权时仅使用系统提供的信息，可能没有完整的时长、封面或控制能力。
