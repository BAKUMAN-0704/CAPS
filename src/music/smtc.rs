//! Follow and control one system media session without moving WinRT objects onto the UI thread.
use std::{sync::Arc, time::Instant};
use tokio::sync::{mpsc, watch};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Previous,
    Toggle,
    Next,
    Stop,
    /// Seconds from the start of this media item.
    Seek(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    previous: bool,
    next: bool,
    stop: bool,
    toggle: bool,
    // Some players expose only separate Play/Pause actions.
    play_or_pause: bool,
    seek: bool,
}

impl Controls {
    pub fn supports(self, command: Command) -> bool {
        match command {
            Command::Previous => self.previous,
            Command::Toggle => self.toggle || self.play_or_pause,
            Command::Next => self.next,
            Command::Stop => self.stop,
            Command::Seek(seconds) => self.seek && seconds.is_finite() && seconds >= 0.,
        }
    }
}

/// Convert a track-relative seek back into the player's absolute 100 ns
/// timeline. Some players leave the optional seek range at (0, 0).
#[cfg(any(windows, test))]
fn seek_ticks(seconds: f64, start: i64, end: i64, min: i64, max: i64) -> Option<i64> {
    let (low, high) = if max > min {
        (start.max(min), end.min(max))
    } else {
        (start, end)
    };
    if !seconds.is_finite() || seconds < 0. || low >= high {
        return None;
    }
    let offset = (seconds * 10_000_000.).round() as i64;
    Some(start.saturating_add(offset).clamp(low, high))
}

#[derive(Clone, Copy)]
struct Request {
    route: u64,
    command: Command,
}

pub struct Monitor {
    pub states: watch::Receiver<State>,
    commands: mpsc::Sender<Request>,
}

impl Monitor {
    /// True means queued. The worker checks the session and controls again
    /// before dispatching. Playback state always comes from the player.
    pub fn send(&self, track: &Snapshot, command: Command) -> bool {
        track.controls.supports(command)
            && self
                .commands
                .try_send(Request {
                    route: track.route,
                    command,
                })
                .is_ok()
    }
}

#[cfg(test)]
pub fn test_monitor(states: watch::Receiver<State>) -> Monitor {
    let (commands, _) = mpsc::channel(1);
    Monitor { states, commands }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Unavailable,
    Active(Snapshot),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<u64>,
    pub playing: bool,
    pub controls: Controls,
    pub cover: Option<Arc<Vec<u8>>>,
    // A new identity for each session/track pair, even across monitor restarts.
    route: u64,
    clock: Option<Clock>,
}

impl Snapshot {
    pub fn same_track(&self, other: &Self) -> bool {
        self.source == other.source
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self
                .duration
                .zip(other.duration)
                .is_none_or(|(a, b)| a.abs_diff(b) <= 3)
    }

    /// Seconds into the track, or None if the player published no timeline.
    pub fn position(&self) -> Option<f64> {
        self.clock.map(|clock| clock.at(Instant::now()))
    }

    #[cfg(any(windows, test))]
    fn follow(&mut self, previous: &State, same_session: bool) -> bool {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ROUTE: AtomicU64 = AtomicU64::new(1);
        if same_session
            && let State::Active(old) = previous
            && self.same_track(old)
        {
            self.route = old.route;
            self.cover = old.cover.clone();
            return true;
        }
        self.route = NEXT_ROUTE.fetch_add(1, Ordering::Relaxed);
        false
    }

    #[cfg(any(windows, test))]
    fn accepts(&self, request: Request) -> bool {
        self.route == request.route && self.controls.supports(request.command)
    }

