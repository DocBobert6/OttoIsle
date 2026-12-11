//! Otto Isle android-compat — thin UniFFI facade over `app-core` for the
//! Kotlin shell (Builds 1–2).
//!
//! FROZEN INTERFACE — Builder B's Kotlin calls these exact names and
//! signatures. Do not rename anything here without coordinating with B.
//!
//! Build 1 scope: version, the idle snapshot for a cutout, priority ranks,
//! transient durations, and spring params. No activity kinds exist yet in
//! Build 1 — `isle_snapshot_for_cutout` returns Idle by construction; the
//! state machine transitions are proven by the `app-core` cargo tests, not
//! by the snapshot.
//!
//! Build 2 scope: the music feed. The island state machine and the
//! activity set are exposed as UniFFI objects (`IsleStateMachine`,
//! `IsleIslandSet`) so the shell drives the same Rust decisions the cargo
//! tests prove — no priority or transition logic duplicated in Kotlin.
//! Media helpers are stateless functions over one MediaSession observation
//! (position / duration / playing / observed-at): the shell holds the
//! observation, Rust does the math.

use std::sync::{Arc, Mutex, MutexGuard};

use app_core::{
    dominant_accent_color, effective_pill_rect, expanded_height_cap_px, expanded_width_px,
    media_position_now, media_progress, media_seek_clamped, pill_geometry_decode,
    pill_geometry_encode, pill_rect_for_cutout, spring_params, spring_progress,
    transient_duration_ms, IslandActivity, IslandEvent, IslandSet, IslandState, IslandStateMachine,
    Kind, PillGeometry, Placement, Rect,
};

/// Activity kinds (PLAN §2 — only kinds Robert kept for v1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IsleKind {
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

impl From<IsleKind> for Kind {
    fn from(kind: IsleKind) -> Self {
        match kind {
            IsleKind::Music => Kind::Music,
            IsleKind::Timer => Kind::Timer,
            IsleKind::Notification => Kind::Notification,
            IsleKind::Call => Kind::Call,
            IsleKind::Navigation => Kind::Navigation,
            IsleKind::Recording => Kind::Recording,
            IsleKind::Charging => Kind::Charging,
            IsleKind::Earbuds => Kind::Earbuds,
            IsleKind::ModeAlert => Kind::ModeAlert,
            IsleKind::Unlock => Kind::Unlock,
        }
    }
}

impl From<Kind> for IsleKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Music => IsleKind::Music,
            Kind::Timer => IsleKind::Timer,
            Kind::Notification => IsleKind::Notification,
            Kind::Call => IsleKind::Call,
            Kind::Navigation => IsleKind::Navigation,
            Kind::Recording => IsleKind::Recording,
            Kind::Charging => IsleKind::Charging,
            Kind::Earbuds => IsleKind::Earbuds,
            Kind::ModeAlert => IsleKind::ModeAlert,
            Kind::Unlock => IsleKind::Unlock,
        }
    }
}

/// Island states (PLAN §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IsleState {
    Hidden,
    Idle,
    Compact,
    Expanded,
    Transient,
}

impl From<IslandState> for IsleState {
    fn from(state: IslandState) -> Self {
        match state {
            IslandState::Hidden => IsleState::Hidden,
            IslandState::Idle => IsleState::Idle,
            IslandState::Compact => IsleState::Compact,
            IslandState::Expanded => IsleState::Expanded,
            IslandState::Transient => IsleState::Transient,
        }
    }
}

/// Events the shell may feed the island state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IsleStateEvent {
    Show,
    Hide,
    ActivityStarted,
    ActivityEnded,
    Expand,
    Collapse,
    TransientBegin,
    TransientEnd,
}

impl From<IsleStateEvent> for IslandEvent {
    fn from(event: IsleStateEvent) -> Self {
        match event {
            IsleStateEvent::Show => IslandEvent::Show,
            IsleStateEvent::Hide => IslandEvent::Hide,
            IsleStateEvent::ActivityStarted => IslandEvent::ActivityStarted,
            IsleStateEvent::ActivityEnded => IslandEvent::ActivityEnded,
            IsleStateEvent::Expand => IslandEvent::Expand,
            IsleStateEvent::Collapse => IslandEvent::Collapse,
            IsleStateEvent::TransientBegin => IslandEvent::TransientBegin,
            IsleStateEvent::TransientEnd => IslandEvent::TransientEnd,
        }
    }
}

