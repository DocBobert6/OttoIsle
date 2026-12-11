//! Otto Isle core — the Rust side of Otto Isle (Build 1).
//!
//! Pure Rust: zero Android / JNI / UniFFI dependencies. Owns the decisions
//! from PLAN §2 — island state machine, activity priority and the split rule,
//! media / timer / recording state, notification previews, transient alerts,
//! allowlist rules, settings model, geometry math from the cutout rect, and
//! spring animation values. Everything here is provable with `cargo test`
//! alone: all time math takes an explicit `now_ms` — the core never reads a
//! clock.
//!
//! Build 1 scope: the data model and the state machine. No live-activity
//! wiring (no MediaSession, no notification parsing, no timer UI, no settings
//! toggles) — the types exist so later builds can wire them in.

use std::fmt;

// ---------------------------------------------------------------------------
// Island state machine (PLAN §2)
// ---------------------------------------------------------------------------

/// Island states. Idle is the black pill: 120dp wide, centred on the
/// cutout (v0.1.1 device gate — the cutout-sized circle was wrong);
/// Compact is the widened pill with one line; Expanded is the wide card
/// (screen width minus 24dp, height cap 200dp); Transient is a timed
/// expansion that shrinks itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IslandState {
    Hidden,
    Idle,
    Compact,
    Expanded,
    Transient,
}

/// Events the state machine accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandEvent {
    /// The island becomes visible (overlay shown).
    Show,
    /// The island is hidden entirely.
    Hide,
    /// A persistent activity started (or is still running).
    ActivityStarted,
    /// The current persistent activity ended.
    ActivityEnded,
    /// Long-press / swipe down on the pill.
    Expand,
    /// Tap outside the expanded view / long-press to collapse.
    Collapse,
    /// A transient alert (charging / earbuds / mode / notification preview /
    /// unlock) begins and pre-empts the current state briefly.
    TransientBegin,
    /// A transient alert's lifetime ran out.
    TransientEnd,
}

/// Rejected transition: the event is illegal from the current state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionError {
    pub from: IslandState,
    pub event: IslandEvent,
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "illegal island transition: {:?} from {:?}",
            self.event, self.from
        )
    }
}

impl std::error::Error for TransitionError {}

/// The island state machine. Starts `Hidden`; Build 1's snapshot is Idle by
/// construction once the overlay is shown.
#[derive(Clone, Debug)]
pub struct IslandStateMachine {
    state: IslandState,
    /// State a transient alert returns to when it expires.
    return_to: IslandState,
}

impl Default for IslandStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl IslandStateMachine {
    pub fn new() -> Self {
        Self {
            state: IslandState::Hidden,
            return_to: IslandState::Idle,
        }
    }

    pub fn state(&self) -> IslandState {
        self.state
    }

    /// Is the island visible in any form (anything but Hidden)?
    pub fn is_visible(&self) -> bool {
        self.state != IslandState::Hidden
    }

    /// Apply one event. Illegal transitions are rejected with an error and
    /// leave the state unchanged.
    pub fn transition(&mut self, event: IslandEvent) -> Result<(), TransitionError> {
        use IslandEvent::*;
        use IslandState::*;
        let next = match (self.state, event) {
            (Hidden, Show) => Idle,
            (Hidden, Hide) => Hidden,
            (Hidden, _) => {
                return Err(TransitionError {
                    from: self.state,
                    event,
                })
            }

            (Idle, Hide) => Hidden,
            (Idle, Show) => Idle,
            (Idle, ActivityStarted) => Compact,
            (Idle, ActivityEnded) => Idle,
            (Idle, Collapse) => Idle,
            (Idle, TransientBegin) => Transient,
            (Idle, Expand) | (Idle, TransientEnd) => {
                return Err(TransitionError {
                    from: self.state,
                    event,
                })
            }

            (Compact, Hide) => Hidden,
            (Compact, Show) => Compact,
            (Compact, ActivityStarted) => Compact,
            (Compact, ActivityEnded) => Idle,
            (Compact, Expand) => Expanded,
            (Compact, Collapse) => Compact,
            (Compact, TransientBegin) => Transient,
            (Compact, TransientEnd) => {
                return Err(TransitionError {
                    from: self.state,
                    event,
                })
            }

            (Expanded, Hide) => Hidden,
            (Expanded, Show) => Expanded,
            (Expanded, ActivityStarted) => Expanded,
            (Expanded, ActivityEnded) => Compact,
            (Expanded, Expand) => Expanded,
            (Expanded, Collapse) => Compact,
            (Expanded, TransientBegin) => Transient,
            (Expanded, TransientEnd) => {
                return Err(TransitionError {
                    from: self.state,
                    event,
                })
            }

            (Transient, Hide) => Hidden,
            (Transient, ActivityStarted) => Transient,
            (Transient, ActivityEnded) => Transient,
            (Transient, TransientEnd) => self.return_to,
            (Transient, _) => {
                return Err(TransitionError {
                    from: self.state,
                    event,
                })
            }
        };
        if self.state != Transient && next == Transient {
            // Entering a transient: remember where to return to.
            self.return_to = self.state;
        }
        if self.state == Transient && next != Transient {
            // Leaving a transient any other way forgets the return state.
            self.return_to = Idle;
        }
        self.state = next;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Activity kinds and priority (PLAN §2 — decided order)
// ---------------------------------------------------------------------------

/// Only kinds Robert kept for v1. No other kind may be added without his word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Music,
    Timer,
    Notification,
    Call,
    Navigation,
    Recording,
    Charging,
    Earbuds,
    ModeAlert,
    Unlock,
}

impl Kind {
    /// Priority rank among persistent activities, lowest number first.
    /// Decided order: Calls > Timer > Navigation > Music > Recording.
    /// Notification previews and transient alerts pre-empt briefly and are
    /// NOT in the priority list — they return `None`.
    pub fn priority_rank(&self) -> Option<u8> {
        match self {
            Kind::Call => Some(0),
            Kind::Timer => Some(1),
            Kind::Navigation => Some(2),
            Kind::Music => Some(3),
            Kind::Recording => Some(4),
            _ => None,
        }
    }

    /// Persistent activities live in the island until they end; transient /
    /// preview kinds show briefly and then the island returns to the
    /// highest-priority persistent activity.
    pub fn is_persistent(&self) -> bool {
        self.priority_rank().is_some()
    }

    /// True if `self` outranks `other` in the decided priority order.
    /// A kind outside the priority list never outranks a listed kind.
    pub fn outranks(&self, other: &Kind) -> bool {
        match (self.priority_rank(), other.priority_rank()) {
            (Some(a), Some(b)) => a < b,
            (Some(_), None) => true,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Transient durations (PLAN §3 — pure time math, no clock in the core)
// ---------------------------------------------------------------------------

/// Transient lifetime in milliseconds. Charging / earbuds / mode alerts:
/// 3000ms. Notification previews: 5000ms. Unlock animation: 1000ms.
/// Persistent kinds are not transient: 0.
pub fn transient_duration_ms(kind: Kind) -> u64 {
    match kind {
        Kind::Charging | Kind::Earbuds | Kind::ModeAlert => 3_000,
        Kind::Notification => 5_000,
        Kind::Unlock => 1_000,
        _ => 0,
    }
}

/// True once `now_ms` has reached `started_at_ms + duration_ms` (boundary
/// inclusive: at exactly the duration the transient is over).
pub fn transient_expired(started_at_ms: u64, duration_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(started_at_ms) >= duration_ms
}

// ---------------------------------------------------------------------------
// Island activity, split rule, queue (PLAN §2)
// ---------------------------------------------------------------------------

/// One live activity shown in the island.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandActivity {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    /// Icon identifier (resource name / package icon key — Kotlin resolves it).
    pub icon: String,
    /// 0.0..=1.0 progress where the kind has one (music seek, timer).
    pub progress: Option<f32>,
    /// Action identifiers the shell maps to intents (e.g. "TogglePlay").
    pub actions: Vec<String>,
    pub owning_package: String,
    /// Milliseconds since an arbitrary epoch, supplied by the caller.
    pub started_at_ms: u64,
}

impl IslandActivity {
    pub fn new(kind: Kind, title: impl Into<String>, owning_package: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            subtitle: String::new(),
            icon: String::new(),
            progress: None,
            actions: Vec::new(),
            owning_package: owning_package.into(),
            started_at_ms: 0,
        }
    }
}

/// Where a newly added activity lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// In the main pill.
    Primary,
    /// In the small black circle beside the main pill.
    Secondary,
    /// Waiting — a third activity never renders.
    Queued,
    /// Not a persistent kind (notification preview / transient alert): it
    /// pre-empts briefly instead of taking a slot.
    NotPersistent,
}

/// The rendered pair plus the queue. Max 2 activities render; a third waits
/// in the queue and never renders.
#[derive(Clone, Debug, Default)]
pub struct IslandSet {
    primary: Option<IslandActivity>,
    secondary: Option<IslandActivity>,
    queue: Vec<IslandActivity>,
}

impl IslandSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn primary(&self) -> Option<&IslandActivity> {
        self.primary.as_ref()
    }

    pub fn secondary(&self) -> Option<&IslandActivity> {
        self.secondary.as_ref()
    }

    pub fn queue(&self) -> &[IslandActivity] {
        &self.queue
    }

    /// Number of activities rendered (0, 1, or 2 — never more).
    pub fn rendered_count(&self) -> usize {
        self.primary.is_some() as usize + self.secondary.is_some() as usize
    }

    /// Add an activity. Persistent kinds are ranked by the decided priority
    /// order; the top two render, the rest queue. A higher-priority arrival
    /// demotes the current primary to secondary and the secondary to the
    /// queue — nothing is lost.
    ///
    /// One activity per kind: re-adding a kind replaces its existing entry
    /// (a new track on the same music session updates the entry instead of
    /// duplicating it into a second slot).
    pub fn add(&mut self, activity: IslandActivity) -> Placement {
        if !activity.kind.is_persistent() {
            return Placement::NotPersistent;
        }
        let new_kind = activity.kind;
        let mut all: Vec<IslandActivity> = Vec::new();
        if let Some(a) = self.primary.take() {
            if a.kind != new_kind {
                all.push(a);
            }
        }
        if let Some(a) = self.secondary.take() {
            if a.kind != new_kind {
                all.push(a);
            }
        }
        all.extend(self.queue.drain(..).filter(|a| a.kind != new_kind));
        all.push(activity);
        // Stable sort by priority rank; equal ranks keep arrival order.
        // Kinds are unique per set in practice (one timer, one call, ...),
        // so the new activity is identified by its kind after the sort.
        all.sort_by_key(|a| a.kind.priority_rank().unwrap_or(u8::MAX));
        self.primary = all.first().cloned();
        self.secondary = all.get(1).cloned();
        self.queue = all.into_iter().skip(2).collect();
        if self.primary.as_ref().map(|a| a.kind) == Some(new_kind) {
            Placement::Primary
        } else if self.secondary.as_ref().map(|a| a.kind) == Some(new_kind) {
            Placement::Secondary
        } else {
            Placement::Queued
        }
    }