    #[cfg(test)]
    pub fn test_track(title: &str, position: Option<f64>) -> Self {
        Self {
            source: "Player".into(),
            title: title.into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration: Some(180),
            playing: true,
            controls: Controls::default(),
            cover: None,
            route: 0,
            clock: position.map(|p| Clock {
                raw: (0, 0),
                observed: Instant::now(),
                base: p,
                rate: 0.,
                end: Some(180.),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    raw: (i64, i64),
    observed: Instant,
    base: f64,
    rate: f64,
    end: Option<f64>,
}

impl Clock {
    fn at(self, now: Instant) -> f64 {
        let seconds = self.base + now.duration_since(self.observed).as_secs_f64() * self.rate;
        seconds.min(self.end.unwrap_or(f64::INFINITY))
    }

    #[cfg(any(windows, test))]
    fn sample(position: i64, length: i64, updated: i64, now: i64, rate: f64) -> Option<Self> {
        // WinRT reports 100 ns ticks. An all-zero timeline is the default
        // for players that only publish metadata, not the start of a song.
        const TICKS: f64 = 10_000_000.;
        if position < 0 || (position == 0 && length <= 0) {
            return None;
        }
        let end = (length > 0).then_some(length as f64 / TICKS);
        // Position is as of LastUpdatedTime, which can predate app startup.
        // Ignore absent, future and implausibly old wall-clock samples.
        let age = now.saturating_sub(updated) as f64 / TICKS;
        let elapsed = if updated > 0 && (0.0..=end.unwrap_or(86_400.)).contains(&age) {
            age
        } else {
            0.
        };
        Some(Self {
            raw: (position, updated),
            observed: Instant::now(),
            base: position as f64 / TICKS + elapsed * rate,
            rate,
            end,
        })
    }
}

#[cfg(any(windows, test))]
impl State {
    fn attach_cover(&mut self, route: u64, bytes: Vec<u8>) -> bool {
        let Self::Active(track) = self else {
            return false;
        };
        if track.route != route || track.cover.is_some() {
            return false;
        }
        track.cover = Some(Arc::new(bytes));
        true
    }

    fn replace(&mut self, mut next: Self) -> bool {
        // Some players change playback status without republishing the
        // timeline. Freeze/resume the existing clock until a fresh sample
        // arrives. Any new position, including a backward seek, wins.
        if let (Self::Active(old), Self::Active(new)) = (&*self, &mut next)
            && old.route == new.route
            && old.same_track(new)
            && let (Some(before), Some(after)) = (old.clock, &mut new.clock)
            && before.raw == after.raw
            && before.end == after.end
        {
            if before.rate == after.rate {
                *after = before;
            } else {
                after.base = before.at(after.observed);
            }
        }
        if *self == next {
            return false;
        }
        *self = next;
        true
    }
}

pub fn monitor() -> Monitor {
    let (tx, states) = watch::channel(State::Idle);
    let (commands, _requests) = mpsc::channel(4);
    #[cfg(windows)]
    {
        let sender = tx.clone();
        if std::thread::Builder::new()
            .name("smtc".into())
            .spawn(move || native::run(sender, _requests))
            .is_ok()
        {
            return Monitor { states, commands };
        }
    }
    let _ = tx.send(State::Unavailable);
    Monitor { states, commands }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::sync::Notify;
    use windows::{
        Foundation::TypedEventHandler,
        Media::Control::{
            CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionMediaProperties as Media,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
            MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs,
            SessionsChangedEventArgs,
        },
        Media::MediaPlaybackType,
        Storage::Streams::{Buffer, DataReader, IRandomAccessStreamReference, InputStreamOptions},
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::{Result, RuntimeType},
    };

    pub(super) fn run(tx: watch::Sender<State>, commands: mpsc::Receiver<Request>) {
        // Keep the apartment and all WinRT calls on this dedicated thread.
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
        else {
            let _ = tx.send(State::Unavailable);
            return;
        };
        // SAFETY: this worker owns the apartment and releases it after the
        // last session and manager have gone out of scope.
        if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
            let _ = tx.send(State::Unavailable);
            return;
        }
        runtime.block_on(watch_session(tx, commands));
        // SAFETY: balances the successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }

    struct Selection {
        session: Session,
        media: Media,
        track: Snapshot,
    }

    // WinRT may call from any thread. Coalesce events into a wake-up and
    // always reselect the session on our worker before using its metadata.
    fn wake_on<T: RuntimeType + 'static, E: RuntimeType + 'static>(
        wake: &Arc<Notify>,
    ) -> TypedEventHandler<T, E> {
        let wake = wake.clone();
        TypedEventHandler::new(move |_, _| {
            wake.notify_one();
            Ok(())
        })
    }

    type Token<T> = (Result<i64>, fn(&T, i64) -> Result<()>);
    struct Listener<T> {
        source: T,
        tokens: [Token<T>; 2],
    }

    impl<T> Drop for Listener<T> {
        fn drop(&mut self) {
            for (token, remove) in &self.tokens {
                if let Ok(token) = token {
                    let _ = remove(&self.source, *token);
                }
            }
        }
    }

    async fn watch_session(tx: watch::Sender<State>, mut commands: mpsc::Receiver<Request>) {
        use tokio::time::{sleep_until, timeout};
        let wake = Arc::new(Notify::new());
        let mut manager = None;
        let mut previous: Option<Listener<Session>> = None;
        let mut pending = None;
        let mut thumbnail = None;
        let mut attempts = 0;
        while !tx.is_closed() {
            // Waking for a command also reselects the session. SourceAppUserModelId
            // alone cannot distinguish two tabs playing the same song.
            let request = pending.take();
            let state = match timeout(Duration::from_secs(4), poll(&mut manager, &wake)).await {
                Ok(Ok(Some(Selection {
                    session,
                    media,
                    mut track,
                }))) => {
                    let same = previous.as_ref().is_some_and(|old| old.source == session);
                    if !track.follow(&tx.borrow(), same) {
                        attempts = 0;
                        thumbnail = None;
                    }
                    if let Some(request) = request
                        && track.accepts(request)
                        && !tx.is_closed()
                    {
                        let _ = timeout(
                            Duration::from_secs(2),
                            dispatch(&session, &track, request.command),
                        )
                        .await;
                        continue;
                    }
                    if !same {
                        let metadata = wake_on::<Session, MediaPropertiesChangedEventArgs>(&wake);
                        let playback = wake_on::<Session, PlaybackInfoChangedEventArgs>(&wake);
                        previous = Some(Listener {
                            tokens: [
                                (
                                    session.MediaPropertiesChanged(&metadata),
                                    Session::RemoveMediaPropertiesChanged,
                                ),
                                (
                                    session.PlaybackInfoChanged(&playback),
                                    Session::RemovePlaybackInfoChanged,
                                ),
                            ],
                            source: session,
                        });
                    }
                    // A missing reference may be filled in by a later metadata
                    // update. Count only actual stream reads against the limit.
                    if track.cover.is_none()
                        && thumbnail.is_none()
                        && attempts < 3
                        && let Ok(reference) = media.Thumbnail()
                    {
                        attempts += 1;
                        let route = track.route;
                        thumbnail = Some(Box::pin(async move {
                            let bytes = timeout(Duration::from_secs(5), cover(reference)).await;
                            (route, bytes.ok().flatten())
                        }));
                    }
                    State::Active(track)
                }
                Ok(Ok(None)) => {
                    previous = None;
                    thumbnail = None;
                    State::Idle
                }
                _ => {
                    previous = None;
                    thumbnail = None;
                    manager = None;
                    State::Unavailable
                }
            };
            let interval = match state {
                State::Active(_) => 400,
                State::Idle => 1000,
                State::Unavailable => 3000,
            };
            tx.send_if_modified(|old| old.replace(state));

            // Borrow the pinned read across polls and commands. A completion
            // never pushes back the deadline for refreshing the clock.
            let deadline = tokio::time::Instant::now() + Duration::from_millis(interval);
            loop {
                tokio::select! {
                    biased;
                    request = commands.recv() => {
                        let Some(request) = request else { return };
                        pending = Some(request);
                        break;
                    }
                    _ = wake.notified() => break,
                    _ = sleep_until(deadline) => break,
                    (route, bytes) = async { thumbnail.as_mut().unwrap().await }, if thumbnail.is_some() => {
                        thumbnail = None;
                        if let Some(bytes) = bytes {
                            tx.send_if_modified(|state| state.attach_cover(route, bytes));
                        }
                    }
                }
            }
        }
    }

    async fn cover(reference: IRandomAccessStreamReference) -> Option<Vec<u8>> {
        let stream = reference.OpenReadAsync().ok()?.await.ok()?;
        let size = stream.Size().ok()?;
        if !(1..=8 * 1024 * 1024).contains(&size) {
            return None;
        }
        let size = size as u32;
        let buffer = Buffer::Create(size).ok()?;
        let bytes = stream
            .ReadAsync(&buffer, size, InputStreamOptions::None)
            .ok()?
            .await
            .ok()?;
        if bytes.Length().ok()? != size {
            return None;
        }
        let mut image = vec![0; size as usize];
        DataReader::FromBuffer(&bytes)
            .ok()?
            .ReadBytes(&mut image)
            .ok()?;
        Some(image)
    }

    async fn dispatch(session: &Session, track: &Snapshot, command: Command) -> Result<bool> {
        let action = match command {
            Command::Previous => session.TrySkipPreviousAsync()?,
            Command::Next => session.TrySkipNextAsync()?,
            Command::Stop => session.TryStopAsync()?,
            Command::Toggle if track.controls.toggle => session.TryTogglePlayPauseAsync()?,
            Command::Toggle if track.playing => session.TryPauseAsync()?,
            Command::Toggle => session.TryPlayAsync()?,
            Command::Seek(seconds) => {
                let timeline = session.GetTimelineProperties()?;
                let Some(position) = seek_ticks(
                    seconds,
                    timeline.StartTime()?.Duration,
                    timeline.EndTime()?.Duration,
                    timeline.MinSeekTime().unwrap_or_default().Duration,
                    timeline.MaxSeekTime().unwrap_or_default().Duration,
                ) else {
                    return Ok(false);
                };
                session.TryChangePlaybackPositionAsync(position)?
            }
        };
        action.await
    }

    async fn poll(
        manager: &mut Option<Listener<Manager>>,
        wake: &Arc<Notify>,
    ) -> Result<Option<Selection>> {
        let listener = match manager {
            Some(manager) => manager,
            None => {
                let source = Manager::RequestAsync()?.await?;
                let current = wake_on::<Manager, CurrentSessionChangedEventArgs>(wake);
                let sessions = wake_on::<Manager, SessionsChangedEventArgs>(wake);
                manager.insert(Listener {
                    tokens: [
                        (
                            source.CurrentSessionChanged(&current),
                            Manager::RemoveCurrentSessionChanged,
                        ),
                        (
                            source.SessionsChanged(&sessions),
                            Manager::RemoveSessionsChanged,
                        ),
                    ],
                    source,
                })
            }
        };
        let manager = &listener.source;
        // GetCurrentSession can return null, or a paused session while a
        // different app is playing. Never revive a stopped or closed session.
        let current = manager.GetCurrentSession().ok();
        let mut paused = None;
        if let Some(session) = &current
            && let Some(selected) = read(session, true).await
        {
            if selected.track.playing {
                return Ok(Some(selected));
            }
            paused = Some(selected);
        }
        let sessions = manager.GetSessions()?;
        for index in 0..sessions.Size()? {
            if let Ok(session) = sessions.GetAt(index)
                && Some(&session) != current.as_ref()
                && let Some(selected) = read(&session, false).await
            {
                return Ok(Some(selected));
            }
        }
        Ok(paused)
    }

    async fn read(session: &Session, allow_paused: bool) -> Option<Selection> {
        let info = session.GetPlaybackInfo().ok()?;
        let playing = match info.PlaybackStatus().ok()? {
            Status::Playing => true,
            Status::Paused if allow_paused => false,
            _ => return None,
        };
        let media = session.TryGetMediaPropertiesAsync().ok()?.await.ok()?;
        // Do not turn a video caption into a query on a lyrics service.
        // Some music players leave this optional property unset.
        if [info.PlaybackType(), media.PlaybackType()]
            .into_iter()
            .any(|kind| {
                matches!(
                    kind.and_then(|value| value.Value()),
                    Ok(MediaPlaybackType::Video | MediaPlaybackType::Image)
                )
            })
        {
            return None;
        }
        let title = media.Title().ok()?.to_string_lossy().trim().to_owned();
        if title.is_empty() {
            return None;
        }
        let mut artist = media.Artist().unwrap_or_default().to_string_lossy();
        if artist.trim().is_empty() {
            artist = media.AlbumArtist().unwrap_or_default().to_string_lossy();
        }
        let rate = if playing {
            info.PlaybackRate()
                .and_then(|rate| rate.Value())
                .ok()
                .filter(|rate| rate.is_finite() && *rate > 0.)
                .unwrap_or(1.)
        } else {
            0.
        };
        let clock = timeline(session, rate);
        let controls = info
            .Controls()
            .map(|c| Controls {
                previous: c.IsPreviousEnabled().unwrap_or(false),
                next: c.IsNextEnabled().unwrap_or(false),
                stop: c.IsStopEnabled().unwrap_or(false),
                toggle: c.IsPlayPauseToggleEnabled().unwrap_or(false),
                play_or_pause: if playing {
                    c.IsPauseEnabled()
                } else {
                    c.IsPlayEnabled()
                }
                .unwrap_or(false),
                seek: c.IsPlaybackPositionEnabled().unwrap_or(false)
                    && clock.is_some_and(|clock| clock.end.is_some()),
            })
            .unwrap_or_default();
        let track = Snapshot {
            source: session
                .SourceAppUserModelId()
                .unwrap_or_default()
                .to_string_lossy(),
            title,
            artist: artist.trim().to_owned(),
            album: media
                .AlbumTitle()
                .unwrap_or_default()
                .to_string_lossy()
                .trim()
                .to_owned(),
            duration: clock
                .and_then(|c| c.end)
                .map(|s| s.round() as u64)
                .filter(|s| *s > 0),
            playing,
            controls,
            cover: None,
            route: 0,
            clock,
        };
        Some(Selection {
            session: session.clone(),
            track,
            media,
        })
    }

    fn timeline(session: &Session, rate: f64) -> Option<Clock> {
        let timeline = session.GetTimelineProperties().ok()?;
        let start = timeline.StartTime().unwrap_or_default().Duration;
        let length = timeline
            .EndTime()
            .unwrap_or_default()
            .Duration
            .saturating_sub(start);
        let position = timeline.Position().ok()?.Duration.saturating_sub(start);
        let updated = timeline.LastUpdatedTime().unwrap_or_default().UniversalTime;
        // Windows DateTime counts ticks since 1601, SystemTime since 1970.
        const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let now = UNIX_EPOCH_TICKS + (elapsed.as_nanos() / 100) as i64;
        Clock::sample(position, length, updated, now, rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const SECOND: i64 = 10_000_000;

    #[test]
    fn only_the_current_route_can_supply_the_missing_cover() {
        let mut track = Snapshot::test_track("A", Some(1.));
        track.follow(&State::Idle, false);
        let route = track.route;
        let mut state = State::Active(track);
        assert!(!state.attach_cover(route + 1, vec![1]));
        assert!(state.attach_cover(route, vec![2]));
        assert!(!state.attach_cover(route, vec![3]));
        assert!(!State::Idle.attach_cover(route, vec![4]));
    }

    #[test]
    fn only_the_selected_track_accepts_its_enabled_commands() {
        let mut first = Snapshot::test_track("A", Some(1.));
        first.controls = Controls {
            previous: true,
            next: true,
            play_or_pause: true,
            ..Default::default()
        };
        first.cover = Some(Arc::new(vec![1, 2]));
        first.follow(&State::Idle, false);
        let (commands, mut queue) = mpsc::channel(4);
        let (_, states) = watch::channel(State::Active(first.clone()));
        let monitor = Monitor { states, commands };
        assert!(!monitor.send(&first, Command::Stop));
        for command in [Command::Previous, Command::Toggle, Command::Next] {
            assert!(monitor.send(&first, command));
            let request = queue.try_recv().unwrap();
            assert_eq!(request.command, command);
            let mut tick = first.clone();
            tick.cover = None;
            let old = State::Active(first.clone());
            assert!(tick.follow(&old, true));
            assert!(tick.accepts(request));
            assert_eq!(tick.cover, first.cover);
            assert!(!tick.follow(&old, false));
            assert!(!tick.accepts(request));
            tick.title = "B".into();
            assert!(!tick.follow(&old, true));
            assert!(!tick.accepts(request));
        }
    }

    #[test]
    fn seek_uses_relative_seconds_and_respects_the_player_range() {
        assert_eq!(seek_ticks(2.5, SECOND, 8 * SECOND, 0, 0), Some(35_000_000));
        assert_eq!(
            seek_ticks(99., 0, 8 * SECOND, SECOND, 6 * SECOND),
            Some(6 * SECOND)
        );
        assert_eq!(seek_ticks(f64::NAN, 0, SECOND, 0, 0), None);
        assert_eq!(seek_ticks(4., 0, 0, 0, 0), None);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a Windows music session, reads only"]
    fn read_current_player_capabilities() {
        let monitor = monitor();
        let mut observed = None;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(400));
            if let State::Active(track) = &*monitor.states.borrow() {
                let route = (track.route, track.controls, track.cover.is_some());
                if observed != Some(route) {
                    println!(
                        "session={}, controls={:?}, artwork={}",
                        route.0, route.1, route.2
                    );
                    observed = Some(route);
                }
            }
        }
        assert!(observed.is_some(), "no active music session");
    }

    #[test]
    fn interpolates_from_last_update_at_playback_rate_and_clamps_to_end() {
        let clock = Clock::sample(20 * SECOND, 30 * SECOND, SECOND, 3 * SECOND, 1.5).unwrap();
        assert_eq!(clock.at(clock.observed), 23.);
        assert_eq!(clock.at(clock.observed + Duration::from_secs(2)), 26.);
        assert_eq!(clock.at(clock.observed + Duration::from_secs(9)), 30.);
    }

    #[test]
    fn metadata_only_and_invalid_times_do_not_fabricate_a_position() {
        assert!(Clock::sample(0, 0, 0, SECOND, 1.).is_none());
        assert!(Clock::sample(-1, SECOND, 0, SECOND, 1.).is_none());
        for updated in [0, SECOND, 100 * SECOND] {
            let clock = Clock::sample(SECOND, 10 * SECOND, updated, 50 * SECOND, 1.).unwrap();
            assert_eq!(clock.at(clock.observed), 1.);
        }
    }

    #[test]
    fn unchanged_timeline_survives_pause_resume_and_yields_to_a_seek() {
        let start = Instant::now();
        let sample = |time: u64, pos: i64, playing: bool| {
            let mut track = Snapshot::test_track("A", None);
            track.playing = playing;
            let mut clock = Clock::sample(
                pos * SECOND,
                180 * SECOND,
                0,
                0,
                if playing { 1. } else { 0. },
            )
            .unwrap();
            clock.observed = start + Duration::from_secs(time);
            track.clock = Some(clock);
            State::Active(track)
        };
        let at = |state: &State, time: u64| {
            let State::Active(track) = state else {
                panic!("expected active session")
            };
            track.clock.unwrap().at(start + Duration::from_secs(time))
        };
        let mut state = sample(0, 10, true);
        assert!(!state.replace(sample(2, 10, true)));
        assert!(state.replace(sample(3, 10, false)));
        assert_eq!(at(&state, 10), 13.);
        assert!(state.replace(sample(11, 10, true)));
        assert_eq!(at(&state, 12), 14.);
        assert!(state.replace(sample(13, 2, true)));
        assert_eq!(at(&state, 13), 2.);
        assert!(state.replace(State::Idle));
    }
}