/// Where a newly added activity lands in the rendered set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum IslePlacement {
    Primary,
    Secondary,
    Queued,
    NotPersistent,
}

impl From<Placement> for IslePlacement {
    fn from(placement: Placement) -> Self {
        match placement {
            Placement::Primary => IslePlacement::Primary,
            Placement::Secondary => IslePlacement::Secondary,
            Placement::Queued => IslePlacement::Queued,
            Placement::NotPersistent => IslePlacement::NotPersistent,
        }
    }
}

/// The island state machine, as a UniFFI object (Build 2). The shell owns
/// one instance for the overlay's lifetime and feeds it the same events
/// the `app-core` cargo tests prove: Show on overlay up, ActivityStarted
/// when a persistent activity (music) goes live, ActivityEnded when it
/// stops, Expand / Collapse on the expand and collapse gestures.
/// `transition` returns false for an illegal transition and leaves the
/// state unchanged — the shell logs that, it never crashes on it.
#[derive(uniffi::Object)]
pub struct IsleStateMachine {
    inner: Mutex<IslandStateMachine>,
}

impl IsleStateMachine {
    fn lock(&self) -> MutexGuard<'_, IslandStateMachine> {
        // A poisoned mutex (a previous holder panicked) still yields its
        // state: the island degrades, it never kills the service.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl IsleStateMachine {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(IslandStateMachine::new()),
        })
    }

    pub fn transition(&self, event: IsleStateEvent) -> bool {
        self.lock().transition(IslandEvent::from(event)).is_ok()
    }

    pub fn state(&self) -> IsleState {
        self.lock().state().into()
    }

    pub fn is_visible(&self) -> bool {
        self.lock().is_visible()
    }
}

/// The rendered activity set, as a UniFFI object (Build 2). The shell adds
/// the live activity on arrival and removes it when it ends; the set
/// applies the decided priority order (Calls > Timer > Navigation > Music
/// > Recording) so a higher-priority arrival demotes music to secondary
/// and a removal promotes the next activity — the split UI of Build 3
/// reads `primary_kind` / `secondary_kind` from this same object.
/// In Build 2 only music is ever added, so the primary is music whenever
/// a track is live and `None` when it is not.
#[derive(uniffi::Object)]
pub struct IsleIslandSet {
    inner: Mutex<IslandSet>,
}

impl IsleIslandSet {
    fn lock(&self) -> MutexGuard<'_, IslandSet> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl IsleIslandSet {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(IslandSet::new()),
        })
    }

    pub fn add(&self, kind: IsleKind, title: String, owning_package: String) -> IslePlacement {
        let activity = IslandActivity::new(Kind::from(kind), title, owning_package);
        self.lock().add(activity).into()
    }

    pub fn remove(&self, kind: IsleKind) {
        self.lock().remove(Kind::from(kind));
    }

    pub fn swap(&self) {
        self.lock().swap();
    }

    pub fn primary_kind(&self) -> Option<IsleKind> {
        self.lock().primary().map(|a| IsleKind::from(a.kind))
    }

    pub fn secondary_kind(&self) -> Option<IsleKind> {
        self.lock().secondary().map(|a| IsleKind::from(a.kind))
    }

    pub fn rendered_count(&self) -> u32 {
        self.lock().rendered_count() as u32
    }
}

/// Coarse snapshot of the island for one frame — no per-frame FFI.
/// Kotlin draws from this; Rust never drives Compose frame by frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct IsleSnapshot {
    pub state: IsleState,
    pub pill_left_px: i32,
    pub pill_top_px: i32,
    pub pill_right_px: i32,
    pub pill_bottom_px: i32,
    pub visible: bool,
}

/// Spring parameters for the 250–300ms morph.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct SpringParams {
    pub duration_ms: u32,
    pub stiffness: f32,
    pub damping_ratio: f32,
}

