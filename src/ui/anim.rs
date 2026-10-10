//! Folder-change transitions: zoom into or out of a folder, or crossfade.

use std::time::Instant;

const ZOOM_SECS: f32 = 0.3;
const FADE_SECS: f32 = 0.15;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Between `parent` and its descendant `parent + rel`. `zoom_in` is true when moving down.
    Zoom { parent: Vec<usize>, rel: Vec<usize>, zoom_in: bool },
    Fade,
}

pub struct Transition {
    pub kind: Kind,
    started: Instant,
}

impl Transition {
    /// The transition for moving from folder `old` to folder `new` (absolute index paths).
    pub fn between(old: &[usize], new: &[usize]) -> Self {
        let kind = if new.len() > old.len() && new.starts_with(old) {
            Kind::Zoom { parent: old.to_vec(), rel: new[old.len()..].to_vec(), zoom_in: true }
        } else if old.len() > new.len() && old.starts_with(new) {
            Kind::Zoom { parent: new.to_vec(), rel: old[new.len()..].to_vec(), zoom_in: false }
        } else {
            Kind::Fade
        };
        Self { kind, started: Instant::now() }
    }

    fn duration(&self) -> f32 {
        match self.kind {
            Kind::Zoom { .. } => ZOOM_SECS,
            Kind::Fade => FADE_SECS,
        }
    }

    fn linear(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() / self.duration()).min(1.0)
    }

    /// Eased progress from 0 to 1.
    pub fn progress(&self) -> f32 {
        ease_out_cubic(self.linear())
    }

    pub fn finished(&self) -> bool {
        self.linear() >= 1.0
    }

    /// How far the view is zoomed towards `parent + rel`: 0 shows `parent`, 1 shows the descendant.
    pub fn zoom_amount(&self) -> f32 {
        match self.kind {
            Kind::Zoom { zoom_in: true, .. } => self.progress(),
            Kind::Zoom { zoom_in: false, .. } => 1.0 - self.progress(),
            Kind::Fade => 1.0,
        }
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 0 below `edge0`, 1 above `edge1`, smooth in between.
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_hits_endpoints_and_is_monotonic() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        let samples: Vec<f32> = (0..=20).map(|i| ease_out_cubic(i as f32 / 20.0)).collect();
        assert!(samples.windows(2).all(|w| w[1] >= w[0]));
        assert!(ease_out_cubic(0.5) > 0.5, "ease-out front-loads the motion");
        assert_eq!(smoothstep(0.2, 0.8, 0.1), 0.0);
        assert_eq!(smoothstep(0.2, 0.8, 0.9), 1.0);
    }

    #[test]
    fn transition_kind_follows_the_tree() {
        let down = Transition::between(&[1], &[1, 4, 2]);
        assert_eq!(down.kind, Kind::Zoom { parent: vec![1], rel: vec![4, 2], zoom_in: true });
        let up = Transition::between(&[1, 4, 2], &[]);
        assert_eq!(up.kind, Kind::Zoom { parent: vec![], rel: vec![1, 4, 2], zoom_in: false });
        assert_eq!(Transition::between(&[1, 2], &[3]).kind, Kind::Fade);
        assert_eq!(Transition::between(&[1], &[1]).kind, Kind::Fade);
    }
}
