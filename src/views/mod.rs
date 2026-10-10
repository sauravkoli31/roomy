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