    /// Tap the small circle: primary and secondary swap.
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.primary, &mut self.secondary);
    }

    /// Remove the activity of the given kind. The secondary promotes to the
    /// main pill and the queue head becomes secondary — no activity is lost
    /// or duplicated.
    pub fn remove(&mut self, kind: Kind) {
        let mut all: Vec<IslandActivity> = Vec::new();
        if let Some(a) = self.primary.take() {
            if a.kind != kind {
                all.push(a);
            }
        }
        if let Some(a) = self.secondary.take() {
            if a.kind != kind {
                all.push(a);
            }
        }
        all.extend(self.queue.drain(..).filter(|a| a.kind != kind));
        all.sort_by_key(|a| a.kind.priority_rank().unwrap_or(u8::MAX));
        self.primary = all.first().cloned();
        self.secondary = all.get(1).cloned();
        self.queue = all.into_iter().skip(2).collect();
    }
}

// ---------------------------------------------------------------------------
// Media / timer / recording state (PLAN §2)
// ---------------------------------------------------------------------------

/// Now-playing state. `accent_color` is the dominant colour pulled from the
/// album artwork (music only). No album art → no accent colour (white icons
/// only), never a guessed colour.
///
/// `position_ms` is the playback position at `updated_at_ms` — a monotonic
/// millisecond clock in the shell's time base (`elapsedRealtime`). While
/// playing, the live position advances from that observation; while paused
/// it stays frozen. The shell reports a fresh observation on every
/// MediaSession callback, so a kill-and-relaunch re-syncs from the live
/// session and can never show a stale track or a stale position.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaState {
    pub track: String,
    pub artist: String,
    pub has_album_art: bool,
    pub accent_color: Option<u32>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
    pub updated_at_ms: u64,
    pub owning_package: String,
}

impl MediaState {
    pub fn new(
        track: impl Into<String>,
        artist: impl Into<String>,
        owning_package: impl Into<String>,
    ) -> Self {
        Self {
            track: track.into(),
            artist: artist.into(),
            has_album_art: false,
            accent_color: None,
            position_ms: 0,
            duration_ms: 0,
            playing: false,
            updated_at_ms: 0,
            owning_package: owning_package.into(),
        }
    }

    /// True when there is a track to show. An empty track means no music
    /// is live — the island returns to idle.
    pub fn has_track(&self) -> bool {
        !self.track.is_empty()
    }

    /// Live playback position at `now_ms`: while playing it advances from
    /// the last observation, clamped to the duration (when known); while
    /// paused it is frozen at the observation.
    pub fn position_now(&self, now_ms: u64) -> u64 {
        media_position_now(
            self.position_ms,
            self.duration_ms,
            self.playing,
            self.updated_at_ms,
            now_ms,
        )
    }

    /// Seek position as 0.0..=1.0; 0.0 when there is no duration.
    pub fn progress(&self, now_ms: u64) -> f32 {
        media_progress(
            self.position_ms,
            self.duration_ms,
            self.playing,
            self.updated_at_ms,
            now_ms,
        )
    }

    /// Apply a seek: the position becomes `requested_ms` clamped to
    /// [0, duration] (unclamped when the duration is unknown), observed
    /// at `now_ms`. Returns the position actually applied.
    pub fn seek_to(&mut self, requested_ms: u64, now_ms: u64) -> u64 {
        let applied = media_seek_clamped(requested_ms, self.duration_ms);
        self.position_ms = applied;
        self.updated_at_ms = now_ms;
        applied
    }

    /// Apply a fresh MediaSession reading: playing flag plus the observed
    /// position, both stamped at `now_ms`.
    pub fn update_playback(&mut self, playing: bool, position_ms: u64, now_ms: u64) {
        self.playing = playing;
        self.position_ms = position_ms;
        self.updated_at_ms = now_ms;
    }

    /// True once the track has played through (live position reached the
    /// duration). A track with an unknown duration never reports ended —
    /// the session callback is the authority there.
    pub fn has_ended(&self, now_ms: u64) -> bool {
        self.duration_ms != 0 && self.position_now(now_ms) >= self.duration_ms
    }
}

/// Live playback position at `now_ms` from one observation: while playing
/// it advances from the observation, clamped to the duration (when known);
/// while paused it is frozen at the observation.
pub fn media_position_now(
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    updated_at_ms: u64,
    now_ms: u64,
) -> u64 {
    if !playing {
        return position_ms;
    }
    let advanced = position_ms.saturating_add(now_ms.saturating_sub(updated_at_ms));
    if duration_ms == 0 {
        advanced
    } else {
        advanced.min(duration_ms)
    }
}

/// Seek position as 0.0..=1.0 from one observation; 0.0 when there is no
/// duration.
pub fn media_progress(
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    updated_at_ms: u64,
    now_ms: u64,
) -> f32 {
    if duration_ms == 0 {
        0.0
    } else {
        (media_position_now(position_ms, duration_ms, playing, updated_at_ms, now_ms) as f32
            / duration_ms as f32)
            .clamp(0.0, 1.0)
    }
}

/// Clamp a seek request to [0, duration]. With an unknown duration (0) the
/// request passes through unchanged — the player is the authority there.
pub fn media_seek_clamped(requested_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms == 0 {
        requested_ms
    } else {
        requested_ms.min(duration_ms)
    }
}

/// Dominant accent colour from downsampled album-art pixels (Phase 0
/// method: computed in the core from the art bytes, so the colour is a
/// Rust-owned snapshot value, not a Kotlin guess).
///
/// The shell decodes the art and hands over raw ARGB pixels (already
/// downsampled — a 64x64 grid is plenty); the core only decides which
/// colour wins. Pixels are bucketed 32-per-channel (512 buckets); the
/// winning bucket's average colour is the accent, so the result is a real
/// colour from the art, not a quantised grid value.
///
/// Ignored — they would be invisible or read as "no accent" on the pure
/// black island: transparent pixels (alpha < 128), near-black (brightest
/// channel < 32), near-white (darkest channel > 235), and greys
/// (channel spread < 32). Returns `None` when no pixel carries a usable
/// colour: no art → no accent, white icons only, never a guessed colour.
/// Ties break toward the lowest bucket index, so the result is
/// deterministic for the same pixels.
pub fn dominant_accent_color(pixels: &[u32]) -> Option<u32> {
    const BUCKET: u32 = 32;
    const BUCKETS_PER_CHANNEL: u32 = 256 / BUCKET; // 8
    let mut counts = [0u32; 512];
    let mut sums = [(0u64, 0u64, 0u64); 512];
    for &px in pixels {
        let a = (px >> 24) & 0xFF;
        if a < 128 {
            continue;
        }
        let r = (px >> 16) & 0xFF;
        let g = (px >> 8) & 0xFF;
        let b = px & 0xFF;
        let brightest = r.max(g).max(b);
        let darkest = r.min(g).min(b);
        if brightest < 32 || darkest > 235 || brightest - darkest < 32 {
            continue;
        }
        let idx = (((r / BUCKET) * BUCKETS_PER_CHANNEL + (g / BUCKET)) * BUCKETS_PER_CHANNEL
            + (b / BUCKET)) as usize;
        counts[idx] += 1;
        sums[idx].0 += r as u64;
        sums[idx].1 += g as u64;
        sums[idx].2 += b as u64;
    }
    let mut best: Option<usize> = None;
    for (i, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        // Strict `>`: the first (lowest-index) bucket keeps a tie.
        if best.is_none_or(|b| count > counts[b]) {
            best = Some(i);
        }
    }
    best.map(|i| {
        let n = counts[i] as u64;
        let r = (sums[i].0 / n) as u32;
        let g = (sums[i].1 / n) as u32;
        let b = (sums[i].2 / n) as u32;
        0xFF00_0000 | (r << 16) | (g << 8) | b
    })
}

/// Shared elapsed / countdown machine: a timer counts down from a duration,
/// a recording counts up from zero. All math is pure `now_ms` arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElapsedCountdown {
    /// Total duration for a countdown; 0 for a count-up (recording).
    pub total_ms: u64,
    pub started_at_ms: u64,
    pub running: bool,
    /// Remaining time frozen at the moment of pausing.
    pub remaining_when_paused_ms: u64,
}

impl ElapsedCountdown {
    pub fn countdown(total_ms: u64, started_at_ms: u64) -> Self {
        Self {
            total_ms,
            started_at_ms,
            running: true,
            remaining_when_paused_ms: total_ms,
        }
    }

    pub fn count_up(started_at_ms: u64) -> Self {
        Self {
            total_ms: 0,
            started_at_ms,
            running: true,
            remaining_when_paused_ms: 0,
        }
    }

    /// Milliseconds elapsed since start (0 while paused is not modelled here
    /// — pausing freezes `remaining_when_paused_ms` instead).
    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        if self.running {
            now_ms.saturating_sub(self.started_at_ms)
        } else {
            self.total_ms.saturating_sub(self.remaining_when_paused_ms)
        }
    }

    /// Milliseconds remaining on a countdown; 0 once expired. Count-ups
    /// report 0 (they have no end).
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        if self.total_ms == 0 {
            return 0;
        }
        if self.running {
            self.total_ms.saturating_sub(self.elapsed_ms(now_ms))
        } else {
            self.remaining_when_paused_ms
        }
    }

    /// A countdown is expired once its duration has fully elapsed (boundary
    /// inclusive). A count-up never expires.
    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.total_ms != 0 && self.remaining_ms(now_ms) == 0
    }

    /// Pause: freeze the remaining time.
    pub fn pause(&mut self, now_ms: u64) {
        if self.running {
            self.remaining_when_paused_ms = self.remaining_ms(now_ms);
            self.running = false;
        }
    }

    /// Resume: restart the clock from the frozen remaining time.
    pub fn resume(&mut self, now_ms: u64) {
        if !self.running {
            self.started_at_ms =
                now_ms.saturating_sub(self.total_ms.saturating_sub(self.remaining_when_paused_ms));
            self.running = true;
        }
    }
}

/// Timer / stopwatch countdown state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerState {
    pub label: String,
    pub clock: ElapsedCountdown,
}

impl TimerState {
    pub fn new(label: impl Into<String>, duration_ms: u64, started_at_ms: u64) -> Self {
        Self {
            label: label.into(),
            clock: ElapsedCountdown::countdown(duration_ms, started_at_ms),
        }
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.clock.remaining_ms(now_ms)
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.clock.is_expired(now_ms)
    }

    /// Compact pill text: mm:ss.
    pub fn compact_text(&self, now_ms: u64) -> String {
        format_mm_ss(self.remaining_ms(now_ms))
    }
}

/// What is being recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingKind {
    Screen,
    VoiceMemo,
}

/// Recording state — elapsed time on the same machine as the timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingState {
    pub kind: RecordingKind,
    pub clock: ElapsedCountdown,
}

impl RecordingState {
    pub fn new(kind: RecordingKind, started_at_ms: u64) -> Self {
        Self {
            kind,
            clock: ElapsedCountdown::count_up(started_at_ms),
        }
    }

    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        self.clock.elapsed_ms(now_ms)
    }

    /// Compact pill text: elapsed mm:ss (the red dot is drawn by Kotlin).
    pub fn compact_text(&self, now_ms: u64) -> String {
        format_mm_ss(self.elapsed_ms(now_ms))
    }
}

