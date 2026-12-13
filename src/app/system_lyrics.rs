//! Each recording owns its own result channel so a late response cannot
//! replace a newer song's lyrics. Artwork can arrive after the first snapshot.
use crate::music::{
    lyric_finder,
    lyrics::LyricLine,
    smtc::{self, Snapshot, State},
};
use std::{sync::mpsc, time::Duration};
use tokio::task::JoinHandle;

struct Lookup {
    task: JoinHandle<()>,
    result: mpsc::Receiver<Vec<LyricLine>>,
}

impl Drop for Lookup {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct SystemLyrics {
    monitor: Option<smtc::Monitor>,
    state: State,
    pub artwork_changed: bool,
    lookup: Option<Lookup>,
    pub lines: Vec<LyricLine>,
}

impl SystemLyrics {
    pub fn track(&self) -> Option<&Snapshot> {
        match &self.state {
            State::Active(track) => Some(track),
            _ => None,
        }
    }

    pub fn unavailable(&self) -> bool {
        matches!(self.state, State::Unavailable)
    }

    pub fn searching(&self) -> bool {
        self.lookup.is_some()
    }

    pub fn send(&self, command: smtc::Command) -> bool {
        match (&self.monitor, self.track()) {
            (Some(monitor), Some(track)) => monitor.send(track, command),
            _ => false,
        }
    }

    pub fn poll(&mut self, enabled: bool) -> bool {
        self.artwork_changed = false;
        if !enabled {
            let changed = self.monitor.is_some();
            if changed {
                *self = Self {
                    artwork_changed: self.track().is_some(),
                    ..Default::default()
                };
            }
            return changed;
        }
        let monitor = &mut self.monitor.get_or_insert_with(smtc::monitor).states;
        let update = match monitor.has_changed() {
            Ok(true) => Some(monitor.borrow_and_update().clone()),
            Err(_) if !matches!(self.state, State::Unavailable) => Some(State::Unavailable),
            _ => None,
        };
        let changed = update.is_some();
        if let Some(mut next) = update {
            let same_song = match (&self.state, &mut next) {
                (State::Active(a), State::Active(b)) if a.same_track(b) => {
                    // Preserve a known duration through intermittent missing
                    // timelines. A newly supplied duration can resolve a miss.
                    b.duration = b.duration.or(a.duration);
                    a.duration.is_some() || b.duration.is_none() || !self.lines.is_empty()
                }
                _ => false,
            };
            self.artwork_changed = match (&self.state, &next) {
                (State::Active(a), State::Active(b)) => !same_song || a.cover != b.cover,
                (State::Active(_), _) | (_, State::Active(_)) => true,
                _ => false,
            };
            self.state = next;
            if !same_song {
                self.reload();
            }
        }
        if let Some(job) = &self.lookup {
            self.lines = match job.result.try_recv() {
                Ok(lines) => lines,
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
            };
            self.lookup = None;
            return true;
        }
        changed
    }

    pub fn reload(&mut self) {
        self.lookup = None;
        self.lines.clear();
        let Some(track) = self.track().cloned() else {
            return;
        };
        let (tx, result) = mpsc::channel();
        let task = tokio::spawn(async move {
            // Let rapid skips and staggered title/artist updates settle.
            tokio::time::sleep(Duration::from_millis(300)).await;
            let lines = lyric_finder::find_synced(
                &track.title,
                &track.artist,
                &track.album,
                track.duration,
            )
            .await;
            let _ = tx.send(lines);
        });
        self.lookup = Some(Lookup { task, result });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::lyrics::{current_lyric_line, parse_lrc};
    use tokio::sync::watch;

    #[tokio::test]
    async fn late_artwork_updates_once_without_restarting_the_lyric_search() {
        let (tx, rx) = watch::channel(State::Idle);
        let mut system = SystemLyrics {
            monitor: Some(smtc::test_monitor(rx)),
            ..Default::default()
        };
        let mut track = Snapshot::test_track("A", Some(42.));
        tx.send(State::Active(track.clone())).unwrap();
        system.poll(true);
        assert!(system.artwork_changed);
        let (reply, result) = mpsc::channel();
        system.lookup.as_mut().unwrap().result = result;
        track.cover = Some(vec![1, 2, 3].into());
        tx.send(State::Active(track.clone())).unwrap();
        system.poll(true);
        assert!(system.artwork_changed);
        reply.send(parse_lrc("[00:01]First")).unwrap();
        track.playing = false;
        tx.send(State::Active(track)).unwrap();
        system.poll(true);
        assert!(!system.artwork_changed);
        assert_eq!(system.lines.len(), 1);
        system.poll(false);
        assert!(system.artwork_changed);
        assert!(!system.send(smtc::Command::Next));
    }

    #[tokio::test]
    async fn seeks_and_pauses_reuse_the_lookup_but_new_tracks_discard_stale_results() {
        let (tx, rx) = watch::channel(State::Idle);
        let mut system = SystemLyrics {
            monitor: Some(smtc::test_monitor(rx)),
            ..Default::default()
        };
        let first = Snapshot::test_track("A", Some(10.));
        tx.send(State::Active(first.clone())).unwrap();
        assert!(system.poll(true));
        assert!(system.searching());
        let (reply, result) = mpsc::channel();
        system.lookup.as_mut().unwrap().result = result;
        reply.send(parse_lrc("[00:00]One\n[00:08]Two")).unwrap();
        let mut paused = Snapshot::test_track("A", Some(3.));
        paused.playing = false;
        tx.send(State::Active(paused)).unwrap();
        assert!(system.poll(true));
        let pos = system.track().unwrap().position().unwrap();
        assert_eq!(current_lyric_line(&system.lines, pos), Some("One"));
        for duration in [None, Some(181), Some(180)] {
            let mut resumed = first.clone();
            resumed.duration = duration;
            tx.send(State::Active(resumed)).unwrap();
            system.poll(true);
            assert!(!system.searching());
            assert_eq!(system.lines.len(), 2);
        }

        system.reload();
        let (late, result) = mpsc::channel();
        system.lookup.as_mut().unwrap().result = result;
        late.send(parse_lrc("[00:00]Old")).unwrap();
        tx.send(State::Active(Snapshot::test_track("B", None)))
            .unwrap();
        assert!(system.poll(true));
        assert!(system.lines.is_empty());
        assert!(system.track().unwrap().position().is_none());
        tx.send(State::Idle).unwrap();
        assert!(system.poll(true));
        assert!(!system.searching());
        assert!(system.track().is_none());
        assert!(system.poll(false));
        assert!(tx.is_closed());
    }
}
