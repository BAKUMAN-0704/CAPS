# Lyric timing

## Windows media sessions

When the built-in player has no loaded track, CAPS follows the current Windows media session if enabled. It prefers active playback to a paused session. Video and image sessions are excluded. The SMTC worker runs independently of the UI, reports metadata and samples the timeline. The display interpolates from the last update using playback speed, freezes when paused and accepts backward seeks. A missing clock leaves the title in the capsule and the lyric text readable in the expanded panel.

The system session provides metadata, not lyric text. A recording change cancels the previous lookup and drops its result channel. A short delay lets staggered metadata updates settle. Search results are checked against the available title, artist, album and duration. The lookup accepts timed text only. The built-in queue and playback position remain independent.

## Built-in playback

Lyrics use the current audio generation's playback position. While a replacement track loads, its lyrics cannot accidentally follow the previous track's clock.

The audio worker publishes position at 25 ms intervals (previously 100 ms). Volume commands also publish the current position: continuous slider input previously prevented the receive timeout from firing and froze the displayed clock. Stream position continues to count consumed media samples rather than wall-clock time, so buffering silence and pausing do not advance the lyrics. Seeking updates the stream's media position and discards old PCM as before.

## Shared display

LRC offsets apply to the entire file, including metadata placed after timed lines. Positive offsets advance lyrics, negative offsets delay them. Empty timed cues clear the previous text during instrumental sections and the folded capsule shows the title. Invalid/non-finite timestamps are ignored. Cue selection uses binary search and the actual timestamp.

Incoming and outgoing lyrics crossfade over 120 ms, replacing the incoming 360 ms transition that made correctly selected lines appear late. Reduced motion snaps directly to the current line.

Regression coverage includes positive/negative offsets, UTF-8 BOMs, repeated timestamps, backwards position changes, empty timed lines and invalid timestamps. Existing stream tests cover buffering and discarding old PCM after seeking. Provider lyrics for a different recording/version can still have incorrect timings; the app cannot infer those corrections from LRC alone.