/// Manual pill size/position overrides (Build 3, Settings) — the UniFFI
/// mirror of `app_core::PillGeometry`. `width_dp` / `height_dp` replace
/// the automatic size when `Some`; `None` means automatic (the
/// cutout-derived value). Offsets shift the pill from its automatic
/// position, in dp; 0 means no shift. Manual values are honoured as
/// set (Robert, 2026-12-11): height may exceed the status bar and the
/// vertical offset may move the pill below it — only the screen bounds
/// clamp manual geometry; the status-bar limit is automatic-only. No
/// new enum is introduced here — records are unaffected by the UniFFI
/// Kotlin enum-variant uppercasing that bit the Build 2 music work.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct IslePillGeometry {
    pub width_dp: Option<f32>,
    pub height_dp: Option<f32>,
    pub offset_x_dp: f32,
    pub offset_y_dp: f32,
}

impl From<IslePillGeometry> for PillGeometry {
    fn from(geometry: IslePillGeometry) -> Self {
        PillGeometry {
            width_dp: geometry.width_dp,
            height_dp: geometry.height_dp,
            offset_x_dp: geometry.offset_x_dp,
            offset_y_dp: geometry.offset_y_dp,
        }
    }
}

impl From<PillGeometry> for IslePillGeometry {
    fn from(geometry: PillGeometry) -> Self {
        IslePillGeometry {
            width_dp: geometry.width_dp,
            height_dp: geometry.height_dp,
            offset_x_dp: geometry.offset_x_dp,
            offset_y_dp: geometry.offset_y_dp,
        }
    }
}

/// The core's version string.
#[uniffi::export]
pub fn isle_core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Idle snapshot for a cutout rect. No activity kinds exist yet in Build 1,
/// so the snapshot is Idle by construction: state Idle, visible true, pill
/// rect = 120dp wide centred on the cutout centre, height = cutout height +
/// 4dp padding (density-aware), clamped to the status-bar height and the
/// screen (v0.1.1 device gate — the cutout-sized circle was wrong). This
/// status-bar clamp is the automatic geometry only; manual overrides go
/// through `isle_snapshot_for_cutout_with_geometry`.
#[uniffi::export]
pub fn isle_snapshot_for_cutout(
    cutout_left: i32,
    cutout_top: i32,
    cutout_right: i32,
    cutout_bottom: i32,
    status_bar_height_px: i32,
    screen_width_px: i32,
    screen_height_px: i32,
    density: f32,
) -> IsleSnapshot {
    let cutout = Rect {
        left: cutout_left,
        top: cutout_top,
        right: cutout_right,
        bottom: cutout_bottom,
    };
    let pill = pill_rect_for_cutout(
        cutout,
        status_bar_height_px,
        screen_width_px,
        screen_height_px,
        density,
    );
    IsleSnapshot {
        state: IsleState::Idle,
        pill_left_px: pill.left,
        pill_top_px: pill.top,
        pill_right_px: pill.right,
        pill_bottom_px: pill.bottom,
        visible: true,
    }
}

/// Idle snapshot for a cutout rect with the manual pill size/position
/// overrides applied (Build 3, Settings). Identical shape to
/// `isle_snapshot_for_cutout` — state Idle, visible true — but the pill
/// rect comes from `app_core::effective_pill_rect` with the geometry, so
/// a default geometry returns exactly the automatic rect and manual
/// overrides are honoured as set, clamped only to the screen (never
/// wider than the screen width, never taller than the screen height;
/// a manual height may exceed the status bar and a manual offset may
/// move the pill below it — the status-bar limit is automatic-only).
#[uniffi::export]
pub fn isle_snapshot_for_cutout_with_geometry(
    cutout_left: i32,
    cutout_top: i32,
    cutout_right: i32,
    cutout_bottom: i32,
    status_bar_height_px: i32,
    screen_width_px: i32,
    screen_height_px: i32,
    density: f32,
    geometry: IslePillGeometry,
) -> IsleSnapshot {
    let cutout = Rect {
        left: cutout_left,
        top: cutout_top,
        right: cutout_right,
        bottom: cutout_bottom,
    };
    let pill = effective_pill_rect(
        cutout,
        status_bar_height_px,
        screen_width_px,
        screen_height_px,
        density,
        PillGeometry::from(geometry),
    );
    IsleSnapshot {
        state: IsleState::Idle,
        pill_left_px: pill.left,
        pill_top_px: pill.top,
        pill_right_px: pill.right,
        pill_bottom_px: pill.bottom,
        visible: true,
    }
}

