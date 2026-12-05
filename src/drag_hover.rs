//! Hover-while-dragging logic (pure, no Win32): when the left button is pressed outside the dock and the
//! pointer then rests on an app button of the bar for `HOVER_MS` with the button still down, the window
//! behind that button is brought to the front. The low-level mouse hook and the timer only feed events
//! (press origin, pointer position, release) into this state machine and execute the action it returns.

/// Dwell time over the same button before its window is activated.
pub const HOVER_MS: u64 = 1500;

/// What the caller must do after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverAction<K> {
    /// Nothing.
    None,
    /// A new button is hovered: arm the one-shot timer for this many ms, then call `tick`.
    Arm(u64),
    /// The pointer left the buttons: kill the timer.
    Disarm,
    /// The dwell elapsed on this button: activate it (fires once per hover).
    Activate(K),
}

/// Hover state of one press. `K` identifies the hovered button (e.g. the group key or index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverState<K> {
    target: Option<K>,
    since: u64,
    fired: bool,
    threshold: u64,
    /// The left button is down and the press started outside the dock.
    armed: bool,
}

impl<K: Copy + PartialEq> HoverState<K> {
    pub fn new() -> Self {
        Self::with_threshold(HOVER_MS)
    }

    pub fn with_threshold(threshold: u64) -> Self {
        Self { target: None, since: 0, fired: false, threshold, armed: false }
    }

    /// Currently hovered button, if any.
    #[cfg(test)]
    pub fn target(&self) -> Option<K> {
        self.target
    }

    /// Left button pressed. Only a press that starts outside the dock (`inside_dock == false`) arms the
    /// machine; a press inside the dock (its own internal drag) leaves it idle until the release.
    pub fn press(&mut self, inside_dock: bool) -> HoverAction<K> {
        let action = self.clear();
        self.armed = !inside_dock;
        action
    }

    /// Pointer moved (or still there): it is on `target` (None = not on a button) at `now` (ms, monotonic).
    /// Ignored unless the button was pressed outside the dock.
    pub fn over(&mut self, target: Option<K>, now: u64) -> HoverAction<K> {
        if !self.armed {
            return HoverAction::None;
        }
        if target != self.target {
            let had_target = self.target.is_some();
            self.target = target;
            self.since = now;
            self.fired = false;
            return match target {
                Some(_) => HoverAction::Arm(self.threshold),
                None if had_target => HoverAction::Disarm,
                None => HoverAction::None,
            };
        }
        self.tick(now)
    }

    /// Timer expiry (or any later event on the same button): `Activate` once the dwell has elapsed.
    pub fn tick(&mut self, now: u64) -> HoverAction<K> {
        match self.target {
            Some(k) if !self.fired && now.saturating_sub(self.since) >= self.threshold => {
                self.fired = true;
                HoverAction::Activate(k)
            }
            _ => HoverAction::None,
        }
    }

    /// Button released: forget everything.
    pub fn release(&mut self) -> HoverAction<K> {
        let action = self.clear();
        self.armed = false;
        action
    }

    fn clear(&mut self) -> HoverAction<K> {
        let had_target = self.target.take().is_some();
        self.fired = false;
        if had_target {
            HoverAction::Disarm
        } else {
            HoverAction::None
        }
    }
}

