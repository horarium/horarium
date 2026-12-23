//! The collectors a process-wide observer reports to.

/// The live receivers of a notification that is registered once per process,
/// each under a ticket that only its owner can remove.
pub(crate) struct Targets<T> {
    next: u64,
    live: Vec<(u64, T)>,
}

impl<T: Clone> Targets<T> {
    pub(crate) const fn new() -> Self {
        Self {
            next: 0,
            live: Vec::new(),
        }
    }

    /// Adds a receiver and returns its ticket.
    pub(crate) fn add(&mut self, target: T) -> u64 {
        let ticket = self.next;
        self.next += 1;
        self.live.push((ticket, target));
        ticket
    }

    /// Removes the receiver of `ticket`; the others stay.
    pub(crate) fn remove(&mut self, ticket: u64) {
        self.live.retain(|(live, _)| *live != ticket);
    }

    /// The receivers now, so that the caller can notify them without holding
    /// whatever guards `self`.
    pub(crate) fn all(&self) -> Vec<T> {
        self.live.iter().map(|(_, target)| target.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recreated_collector_is_the_only_receiver() {
        let mut targets = Targets::new();
        let first = targets.add("first");
        targets.remove(first);
        let _second = targets.add("second");

        assert_eq!(targets.all(), ["second"]);
    }

    #[test]
    fn two_live_collectors_both_receive_until_one_is_removed() {
        let mut targets = Targets::new();
        let first = targets.add("first");
        let _second = targets.add("second");
        assert_eq!(targets.all(), ["first", "second"]);

        targets.remove(first);
        assert_eq!(targets.all(), ["second"]);
    }

    #[test]
    fn removing_twice_or_an_unknown_ticket_changes_nothing() {
        let mut targets = Targets::new();
        let first = targets.add("first");
        let _second = targets.add("second");
        targets.remove(first);
        targets.remove(first);
        targets.remove(99);

        assert_eq!(targets.all(), ["second"]);
    }

    #[test]
    fn a_ticket_is_not_reused() {
        let mut targets = Targets::new();
        let first = targets.add(1);
        targets.remove(first);

        assert_ne!(targets.add(2), first);
    }
}
