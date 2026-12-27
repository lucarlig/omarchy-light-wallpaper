//! Tells a double click from two clicks.

/// As in Qt, which draws the rest of the Omarchy shell.
const LONGEST_MS: u32 = 400;
const FARTHEST: f64 = 5.0;

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

#[derive(Default)]
pub struct Clicks {
    last: Option<(u32, u32, (f64, f64))>,
}

impl Clicks {
    /// The name of the button when this press completes a double click.
    pub fn press(&mut self, button: u32, time: u32, at: (f64, f64)) -> Option<&'static str> {
        let name = match button {
            LEFT => "left",
            RIGHT => "right",
            _ => {
                self.last = None;
                return None;
            }
        };
        let is_double = self.last.is_some_and(|(last, then, place)| {
            // The clock of the events starts over after 49 days.
            last == button
                && time.wrapping_sub(then) <= LONGEST_MS
                && (place.0 - at.0).abs() <= FARTHEST
                && (place.1 - at.1).abs() <= FARTHEST
        });
        self.last = (!is_double).then_some((button, time, at));
        is_double.then_some(name)
    }

    /// The pointer went somewhere else.
    pub fn forget(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_quick_presses_are_a_double_click() {
        let mut clicks = Clicks::default();
        assert_eq!(clicks.press(LEFT, 1000, (10.0, 10.0)), None);
        assert_eq!(clicks.press(LEFT, 1200, (12.0, 9.0)), Some("left"));
        // The third one starts over.
        assert_eq!(clicks.press(LEFT, 1300, (12.0, 9.0)), None);
        assert_eq!(clicks.press(RIGHT, 1400, (12.0, 9.0)), None);
        assert_eq!(clicks.press(RIGHT, 1500, (12.0, 9.0)), Some("right"));
    }

    #[test]
    fn slow_distant_and_other_presses_are_not() {
        let mut clicks = Clicks::default();
        clicks.press(LEFT, 1000, (10.0, 10.0));
        assert_eq!(clicks.press(LEFT, 1401, (10.0, 10.0)), None, "too slow");
        assert_eq!(clicks.press(LEFT, 1500, (20.0, 10.0)), None, "too far");
        assert_eq!(clicks.press(0x112, 1550, (20.0, 10.0)), None, "the middle button");
        assert_eq!(clicks.press(LEFT, 1600, (20.0, 10.0)), None, "another button in between");
        clicks.forget();
        assert_eq!(clicks.press(LEFT, 1650, (20.0, 10.0)), None, "the pointer left");
    }

    #[test]
    fn the_clock_may_start_over() {
        let mut clicks = Clicks::default();
        clicks.press(LEFT, u32::MAX - 50, (0.0, 0.0));
        assert_eq!(clicks.press(LEFT, 100, (0.0, 0.0)), Some("left"));
    }
}