impl<K: Copy + PartialEq> Default for HoverState<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// Which window of a hovered button to bring to the front. `wins` are the windows of the group in MRU
/// order (most recent first), `pinned` the specific window the button stands for (a per-window button),
/// `fg` the window that has the foreground now (0 = none). The pinned window wins if it is alive in the
/// group; otherwise the most recently used one (the groups are never cycled while dragging). None when
/// the chosen window already is in front: there is nothing to do and no flicker.
pub fn pick_window(wins: &[isize], pinned: Option<isize>, fg: isize) -> Option<isize> {
    let chosen = match pinned {
        Some(p) if wins.contains(&p) => p,
        _ => *wins.first()?,
    };
    if chosen == fg {
        None
    } else {
        Some(chosen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state machine with the button pressed outside the dock.
    fn armed(threshold: u64) -> HoverState<u32> {
        let mut h = HoverState::with_threshold(threshold);
        assert_eq!(h.press(false), HoverAction::None);
        h
    }

    #[test]
    fn default_threshold_is_1500ms() {
        assert_eq!(HOVER_MS, 1500);
        let mut h = HoverState::<u32>::new();
        h.press(false);
        assert_eq!(h.over(Some(1), 0), HoverAction::Arm(1500));
    }

    #[test]
    fn nothing_at_1400ms_activation_at_1500ms() {
        let mut h = armed(HOVER_MS);
        assert_eq!(h.over(Some(1), 1000), HoverAction::Arm(1500));
        assert_eq!(h.over(Some(1), 2000), HoverAction::None);
        assert_eq!(h.tick(2399), HoverAction::None);
        assert_eq!(h.tick(2400), HoverAction::None);
        assert_eq!(h.tick(2500), HoverAction::Activate(1));
    }

    #[test]
    fn press_inside_the_dock_never_activates() {
        let mut h = HoverState::<u32>::with_threshold(HOVER_MS);
        assert_eq!(h.press(true), HoverAction::None);
        assert_eq!(h.over(Some(1), 0), HoverAction::None);
        assert_eq!(h.over(Some(1), 5000), HoverAction::None);
        assert_eq!(h.tick(9000), HoverAction::None);
        assert_eq!(h.target(), None);
    }

    #[test]
    fn move_without_press_is_ignored() {
        let mut h = HoverState::<u32>::new();
        assert_eq!(h.over(Some(1), 0), HoverAction::None);
        assert_eq!(h.tick(5000), HoverAction::None);
    }

    #[test]
    fn fires_once_per_hover() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 0);
        assert_eq!(h.tick(1600), HoverAction::Activate(1));
        assert_eq!(h.tick(1700), HoverAction::None);
        assert_eq!(h.over(Some(1), 4000), HoverAction::None);
    }

    #[test]
    fn changing_button_restarts_the_clock() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 0);
        assert_eq!(h.over(Some(2), 1400), HoverAction::Arm(1500));
        assert_eq!(h.tick(2800), HoverAction::None);
        assert_eq!(h.tick(2900), HoverAction::Activate(2));
    }

    #[test]
    fn empty_dock_zone_has_no_effect() {
        let mut h = armed(HOVER_MS);
        assert_eq!(h.over(None, 0), HoverAction::None);
        assert_eq!(h.over(None, 5000), HoverAction::None);
        assert_eq!(h.tick(9000), HoverAction::None);
    }

    #[test]
    fn leaving_the_buttons_disarms_and_resets() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 0);
        assert_eq!(h.over(None, 100), HoverAction::Disarm);
        assert_eq!(h.tick(2000), HoverAction::None);
        assert_eq!(h.over(None, 2100), HoverAction::None);
        // Coming back starts from scratch.
        assert_eq!(h.over(Some(1), 2200), HoverAction::Arm(1500));
        assert_eq!(h.tick(3600), HoverAction::None);
    }

    #[test]
    fn release_before_threshold_never_activates() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 0);
        assert_eq!(h.release(), HoverAction::Disarm);
        assert_eq!(h.target(), None);
        assert_eq!(h.tick(9000), HoverAction::None);
        assert_eq!(h.over(Some(1), 9100), HoverAction::None);
        assert_eq!(h.release(), HoverAction::None);
    }

    #[test]
    fn rehover_after_fire_and_new_press_fires_again() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 0);
        assert_eq!(h.tick(1500), HoverAction::Activate(1));
        h.release();
        h.press(false);
        h.over(Some(1), 3000);
        assert_eq!(h.tick(4500), HoverAction::Activate(1));
    }

    #[test]
    fn backwards_clock_does_not_fire() {
        let mut h = armed(HOVER_MS);
        h.over(Some(1), 1000);
        assert_eq!(h.tick(10), HoverAction::None);
    }

    #[test]
    fn group_picks_most_recent_window() {
        assert_eq!(pick_window(&[10, 20, 30], None, 0), Some(10));
        // A foreground window outside the group does not matter.
        assert_eq!(pick_window(&[10, 20], None, 99), Some(10));
    }

    #[test]
    fn group_never_cycles_while_dragging() {
        // The most recent window already is in front: leave it alone (no jump to the second one).
        assert_eq!(pick_window(&[10, 20], None, 10), None);
    }

    #[test]
    fn pinned_window_wins_when_alive() {
        assert_eq!(pick_window(&[10, 20, 30], Some(30), 10), Some(30));
        assert_eq!(pick_window(&[10, 20], Some(20), 20), None);
    }

    #[test]
    fn stale_pinned_window_falls_back_to_most_recent() {
        assert_eq!(pick_window(&[10, 20], Some(77), 0), Some(10));
    }

    #[test]
    fn empty_group_has_no_target() {
        assert_eq!(pick_window(&[], None, 0), None);
        assert_eq!(pick_window(&[], Some(5), 0), None);
    }
}
