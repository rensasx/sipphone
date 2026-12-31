//! Do Not Disturb, as far as it is a preference.

use serde::{Deserialize, Serialize};

/// What Do Not Disturb of the whole phone is when the application starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DndAtStart {
    /// Nobody misses calls because it was forgotten yesterday. One that ends by itself goes on.
    #[default]
    Off,
    On,
    /// As it was when the application ended.
    AsLeft,
}

impl DndAtStart {
    pub const ALL: [Self; 3] = [Self::Off, Self::On, Self::AsLeft];
}
