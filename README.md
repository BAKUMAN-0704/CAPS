<p align="center">
  <img src="assets/brand.svg" alt="CAPS" width="600" height="100">
</p>

# CAPS 桌面歌词

[English](README.en.md) · [内置播放器](docs/music-playback.md) · [歌词同步原理](docs/lyric-timing.md)

在惯用的音乐软件里播放歌曲，CAPS 会通过 Windows 系统媒体传输控件（SMTC）读取当前曲目和播放进度，自动查找同步歌词。桌面顶部的胶囊显示专辑封面和当前一句歌词。鼠标悬停展开后，可控制播放，在「歌词」页查看前后两句和播放进度。

## 使用

1. 启动 `CAPS-Lyrics.exe`（自行编译时为 `caps.exe`）。首次启动默认使用中文并开启「跟随系统」。
2. 在支持 SMTC 的播放器里播放音乐。如果一直显示「等待播放音乐」，请检查播放器设置中的「系统媒体控制」或「SMTC」。
3. 鼠标悬停在胶囊上，使用顶部的上一首、播放或暂停、下一首、停止按钮控制当前播放器。播放器不支持的按钮会变灰。支持跳转时，还可拖动进度条，松开后跳到指定位置。
4. 匹配失败时可点「重新查找」。点「停止跟随」可关闭系统会话读取和相应的自动查词，设置会保留。

前奏、间奏或暂未找到歌词时，胶囊显示歌名。如果有同步歌词但播放器没有提供时间轴，展开后可手动滚动阅读。

按住 **Shift + 鼠标左键** 拖动胶囊即可移动。移开鼠标收起，左键单击托盘图标隐藏或显示，右键点击胶囊退出。设置页可调整大小、透明度、字体和语言。同一用户重复启动时只保留一份新版。升级前请先退出所有旧版胶囊。

## 歌词来源与隐私

SMTC 提供曲目信息和时间轴。CAPS 用歌名、歌手以及可用的专辑和时长向 LRCLIB、网易云音乐查询同步歌词，未匹配时尝试 QQ 音乐和酷狗音乐。明确标记为视频或图片的会话会被跳过。未标明媒体类型的播放器也可能被识别为歌曲来源。

封面在播放时保持静止。CAPS 优先显示播放器通过 SMTC 提供的图片。如果 Spotify 缩略图的底部标志与专辑图之间有透明间隔，CAPS 只显示上方的专辑图。普通封面保持原样。

如果图片缺失或无法读取，CAPS 会按曲目信息向 QQ 音乐、网易云音乐和酷狗音乐查找封面。无可用图片时显示唱片图标。CAPS 在内存中保留最近 24 张播放封面，切回歌曲时可立即复用，退出后清空。

跟随系统时无需导入音频、登录账号或在 CAPS 里重新播放。查词和查找封面都不会上传音频。不同录音版本、缺失的元数据、网络状况和音乐平台收录情况都会影响结果。

## 内置播放

「搜索」页支持网易云、QQ 音乐、酷狗、汽水音乐和本地音乐。点击结果加入队列，点击队列中的歌曲播放。内置播放期间，胶囊显示并控制队列歌曲，暂停时保留该歌曲。停止内置播放后按原设置恢复跟随，也可在「歌词」页点击「停止内置播放并跟随系统」。CAPS 的音量设置仅影响内置播放。

## 开发

Windows x64 需要 Rust nightly、Visual Studio C++ Build Tools 和 Windows SDK。在仓库根目录执行以下命令。

```powershell
rustup toolchain install nightly --profile minimal
cargo +nightly test --locked --all-targets
cargo +nightly build --release --locked
.\target\release\caps.exe
```

联网查词测试可单独运行 `cargo +nightly test --locked lookup_synced_lyrics_by_media_metadata -- --ignored`。

[代码目录](docs/source-layout.md) · [MIT License](LICENSE)