/// Encode a pill geometry to its versioned persistence string (Build 3,
/// Settings). Thin wrapper over `app_core::pill_geometry_encode`.
#[uniffi::export]
pub fn isle_pill_geometry_encode(geometry: IslePillGeometry) -> String {
    pill_geometry_encode(&PillGeometry::from(geometry))
}

/// Decode a pill geometry from its persistence string (Build 3,
/// Settings). Thin wrapper over `app_core::pill_geometry_decode` — never
/// panics; garbage decodes to the default geometry.
#[uniffi::export]
pub fn isle_pill_geometry_decode(encoded: String) -> IslePillGeometry {
    IslePillGeometry::from(pill_geometry_decode(&encoded))
}

/// Priority rank of a kind in the decided order: Calls 0, Timer 1,
/// Navigation 2, Music 3, Recording 4. Kinds outside the priority list
/// (Notification previews and transient alerts) return 255 — they pre-empt
/// briefly and are NOT in the priority list.
#[uniffi::export]
pub fn isle_priority_rank(kind: IsleKind) -> u8 {
    Kind::from(kind).priority_rank().unwrap_or(u8::MAX)
}

/// Transient lifetime in milliseconds: charging / earbuds / mode alerts
/// 3000, notification preview 5000, unlock 1000, persistent kinds 0.
#[uniffi::export]
pub fn isle_transient_duration_ms(kind: IsleKind) -> u64 {
    transient_duration_ms(Kind::from(kind))
}

/// Spring parameters for the 250–300ms morph (275ms, critically damped).
#[uniffi::export]
pub fn isle_spring_params() -> SpringParams {
    let p = spring_params();
    SpringParams {
        duration_ms: p.duration_ms,
        stiffness: p.stiffness,
        damping_ratio: p.damping_ratio,
    }
}

/// The morph curve itself, sampled once per animation: `steps` values of
/// 0.0..=1.0 from the Rust spring, so the shell draws the curve without
/// per-frame FFI. The first sample is 0.0 and the last is effectively
/// complete (>= 0.98 at the duration); the curve never exceeds 1.0 — no
/// big bounce. `steps` below 2 is clamped to 2.
#[uniffi::export]
pub fn isle_spring_curve(duration_ms: u32, steps: u32) -> Vec<f32> {
    let params = spring_params();
    let params = app_core::SpringParams {
        duration_ms,
        ..params
    };
    let steps = steps.max(2) as usize;
    (0..steps)
        .map(|i| {
            let elapsed = duration_ms as u64 * i as u64 / (steps as u64 - 1);
            spring_progress(elapsed, &params)
        })
        .collect()
}

/// Expanded card width in pixels: screen width minus 24dp total (12dp each
/// side).
#[uniffi::export]
pub fn isle_expanded_width_px(screen_width_px: i32, density: f32) -> i32 {
    expanded_width_px(screen_width_px, density)
}

/// Expanded card height cap in pixels: 200dp max (a cap, not a fixed
/// height — the card is only as tall as its content, up to this).
#[uniffi::export]
pub fn isle_expanded_height_cap_px(density: f32) -> i32 {
    expanded_height_cap_px(density)
}

/// Live playback position in milliseconds from one MediaSession
/// observation: while playing it advances from the observed position,
/// clamped to the duration when known; while paused it is frozen.
/// All times are milliseconds in the shell's monotonic time base
/// (`elapsedRealtime`); `updated_at_ms` is when `position_ms` was
/// observed.
#[uniffi::export]
pub fn isle_media_position_now(
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    updated_at_ms: u64,
    now_ms: u64,
) -> u64 {
    media_position_now(position_ms, duration_ms, playing, updated_at_ms, now_ms)
}

/// Seek position as 0.0..=1.0 from one MediaSession observation; 0.0 when
/// there is no duration.
#[uniffi::export]
pub fn isle_media_progress(
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    updated_at_ms: u64,
    now_ms: u64,
) -> f32 {
    media_progress(position_ms, duration_ms, playing, updated_at_ms, now_ms)
}

/// Clamp a seek request to [0, duration]. With an unknown duration (0)
/// the request passes through unchanged.
#[uniffi::export]
pub fn isle_media_seek_clamped(requested_ms: u64, duration_ms: u64) -> u64 {
    media_seek_clamped(requested_ms, duration_ms)
}