/// Format milliseconds as mm:ss (hours fold into minutes).
pub fn format_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1_000;
    format!("{:02}:{:02}", total_secs / 60, total_secs % 60)
}

// ---------------------------------------------------------------------------
// Notification preview, transient alert, allowlist, settings (PLAN §2)
// ---------------------------------------------------------------------------

/// A notification preview: 5s in compact, then the island shrinks back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPreview {
    pub package: String,
    pub app_icon: String,
    pub title: String,
    pub snippet: String,
    pub full_text: String,
    pub can_reply: bool,
    pub posted_at_ms: u64,
}

/// A transient alert: charging / earbuds / mode — 3s lifetime, Rust-owned
/// countdown. `expires_at_ms` is set by the caller from
/// `started_at_ms + transient_duration_ms(kind)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransientAlert {
    pub kind: Kind,
    pub icon: String,
    pub text: String,
    pub expires_at_ms: u64,
}

impl TransientAlert {
    pub fn new(kind: Kind, text: impl Into<String>, started_at_ms: u64) -> Self {
        Self {
            icon: String::new(),
            text: text.into(),
            expires_at_ms: started_at_ms.saturating_add(transient_duration_ms(kind)),
            kind,
        }
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.expires_at_ms.saturating_sub(now_ms)
    }
}

/// Notification allowlist: messaging apps on by default; everything else off
/// until added in Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowlist {
    pub messaging_only_default: bool,
    pub extra_packages: Vec<String>,
}

impl Default for Allowlist {
    fn default() -> Self {
        Self {
            messaging_only_default: true,
            extra_packages: Vec::new(),
        }
    }
}

impl Allowlist {
    /// `is_messaging_app` comes from the shell's classification; the core
    /// only applies the rule.
    pub fn is_allowed(&self, package: &str, is_messaging_app: bool) -> bool {
        if self.extra_packages.iter().any(|p| p == package) {
            return true;
        }
        self.messaging_only_default && is_messaging_app
    }
}

/// Settings model: one toggle per kept feature, plus the allowlist and the
/// manual pill geometry overrides (Build 3). No colour settings.
///
/// No `Eq`: `PillGeometry` holds `f32` values, which have no total
/// equality, so `Settings` is `PartialEq` only.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub music_enabled: bool,
    pub timer_enabled: bool,
    pub notification_enabled: bool,
    pub calls_enabled: bool,
    pub navigation_enabled: bool,
    pub recording_enabled: bool,
    pub charging_enabled: bool,
    pub earbuds_enabled: bool,
    pub mode_alerts_enabled: bool,
    pub unlock_animation_enabled: bool,
    pub lock_screen_enabled: bool,
    pub split_enabled: bool,
    /// Manual pill size/position overrides (Build 3). Default = automatic
    /// (the cutout-derived pill); see `PillGeometry`.
    pub pill_geometry: PillGeometry,
    pub allowlist: Allowlist,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            music_enabled: true,
            timer_enabled: true,
            notification_enabled: true,
            calls_enabled: true,
            navigation_enabled: true,
            recording_enabled: true,
            charging_enabled: true,
            earbuds_enabled: true,
            mode_alerts_enabled: true,
            unlock_animation_enabled: true,
            lock_screen_enabled: true,
            split_enabled: true,
            pill_geometry: PillGeometry::default(),
            allowlist: Allowlist::default(),
        }
    }
}

