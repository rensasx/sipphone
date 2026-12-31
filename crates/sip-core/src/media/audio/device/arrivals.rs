//! Remembers which of several headsets goes first: the last one connected, or the one already in
//! use, as the user wants. When it is unplugged, the next one is used.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The order of the connected headsets, also between calls. Clones share it.
#[derive(Debug, Clone, Default)]
pub struct Arrivals(Arc<Mutex<Order>>);

#[derive(Debug, Default)]
struct Order {
    /// The one to use is last.
    headsets: Vec<String>,
    /// The one the user chose, while it is connected.
    chosen: Option<String>,
}

impl Arrivals {
    /// The headset to use, given the ones `connected` now. One the user has just chosen goes first;
    /// a new one does if `new_first`. Of several that came together the first is used.
    pub fn first(
        &self,
        connected: &[String],
        chosen: Option<&str>,
        new_first: bool,
    ) -> Option<String> {
        let mut order = self.order();
        order.headsets.retain(|known| connected.contains(known));
        let is_new = |headset: &&String| !order.headsets.contains(headset);
        let new: Vec<String> = connected.iter().filter(is_new).rev().cloned().collect();
        let at = if new_first { order.headsets.len() } else { 0 };
        order.headsets.splice(at..at, new);
        if order.chosen.as_deref() != chosen {
            order.chosen = chosen.map(str::to_owned);
            if let Some(chosen) = chosen {
                order.headsets.retain(|headset| headset != chosen);
                order.headsets.push(chosen.to_owned());
            }
        }
        order.headsets.last().cloned()
    }

    pub fn count(&self) -> usize {
        self.order().headsets.len()
    }

    /// The headset in use does not open: the one before it goes first. After as many calls as there
    /// are headsets the order is what it was.
    pub fn pass_over(&self) {
        let mut order = self.order();
        if let Some(refused) = order.headsets.pop() {
            order.headsets.insert(0, refused);
        }
    }

    fn order(&self) -> MutexGuard<'_, Order> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latest(arrivals: &Arrivals, connected: &[&str], chosen: Option<&str>) -> Option<String> {
        let connected: Vec<String> = connected.iter().map(|&name| name.to_owned()).collect();
        arrivals.first(&connected, chosen, true)
    }

    #[test]
    fn the_last_connected_headset_is_used_and_then_the_one_before_it() {
        let arrivals = Arrivals::default();
        let used = |connected: &[&str]| latest(&arrivals, connected, None);
        assert_eq!(used(&["B"]).as_deref(), Some("B"));
        // Wherever the system lists it.
        assert_eq!(used(&["A", "B"]).as_deref(), Some("A"));
        assert_eq!(used(&["A", "B", "C"]).as_deref(), Some("C"));
        assert_eq!(used(&["A", "B"]).as_deref(), Some("A"));
        assert_eq!(used(&["B"]).as_deref(), Some("B"));
        assert_eq!(used(&[]), None);
    }

    #[test]
    fn a_headset_connected_again_is_the_last_one() {
        let arrivals = Arrivals::default();
        for (connected, expected) in [
            (&["A"][..], "A"),
            (&["A", "B"], "B"),
            (&["B"], "B"),
            (&["A", "B"], "A"),
        ] {
            assert_eq!(
                latest(&arrivals, connected, None).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn a_choice_counts_as_connecting_but_only_once() {
        let arrivals = Arrivals::default();
        let used = |connected: &[&str], chosen| latest(&arrivals, connected, Some(chosen));
        assert_eq!(used(&["A", "B"], "B").as_deref(), Some("B"));
        assert_eq!(used(&["A", "B", "C"], "B").as_deref(), Some("C"));
        assert_eq!(used(&["A", "B", "C"], "A").as_deref(), Some("A"));
    }

    #[test]
    fn a_new_headset_can_wait_for_the_one_in_use() {
        let arrivals = Arrivals::default();
        let used = |connected: &[&str]| {
            let connected: Vec<String> = connected.iter().map(|&name| name.to_owned()).collect();
            arrivals.first(&connected, None, false)
        };
        assert_eq!(used(&["B"]).as_deref(), Some("B"));
        assert_eq!(used(&["A", "B"]).as_deref(), Some("B"));
        assert_eq!(used(&["A", "B", "C"]).as_deref(), Some("B"));
        assert_eq!(used(&["A", "C"]).as_deref(), Some("A"));
    }

    #[test]
    fn passing_over_every_headset_leaves_the_order_as_it_was() {
        let arrivals = Arrivals::default();
        let used = || latest(&arrivals, &["A", "B", "C"], None);
        for expected in ["A", "B", "C", "A"] {
            assert_eq!(used().as_deref(), Some(expected));
            assert_eq!(arrivals.count(), 3);
            arrivals.pass_over();
        }
    }
}
