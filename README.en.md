<p align="center">
  <img src="assets/brand.svg" alt="CAPS" width="600" height="100">
</p>

# CAPS desktop lyrics

[中文](README.md) · [Built-in player](docs/music-playback.md) · [Lyric timing](docs/lyric-timing.md)

Play a track in your usual Windows music app. CAPS follows the current system media session through SMTC and shows the album cover and current lyric in a floating capsule. Hover and open **Lyrics** to see two lines on either side and the playback position.

## Using CAPS

1. Run `CAPS-Lyrics.exe` (or `caps.exe` if built locally). System following is on by default. The initial interface is Chinese. Choose **设置 → 语言 → 英语** for English.
2. Enable Windows media controls in your player and start a song. CAPS shows the title while looking up lyrics and during instrumental gaps.
3. Hover over the capsule to skip back, play or pause, skip forward or stop the current player. Unsupported buttons are dimmed. If the player supports seeking, drag the progress bar and release it to jump to a new position.
4. If the player omits the timeline, scroll the lyrics manually. Use **Retry** to repeat a lookup or **Stop following** to stop reading the session and looking up lyrics. CAPS remembers this preference.

Shift-drag the capsule to move it, click its tray icon to hide or show it, and right-click the capsule to quit. Size, opacity and fonts are adjustable in Settings. This version runs one instance per user. Quit all older copies before upgrading.

## Sources and privacy

CAPS sends the title, artist and available album and duration to lyric providers. It tries LRCLIB and NetEase Music first, then QQ Music and KuGou. The lookup sends no audio. Sessions marked as video or images are skipped. An app that omits its media type may still supply a title. Coverage depends on metadata, connectivity and the recording.

The cover stays still during playback. CAPS prefers the image supplied by the player through SMTC. When a Spotify thumbnail has a logo below the album art separated by a transparent gap, CAPS displays just the album square. Ordinary covers are unchanged.

If the image is missing or unreadable, CAPS uses the track metadata to look for a cover on QQ Music, NetEase Music and KuGou. A record icon appears when no image is available. CAPS keeps the last 24 playback covers in memory for quick reuse until you quit.

## Built-in player

Search NetEase, QQ Music, KuGou and Qishui or load a local folder. Click a result to queue it, then click a queue entry to play. The capsule controls the built-in player while a track is loaded, including while paused. Stopping the track restores the previous following preference. **Stop & follow system** on the Lyrics tab switches back immediately. The volume setting only affects the built-in player.

## Development

Use Rust nightly, Visual Studio C++ Build Tools and the Windows SDK on Windows x64.

```powershell
rustup toolchain install nightly --profile minimal
cargo +nightly test --locked --all-targets
cargo +nightly build --release --locked
.\target\release\caps.exe
```

To verify lyrics against online providers, run `cargo +nightly test --locked lookup_synced_lyrics_by_media_metadata -- --ignored`.

[Source layout](docs/source-layout.md) · [MIT License](LICENSE)
