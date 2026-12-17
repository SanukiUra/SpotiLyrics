# Using SpotiLyrics

Play a track in your music app. SpotiLyrics follows the active local player until you choose a specific player in the top menu. If you press pause inside SpotiLyrics, the next play command stays with that player even if another app starts playing.

On macOS, allow Automation for the running Spotify or Music app when prompted. Review permissions under System Settings → Privacy & Security → Automation. On Android, tap an empty area to show the toolbar. Notification access lets the app find local media sessions. Floating lyrics and audio capture require separate permissions.

## Desktop shortcuts

| Action | Control |
| --- | --- |
| Pause or resume | Click the cover or press Space |
| Next or previous track | Swipe across the cover, or press N or P |
| Seek | Left or right arrow for five seconds, click a lyric for its start, or drag and release the progress bar |
| Shuffle or repeat | S or R, when supported |
| Browse lyrics | Scroll, then wait about 3.5 seconds to return to the current line |
| Toggle translation, adjust timing offset | T, [ and ] |
| Import, search or match again | Ctrl+O, Ctrl+F or Ctrl+R |
| Settings | Gear button or Ctrl+, |
| Floating lyrics, switch between demo and automatic playback tracking | D, Shift+D |
| Toolbar, full screen, back or exit | H, F11, Esc |

Drag a synchronized lyrics file into the window to import it. If a player provides a local file path, SpotiLyrics checks for lyrics with the same base name. For example, use `track.lrc` and `track.trans.lrc` for a song and its translation. Each lyrics file can be up to 2 MiB.

## Desktop commands

```sh
spotilyrics --demo --offline
spotilyrics --list
spotilyrics --player vlc --desktop
spotilyrics --lyrics track.lrc
spotilyrics --fonts
spotilyrics --diagnostics
```

Use `--lyrics` alone to preview timing silently, or combine it with `--player` to pin a file to a player. To inspect a particular frame, try `--demo --paused --position-ms 11320`. If the player does not supply a duration or seek control, the timeline shows only the available information.

Use `--version` for the build ID. The diagnostic output lists fonts, session capabilities and whether duration is available. Unlike `--list`, it omits track titles.

## Choosing lyrics

With 逐字高亮 enabled, both the main window and floating lyrics follow the original timestamps for highlighting. SpotiLyrics groups Chinese and Japanese words offline, keeps Japanese particles with the preceding word when possible, and uses spaces to group Korean lyrics. Characters rise in a gentle ripple within each word. Sustained notes automatically glow and expand. Several short notes in the same word do not trigger that effect.

SpotiLyrics checks the title, artist, recording version and duration. When names differ across languages, it can look up aliases, artist credits and bilingual album titles on QQ Music and NetEase Cloud Music.

For the same recording, SpotiLyrics prefers word-synced lyrics with translations and compares how many lines have both. Turning off 逐字高亮 removes word timing from the comparison. When match confidence and quality are equal, your preferred source wins the tie. The available sources are QQ Music, NetEase Cloud Music, Kugou, Musixmatch and LRCLIB.

Use the search icon to edit the title or artist and select a result. SpotiLyrics saves your choice locally and keeps it until a new match succeeds.

## Privacy and storage

Online matching can send title, artist, album and duration to lyrics providers. Online artwork may be fetched from a URL supplied by the player. Turn off 在线匹配与封面 in settings, or start with `--offline` to use local files and cache only.

Settings and cached matches live in XDG configuration and cache directories on Linux, AppData on Windows, the user Library on macOS or app-private storage on Android.

## Appearance

Choose Latin and CJK fonts independently. SpotiLyrics prefers SF Pro Display and also supports SF Pro, SF Pro Text and SF Pro Rounded. On macOS it can use the built-in SF Pro. The settings panel shows the detected family and disables unavailable options. CJK text uses PingFang when available. Choose 系统字体 for system fallback. Fonts are never bundled or downloaded. Restart after installing a new font.

Drag the floating lyrics to move them. Right-click on desktop or double-tap on Android to close. With click-through enabled, use the main window instead. The two background modes retain independent settings.

- 歌曲封面 uses adjustable Gaussian blur on the cover. Set opacity to zero to hide the background while keeping the lyrics visible.
- 窗口后方 uses the platform compositor. The system controls blur strength on Windows and some KDE setups. Android needs cross-window blur support. The optional GNOME 50 extension is included with the DEB and must be enabled separately.

Bass response is off by default. When enabled, it analyzes system audio locally without saving or uploading it. Linux needs a working PulseAudio or PipeWire Pulse output monitor and `parec`.
