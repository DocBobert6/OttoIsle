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

/// Island states. Idle is the black pill at cutout size; Compact is the
/// widened pill with one line; Expanded is the wide card (screen width minus
/// 24dp, height cap 200dp); Transient is a timed expansion that shrinks
/// itself.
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
    pub fn add(&mut self, activity: IslandActivity) -> Placement {
        if !activity.kind.is_persistent() {
            return Placement::NotPersistent;
        }
        let new_kind = activity.kind;
        let mut all: Vec<IslandActivity> = Vec::new();
        if let Some(a) = self.primary.take() {
            all.push(a);
        }
        if let Some(a) = self.secondary.take() {
            all.push(a);
        }
        all.extend(self.queue.drain(..));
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
#[derive(Clone, Debug, PartialEq)]
pub struct MediaState {
    pub track: String,
    pub artist: String,
    pub has_album_art: bool,
    pub accent_color: Option<u32>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
}

impl MediaState {
    /// Seek position as 0.0..=1.0; 0.0 when there is no duration.
    pub fn progress(&self) -> f32 {
        if self.duration_ms == 0 {
            0.0
        } else {
            (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
        }
    }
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

/// Settings model: one toggle per kept feature, plus the allowlist.
/// No size / position / colour settings in v1.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// Idle pill padding around the cutout, in dp — "only a few dp of padding so
/// it reads as one shape".
pub const IDLE_PILL_PADDING_DP: f32 = 4.0;
/// Fallback cutout width (dp) when the device reports a zero-size cutout.
pub const FALLBACK_CUTOUT_WIDTH_DP: f32 = 100.0;

/// Idle pill rect from the real cutout rect.
///
/// - Pill = cutout + 4dp padding on every side — never wider than cutout +
///   padding, never taller than the status bar.
/// - Clamped to the screen and to the status-bar height, so the idle pill
///   can never cover an Otto pill, battery, clock, or status bubble.
/// - Zero-size cutout fallback: a centred 100dp-wide pill at status-bar
///   height, so the island still renders instead of vanishing.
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

    let left = (cutout.left - pad).max(0);
    let mut right = (cutout.right + pad).min(screen_width_px);
    let mut top = (cutout.top - pad).max(0);
    let mut bottom = (cutout.bottom + pad).min(status_bar_height_px);
    // Never taller than the status bar, even if the cutout rect was padded
    // by the skin (PLAN §6 sanity check).
    if bottom - top > status_bar_height_px {
        top = 0;
        bottom = status_bar_height_px;
    }
    if right < left {
        right = left;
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
    fn geometry_centred_punch_hole_pill_is_cutout_plus_4dp() {
        // Pixel 10a-ish: 1080x2400 @ 2.625 density, centred punch-hole
        // 60x60px at the top, status bar 84px.
        let cutout = Rect {
            left: 510,
            top: 0,
            right: 570,
            bottom: 60,
        };
        let pill = pill_rect_for_cutout(cutout, 84, 1080, 2400, 2.625);
        let pad = (4.0f32 * 2.625).round() as i32; // 11px
        assert_eq!(pill.left, 510 - pad);
        assert_eq!(pill.right, 570 + pad);
        assert_eq!(pill.top, 0);
        assert_eq!(pill.bottom, 60 + pad);
        // Never wider than cutout + padding, never taller than status bar.
        assert_eq!(pill.width(), cutout.width() + 2 * pad);
        assert!(pill.height() <= 84);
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
        // Centred on screen.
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
        };
        assert_eq!(m.progress(), 0.0);
        assert_eq!(m.accent_color, None, "no art -> no accent, never guessed");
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
