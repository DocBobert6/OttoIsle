//! Otto Isle android-compat — thin UniFFI facade over `app-core` for the
//! Kotlin shell (Build 1).
//!
//! FROZEN INTERFACE — Builder B's Kotlin calls these exact names and
//! signatures. Do not rename anything here without coordinating with B.
//!
//! Build 1 scope: version, the idle snapshot for a cutout, priority ranks,
//! transient durations, and spring params. No activity kinds exist yet in
//! Build 1 — `isle_snapshot_for_cutout` returns Idle by construction; the
//! state machine transitions are proven by the `app-core` cargo tests, not
//! by the snapshot.

use app_core::{
    pill_rect_for_cutout, spring_params, transient_duration_ms, IslandState, Kind, Rect,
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

/// The core's version string.
#[uniffi::export]
pub fn isle_core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Idle snapshot for a cutout rect. No activity kinds exist yet in Build 1,
/// so the snapshot is Idle by construction: state Idle, visible true, pill
/// rect = cutout + 4dp padding (density-aware), clamped to the status-bar
/// height and the screen.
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
        let pad = (4.0f32 * 2.625).round() as i32;
        assert_eq!(s.pill_left_px, 510 - pad);
        assert_eq!(s.pill_right_px, 570 + pad);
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
}
