use crate::deck::{Deck, Slide, SlideContent};
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TimerPhase {
    Setup,
    Talk,
    Qa,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimerSnapshot {
    pub phase: TimerPhase,
    pub talk_duration_secs: u64,
    pub qa_duration_secs: u64,
    pub elapsed_secs: u64,
    pub qa_budget_secs: Option<u64>,
}

pub struct PresentationState {
    deck_id: u64,
    deck: Deck,
    current: usize,
    current_frame: usize,
    talk_duration_secs: u64,
    qa_duration_secs: u64,
    /// Timer moments are kept as time since this origin, so tests can pass
    /// them in instead of waiting for the wall clock.
    clock_origin: Instant,
    timer_started_at: Option<Duration>,
    qa_started_at: Option<Duration>,
    qa_budget_secs: Option<u64>,
}

impl PresentationState {
    pub fn new(deck: Deck, talk_duration_secs: u64, qa_duration_secs: u64) -> Self {
        static NEXT_DECK_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            deck_id: NEXT_DECK_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            deck,
            current: 0,
            current_frame: 0,
            talk_duration_secs,
            qa_duration_secs,
            clock_origin: Instant::now(),
            timer_started_at: None,
            qa_started_at: None,
            qa_budget_secs: None,
        }
    }

    pub const fn deck_id(&self) -> u64 {
        self.deck_id
    }

    pub const fn current_index(&self) -> usize {
        self.current
    }

    pub const fn current_frame(&self) -> usize {
        self.current_frame
    }

    pub const fn slide_count(&self) -> usize {
        self.deck.slides.len()
    }

    pub fn next(&mut self) -> bool {
        let frames_here = frame_count(&self.deck.slides[self.current]);
        if self.current_frame + 1 < frames_here {
            self.current_frame += 1;
            return true;
        }
        if self.current + 1 < self.deck.slides.len() {
            self.current += 1;
            self.current_frame = 0;
            true
        } else {
            false
        }
    }

    pub fn prev(&mut self) -> bool {
        if self.current_frame > 0 {
            self.current_frame -= 1;
            return true;
        }
        if self.current > 0 {
            self.current -= 1;
            self.current_frame = frame_count(&self.deck.slides[self.current]).saturating_sub(1);
            true
        } else {
            false
        }
    }

    pub const fn go_to(&mut self, index: usize) -> bool {
        if index < self.deck.slides.len() {
            self.current = index;
            self.current_frame = 0;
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

    /// No-op after the first call — the "Старт" button firing twice (or a
    /// stray double click) must not push the talk clock forward.
    pub fn start_timer(&mut self) {
        self.start_timer_at(self.clock_origin.elapsed());
    }

    const fn start_timer_at(&mut self, now: Duration) {
        if self.timer_started_at.is_none() {
            self.timer_started_at = Some(now);
        }
    }

    /// No-op after the first call — both the manual "Начать QA" button and
    /// the frontend's automatic call when the talk countdown hits zero can
    /// race or double-fire; only the first call may set the QA budget.
    /// The talk is over: the timer goes back to setup, ready for the next start.
    pub const fn finish_talk(&mut self) {
        self.timer_started_at = None;
        self.qa_started_at = None;
        self.qa_budget_secs = None;
    }

    pub fn start_qa(&mut self) {
        self.start_qa_at(self.clock_origin.elapsed());
    }

    fn start_qa_at(&mut self, now: Duration) {
        if self.qa_started_at.is_some() {
            return;
        }
        let talk_elapsed = self.timer_started_at.map_or(0, |t| now.saturating_sub(t).as_secs());
        let overtime = talk_elapsed.saturating_sub(self.talk_duration_secs);
        self.qa_budget_secs = Some(self.qa_duration_secs.saturating_sub(overtime));
        self.qa_started_at = Some(now);
    }

    pub const fn timer_phase(&self) -> TimerPhase {
        if self.qa_started_at.is_some() {
            TimerPhase::Qa
        } else if self.timer_started_at.is_some() {
            TimerPhase::Talk
        } else {
            TimerPhase::Setup
        }
    }

    pub fn timer_snapshot(&self) -> TimerSnapshot {
        self.timer_snapshot_at(self.clock_origin.elapsed())
    }

    fn timer_snapshot_at(&self, now: Duration) -> TimerSnapshot {
        let phase = self.timer_phase();
        let since = |started: Option<Duration>| started.map_or(0, |t| now.saturating_sub(t).as_secs());
        let elapsed_secs = match phase {
            TimerPhase::Setup => 0,
            TimerPhase::Talk => since(self.timer_started_at),
            TimerPhase::Qa => since(self.qa_started_at),
        };
        TimerSnapshot {
            phase,
            talk_duration_secs: self.talk_duration_secs,
            qa_duration_secs: self.qa_duration_secs,
            elapsed_secs,
            qa_budget_secs: self.qa_budget_secs,
        }
    }

    pub fn deck_slides(&self) -> &[Slide] {
        &self.deck.slides
    }

    pub fn web_html(&self) -> Option<&str> {
        self.deck.web_html.as_deref()
    }

    /// Records how many clicks a live HTML page has, once a window that
    /// mounted it knows. Ignored for any other kind of slide.
    pub fn set_web_clicks(&mut self, index: usize, total: u32) {
        if let Some(SlideContent::Web { clicks, .. }) = self.deck.slides.get_mut(index).map(|s| &mut s.content) {
            *clicks = total;
            if index == self.current {
                self.current_frame = self.current_frame.min(total as usize);
            }
        }
    }
}

fn frame_count(slide: &Slide) -> usize {
    match &slide.content {
        SlideContent::ImageFrames { base64_pngs } => base64_pngs.len().max(1),
        SlideContent::Web { clicks, .. } => *clicks as usize + 1,
        _ => 1,
    }
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "the team test standard: every test returns Result")]
mod tests {
    use super::*;
    use crate::deck::SlideContent;

    fn deck_with_a_two_frame_slide() -> Deck {
        Deck {
            web_html: None,
            slides: vec![
                Slide {
                    content: SlideContent::ImageFrames { base64_pngs: vec!["f0".into(), "f1".into()] },
                    notes: None,
                    is_probably_notes_export: false,
                    overlays: Vec::new(),
                },
                Slide {
                    content: SlideContent::Image { base64_png: "single".into() },
                    notes: None,
                    is_probably_notes_export: false,
                    overlays: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn test_finish_talk_returns_the_timer_to_setup() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 1800, 300);
        state.start_timer_at(Duration::from_secs(5));
        state.start_qa_at(Duration::from_secs(10));
        state.finish_talk();
        let snap = state.timer_snapshot();
        assert!(matches!(snap.phase, TimerPhase::Setup), "got {:?}", snap.phase);
        assert_eq!(snap.qa_budget_secs, None);
        assert_eq!(snap.elapsed_secs, 0);
        Ok(())
    }

    #[test]
    fn test_next_advances_through_build_frames_before_advancing_the_slide_index() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_with_a_two_frame_slide(), 0, 0);
        assert_eq!((state.current_index(), state.current_frame()), (0, 0));

        assert!(state.next());
        assert_eq!((state.current_index(), state.current_frame()), (0, 1), "second build frame of slide 0, slide index unchanged");

        assert!(state.next());
        assert_eq!((state.current_index(), state.current_frame()), (1, 0), "no more frames on slide 0 -> advance to slide 1, frame reset to 0");

        assert!(!state.next(), "last slide, last frame -> no further movement");
        Ok(())
    }

    #[test]
    fn test_prev_retreats_through_build_frames_before_retreating_the_slide_index() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_with_a_two_frame_slide(), 0, 0);
        state.next();
        state.next();
        assert_eq!((state.current_index(), state.current_frame()), (1, 0));

        assert!(state.prev());
        assert_eq!((state.current_index(), state.current_frame()), (0, 1), "back onto slide 0's last frame, not frame 0");
        Ok(())
    }

    fn web_deck(pages: u32) -> Deck {
        Deck {
            web_html: Some("<html></html>".into()),
            slides: (1..=pages)
                .map(|page| Slide {
                    content: SlideContent::Web { deck: 1, page, title: String::new(), clicks: 0, driver: crate::deck::WebDriver::Slidev },
                    notes: None,
                    is_probably_notes_export: false,
                    overlays: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn test_next_steps_through_a_live_pages_reported_clicks_before_leaving_it() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(web_deck(2), 0, 0);
        state.set_web_clicks(0, 2);

        let steps: Vec<_> = (0..3).map(|_| { state.next(); (state.current_index(), state.current_frame()) }).collect();

        assert_eq!(steps, [(0, 1), (0, 2), (1, 0)]);
        Ok(())
    }

    #[test]
    fn test_live_page_with_unreported_clicks_is_a_single_step() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(web_deck(2), 0, 0);

        state.next();

        assert_eq!((state.current_index(), state.current_frame()), (1, 0));
        Ok(())
    }

    #[test]
    fn test_fewer_clicks_reported_for_the_current_page_pull_its_frame_back() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(web_deck(1), 0, 0);
        state.set_web_clicks(0, 3);
        state.next();
        state.next();

        state.set_web_clicks(0, 1);

        assert_eq!(state.current_frame(), 1);
        Ok(())
    }

    #[test]
    fn test_go_to_resets_the_frame_to_zero() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_with_a_two_frame_slide(), 0, 0);
        state.next();
        assert_eq!(state.current_frame(), 1);

        state.go_to(1);

        assert_eq!(state.current_frame(), 0, "jumping to a slide by index always starts at its first frame");
        Ok(())
    }

    fn deck_of(n: usize) -> Deck {
        Deck {
            web_html: None,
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
    fn test_starts_on_the_first_slide() -> Result<(), Box<dyn std::error::Error>> {
        let state = PresentationState::new(deck_of(3), 1200, 300);
        assert_eq!(state.current_index(), 0);
        assert_eq!(state.slide_count(), 3);
        Ok(())
    }

    #[test]
    fn test_next_advances_and_returns_true_until_the_last_slide() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(state.next());
        assert_eq!(state.current_index(), 1);
        assert!(state.next());
        assert_eq!(state.current_index(), 2);
        assert!(!state.next(), "next() past the last slide should return false");
        assert_eq!(state.current_index(), 2, "index must not move past the last slide");
        Ok(())
    }

    #[test]
    fn test_prev_retreats_and_returns_false_at_the_first_slide() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(!state.prev(), "prev() at the first slide should return false");
        assert_eq!(state.current_index(), 0);
        state.next();
        assert!(state.prev());
        assert_eq!(state.current_index(), 0);
        Ok(())
    }

    #[test]
    fn test_go_to_clamps_to_valid_range() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(3), 1200, 300);
        assert!(state.go_to(2));
        assert_eq!(state.current_index(), 2);
        assert!(!state.go_to(5), "out-of-range index should be rejected");
        assert_eq!(state.current_index(), 2, "index must not change on rejected go_to");
        Ok(())
    }

    #[test]
    fn test_next_slide_is_none_on_the_last_slide() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(2), 1200, 300);
        state.next_slide().ok_or("the first of two slides must have a next one")?;
        state.next();
        let after_last = state.next_slide();
        assert!(after_last.is_none(), "got {after_last:?}");
        Ok(())
    }

    #[test]
    fn test_timer_starts_in_setup_phase_with_no_elapsed_time_and_no_qa_budget() -> Result<(), Box<dyn std::error::Error>> {
        let state = PresentationState::new(deck_of(1), 1200, 300);
        let snap = state.timer_snapshot();
        assert_eq!(snap.phase, TimerPhase::Setup);
        assert_eq!(snap.talk_duration_secs, 1200);
        assert_eq!(snap.qa_duration_secs, 300);
        assert_eq!(snap.elapsed_secs, 0);
        assert_eq!(snap.qa_budget_secs, None);
        Ok(())
    }

    #[test]
    fn test_start_timer_moves_to_talk_phase() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        state.start_timer();
        assert_eq!(state.timer_phase(), TimerPhase::Talk);
        Ok(())
    }

    #[test]
    fn test_start_timer_is_idempotent_and_does_not_reset_the_clock() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        let t0 = Duration::from_secs(5);
        state.start_timer_at(t0);
        state.start_timer_at(t0 + Duration::from_millis(1100)); // second call must be a no-op
        assert_eq!(
            state.timer_snapshot_at(t0 + Duration::from_millis(1100)).elapsed_secs,
            1,
            "a second start_timer() call must not push started_at forward"
        );
        Ok(())
    }

    #[test]
    fn test_start_qa_before_start_timer_does_not_panic_and_charges_zero_overtime() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 1200, 300);
        state.start_qa();
        let snap = state.timer_snapshot();
        assert_eq!(snap.phase, TimerPhase::Qa);
        assert_eq!(snap.qa_budget_secs, Some(300), "no talk time elapsed means no overtime to deduct");
        Ok(())
    }

    #[test]
    fn test_start_qa_deducts_overtime_from_the_qa_budget() -> Result<(), Box<dyn std::error::Error>> {
        // talk_duration_secs = 0 means any elapsed time at all is overtime.
        let mut state = PresentationState::new(deck_of(1), 0, 300);
        let t0 = Duration::from_secs(5);
        state.start_timer_at(t0);
        state.start_qa_at(t0 + Duration::from_millis(1100));
        assert_eq!(
            state.timer_snapshot().qa_budget_secs,
            Some(299),
            "1s of overtime against a 0s talk budget should shave 1s off the 300s QA budget"
        );
        Ok(())
    }

    #[test]
    fn test_start_qa_saturates_the_budget_at_zero_when_overtime_exceeds_qa_duration() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 0, 0);
        let t0 = Duration::from_secs(5);
        state.start_timer_at(t0);
        state.start_qa_at(t0 + Duration::from_millis(1100));
        assert_eq!(state.timer_snapshot().qa_budget_secs, Some(0));
        Ok(())
    }

    #[test]
    fn test_start_qa_is_idempotent_and_does_not_recompute_the_budget() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = PresentationState::new(deck_of(1), 0, 300);
        let t0 = Duration::from_secs(5);
        state.start_timer_at(t0);
        state.start_qa_at(t0 + Duration::from_millis(1100));
        let first_budget = state.timer_snapshot().qa_budget_secs;
        state.start_qa_at(t0 + Duration::from_millis(2200)); // second call must be a no-op
        assert_eq!(
            state.timer_snapshot().qa_budget_secs,
            first_budget,
            "a second start_qa() call must not recompute the budget from more elapsed time"
        );
        Ok(())
    }
}
