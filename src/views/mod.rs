pub mod list;
pub mod stats;
pub mod sunburst;
pub mod treemap;

/// What the user did inside a view. Paths are relative to the node the view displays.
#[derive(Default)]
pub struct Interaction {
    pub hovered: Option<Vec<usize>>,
    pub selected: Option<Vec<usize>>,
    /// Navigate into this directory.
    pub enter: Option<Vec<usize>>,
    pub go_up: bool,
}

/// An in-progress zoom from the displayed node towards its descendant `rel`.
#[derive(Clone, Copy)]
pub struct Zoom<'a> {
    pub rel: &'a [usize],
    /// 0 = the displayed node as usual, 1 = `rel` fills the view.
    pub amount: f32,
}
