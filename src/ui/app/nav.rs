use super::App;
use crate::ui::anim::Transition;

impl App {
    pub(super) fn navigate(&mut self, target: Vec<usize>) {
        if target != self.nav && self.node(&target).is_some_and(|n| n.is_dir) {
            self.anim = Some(Transition::between(&self.nav, &target));
            self.back.push(std::mem::replace(&mut self.nav, target));
            self.forward.clear();
        }
    }

    pub(super) fn go_up(&mut self) {
        if let Some((_, parent)) = self.nav.split_last() {
            self.navigate(parent.to_vec());
        }
    }

    pub(super) fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            self.anim = Some(Transition::between(&self.nav, &prev));
            self.forward.push(std::mem::replace(&mut self.nav, prev));
        }
    }

    pub(super) fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            self.anim = Some(Transition::between(&self.nav, &next));
            self.back.push(std::mem::replace(&mut self.nav, next));
        }
    }
}
