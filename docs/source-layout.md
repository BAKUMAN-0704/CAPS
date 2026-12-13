# Source layout

`src/main.rs` starts the Tokio runtime, tray, spectrum monitor and GPUI window.

| Path | Responsibility |
| --- | --- |
| `src/music/smtc.rs` | Windows media session selection, metadata, thumbnails, playback clock and transport commands |
| `src/music/artwork.rs` | Player artwork, online cover fallback, decoding and static cover cache |
| `src/app/system_lyrics.rs` | Follow preference, per-song lookup lifetime and result isolation |
| `src/music/lyric_finder.rs` | Recording matching and timed lyric lookup across providers |
| `src/music/lyrics.rs` | LRC parsing and current cue selection |
| `src/ui/lyrics_panel.rs` | Current and surrounding lyrics, status and follow controls |
| `src/app/` | Application state, background jobs, settings and updates |
| `src/ui/` | Capsule header, panels, typography, animation and native window geometry |
| `src/music/` | Built-in playback, spectrum, local files, artwork, tracks and queues |
| `src/providers/` | Music catalogues, lyrics, media transport and streaming decoder |

The built-in player example in `examples/music_playback.rs` compiles its dependencies directly. Run `cargo +nightly test --locked --all-targets` to check both the application and the example.