impl Settings {
    /// Is the feature behind this kind enabled? Transient kinds map to their
    /// own toggles; Notification maps to the notification toggle.
    pub fn is_enabled(&self, kind: Kind) -> bool {
        match kind {
            Kind::Music => self.music_enabled,
            Kind::Timer => self.timer_enabled,
            Kind::Notification => self.notification_enabled,
            Kind::Call => self.calls_enabled,
            Kind::Navigation => self.navigation_enabled,
            Kind::Recording => self.recording_enabled,
            Kind::Charging => self.charging_enabled,
            Kind::Earbuds => self.earbuds_enabled,
            Kind::ModeAlert => self.mode_alerts_enabled,
            Kind::Unlock => self.unlock_animation_enabled,
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry (PLAN §3, §6)
// ---------------------------------------------------------------------------

/// A pixel rectangle: left/top inclusive, right/bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
}

/// Idle pill width, in dp — a real pill, wider than tall, centred on the
/// cutout (v0.1.1 device gate: the cutout-sized circle was wrong — the
/// idle state must read as a pill). 120dp stays well clear of Otto's edge
/// UI (pills, battery, clock, status bubbles) on a 1080px-wide screen.
pub const IDLE_PILL_WIDTH_DP: f32 = 120.0;
/// Idle pill padding around the cutout's height, in dp — "only a few dp of
/// padding so it reads as one shape". Top and bottom only now: the width
/// is the fixed 120dp above, never the cutout width.
pub const IDLE_PILL_PADDING_DP: f32 = 4.0;
/// Fallback cutout width (dp) when the device reports a zero-size cutout.
pub const FALLBACK_CUTOUT_WIDTH_DP: f32 = 100.0;

/// Idle pill rect from the real cutout rect.
///
/// - Automatic pill is 120dp wide, centred horizontally on the cutout
///   centre, with cutout height + 4dp padding top and bottom — a real
///   pill (wider than tall), never taller than the status bar, never
///   wider than the screen.
/// - Clamped to the screen and to the status-bar height, so the
///   automatic idle pill can never cover an Otto pill, battery, clock, or
///   status bubble. This status-bar limit is automatic-only: manual
///   overrides (`effective_pill_rect`) are honoured as set and clamped
///   only to the screen (Robert, 2026-12-11).
/// - Zero-size cutout fallback: a centred 100dp-wide cutout at status-bar
///   height, so the island still renders instead of vanishing; the pill
///   is still 120dp wide, centred on the screen.
pub fn pill_rect_for_cutout(
    cutout: Rect,
    status_bar_height_px: i32,
    screen_width_px: i32,
    screen_height_px: i32,
    density: f32,
) -> Rect {
    let density = if density > 0.0 { density } else { 1.0 };
    let pad = (IDLE_PILL_PADDING_DP * density).round() as i32;
    let status_bar_height_px = status_bar_height_px.max(0);
    let screen_width_px = screen_width_px.max(0);
    let screen_height_px = screen_height_px.max(0);

    let cutout = if cutout.is_empty() {
        let w = (FALLBACK_CUTOUT_WIDTH_DP * density).round() as i32;
        let left = (screen_width_px - w) / 2;
        Rect {
            left: left.max(0),
            top: 0,
            right: (left + w).min(screen_width_px),
            bottom: status_bar_height_px.min(screen_height_px),
        }
    } else {
        cutout
    };

    // Width is fixed: 120dp, centred on the cutout centre. `left + width`
    // (not centre + half-width) keeps the width exact when the pixel
    // width is odd.
    let width = (IDLE_PILL_WIDTH_DP * density).round() as i32;
    let centre_x = (cutout.left + cutout.right) / 2;
    let mut left = (centre_x - width / 2).max(0);
    let mut right = (left + width).min(screen_width_px);
    // Screen narrower than the pill: pin to the left edge rather than
    // returning a short or negative-width rect.
    if right - left < width {
        left = (right - width).max(0);
    }
    let mut top = (cutout.top - pad).max(0);
    let mut bottom = (cutout.bottom + pad).min(status_bar_height_px);
    // Never taller than the status bar, even if the cutout rect was padded
    // by the skin (PLAN §6 sanity check).
    if bottom - top > status_bar_height_px {
        top = 0;
        bottom = status_bar_height_px;
    }
    if bottom < top {
        bottom = top;
    }
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// Manual pill size/position overrides (Build 3, Settings).
///
/// `width_dp` / `height_dp` replace the automatic size when `Some`;
/// `None` means "automatic" (the cutout-derived value from
/// `pill_rect_for_cutout`). Offsets shift the pill from its automatic
/// position, in dp; 0 means no shift. Everything is in dp so the same
/// geometry survives a density change; the shell converts with the live
/// density when it applies the rect. Manual values are honoured as set
/// (Robert, 2026-12-11): a manual height may exceed the status bar and a
/// manual offset may move the pill below it — only the screen bounds
/// clamp manual geometry. The status-bar limit applies to the automatic
/// geometry only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillGeometry {
    pub width_dp: Option<f32>,
    pub height_dp: Option<f32>,
    pub offset_x_dp: f32,
    pub offset_y_dp: f32,
}

impl Default for PillGeometry {
    fn default() -> Self {
        Self {
            width_dp: None,
            height_dp: None,
            offset_x_dp: 0.0,
            offset_y_dp: 0.0,
        }
    }
}

impl PillGeometry {
    /// True when nothing is overridden and both offsets are zero — the
    /// automatic pill, exactly as `pill_rect_for_cutout` computes it.
    /// (`-0.0` counts as zero: `-0.0 == 0.0` in Rust.)
    pub fn is_default(&self) -> bool {
        self.width_dp.is_none()
            && self.height_dp.is_none()
            && self.offset_x_dp == 0.0
            && self.offset_y_dp == 0.0
    }
}

/// Idle pill rect with the manual size/position overrides applied
/// (Build 3).
///
/// - Base = `pill_rect_for_cutout(...)` with the same arguments.
/// - Default geometry (no overrides, zero offsets) returns the base rect
///   EXACTLY — no rounding drift from re-deriving the centre or size.
/// - Otherwise: width = the `width_dp` override converted with the
///   density (rounded to px) or the base width; height likewise; the rect
///   is centred on the base rect's centre plus the offsets converted with
///   the density.
/// - Manual settings are honoured fully (Robert, 2026-12-11): the
///   status-bar limit applies to the automatic geometry only, so a
///   manual height may be taller than the status bar and a manual
///   vertical offset may move the pill below the status-bar band.
///   `status_bar_height_px` is used only to compute the automatic base.
/// - Hard clamps for manual geometry (never violated, whatever the
///   overrides say): left >= 0, right <= screen width, top >= 0,
///   bottom <= screen height, width and height at least 1px. A width
///   override wider than the screen pins to the screen width; a height
///   override taller than the screen pins to the screen height.
///   Density <= 0 behaves as 1.0, the same convention as
///   `pill_rect_for_cutout`. Non-finite override values are treated as
///   unset (width/height) or zero (offsets).
pub fn effective_pill_rect(
    cutout: Rect,
    status_bar_height_px: i32,
    screen_width_px: i32,
    screen_height_px: i32,
    density: f32,
    geometry: PillGeometry,
) -> Rect {
    let base = pill_rect_for_cutout(
        cutout,
        status_bar_height_px,
        screen_width_px,
        screen_height_px,
        density,
    );
    if geometry.is_default() {
        return base;
    }
    let density = if density > 0.0 { density } else { 1.0 };
    let screen_width_px = screen_width_px.max(0);
    let screen_height_px = screen_height_px.max(0);

    // Non-finite overrides are nonsense from a slider: treat them as
    // unset (size) or zero (offset) rather than letting a NaN through the
    // float-to-int cast (which saturates to 0).
    let width_dp = geometry.width_dp.filter(|w| w.is_finite());
    let height_dp = geometry.height_dp.filter(|h| h.is_finite());
    let offset_x_dp = if geometry.offset_x_dp.is_finite() {
        geometry.offset_x_dp
    } else {
        0.0
    };
    let offset_y_dp = if geometry.offset_y_dp.is_finite() {
        geometry.offset_y_dp
    } else {
        0.0
    };

    // Size: override (rounded to px) or the automatic base size. Never
    // 0 or negative — pin to 1px. Manual size is honoured as set and
    // clamped only to the screen: wider than the screen pins to the
    // screen width, taller than the screen pins to the screen height.
    // In particular a manual height taller than the status bar stands.
    let mut width = match width_dp {
        Some(w) => (w * density).round() as i32,
        None => base.width(),
    }
    .max(1);
    if width > screen_width_px {
        width = screen_width_px.max(1);
    }
    let mut height = match height_dp {
        Some(h) => (h * density).round() as i32,
        None => base.height(),
    }
    .max(1);
    if height > screen_height_px {
        height = screen_height_px.max(1);
    }

    // Position: centred on the base rect's centre plus the offsets.
    // `left + width` (not centre + half-width) keeps the width exact when
    // the pixel width is odd — the same convention as pill_rect_for_cutout.
    // i64 + saturating arithmetic: a huge finite offset saturates the
    // float-to-int cast, and centre + offset must not overflow before
    // the screen clamp below pulls the rect back inside.
    let centre_x = (i64::from(base.left) + i64::from(base.right)) / 2;
    let centre_y = (i64::from(base.top) + i64::from(base.bottom)) / 2;
    let offset_x = (offset_x_dp * density).round() as i64;
    let offset_y = (offset_y_dp * density).round() as i64;
    let left = centre_x
        .saturating_add(offset_x)
        .saturating_sub(i64::from(width) / 2);
    let top = centre_y
        .saturating_add(offset_y)
        .saturating_sub(i64::from(height) / 2);
    // Shift the rect back inside the screen, preserving its exact size:
    // left in [0, screen width - width], top in
    // [0, screen height - height] — NOT the status-bar band, so a manual
    // offset can move the pill below the bar. (A degenerate zero-size
    // screen cannot hold both the >= 1px size rule and the bounds rule;
    // size wins there, pinned at the origin.)
    let max_left = (i64::from(screen_width_px) - i64::from(width)).max(0);
    let max_top = (i64::from(screen_height_px) - i64::from(height)).max(0);
    let left = left.clamp(0, max_left) as i32;
    let top = top.clamp(0, max_top) as i32;
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Persistence format for `PillGeometry` (Build 3): a versioned
/// `key=value` text string, std-only, no serde.
///
/// ```text
/// v1;w=120.5;h=;x=8;y=-4.25
/// ```
///
/// Keys: `w` = width override in dp (empty = automatic / `None`),
/// `h` = height override in dp (empty = automatic), `x` = horizontal
/// offset in dp, `y` = vertical offset in dp. All four keys are always
/// written, so the string is stable across writes; `f32` values use
/// Rust's `Display`, whose shortest round-trip form parses back to the
/// exact same bits.
///
/// Migration-safe by construction: decode ignores unknown keys, missing
/// keys fall back to defaults, and anything without the exact `v1;`
/// prefix — garbage, an empty string, a future version — decodes to the
/// default geometry. Decode never panics on any input. Non-finite values
/// are not representable: encode writes them as unset (`w`/`h`) or `0`
/// (`x`/`y`), and decode ignores a non-finite value for its key.
pub fn pill_geometry_encode(geometry: &PillGeometry) -> String {
    fn fmt_opt(v: Option<f32>) -> String {
        match v.filter(|x| x.is_finite()) {
            Some(x) => format!("{x}"),
            None => String::new(),
        }
    }
    fn fmt_num(v: f32) -> String {
        if v.is_finite() {
            format!("{v}")
        } else {
            "0".to_string()
        }
    }
    format!(
        "v1;w={};h={};x={};y={}",
        fmt_opt(geometry.width_dp),
        fmt_opt(geometry.height_dp),
        fmt_num(geometry.offset_x_dp),
        fmt_num(geometry.offset_y_dp),
    )
}

/// Decode a string written by [`pill_geometry_encode`]. See that function
/// for the format and the migration guarantees. Never panics.
pub fn pill_geometry_decode(encoded: &str) -> PillGeometry {
    let mut geometry = PillGeometry::default();
    let mut parts = encoded.split(';');
    if parts.next().map(str::trim) != Some("v1") {
        return geometry;
    }
    for part in parts {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "w" => geometry.width_dp = parse_opt_dp(value),
            "h" => geometry.height_dp = parse_opt_dp(value),
            "x" => {
                if let Some(v) = parse_dp(value) {
                    geometry.offset_x_dp = v;
                }
            }
            "y" => {
                if let Some(v) = parse_dp(value) {
                    geometry.offset_y_dp = v;
                }
            }
            _ => {} // Unknown key: ignored (forward compatibility).
        }
    }
    geometry
}

/// Parse one dp value for `w`/`h`: empty means "unset" (`None`); an
/// unparsable or non-finite value is `None` too, so the caller falls back
/// to the default for that key.
fn parse_opt_dp(value: &str) -> Option<f32> {
    if value.is_empty() {
        None
    } else {
        parse_dp(value)
    }
}

/// Parse one dp value, accepting only finite numbers. (`"1e999"` parses
/// to infinity in Rust — the finiteness check catches that too.)
fn parse_dp(value: &str) -> Option<f32> {
    value.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Expanded card width: screen width minus 24dp total (12dp each side).
pub fn expanded_width_px(screen_width_px: i32, density: f32) -> i32 {
    let density = if density > 0.0 { density } else { 1.0 };
    let margin = (12.0 * density).round() as i32;
    (screen_width_px - 2 * margin).max(0)
}

/// Expanded card height cap: 200dp max (a cap, not a fixed height).
pub fn expanded_height_cap_px(density: f32) -> i32 {
    let density = if density > 0.0 { density } else { 1.0 };
    (200.0 * density).round() as i32
}

// ---------------------------------------------------------------------------
// Spring animation values (PLAN §3 — 250–300ms, no big bounce)
// ---------------------------------------------------------------------------

/// Spring parameters for the 250–300ms morph. Critically damped
/// (`damping_ratio` 1.0) so there is no big bounce — the pill stretches like
/// one shape, it does not overshoot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    pub duration_ms: u32,
    pub stiffness: f32,
    pub damping_ratio: f32,
}

/// Decided spring: 275ms (midpoint of the 250–300ms window), stiffness 580,
/// critically damped.
pub fn spring_params() -> SpringParams {
    SpringParams {
        duration_ms: 275,
        stiffness: 580.0,
        damping_ratio: 1.0,
    }
}

/// Normalised morph progress 0.0..=1.0 for a critically damped spring:
/// `1 - (1 + ωt)·e^(-ωt)` with `ω = sqrt(stiffness)`. At `duration_ms` the
/// morph is effectively complete (>= 0.98).
pub fn spring_progress(elapsed_ms: u64, params: &SpringParams) -> f32 {
    if params.duration_ms == 0 {
        return 1.0;
    }
    let t = (elapsed_ms as f32 / 1_000.0).min(params.duration_ms as f32 / 1_000.0);
    let omega = params.stiffness.max(0.0).sqrt();
    let x = omega * t;
    let progress = 1.0 - (1.0 + x) * (-x).exp();
    progress.clamp(0.0, 1.0)
}

// ---------------------------------------------------------------------------
// Tests — Build 1 cargo test suite
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn activity(kind: Kind) -> IslandActivity {
        IslandActivity::new(kind, format!("{:?}", kind), "com.example.app")
    }

    // -- state machine: legal transitions -------------------------------

    #[test]
    fn state_machine_starts_hidden_and_shows_to_idle() {
        let mut m = IslandStateMachine::new();
        assert_eq!(m.state(), IslandState::Hidden);
        assert!(!m.is_visible());
        assert!(m.transition(IslandEvent::Show).is_ok());
        assert_eq!(m.state(), IslandState::Idle);
        assert!(m.is_visible());
    }

    #[test]
    fn state_machine_idle_compact_expanded_round_trip() {
        let mut m = IslandStateMachine::new();
        m.transition(IslandEvent::Show).unwrap();
        m.transition(IslandEvent::ActivityStarted).unwrap();
        assert_eq!(m.state(), IslandState::Compact);
        m.transition(IslandEvent::Expand).unwrap();
        assert_eq!(m.state(), IslandState::Expanded);
        m.transition(IslandEvent::Collapse).unwrap();
        assert_eq!(m.state(), IslandState::Compact);
        m.transition(IslandEvent::ActivityEnded).unwrap();
        assert_eq!(m.state(), IslandState::Idle);
        m.transition(IslandEvent::Hide).unwrap();
        assert_eq!(m.state(), IslandState::Hidden);
    }

    #[test]
    fn state_machine_transient_returns_to_previous_state() {
        let mut m = IslandStateMachine::new();
        m.transition(IslandEvent::Show).unwrap();
        m.transition(IslandEvent::ActivityStarted).unwrap(); // Compact
        m.transition(IslandEvent::TransientBegin).unwrap();
        assert_eq!(m.state(), IslandState::Transient);
        m.transition(IslandEvent::TransientEnd).unwrap();
        assert_eq!(m.state(), IslandState::Compact);

        // Transient from Idle returns to Idle.
        m.transition(IslandEvent::ActivityEnded).unwrap();
        m.transition(IslandEvent::TransientBegin).unwrap();
        m.transition(IslandEvent::TransientEnd).unwrap();
        assert_eq!(m.state(), IslandState::Idle);
    }

    #[test]
    fn state_machine_transient_from_expanded_returns_to_expanded() {
        let mut m = IslandStateMachine::new();
        m.transition(IslandEvent::Show).unwrap();
        m.transition(IslandEvent::ActivityStarted).unwrap();
        m.transition(IslandEvent::Expand).unwrap();
        m.transition(IslandEvent::TransientBegin).unwrap();
        assert_eq!(m.state(), IslandState::Transient);
        m.transition(IslandEvent::TransientEnd).unwrap();
        assert_eq!(m.state(), IslandState::Expanded);
    }

    // -- state machine: illegal transitions rejected --------------------

    #[test]
    fn state_machine_illegal_transitions_are_rejected() {
        let mut m = IslandStateMachine::new();
        // Hidden cannot jump straight to Compact / Expanded / Transient.
        for event in [
            IslandEvent::ActivityStarted,
            IslandEvent::Expand,
            IslandEvent::TransientBegin,
        ] {
            let before = m.state();
            assert!(m.transition(event).is_err(), "{event:?} from {before:?}");
            assert_eq!(m.state(), before, "state must not change on rejection");
        }
        // Idle cannot expand without an activity (must go via Compact).
        m.transition(IslandEvent::Show).unwrap();
        assert!(m.transition(IslandEvent::Expand).is_err());
        assert_eq!(m.state(), IslandState::Idle);
        // TransientEnd with no transient running is illegal.
        assert!(m.transition(IslandEvent::TransientEnd).is_err());
        // A second TransientBegin while already transient is illegal.
        m.transition(IslandEvent::TransientBegin).unwrap();
        assert!(m.transition(IslandEvent::TransientBegin).is_err());
        assert_eq!(m.state(), IslandState::Transient);
    }

    // -- priority ordering ----------------------------------------------

    #[test]
    fn priority_order_all_pairs_in_decided_order() {
        // Decided: Calls > Timer > Navigation > Music > Recording.
        let ordered = [
            Kind::Call,
            Kind::Timer,
            Kind::Navigation,
            Kind::Music,
            Kind::Recording,
        ];
        for (i, higher) in ordered.iter().enumerate() {
            for lower in &ordered[i + 1..] {
                assert!(higher.outranks(lower), "{higher:?} must outrank {lower:?}");
                assert!(
                    !lower.outranks(higher),
                    "{lower:?} must not outrank {higher:?}"
                );
                assert!(
                    higher.priority_rank() < lower.priority_rank(),
                    "rank({higher:?}) < rank({lower:?})"
                );
            }
        }
        assert_eq!(Kind::Call.priority_rank(), Some(0));
        assert_eq!(Kind::Timer.priority_rank(), Some(1));
        assert_eq!(Kind::Navigation.priority_rank(), Some(2));
        assert_eq!(Kind::Music.priority_rank(), Some(3));
        assert_eq!(Kind::Recording.priority_rank(), Some(4));
    }

    #[test]
    fn priority_notification_and_transients_are_not_in_priority_list() {
        for kind in [
            Kind::Notification,
            Kind::Charging,
            Kind::Earbuds,
            Kind::ModeAlert,
            Kind::Unlock,
        ] {
            assert_eq!(kind.priority_rank(), None, "{kind:?} has no priority rank");
            assert!(!kind.is_persistent(), "{kind:?} is not persistent");
            // A listed kind always outranks an unlisted one.
            assert!(Kind::Recording.outranks(&kind));
            assert!(!kind.outranks(&Kind::Recording));
        }
    }

    #[test]
    fn discrimination_priority_call_beats_timer_reversed_order_fails() {
        // DISCRIMINATION CHECK: this test FAILS if the priority order is
        // reversed (Timer above Call). If someone swaps the two ranks, the
        // assertions below break — a green run here proves the decided
        // order Calls > Timer, not just that *some* order exists.
        assert_eq!(Kind::Call.priority_rank(), Some(0));
        assert_eq!(Kind::Timer.priority_rank(), Some(1));
        assert!(Kind::Call.outranks(&Kind::Timer));
        assert!(!Kind::Timer.outranks(&Kind::Call));
        // And in the rendered set, a Call arriving after a Timer takes the
        // main pill.
        let mut set = IslandSet::new();
        set.add(activity(Kind::Timer));
        assert_eq!(set.primary().unwrap().kind, Kind::Timer);
        set.add(activity(Kind::Call));
        assert_eq!(set.primary().unwrap().kind, Kind::Call);
        assert_eq!(set.secondary().unwrap().kind, Kind::Timer);
    }

    // -- split rule / queue ----------------------------------------------

    #[test]
    fn split_max_two_rendered_third_queued_never_rendered() {
        let mut set = IslandSet::new();
        set.add(activity(Kind::Music));
        set.add(activity(Kind::Timer));
        set.add(activity(Kind::Recording));
        assert_eq!(set.rendered_count(), 2);
        // Priority order: Timer primary, Music secondary, Recording queued.
        assert_eq!(set.primary().unwrap().kind, Kind::Timer);
        assert_eq!(set.secondary().unwrap().kind, Kind::Music);
        assert_eq!(set.queue().len(), 1);
        assert_eq!(set.queue()[0].kind, Kind::Recording);
    }

    #[test]
    fn split_swap_exchanges_primary_and_secondary() {
        let mut set = IslandSet::new();
        set.add(activity(Kind::Music));
        set.add(activity(Kind::Timer));
        assert_eq!(set.primary().unwrap().kind, Kind::Timer);
        set.swap();
        assert_eq!(set.primary().unwrap().kind, Kind::Music);
        assert_eq!(set.secondary().unwrap().kind, Kind::Timer);
        // Queue untouched by a swap.
        assert_eq!(set.queue().len(), 0);
    }

    #[test]
    fn split_remove_promotes_secondary_and_queue_head() {
        let mut set = IslandSet::new();
        set.add(activity(Kind::Music));
        set.add(activity(Kind::Timer));
        set.add(activity(Kind::Recording));
        set.remove(Kind::Timer);
        assert_eq!(set.primary().unwrap().kind, Kind::Music);
        assert_eq!(set.secondary().unwrap().kind, Kind::Recording);
        assert_eq!(set.queue().len(), 0);
    }

    #[test]
    fn split_readd_same_kind_replaces_instead_of_duplicating() {
        // A new track on the same music session re-adds the Music entry:
        // the entry is replaced (title updated), never duplicated into a
        // second slot.
        let mut set = IslandSet::new();
        let mut first = activity(Kind::Music);
        first.title = "Song A".into();
        assert_eq!(set.add(first), Placement::Primary);
        let mut second = activity(Kind::Music);
        second.title = "Song B".into();
        assert_eq!(set.add(second), Placement::Primary);
        assert_eq!(set.rendered_count(), 1);
        assert_eq!(set.primary().unwrap().title, "Song B");
        assert_eq!(set.queue().len(), 0);
    }

    #[test]
    fn priority_music_yields_main_pill_to_higher_priority_activities() {
        // Build 2: music is the only live activity, so it takes the main
        // pill — but the rule must already be real: a higher-priority
        // arrival demotes music to the secondary slot (Build 3 renders it
        // as the small circle), and when the higher activity ends, music
        // promotes back. Nothing is lost or duplicated.
        let mut set = IslandSet::new();
        set.add(activity(Kind::Music));
        assert_eq!(set.primary().unwrap().kind, Kind::Music);
        assert_eq!(set.secondary(), None);

        set.add(activity(Kind::Timer));
        assert_eq!(set.primary().unwrap().kind, Kind::Timer);
        assert_eq!(set.secondary().unwrap().kind, Kind::Music);

        set.add(activity(Kind::Call));
        assert_eq!(set.primary().unwrap().kind, Kind::Call);
        assert_eq!(set.secondary().unwrap().kind, Kind::Timer);
        assert_eq!(set.queue().len(), 1);
        assert_eq!(set.queue()[0].kind, Kind::Music);

        // Navigation outranks music but not timer or calls.
        set.remove(Kind::Call);
        set.add(activity(Kind::Navigation));
        assert_eq!(set.primary().unwrap().kind, Kind::Timer);
        assert_eq!(set.secondary().unwrap().kind, Kind::Navigation);
        assert_eq!(set.queue()[0].kind, Kind::Music);

        // The timer ends: navigation promotes, music takes the secondary.
        set.remove(Kind::Timer);
        assert_eq!(set.primary().unwrap().kind, Kind::Navigation);
        assert_eq!(set.secondary().unwrap().kind, Kind::Music);
        assert_eq!(set.queue().len(), 0);

        // Navigation ends: music takes the main pill again.
        set.remove(Kind::Navigation);
        assert_eq!(set.primary().unwrap().kind, Kind::Music);
        assert_eq!(set.secondary(), None);

        // Music outranks recording, the lowest priority.
        set.add(activity(Kind::Recording));
        assert_eq!(set.primary().unwrap().kind, Kind::Music);
        assert_eq!(set.secondary().unwrap().kind, Kind::Recording);
    }

    #[test]
    fn split_non_persistent_kinds_never_take_a_slot() {
        let mut set = IslandSet::new();
        assert_eq!(
            set.add(activity(Kind::Notification)),
            Placement::NotPersistent
        );
        assert_eq!(set.add(activity(Kind::Charging)), Placement::NotPersistent);
        assert_eq!(set.rendered_count(), 0);
    }

    // -- transient expiry math (boundary-inclusive) ----------------------

    #[test]
    fn transient_expiry_charging_earbuds_mode_at_exactly_3000ms() {
        for kind in [Kind::Charging, Kind::Earbuds, Kind::ModeAlert] {
            assert_eq!(transient_duration_ms(kind), 3_000);
            let started = 10_000;
            assert!(!transient_expired(started, 3_000, 12_999));
            assert!(transient_expired(started, 3_000, 13_000));
            assert!(transient_expired(started, 3_000, 13_001));
            let alert = TransientAlert::new(kind, "test", started);
            assert_eq!(alert.expires_at_ms, 13_000);
            assert!(!alert.is_expired(12_999));
            assert!(alert.is_expired(13_000));
            assert_eq!(alert.remaining_ms(12_500), 500);
            assert_eq!(alert.remaining_ms(13_000), 0);
        }
    }

    #[test]
    fn transient_expiry_notification_preview_at_exactly_5000ms() {
        assert_eq!(transient_duration_ms(Kind::Notification), 5_000);
        let started = 1_000;
        assert!(!transient_expired(started, 5_000, 5_999));
        assert!(transient_expired(started, 5_000, 6_000));
        let alert = TransientAlert::new(Kind::Notification, "msg", started);
        assert!(alert.is_expired(6_000));
        assert!(!alert.is_expired(5_999));
    }

    #[test]
    fn transient_expiry_unlock_at_exactly_1000ms() {
        assert_eq!(transient_duration_ms(Kind::Unlock), 1_000);
        let started = 500;
        assert!(!transient_expired(started, 1_000, 1_499));
        assert!(transient_expired(started, 1_000, 1_500));
    }

    #[test]
    fn transient_duration_zero_for_persistent_kinds() {
        for kind in [
            Kind::Music,
            Kind::Timer,
            Kind::Call,
            Kind::Navigation,
            Kind::Recording,
        ] {
            assert_eq!(transient_duration_ms(kind), 0, "{kind:?} is not transient");
        }
    }

    // -- geometry ---------------------------------------------------------

    #[test]
    fn geometry_centred_punch_hole_pill_is_120dp_wide_centred_on_cutout() {
        // Pixel 10a-ish: 1080x2400 @ 2.625 density, centred punch-hole
        // 60x60px at the top, status bar 84px.
        let cutout = Rect {
            left: 510,
            top: 0,
            right: 570,
            bottom: 60,
        };
        let pill = pill_rect_for_cutout(cutout, 84, 1080, 2400, 2.625);
        let width = (120.0f32 * 2.625).round() as i32; // 315px
        let pad = (4.0f32 * 2.625).round() as i32; // 11px
        assert_eq!(pill.width(), width, "pill is 120dp wide");
        assert!(
            pill.width() > pill.height(),
            "pill reads as a pill: wider than tall"
        );
        // Centred on the cutout centre (540), not just on the screen.
        let centre = (pill.left + pill.right) / 2;
        assert_eq!(centre, 540);
        assert_eq!(pill.left, 540 - width / 2);
        assert_eq!(pill.right, pill.left + width);
        // Height is the cutout height plus 4dp padding top and bottom.
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 60 + pad);
        assert!(pill.height() <= 84, "never taller than the status bar");
    }

