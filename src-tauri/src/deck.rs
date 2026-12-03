use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum SlideContent {
    Image { base64_png: String },
    Html { markup: String },
    /// One PNG per build step of a natively-rendered Keynote slide: frame 0 is
    /// the slide before any build-in runs, the last frame is the fully built
    /// slide. Always non-empty — a slide with no builds is a single frame.
    ImageFrames { base64_pngs: Vec<String> },
    /// Page `page` (1-based) of a live HTML deck, shown in the window's
    /// `WebView` rather than as pixels. Its build steps are the deck's own:
    /// frame `k` is `clicks = k`. `clicks` is only known once the page is
    /// running, so it starts at 0 and the audience window reports it.
    /// `deck` tells one opened HTML deck from the next.
    Web { deck: u32, page: u32, title: String, clicks: u32, driver: WebDriver },
}

/// How the app moves a live HTML deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum WebDriver {
    /// A Slidev export: pages and clicks set through Slidev's navigation.
    Slidev,
    /// Any other page, as one slide: each step is an arrow key pressed in it.
    Keys,
}

/// A real piece of content (video or a redrawn chart) composited on top of
/// a Html slide's static layout, at the pixel position/size its source
/// shape occupied in the original pptx. Always empty for `SlideContent::Image`
/// slides (PDF has no shape geometry to overlay against). Populated by
/// Tasks 7 (video) and 8 (charts) — this task only defines the type and
/// leaves every PDF slide's `overlays` empty.
#[derive(Debug, Clone, Serialize)]
pub struct Overlay {
    pub x_px: f32,
    pub y_px: f32,
    pub width_px: f32,
    pub height_px: f32,
    pub content: OverlayContent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind")]
pub enum OverlayContent {
    Video { mime: String, base64_data: String },
    Chart { base64_png: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct Slide {
    pub content: SlideContent,
    pub notes: Option<String>,
    pub is_probably_notes_export: bool,
    pub overlays: Vec<Overlay>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Deck {
    pub slides: Vec<Slide>,
    /// The whole HTML of a live HTML deck, handed to each window once
    /// instead of riding along in every slide.
    #[serde(skip)]
    pub web_html: Option<String>,
}
