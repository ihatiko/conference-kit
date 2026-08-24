use crate::deck::{Deck, Slide};

pub struct PresentationState {
    deck: Deck,
    current: usize,
    started_at: std::time::Instant,
}

impl PresentationState {
    pub fn new(deck: Deck) -> Self {
        Self { deck, current: 0, started_at: std::time::Instant::now() }
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn slide_count(&self) -> usize {
        self.deck.slides.len()
    }

    pub fn next(&mut self) -> bool {
        if self.current + 1 < self.deck.slides.len() {
            self.current += 1;
            true
        } else {
            false
        }
    }

    pub fn prev(&mut self) -> bool {
        if self.current > 0 {
            self.current -= 1;
            true
        } else {
            false
        }
    }

    pub fn go_to(&mut self, index: usize) -> bool {
        if index < self.deck.slides.len() {
            self.current = index;
            true
        } else {
            false
        }
    }

    pub fn current_slide(&self) -> &Slide {
        &self.deck.slides[self.current]
    }

    pub fn next_slide(&self) -> Option<&Slide> {
        self.deck.slides.get(self.current + 1)
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn deck_slides(&self) -> &[Slide] {
        &self.deck.slides
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::SlideContent;

    fn deck_of(n: usize) -> Deck {
        Deck {
            slides: (0..n)
                .map(|i| Slide {
                    content: SlideContent::Html { markup: format!("<p>{i}</p>") },
                    notes: None,
                    is_probably_notes_export: false,
                    overlays: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn starts_on_the_first_slide() {
        let state = PresentationState::new(deck_of(3));
        assert_eq!(state.current_index(), 0);
        assert_eq!(state.slide_count(), 3);
    }

    #[test]
    fn next_advances_and_returns_true_until_the_last_slide() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(state.next());
        assert_eq!(state.current_index(), 1);
        assert!(state.next());
        assert_eq!(state.current_index(), 2);
        assert!(!state.next(), "next() past the last slide should return false");
        assert_eq!(state.current_index(), 2, "index must not move past the last slide");
    }

    #[test]
    fn prev_retreats_and_returns_false_at_the_first_slide() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(!state.prev(), "prev() at the first slide should return false");
        assert_eq!(state.current_index(), 0);
        state.next();
        assert!(state.prev());
        assert_eq!(state.current_index(), 0);
    }

    #[test]
    fn go_to_clamps_to_valid_range() {
        let mut state = PresentationState::new(deck_of(3));
        assert!(state.go_to(2));
        assert_eq!(state.current_index(), 2);
        assert!(!state.go_to(5), "out-of-range index should be rejected");
        assert_eq!(state.current_index(), 2, "index must not change on rejected go_to");
    }

    #[test]
    fn next_slide_is_none_on_the_last_slide() {
        let mut state = PresentationState::new(deck_of(2));
        assert!(state.next_slide().is_some());
        state.next();
        assert!(state.next_slide().is_none());
    }
}
