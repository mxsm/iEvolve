use crate::review::Review;
use ievolve_runtime::ReplacementPreview;
use std::cell::{Cell, RefCell};

pub(crate) struct Decision {
    pub file: Option<ReplacementPreview>,
    pub details: String,
    pub full: bool,
    pub position: Cell<usize>,
    pub readable: Cell<bool>,
    pub cache: RefCell<Option<(usize, Review)>>,
}
impl Decision {
    pub fn new(file: Option<ReplacementPreview>, details: String) -> Self {
        Self {
            file,
            details,
            full: false,
            position: Cell::new(0),
            readable: Cell::new(false),
            cache: RefCell::default(),
        }
    }
    pub fn toggle(&mut self) {
        if self.file.is_some() {
            self.full = !self.full;
            self.position.set(0);
            self.cache.take();
        }
    }
    pub fn scroll(&self, amount: isize) {
        self.position.set(
            self.position
                .get()
                .saturating_add_signed(-amount.clamp(-4, 4)),
        );
    }
}