    #[test]
    fn geometry_pill_centre_follows_cutout_and_width_ignores_cutout_width() {
        // An off-centre cutout (left-of-centre punch-hole): the pill
        // centres on the CUTOUT centre, not the screen centre.
        let cutout = Rect {
            left: 370,
            top: 0,
            right: 430,
            bottom: 60,
        };
        let pill = pill_rect_for_cutout(cutout, 84, 1080, 2400, 2.625);
        let width = (120.0f32 * 2.625).round() as i32;
        assert_eq!(pill.width(), width);
        assert_eq!(
            (pill.left + pill.right) / 2,
            400,
            "pill centred on cutout centre 400"
        );
        // A much wider cutout still gets the same 120dp pill — the width
        // comes from the fixed pill size, never from the cutout width.
        // DISCRIMINATION CHECK: this test FAILS if the width is derived
        // from the cutout again (the v0.1.0 shape).
        let wide = Rect {
            left: 440,
            top: 0,
            right: 640,
            bottom: 60,
        };
        let pill_wide = pill_rect_for_cutout(wide, 84, 1080, 2400, 2.625);
        assert_eq!(pill_wide.width(), width);
        assert_eq!((pill_wide.left + pill_wide.right) / 2, 540);
    }

    #[test]
    fn geometry_pill_clamped_to_status_bar_height() {
        // A skin that pads the cutout rect far past the status bar.
        let cutout = Rect {
            left: 500,
            top: 0,
            right: 580,
            bottom: 200,
        };
        let pill = pill_rect_for_cutout(cutout, 84, 1080, 2400, 2.625);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 84);
        assert!(pill.height() <= 84);
    }

    #[test]
    fn geometry_zero_size_cutout_falls_back_to_centred_pill() {
        let cutout = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let pill = pill_rect_for_cutout(cutout, 84, 1080, 2400, 2.625);
        assert!(!pill.is_empty());
        assert!(pill.height() <= 84);
        assert!(pill.left >= 0 && pill.right <= 1080);
        // Still a 120dp-wide pill, centred on screen.
        assert_eq!(pill.width(), (120.0f32 * 2.625).round() as i32);
        let centre = (pill.left + pill.right) / 2;
        assert!((centre - 540).abs() <= 1, "pill centred, got {centre}");
    }

    #[test]
    fn geometry_expanded_size_screen_minus_24dp_height_cap_200dp() {
        assert_eq!(
            expanded_width_px(1080, 2.625),
            1080 - 2 * (12.0f32 * 2.625).round() as i32
        );
        assert_eq!(
            expanded_height_cap_px(2.625),
            (200.0f32 * 2.625).round() as i32
        );
        assert_eq!(expanded_height_cap_px(1.0), 200);
    }

    // -- pill geometry overrides (Build 3) -------------------------------

    /// Pixel 10a case shared by the override tests: 1080x2400 @ 2.625,
    /// centred punch-hole 510..570 x 0..60, status bar 84px.
    fn pixel_10a_cutout() -> Rect {
        Rect {
            left: 510,
            top: 0,
            right: 570,
            bottom: 60,
        }
    }

    fn pixel_10a_args() -> (Rect, i32, i32, i32, f32) {
        (pixel_10a_cutout(), 84, 1080, 2400, 2.625)
    }

    fn effective_default() -> Rect {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        effective_pill_rect(cutout, bar, w, h, d, PillGeometry::default())
    }

    #[test]
    fn pill_geometry_default_returns_base_rect_exactly() {
        // Pixel 10a case: default geometry must be bit-for-bit the
        // automatic pill — no rounding drift from re-deriving anything.
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        assert_eq!(effective_default(), base);
        // An explicitly constructed default is the same geometry.
        let explicit = PillGeometry {
            width_dp: None,
            height_dp: None,
            offset_x_dp: 0.0,
            offset_y_dp: 0.0,
        };
        assert!(explicit.is_default());
        assert_eq!(
            effective_pill_rect(cutout, bar, w, h, d, explicit),
            base
        );
        // And on an off-centre cutout: the pill still follows the cutout
        // centre exactly, not the screen centre.
        let off_centre = Rect {
            left: 370,
            top: 0,
            right: 430,
            bottom: 60,
        };
        let base_off = pill_rect_for_cutout(off_centre, bar, w, h, d);
        assert_eq!(
            effective_pill_rect(off_centre, bar, w, h, d, PillGeometry::default()),
            base_off
        );
        assert_eq!((base_off.left + base_off.right) / 2, 400);
        // Density <= 0 behaves as 1.0, the same convention as
        // pill_rect_for_cutout — including for the default fast path.
        let base_d0 = pill_rect_for_cutout(cutout, bar, w, h, 0.0);
        assert_eq!(
            effective_pill_rect(cutout, bar, w, h, 0.0, PillGeometry::default()),
            base_d0
        );
        assert_eq!(base_d0.width(), 120, "density 0 -> 1.0, so 120dp = 120px");
    }

    #[test]
    fn pill_geometry_width_override_changes_only_width() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        let g = PillGeometry {
            width_dp: Some(160.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        // 160dp @ 2.625 = 420px exactly; nothing else moves.
        assert_eq!(pill.width(), 420);
        assert_eq!(pill.height(), base.height());
        assert_eq!(pill.top, base.top);
        assert_eq!(pill.bottom, base.bottom);
        assert_eq!((pill.left + pill.right) / 2, 540, "still centred on 540");
        assert_eq!(pill.left, 540 - 420 / 2);
        assert_eq!(pill.right, pill.left + 420);
        // DISCRIMINATION CHECK: this test FAILS if the width override is
        // ignored (pill stays 315px) or if it re-centres on the screen
        // instead of the cutout — try the off-centre cutout.
        let off_centre = Rect {
            left: 370,
            top: 0,
            right: 430,
            bottom: 60,
        };
        let pill_off = effective_pill_rect(off_centre, bar, w, h, d, g);
        assert_eq!(pill_off.width(), 420);
        assert_eq!((pill_off.left + pill_off.right) / 2, 400);
        // A narrower override shrinks the pill the same way.
        let narrow = PillGeometry {
            width_dp: Some(80.0),
            ..PillGeometry::default()
        };
        let pill_narrow = effective_pill_rect(cutout, bar, w, h, d, narrow);
        assert_eq!(pill_narrow.width(), (80.0f32 * 2.625).round() as i32);
        assert_eq!((pill_narrow.left + pill_narrow.right) / 2, 540);
        assert_eq!(pill_narrow.height(), base.height());
    }

    #[test]
    fn pill_geometry_height_override_changes_only_height() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        let g = PillGeometry {
            height_dp: Some(20.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        // 20dp @ 2.625 = 52.5 -> 53px; nothing else moves.
        assert_eq!(pill.height(), 53);
        assert_ne!(pill.height(), base.height(), "height must actually change");
        assert_eq!(pill.width(), base.width());
        assert_eq!(pill.left, base.left);
        assert_eq!(pill.right, base.right);
        // Still centred vertically on the base centre (35).
        assert_eq!((pill.top + pill.bottom) / 2, (base.top + base.bottom) / 2);
        assert_eq!(pill.top, 35 - 53 / 2);
        assert_eq!(pill.bottom, pill.top + 53);
    }

    #[test]
    fn pill_geometry_offsets_shift_by_the_right_pixels() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        // +8dp x = +21px exactly (8 * 2.625); width/height untouched.
        let g = PillGeometry {
            offset_x_dp: 8.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.left, base.left + 21);
        assert_eq!(pill.right, base.right + 21);
        assert_eq!(pill.top, base.top);
        assert_eq!(pill.bottom, base.bottom);
        assert_eq!((pill.left + pill.right) / 2, 540 + 21);
        // -8dp x shifts the other way by the same amount.
        let g = PillGeometry {
            offset_x_dp: -8.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.left, base.left - 21);
        assert_eq!(pill.right, base.right - 21);
        // +2dp y = +5px (2 * 2.625 = 5.25, rounded); x untouched.
        let g = PillGeometry {
            offset_y_dp: 2.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, base.top + 5);
        assert_eq!(pill.bottom, base.bottom + 5);
        assert_eq!(pill.left, base.left);
        assert_eq!(pill.right, base.right);
        // -2dp y: the base pill starts at the top edge, so shrink the
        // height first to leave room for a visible upward shift.
        let g = PillGeometry {
            height_dp: Some(10.0),
            offset_y_dp: -2.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.height(), (10.0f32 * 2.625).round() as i32); // 26px
        assert_eq!(pill.top, 35 - 5 - 26 / 2); // centre 35, -5px, half 13
        assert_eq!(pill.bottom, pill.top + 26);
        // Combined: size + both offsets at once.
        let g = PillGeometry {
            width_dp: Some(160.0),
            height_dp: Some(20.0),
            offset_x_dp: 8.0,
            offset_y_dp: 2.0,
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.width(), 420);
        assert_eq!(pill.height(), 53);
        assert_eq!((pill.left + pill.right) / 2, 540 + 21);
        assert_eq!((pill.top + pill.bottom) / 2, 35 + 5);
    }

    #[test]
    fn pill_geometry_height_override_taller_than_status_bar_is_honoured() {
        // Robert, 2026-12-11: "Honour my manual settings fully." The
        // status-bar limit is automatic-only. Base: 383..698 x 0..71,
        // status bar 84px. DISCRIMINATION CHECK: this test FAILS under
        // the old clamp, where both heights below pinned to 84px.
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        assert_eq!(
            base,
            Rect {
                left: 383,
                top: 0,
                right: 698,
                bottom: 71
            }
        );
        // 58dp @ 2.625 = 152.25 -> 152px, centred on base centre_y 35
        // would put the top at -41, so it shifts down to the screen top
        // keeping its exact height: 0..152, well past the 84px bar.
        let g = PillGeometry {
            height_dp: Some(58.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(
            pill,
            Rect {
                left: 383,
                top: 0,
                right: 698,
                bottom: 152
            }
        );
        assert_eq!(pill.height(), 152);
        assert!(pill.height() > bar, "manual height exceeds the status bar");
        assert_eq!(pill.width(), base.width());
        // The slider maximum, 96dp @ 2.625 = 252px exactly.
        let g = PillGeometry {
            height_dp: Some(96.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.height(), 252);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 252);
        // With room to centre, the exact height and centre both hold:
        // 58dp (152px) plus +24dp y (63px) centres on 35 + 63 = 98, so
        // top = 98 - 76 = 22, bottom = 22 + 152 = 174.
        let g = PillGeometry {
            height_dp: Some(58.0),
            offset_y_dp: 24.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 22);
        assert_eq!(pill.bottom, 174);
        assert_eq!(pill.height(), 152);
    }

    #[test]
    fn pill_geometry_vertical_offset_moves_pill_below_status_bar() {
        // A manual vertical offset is honoured even when it takes the
        // pill out of the status-bar band. DISCRIMINATION CHECK: under
        // the old clamp the bottom pinned to 84.
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        // The slider maximum, +24dp @ 2.625 = 63px: the whole 71px pill
        // shifts down 63px, bottom 134 — below the 84px status bar.
        let g = PillGeometry {
            offset_y_dp: 24.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(
            pill,
            Rect {
                left: 383,
                top: 63,
                right: 698,
                bottom: 134
            }
        );
        assert!(pill.bottom > bar, "pill sits below the status-bar band");
        assert_eq!(pill.height(), base.height(), "exact height preserved");
        assert_eq!(pill.width(), base.width());
        // A smaller offset that only just crosses the band: +10dp = 26px
        // (10 * 2.625 = 26.25), bottom 71 + 26 = 97 > 84.
        let g = PillGeometry {
            offset_y_dp: 10.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 26);
        assert_eq!(pill.bottom, 97);
    }

    #[test]
    fn pill_geometry_clamps_oversize_overrides_to_screen() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        // Width override wider than the screen pins to the screen.
        let g = PillGeometry {
            width_dp: Some(500.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.left, 0);
        assert_eq!(pill.right, 1080);
        assert_eq!(pill.width(), 1080);
        assert_eq!(pill.height(), base.height());
        // A height override taller than the status bar but shorter than
        // the screen is honoured, not pinned: 40dp @ 2.625 = 105px.
        let g = PillGeometry {
            height_dp: Some(40.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 105);
        assert_eq!(pill.height(), 105);
        assert_eq!(pill.width(), base.width());
        // Height override taller than the SCREEN pins to the screen
        // height: 2000dp @ 2.625 = 5250px > 2400px.
        let g = PillGeometry {
            height_dp: Some(2000.0),
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 2400);
        assert_eq!(pill.height(), 2400);
        assert_eq!(pill.width(), base.width());
        // A zero or negative size override never yields a 0/negative
        // rect: it pins to 1px.
        for bad in [0.0, -10.0] {
            let g = PillGeometry {
                width_dp: Some(bad),
                ..PillGeometry::default()
            };
            let pill = effective_pill_rect(cutout, bar, w, h, d, g);
            assert_eq!(pill.width(), 1, "width override {bad}dp must pin to 1px");
            assert!(pill.left >= 0 && pill.right <= 1080);
            let g = PillGeometry {
                height_dp: Some(bad),
                ..PillGeometry::default()
            };
            let pill = effective_pill_rect(cutout, bar, w, h, d, g);
            assert_eq!(pill.height(), 1, "height override {bad}dp must pin to 1px");
            assert!(pill.top >= 0 && pill.bottom <= 2400);
        }
    }

    #[test]
    fn pill_geometry_clamps_large_offsets_inside_screen() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        let base = pill_rect_for_cutout(cutout, bar, w, h, d);
        // +400dp x would push the pill far past the right edge: it stops
        // flush against it, keeping its width.
        let g = PillGeometry {
            offset_x_dp: 400.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.right, 1080);
        assert_eq!(pill.left, 1080 - base.width());
        assert_eq!(pill.width(), base.width());
        // -400dp x stops flush against the left edge.
        let g = PillGeometry {
            offset_x_dp: -400.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.left, 0);
        assert_eq!(pill.right, base.width());
        // +400dp y is honoured as set — it does NOT stop at the bottom
        // of the status bar. 400dp @ 2.625 = 1050px, so the 71px pill
        // lands at top 1050, bottom 1121, far below the 84px bar.
        let g = PillGeometry {
            offset_y_dp: 400.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 1050);
        assert_eq!(pill.bottom, 1121);
        assert_eq!(pill.height(), base.height());
        // A +y offset large enough to leave the screen stops flush
        // against the bottom of the SCREEN, keeping its exact height:
        // bottom = 2400, top = 2400 - 71 = 2329.
        let g = PillGeometry {
            offset_y_dp: 2000.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.bottom, 2400);
        assert_eq!(pill.top, 2400 - base.height());
        assert_eq!(pill.top, 2329);
        assert_eq!(pill.height(), base.height());
        // -400dp y stops flush against the top edge.
        let g = PillGeometry {
            offset_y_dp: -400.0,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, base.height());
    }

    #[test]
    fn pill_geometry_degenerate_screen_and_huge_values_do_not_panic() {
        let (cutout, bar, w, h, d) = pixel_10a_args();
        // Degenerate screens (zero or negative): the >= 1px size rule
        // wins over the bounds rule, pinned at the origin — no panic,
        // no negative-size rect.
        let g = PillGeometry {
            width_dp: Some(240.0),
            height_dp: Some(96.0),
            offset_x_dp: 120.0,
            offset_y_dp: 24.0,
        };
        for (sw, sh) in [(0, 0), (-100, -50), (0, 2400), (1080, 0)] {
            let pill = effective_pill_rect(cutout, bar, sw, sh, d, g);
            if sw <= 0 {
                assert_eq!(pill.left, 0, "screen {sw}x{sh}");
            }
            if sh <= 0 {
                assert_eq!(pill.top, 0, "screen {sw}x{sh}");
            }
            assert!(pill.width() >= 1, "screen {sw}x{sh}: {pill:?}");
            assert!(pill.height() >= 1, "screen {sw}x{sh}: {pill:?}");
            if sw > 0 {
                assert!(pill.right <= sw, "screen {sw}x{sh}: {pill:?}");
            }
            if sh > 0 {
                assert!(pill.bottom <= sh, "screen {sw}x{sh}: {pill:?}");
            }
        }
        assert_eq!(
            effective_pill_rect(cutout, bar, 0, 0, d, g),
            Rect {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1
            }
        );
        // Huge finite values saturate the float-to-int casts; the
        // screen clamp must still land exactly, without overflow.
        let g = PillGeometry {
            width_dp: Some(1.0e30),
            height_dp: Some(1.0e30),
            offset_x_dp: 1.0e30,
            offset_y_dp: 1.0e30,
        };
        assert_eq!(
            effective_pill_rect(cutout, bar, w, h, d, g),
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400
            }
        );
        let g = PillGeometry {
            offset_x_dp: -1.0e30,
            offset_y_dp: -1.0e30,
            ..PillGeometry::default()
        };
        let pill = effective_pill_rect(cutout, bar, w, h, d, g);
        assert_eq!(pill.left, 0);
        assert_eq!(pill.top, 0);
        // Non-finite overrides are unset/zero, exactly as before: the
        // rect is the automatic base.
        let g = PillGeometry {
            width_dp: Some(f32::NAN),
            height_dp: Some(f32::INFINITY),
            offset_x_dp: f32::INFINITY,
            offset_y_dp: f32::NEG_INFINITY,
        };
        assert_eq!(
            effective_pill_rect(cutout, bar, w, h, d, g),
            pill_rect_for_cutout(cutout, bar, w, h, d)
        );
    }

    #[test]
    fn pill_geometry_density_zero_behaves_as_one_for_overrides() {
        let (cutout, bar, w, h, _) = pixel_10a_args();
        let g = PillGeometry {
            width_dp: Some(100.0),
            offset_x_dp: 10.0,
            ..PillGeometry::default()
        };
        // Density 0 -> 1.0: 100dp = 100px, +10dp = +10px.
        let pill = effective_pill_rect(cutout, bar, w, h, 0.0, g);
        assert_eq!(pill.width(), 100);
        let base_d0 = pill_rect_for_cutout(cutout, bar, w, h, 0.0);
        assert_eq!((pill.left + pill.right) / 2, (base_d0.left + base_d0.right) / 2 + 10);
        let pill_neg = effective_pill_rect(cutout, bar, w, h, -2.0, g);
        assert_eq!(pill_neg, pill, "negative density also behaves as 1.0");
    }

    #[test]
    fn pill_geometry_encode_decode_round_trips() {
        let cases = [
            PillGeometry::default(),
            PillGeometry {
                width_dp: Some(120.0),
                height_dp: None,
                offset_x_dp: 0.0,
                offset_y_dp: 0.0,
            },
            PillGeometry {
                width_dp: None,
                height_dp: Some(24.5),
                offset_x_dp: -8.25,
                offset_y_dp: 3.75,
            },
            PillGeometry {
                width_dp: Some(160.0),
                height_dp: Some(20.0),
                offset_x_dp: 8.0,
                offset_y_dp: -2.0,
            },
            // Awkward values: tiny fractions, large offsets, -0.0.
            PillGeometry {
                width_dp: Some(0.1),
                height_dp: Some(333.333),
                offset_x_dp: -0.5,
                offset_y_dp: 1000.0,
            },
            PillGeometry {
                width_dp: Some(-0.0),
                height_dp: Some(0.0),
                offset_x_dp: -0.0,
                offset_y_dp: 0.0,
            },
        ];
        for g in cases {
            let encoded = pill_geometry_encode(&g);
            assert_eq!(
                pill_geometry_decode(&encoded),
                g,
                "round-trip failed for {encoded}"
            );
        }
        // The format itself is pinned: keys in w/h/x/y order, empty means
        // automatic, whole numbers print without a decimal point.
        assert_eq!(
            pill_geometry_encode(&PillGeometry {
                width_dp: Some(120.5),
                height_dp: None,
                offset_x_dp: 8.0,
                offset_y_dp: -4.25,
            }),
            "v1;w=120.5;h=;x=8;y=-4.25"
        );
        assert_eq!(
            pill_geometry_encode(&PillGeometry::default()),
            "v1;w=;h=;x=0;y=0"
        );
    }

    #[test]
    fn pill_geometry_decode_garbage_returns_default_without_panicking() {
        // Garbage, empty, wrong version, missing version prefix: default.
        for bad in [
            "",
            "garbage",
            "v2;w=120;x=5",
            "v1",
            "w=120;x=5",
            "V1;w=120",
            "v1;w=abc;x=def",
            "v1;w=NaN;x=inf",
            "v1;w=1e999;x=-1e999",
            ";;;",
            "v1;w=",
            "v1;=5",
            "v1;w=120.5.6",
            "v1;w=\u{1F600}",
            "v1;w=120\0",
        ] {
            assert_eq!(
                pill_geometry_decode(bad),
                PillGeometry::default(),
                "input {bad:?} must decode to the default geometry"
            );
        }
        // Partial input: known keys apply, missing keys stay default.
        assert_eq!(
            pill_geometry_decode("v1;w=120"),
            PillGeometry {
                width_dp: Some(120.0),
                ..PillGeometry::default()
            }
        );
        // Unknown keys are ignored; known keys beside them still apply.
        assert_eq!(
            pill_geometry_decode("v1;w=100;future=42;zzz=hello;x=-3.5"),
            PillGeometry {
                width_dp: Some(100.0),
                height_dp: None,
                offset_x_dp: -3.5,
                offset_y_dp: 0.0,
            }
        );
        // A duplicate key: the last value wins.
        assert_eq!(
            pill_geometry_decode("v1;w=100;w=150"),
            PillGeometry {
                width_dp: Some(150.0),
                ..PillGeometry::default()
            }
        );
        // Whitespace around keys/values is forgiven.
        assert_eq!(
            pill_geometry_decode("v1 ; w = 120 ; x = -3.5 "),
            PillGeometry {
                width_dp: Some(120.0),
                height_dp: None,
                offset_x_dp: -3.5,
                offset_y_dp: 0.0,
            }
        );
    }

    #[test]
    fn pill_geometry_encode_sanitises_non_finite_values() {
        // Non-finite values are not representable: encode writes them as
        // unset / 0, so the encoded form decodes back to that sanitised
        // geometry instead of carrying a NaN through.
        let g = PillGeometry {
            width_dp: Some(f32::NAN),
            height_dp: Some(f32::INFINITY),
            offset_x_dp: f32::INFINITY,
            offset_y_dp: f32::NEG_INFINITY,
        };
        assert_eq!(pill_geometry_encode(&g), "v1;w=;h=;x=0;y=0");
        assert_eq!(pill_geometry_decode(&pill_geometry_encode(&g)), PillGeometry::default());
    }

    #[test]
    fn settings_default_pill_geometry_is_automatic() {
        assert_eq!(Settings::default().pill_geometry, PillGeometry::default());
        assert!(Settings::default().pill_geometry.is_default());
    }

    // -- spring -----------------------------------------------------------

    #[test]
    fn spring_params_within_250_to_300ms_and_no_bounce() {
        let p = spring_params();
        assert!(
            (250..=300).contains(&p.duration_ms),
            "duration {}",
            p.duration_ms
        );
        assert_eq!(p.duration_ms, 275);
        assert_eq!(p.damping_ratio, 1.0, "critically damped: no big bounce");
        assert!(p.stiffness > 0.0);
    }

    #[test]
    fn spring_progress_starts_at_zero_and_completes_by_duration() {
        let p = spring_params();
        assert_eq!(spring_progress(0, &p), 0.0);
        assert!(spring_progress(p.duration_ms as u64, &p) >= 0.98);
        // Elapsed time clamps at the duration: the morph is effectively
        // complete there (0.99), not mathematically 1.0 — the curve is
        // asymptotic, so "past the end" equals "at the end".
        assert_eq!(
            spring_progress(u64::MAX, &p),
            spring_progress(p.duration_ms as u64, &p)
        );
        // Monotonic: no overshoot past 1.0 anywhere in the window.
        let mut prev = 0.0f32;
        for ms in (0..=p.duration_ms as u64).step_by(5) {
            let v = spring_progress(ms, &p);
            assert!(v >= prev, "spring must not go backwards at {ms}ms");
            assert!(v <= 1.0, "spring must not overshoot at {ms}ms");
            prev = v;
        }
    }

    // -- timer / recording machine ----------------------------------------

    #[test]
    fn timer_counts_down_and_expires_at_boundary() {
        let timer = TimerState::new("Tea", 60_000, 1_000);
        assert_eq!(timer.remaining_ms(1_000), 60_000);
        assert_eq!(timer.remaining_ms(31_000), 30_000);
        assert_eq!(timer.remaining_ms(60_999), 1);
        assert!(!timer.is_expired(60_999));
        assert_eq!(timer.remaining_ms(61_000), 0);
        assert!(timer.is_expired(61_000));
        assert_eq!(timer.compact_text(31_000), "00:30");
    }

    #[test]
    fn recording_counts_up_on_same_machine() {
        let rec = RecordingState::new(RecordingKind::Screen, 5_000);
        assert_eq!(rec.elapsed_ms(5_000), 0);
        assert_eq!(rec.elapsed_ms(65_000), 60_000);
        assert_eq!(rec.compact_text(65_000), "01:00");
        assert_eq!(rec.compact_text(125_000), "02:00");
    }

    #[test]
    fn countdown_pause_freezes_and_resume_continues() {
        let mut clock = ElapsedCountdown::countdown(60_000, 0);
        clock.pause(10_000);
        assert_eq!(clock.remaining_ms(50_000), 50_000);
        clock.resume(50_000);
        assert_eq!(clock.remaining_ms(60_000), 40_000);
        assert!(!clock.is_expired(60_000));
        assert!(clock.is_expired(100_000));
    }

    // -- media / allowlist / settings -------------------------------------

    #[test]
    fn media_progress_is_zero_without_duration() {
        let m = MediaState {
            track: "Song".into(),
            artist: "Band".into(),
            has_album_art: false,
            accent_color: None,
            position_ms: 0,
            duration_ms: 0,
            playing: true,
            updated_at_ms: 0,
            owning_package: "com.example.player".into(),
        };
        assert_eq!(m.progress(10_000), 0.0);
        assert_eq!(m.accent_color, None, "no art -> no accent, never guessed");
        assert!(m.has_track());
        assert!(!m.has_ended(10_000), "unknown duration never reports ended");
    }

    // -- media position / seek math (Build 2) -----------------------------

    #[test]
    fn media_position_advances_while_playing_and_freezes_when_paused() {
        // Observed at 5s into a 3-minute track, playing.
        let mut m = MediaState::new("Song", "Band", "com.example.player");
        m.duration_ms = 180_000;
        m.update_playback(true, 5_000, 1_000);
        assert_eq!(m.position_now(1_000), 5_000);
        assert_eq!(m.position_now(6_000), 10_000);
        assert_eq!(m.position_now(61_000), 65_000);
        // Pausing freezes the position at the pause observation.
        m.update_playback(false, 65_000, 61_000);
        assert_eq!(m.position_now(61_000), 65_000);
        assert_eq!(m.position_now(121_000), 65_000, "paused: frozen");
        // Resuming advances from the resume observation.
        m.update_playback(true, 65_000, 121_000);
        assert_eq!(m.position_now(122_000), 66_000);
    }

    #[test]
    fn media_position_clamps_at_duration_and_never_below_observation() {
        let mut m = MediaState::new("Song", "Band", "com.example.player");
        m.duration_ms = 10_000;
        m.update_playback(true, 9_000, 0);
        assert_eq!(m.position_now(500), 9_500);
        assert_eq!(m.position_now(1_000), 10_000);
        assert_eq!(m.position_now(60_000), 10_000, "clamped at duration");
        assert!(m.has_ended(1_000));
        assert!(!m.has_ended(999));
        // A stale clock (now before the observation) never moves backwards.
        assert_eq!(media_position_now(5_000, 10_000, true, 9_000, 1_000), 5_000);
        // Unknown duration: the position advances unclamped.
        assert_eq!(media_position_now(5_000, 0, true, 0, 60_000), 65_000);
    }

    #[test]
    fn media_progress_tracks_position_and_seek_clamps_to_duration() {
        let mut m = MediaState::new("Song", "Band", "com.example.player");
        m.duration_ms = 200_000;
        m.update_playback(true, 50_000, 0);
        assert_eq!(m.progress(0), 0.25);
        assert_eq!(m.progress(50_000), 0.5);
        assert_eq!(m.progress(u64::MAX), 1.0, "progress clamps at 1.0");
        // Seek within range applies exactly; past the end clamps.
        assert_eq!(m.seek_to(120_000, 100_000), 120_000);
        assert_eq!(m.position_now(100_000), 120_000);
        assert_eq!(m.seek_to(999_999, 100_000), 200_000);
        assert_eq!(m.position_now(100_000), 200_000);
        assert!(m.has_ended(100_000));
        // Unknown duration: a seek passes through unchanged.
        assert_eq!(media_seek_clamped(42_000, 0), 42_000);
        assert_eq!(media_seek_clamped(42_000, 200_000), 42_000);
        assert_eq!(media_seek_clamped(250_000, 200_000), 200_000);
    }

    #[test]
    fn media_no_track_means_no_music_live() {
        let m = MediaState::new("", "", "com.example.player");
        assert!(!m.has_track());
        let m = MediaState::new("Song", "", "com.example.player");
        assert!(m.has_track());
    }

    // -- accent colour from album art (Build 2) ---------------------------

    /// ARGB helper: opaque pixels in tests.
    fn px(r: u32, g: u32, b: u32) -> u32 {
        0xFF00_0000 | (r << 16) | (g << 8) | b
    }

    #[test]
    fn accent_solid_red_art_is_red() {
        let pixels = vec![px(255, 0, 0); 100];
        assert_eq!(dominant_accent_color(&pixels), Some(0xFFFF_0000));
    }

    #[test]
    fn accent_majority_colour_wins_and_averages_its_bucket() {
        // 70 blue pixels (two nearby blues in the same bucket) + 30 red.
        let mut pixels = vec![px(0, 0, 255); 35];
        pixels.extend(vec![px(0, 0, 224); 35]);
        pixels.extend(vec![px(255, 0, 0); 30]);
        // The blue bucket's average: (0, 0, (255*35 + 224*35)/70) = (0,0,239).
        assert_eq!(dominant_accent_color(&pixels), Some(px(0, 0, 239)));
    }

    #[test]
    fn accent_ignores_black_white_grey_and_transparent() {
        assert_eq!(dominant_accent_color(&[]), None);
        assert_eq!(dominant_accent_color(&vec![px(0, 0, 0); 50]), None);
        assert_eq!(dominant_accent_color(&vec![px(255, 255, 255); 50]), None);
        assert_eq!(dominant_accent_color(&vec![px(128, 128, 128); 50]), None);
        // Transparent red (alpha 0) carries no colour.
        assert_eq!(dominant_accent_color(&vec![0x0020_0000; 50]), None);
        // Grey majority + a few red pixels: the red still wins — grey is
        // ignored, not counted.
        let mut pixels = vec![px(128, 128, 128); 500];
        pixels.extend(vec![px(255, 0, 0); 3]);
        assert_eq!(dominant_accent_color(&pixels), Some(0xFFFF_0000));
    }

    #[test]
    fn accent_tie_is_deterministic() {
        // Equal red and blue counts: the lowest bucket index wins, and the
        // same pixels always give the same answer.
        let mut pixels = vec![px(255, 0, 0); 10];
        pixels.extend(vec![px(0, 0, 255); 10]);
        let first = dominant_accent_color(&pixels);
        let second = dominant_accent_color(&pixels);
        assert_eq!(first, second);
        // Blue's bucket index (0,0,7 -> 7) is below red's (7,0,0 -> 448).
        assert_eq!(first, Some(0xFF00_00FF));
    }

    #[test]
    fn allowlist_messaging_only_by_default() {
        let list = Allowlist::default();
        assert!(list.messaging_only_default);
        assert!(list.is_allowed("com.example.sms", true));
        assert!(!list.is_allowed("com.example.game", false));
        let mut list = Allowlist::default();
        list.extra_packages.push("com.example.game".into());
        assert!(list.is_allowed("com.example.game", false));
    }

    #[test]
    fn settings_defaults_enable_every_kept_feature() {
        let s = Settings::default();
        for kind in [
            Kind::Music,
            Kind::Timer,
            Kind::Notification,
            Kind::Call,
            Kind::Navigation,
            Kind::Recording,
            Kind::Charging,
            Kind::Earbuds,
            Kind::ModeAlert,
            Kind::Unlock,
        ] {
            assert!(s.is_enabled(kind), "{kind:?} enabled by default");
        }
    }
}