/// Dominant accent colour from downsampled album-art pixels (Phase 0
/// method: the core decides the colour from the art bytes). The shell
/// decodes the art and hands over raw ARGB pixels as signed ints — the
/// bit pattern is preserved — already downsampled (a 64x64 grid is
/// plenty). Returns the accent as a signed ARGB int (alpha 0xFF), or 0
/// when no pixel carries a usable colour: no art → no accent, white icons
/// only, never a guessed colour.
#[uniffi::export]
pub fn isle_accent_color_from_pixels(pixels: Vec<i32>) -> i32 {
    let as_u32: Vec<u32> = pixels.into_iter().map(|p| p as u32).collect();
    dominant_accent_color(&as_u32)
        .map(|c| c as i32)
        .unwrap_or(0)
}

uniffi::setup_scaffolding!();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_0_1_0() {
        assert_eq!(isle_core_version(), "0.1.0");
    }

    #[test]
    fn snapshot_for_centred_punch_hole_is_idle_and_visible() {
        let s = isle_snapshot_for_cutout(510, 0, 570, 60, 84, 1080, 2400, 2.625);
        assert_eq!(s.state, IsleState::Idle);
        assert!(s.visible);
        // Idle pill: 120dp wide (315px), centred on the cutout centre
        // (540), height = cutout height + 4dp padding top and bottom.
        let width = (120.0f32 * 2.625).round() as i32;
        let pad = (4.0f32 * 2.625).round() as i32;
        assert_eq!(s.pill_right_px - s.pill_left_px, width);
        assert_eq!((s.pill_left_px + s.pill_right_px) / 2, 540);
        assert_eq!(s.pill_top_px, 0);
        assert_eq!(s.pill_bottom_px, 60 + pad);
        assert!(s.pill_bottom_px - s.pill_top_px <= 84);
    }

    #[test]
    fn snapshot_for_zero_size_cutout_still_renders_idle() {
        let s = isle_snapshot_for_cutout(0, 0, 0, 0, 84, 1080, 2400, 2.625);
        assert_eq!(s.state, IsleState::Idle);
        assert!(s.visible);
        assert!(s.pill_right_px > s.pill_left_px);
        assert!(s.pill_bottom_px - s.pill_top_px <= 84);
    }

    #[test]
    fn priority_ranks_match_decided_order() {
        assert_eq!(isle_priority_rank(IsleKind::Call), 0);
        assert_eq!(isle_priority_rank(IsleKind::Timer), 1);
        assert_eq!(isle_priority_rank(IsleKind::Navigation), 2);
        assert_eq!(isle_priority_rank(IsleKind::Music), 3);
        assert_eq!(isle_priority_rank(IsleKind::Recording), 4);
        assert_eq!(isle_priority_rank(IsleKind::Notification), 255);
        assert_eq!(isle_priority_rank(IsleKind::Charging), 255);
        assert_eq!(isle_priority_rank(IsleKind::Earbuds), 255);
        assert_eq!(isle_priority_rank(IsleKind::ModeAlert), 255);
        assert_eq!(isle_priority_rank(IsleKind::Unlock), 255);
    }

    #[test]
    fn transient_durations_match_decided_timings() {
        assert_eq!(isle_transient_duration_ms(IsleKind::Charging), 3_000);
        assert_eq!(isle_transient_duration_ms(IsleKind::Earbuds), 3_000);
        assert_eq!(isle_transient_duration_ms(IsleKind::ModeAlert), 3_000);
        assert_eq!(isle_transient_duration_ms(IsleKind::Notification), 5_000);
        assert_eq!(isle_transient_duration_ms(IsleKind::Unlock), 1_000);
        assert_eq!(isle_transient_duration_ms(IsleKind::Music), 0);
        assert_eq!(isle_transient_duration_ms(IsleKind::Call), 0);
    }

    #[test]
    fn spring_params_within_250_to_300ms() {
        let p = isle_spring_params();
        assert!((250..=300).contains(&p.duration_ms));
        assert_eq!(p.duration_ms, 275);
        assert_eq!(p.damping_ratio, 1.0);
    }

    #[test]
    fn spring_curve_samples_the_rust_spring_once_per_animation() {
        let curve = isle_spring_curve(275, 30);
        assert_eq!(curve.len(), 30);
        assert_eq!(curve[0], 0.0);
        assert!(*curve.last().unwrap() >= 0.98);
        // Monotonic and never above 1.0: no big bounce anywhere.
        let mut prev = 0.0f32;
        for v in &curve {
            assert!(*v >= prev, "curve must not go backwards");
            assert!(*v <= 1.0, "curve must not overshoot");
            prev = *v;
        }
        // A 1-step request is clamped to 2 samples (start + end).
        let short = isle_spring_curve(275, 1);
        assert_eq!(short.len(), 2);
        assert_eq!(short[0], 0.0);
        assert!(short[1] >= 0.98);
    }

    #[test]
    fn expanded_geometry_matches_plan_width_and_height_cap() {
        assert_eq!(isle_expanded_width_px(1080, 2.625), 1080 - 2 * 32);
        assert_eq!(isle_expanded_width_px(1080, 1.0), 1080 - 24);
        assert_eq!(isle_expanded_height_cap_px(2.625), 525);
        assert_eq!(isle_expanded_height_cap_px(1.0), 200);
    }

    // -- media helpers ----------------------------------------------------

    #[test]
    fn media_position_now_advances_while_playing_and_freezes_when_paused() {
        // Observed 5s in, playing: 5s later the live position is 10s.
        assert_eq!(
            isle_media_position_now(5_000, 180_000, true, 1_000, 6_000),
            10_000
        );
        // Paused: frozen at the observation whatever the clock says.
        assert_eq!(
            isle_media_position_now(65_000, 180_000, false, 61_000, 121_000),
            65_000
        );
        // Clamped at the duration; unclamped when the duration is unknown.
        assert_eq!(
            isle_media_position_now(9_000, 10_000, true, 0, 60_000),
            10_000
        );
        assert_eq!(isle_media_position_now(5_000, 0, true, 0, 60_000), 65_000);
    }

    #[test]
    fn media_progress_and_seek_clamp() {
        assert_eq!(isle_media_progress(50_000, 200_000, true, 0, 0), 0.25);
        assert_eq!(isle_media_progress(50_000, 200_000, true, 0, 50_000), 0.5);
        assert_eq!(isle_media_progress(0, 0, true, 0, 0), 0.0);
        assert_eq!(isle_media_progress(200_000, 200_000, true, 0, 0), 1.0);
        assert_eq!(isle_media_seek_clamped(120_000, 200_000), 120_000);
        assert_eq!(isle_media_seek_clamped(250_000, 200_000), 200_000);
        assert_eq!(isle_media_seek_clamped(42_000, 0), 42_000);
    }

    #[test]
    fn accent_color_from_pixels_red_is_red_and_grey_is_none() {
        // 0xFFFF0000 as a signed int is -65536 — the bit pattern is
        // preserved across the FFI, which is what Kotlin's Color(int)
        // needs.
        let red = 0xFFFF_0000u32 as i32;
        assert_eq!(red, -65_536);
        assert_eq!(isle_accent_color_from_pixels(vec![red; 10]), red);
        // Grey carries no accent: 0 means "none", white icons only.
        let grey = 0xFF80_8080u32 as i32;
        assert_eq!(isle_accent_color_from_pixels(vec![grey; 10]), 0);
        assert_eq!(isle_accent_color_from_pixels(vec![]), 0);
    }

    // -- state machine object ----------------------------------------------

    #[test]
    fn state_machine_object_drives_idle_compact_expanded() {
        let m = IsleStateMachine::new();
        assert_eq!(m.state(), IsleState::Hidden);
        assert!(!m.is_visible());
        assert!(m.transition(IsleStateEvent::Show));
        assert_eq!(m.state(), IsleState::Idle);
        assert!(m.is_visible());
        // Illegal transitions are rejected (false) and change nothing.
        assert!(!m.transition(IsleStateEvent::Expand));
        assert_eq!(m.state(), IsleState::Idle);
        assert!(m.transition(IsleStateEvent::ActivityStarted));
        assert_eq!(m.state(), IsleState::Compact);
        assert!(m.transition(IsleStateEvent::Expand));
        assert_eq!(m.state(), IsleState::Expanded);
        assert!(m.transition(IsleStateEvent::Collapse));
        assert_eq!(m.state(), IsleState::Compact);
        assert!(m.transition(IsleStateEvent::ActivityEnded));
        assert_eq!(m.state(), IsleState::Idle);
        assert!(m.transition(IsleStateEvent::Hide));
        assert_eq!(m.state(), IsleState::Hidden);
    }

    // -- island set object: priority is real across the FFI ----------------

    #[test]
    fn island_set_object_music_yields_to_timer_and_returns() {
        let set = IsleIslandSet::new();
        assert_eq!(set.primary_kind(), None);
        assert_eq!(set.rendered_count(), 0);
        assert_eq!(
            set.add(IsleKind::Music, "Song".into(), "com.example.player".into()),
            IslePlacement::Primary
        );
        assert_eq!(set.primary_kind(), Some(IsleKind::Music));
        assert_eq!(set.rendered_count(), 1);
        // A timer arrives: it takes the main pill, music yields to
        // secondary (the Build 3 small circle) — the priority rule is
        // live in the running app, not just in the core's cargo tests.
        assert_eq!(
            set.add(
                IsleKind::Timer,
                "Tea".into(),
                "com.android.deskclock".into()
            ),
            IslePlacement::Primary
        );
        assert_eq!(set.primary_kind(), Some(IsleKind::Timer));
        assert_eq!(set.secondary_kind(), Some(IsleKind::Music));
        assert_eq!(set.rendered_count(), 2);
        // Re-adding music with a new track replaces the entry, it does
        // not duplicate it into a second slot.
        assert_eq!(
            set.add(
                IsleKind::Music,
                "Next song".into(),
                "com.example.player".into()
            ),
            IslePlacement::Secondary
        );
        assert_eq!(set.rendered_count(), 2);
        // The timer ends: music promotes back to the main pill.
        set.remove(IsleKind::Timer);
        assert_eq!(set.primary_kind(), Some(IsleKind::Music));
        assert_eq!(set.secondary_kind(), None);
        assert_eq!(set.rendered_count(), 1);
        // Music ends: the island is empty.
        set.remove(IsleKind::Music);
        assert_eq!(set.primary_kind(), None);
        assert_eq!(set.rendered_count(), 0);
    }

    #[test]
    fn island_set_object_non_persistent_kinds_take_no_slot() {
        let set = IsleIslandSet::new();
        assert_eq!(
            set.add(
                IsleKind::Notification,
                "msg".into(),
                "com.example.sms".into()
            ),
            IslePlacement::NotPersistent
        );
        assert_eq!(set.rendered_count(), 0);
    }

    // -- pill geometry (Build 3, Settings) ---------------------------------

    fn default_geometry() -> IslePillGeometry {
        IslePillGeometry {
            width_dp: None,
            height_dp: None,
            offset_x_dp: 0.0,
            offset_y_dp: 0.0,
        }
    }

    #[test]
    fn snapshot_with_default_geometry_matches_plain_snapshot() {
        // Pixel 10a case: cutout 510..570 x 0..60, status bar 84,
        // 1080x2400 @ 2.625. A default geometry must return exactly the
        // automatic rect — no rounding drift.
        let plain = isle_snapshot_for_cutout(510, 0, 570, 60, 84, 1080, 2400, 2.625);
        let with_geometry = isle_snapshot_for_cutout_with_geometry(
            510,
            0,
            570,
            60,
            84,
            1080,
            2400,
            2.625,
            default_geometry(),
        );
        assert_eq!(with_geometry, plain);
        assert_eq!(with_geometry.state, IsleState::Idle);
        assert!(with_geometry.visible);
    }

    #[test]
    fn snapshot_width_override_changes_only_the_width() {
        let base = isle_snapshot_for_cutout(510, 0, 570, 60, 84, 1080, 2400, 2.625);
        let wide = isle_snapshot_for_cutout_with_geometry(
            510,
            0,
            570,
            60,
            84,
            1080,
            2400,
            2.625,
            IslePillGeometry {
                width_dp: Some(200.0),
                ..default_geometry()
            },
        );
        // 200dp @ 2.625 = 525px, still centred on the cutout centre (540);
        // height and vertical position are untouched.
        assert_eq!(wide.pill_right_px - wide.pill_left_px, 525);
        assert_eq!((wide.pill_left_px + wide.pill_right_px) / 2, 540);
        assert_eq!(wide.pill_top_px, base.pill_top_px);
        assert_eq!(wide.pill_bottom_px, base.pill_bottom_px);
        assert_eq!(wide.state, IsleState::Idle);
        assert!(wide.visible);
    }

    #[test]
    fn snapshot_offset_moves_the_rect() {
        let base = isle_snapshot_for_cutout(510, 0, 570, 60, 84, 1080, 2400, 2.625);
        let moved = isle_snapshot_for_cutout_with_geometry(
            510,
            0,
            570,
            60,
            84,
            1080,
            2400,
            2.625,
            IslePillGeometry {
                offset_x_dp: 10.0,
                offset_y_dp: 4.0,
                ..default_geometry()
            },
        );
        // 10dp right = 26px (10 * 2.625 rounds to 26); 4dp down = 11px
        // (4 * 2.625 = 10.5 rounds to 11). Size is unchanged.
        assert_eq!(moved.pill_left_px, base.pill_left_px + 26);
        assert_eq!(moved.pill_right_px, base.pill_right_px + 26);
        assert_eq!(moved.pill_top_px, base.pill_top_px + 11);
        assert_eq!(moved.pill_bottom_px, base.pill_bottom_px + 11);
        assert_eq!(
            moved.pill_right_px - moved.pill_left_px,
            base.pill_right_px - base.pill_left_px
        );
        assert_eq!(
            moved.pill_bottom_px - moved.pill_top_px,
            base.pill_bottom_px - base.pill_top_px
        );
    }

    #[test]
    fn snapshot_manual_height_and_offset_exceed_status_bar() {
        // Robert, 2026-12-11: manual settings honoured fully through the
        // facade — the status-bar limit (84px here) is automatic-only.
        // Base rect 383..698 x 0..71. DISCRIMINATION CHECK: under the
        // old clamp both bottoms below pinned to 84.
        // Height 58dp @ 2.625 = 152px: top shifts to 0, bottom 152.
        let tall = isle_snapshot_for_cutout_with_geometry(
            510,
            0,
            570,
            60,
            84,
            1080,
            2400,
            2.625,
            IslePillGeometry {
                height_dp: Some(58.0),
                ..default_geometry()
            },
        );
        assert_eq!(tall.pill_left_px, 383);
        assert_eq!(tall.pill_right_px, 698);
        assert_eq!(tall.pill_top_px, 0);
        assert_eq!(tall.pill_bottom_px, 152);
        assert!(tall.pill_bottom_px - tall.pill_top_px > 84);
        // Vertical offset +24dp = 63px: 63..134, below the bar band,
        // exact 71px height preserved.
        let moved = isle_snapshot_for_cutout_with_geometry(
            510,
            0,
            570,
            60,
            84,
            1080,
            2400,
            2.625,
            IslePillGeometry {
                offset_y_dp: 24.0,
                ..default_geometry()
            },
        );
        assert_eq!(moved.pill_top_px, 63);
        assert_eq!(moved.pill_bottom_px, 134);
        assert!(moved.pill_bottom_px > 84);
        assert_eq!(moved.pill_bottom_px - moved.pill_top_px, 71);
    }

    #[test]
    fn pill_geometry_encode_decode_round_trips_through_the_facade() {
        // Overrides plus a None field survive the round trip exactly.
        let geometry = IslePillGeometry {
            width_dp: Some(120.5),
            height_dp: None,
            offset_x_dp: 8.0,
            offset_y_dp: -4.25,
        };
        let encoded = isle_pill_geometry_encode(geometry);
        assert_eq!(isle_pill_geometry_decode(encoded), geometry);
        // The default geometry round-trips too, with both sizes unset.
        let encoded_default = isle_pill_geometry_encode(default_geometry());
        assert_eq!(
            isle_pill_geometry_decode(encoded_default),
            default_geometry()
        );
    }

    #[test]
    fn pill_geometry_decode_garbage_returns_default() {
        assert_eq!(
            isle_pill_geometry_decode("".to_string()),
            default_geometry()
        );
        assert_eq!(
            isle_pill_geometry_decode("not a geometry at all".to_string()),
            default_geometry()
        );
        assert_eq!(
            isle_pill_geometry_decode("v2;w=120;h=40;x=8;y=0".to_string()),
            default_geometry()
        );
        assert_eq!(
            isle_pill_geometry_decode("v1;w=banana;h=;x=;y=".to_string()),
            default_geometry()
        );
    }
}
