#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CaretRect {
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_usable(&self) -> bool {
        self.height() > 0 && !(self.left == 0 && self.top == 0)
    }

    pub fn is_inside(&self, left: i32, top: i32, right: i32, bottom: i32) -> bool {
        let middle = self.top + self.height() / 2;
        (left..=right).contains(&self.left) && (top..=bottom).contains(&middle)
    }

    fn is_on_same_line(&self, other: &Self) -> bool {
        (self.top - other.top).abs() * 2 < self.height().min(other.height())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    Keep,
    MoveTo(CaretRect),
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Shown(CaretRect),
    ShownFromOtherSource(CaretRect),
    Hidden(Option<CaretRect>),
}

#[derive(Debug, Clone, Copy)]
pub struct CaretFollower {
    state: State,
}

impl CaretFollower {
    pub fn shown_at(caret: CaretRect) -> Self {
        Self {
            state: State::Shown(caret),
        }
    }

    pub fn shown_from_other_source(caret: CaretRect) -> Self {
        Self {
            state: State::ShownFromOtherSource(caret),
        }
    }

    pub fn settled_at(&self) -> Option<CaretRect> {
        match self.state {
            State::Shown(caret) => Some(caret),
            State::ShownFromOtherSource(_) | State::Hidden(_) => None,
        }
    }

    pub fn observe(&mut self, seen: Option<CaretRect>) -> Follow {
        let (state, follow) = match (self.state, seen) {
            (State::Shown(shown), Some(seen)) if seen == shown => (self.state, Follow::Keep),
            (State::Shown(shown), Some(seen)) if seen.is_on_same_line(&shown) => {
                (State::Shown(seen), Follow::MoveTo(seen))
            }
            (State::ShownFromOtherSource(shown), Some(seen)) if seen.is_on_same_line(&shown) => {
                (State::Shown(seen), Follow::Keep)
            }
            (State::Hidden(Some(previous)), Some(seen)) if seen == previous => {
                (State::Shown(seen), Follow::MoveTo(seen))
            }
            (State::Hidden(_), seen) => (State::Hidden(seen), Follow::Keep),
            (_, seen) => (State::Hidden(seen), Follow::Hide),
        };
        self.state = state;
        follow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(left: i32, top: i32) -> CaretRect {
        CaretRect {
            left,
            top,
            right: left + 1,
            bottom: top + 20,
        }
    }

    #[test]
    fn a_resting_caret_keeps_the_suggestion_where_it_is() {
        let mut follower = CaretFollower::shown_at(caret(100, 300));
        assert_eq!(follower.observe(Some(caret(100, 300))), Follow::Keep);
        assert_eq!(follower.observe(Some(caret(100, 300))), Follow::Keep);
    }

    #[test]
    fn scrolling_hides_the_suggestion_until_the_caret_rests() {
        let mut follower = CaretFollower::shown_at(caret(100, 300));
        assert_eq!(follower.observe(Some(caret(100, 260))), Follow::Hide);
        assert_eq!(follower.observe(Some(caret(100, 220))), Follow::Keep);
        assert_eq!(follower.observe(Some(caret(100, 200))), Follow::Keep);
        assert_eq!(
            follower.observe(Some(caret(100, 200))),
            Follow::MoveTo(caret(100, 200))
        );
        assert_eq!(follower.observe(Some(caret(100, 200))), Follow::Keep);
    }

    #[test]
    fn a_caret_scrolled_out_of_view_hides_the_suggestion_until_it_returns() {
        let mut follower = CaretFollower::shown_at(caret(100, 300));
        assert_eq!(follower.observe(None), Follow::Hide);
        assert_eq!(follower.observe(None), Follow::Keep);
        assert_eq!(follower.observe(Some(caret(100, 300))), Follow::Keep);
        assert_eq!(
            follower.observe(Some(caret(100, 300))),
            Follow::MoveTo(caret(100, 300))
        );
    }

    #[test]
    fn a_shift_along_the_line_is_followed_without_hiding() {
        let mut follower = CaretFollower::shown_at(caret(100, 300));
        assert_eq!(
            follower.observe(Some(caret(112, 302))),
            Follow::MoveTo(caret(112, 302))
        );
    }

    #[test]
    fn a_position_from_another_source_is_only_replaced_when_the_caret_moves() {
        let mut follower = CaretFollower::shown_from_other_source(caret(100, 300));
        assert_eq!(follower.settled_at(), None);
        assert_eq!(follower.observe(Some(caret(101, 298))), Follow::Keep);
        assert_eq!(follower.settled_at(), Some(caret(101, 298)));
        assert_eq!(follower.observe(Some(caret(101, 200))), Follow::Hide);

        let mut scrolled = CaretFollower::shown_from_other_source(caret(100, 300));
        assert_eq!(scrolled.observe(Some(caret(100, 200))), Follow::Hide);
    }

    #[test]
    fn a_caret_is_inside_a_field_when_its_middle_is() {
        assert!(caret(100, 300).is_inside(50, 295, 400, 330));
        assert!(caret(100, 300).is_inside(50, 305, 400, 330));
        assert!(!caret(100, 300).is_inside(50, 315, 400, 330));
        assert!(!caret(40, 300).is_inside(50, 295, 400, 330));
    }
}
