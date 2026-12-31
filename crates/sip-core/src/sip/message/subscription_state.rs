//! The `Subscription-State` header of a NOTIFY (RFC 6665 §4.1.3) and what each terminated reason asks for.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Active,
    Pending,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubscriptionState {
    pub state: State,
    /// Seconds left until the subscription expires, when the notifier says so.
    pub expires: Option<u32>,
    pub reason: Option<String>,
    pub retry_after: Option<u32>,
}

/// What to do after the notifier ended a subscription (RFC 6665 §4.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resubscribe {
    /// `deactivated`, `timeout`: subscribe again at once.
    Now,
    /// `probation`, `giveup`: subscribe again after the given pause (the `retry-after` value, else the default).
    After(Duration),
    /// `rejected`, `noresource`: the notifier refuses; do not subscribe again.
    Never,
}

impl SubscriptionState {
    /// Parses `active;expires=60`, `terminated;reason=timeout;retry-after=30`, and so on.
    /// An unknown state is treated as active, as the RFC prescribes for extensions.
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(';').map(str::trim);
        let state = match parts.next()?.to_ascii_lowercase().as_str() {
            "" => return None,
            "pending" => State::Pending,
            "terminated" => State::Terminated,
            _ => State::Active,
        };
        let mut parsed = Self {
            state,
            expires: None,
            reason: None,
            retry_after: None,
        };
        for param in parts {
            let Some((key, val)) = param.split_once('=') else {
                continue;
            };
            let val = val.trim().trim_matches('"');
            match key.trim().to_ascii_lowercase().as_str() {
                "expires" => parsed.expires = val.parse().ok(),
                "retry-after" => parsed.retry_after = val.parse().ok(),
                "reason" => parsed.reason = Some(val.to_ascii_lowercase()),
                _ => {}
            }
        }
        Some(parsed)
    }

    /// The reaction to a `terminated` state; `default_pause` applies when no `retry-after` is given.
    pub fn resubscribe(&self, default_pause: Duration) -> Resubscribe {
        match self.reason.as_deref() {
            Some("deactivated" | "timeout") => Resubscribe::Now,
            Some("rejected" | "noresource") => Resubscribe::Never,
            _ => Resubscribe::After(
                self.retry_after
                    .map_or(default_pause, |s| Duration::from_secs(u64::from(s))),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSE: Duration = Duration::from_secs(30);

    #[test]
    fn parses_state_and_parameters() {
        let s = SubscriptionState::parse("active;expires=59").expect("parsed");
        assert_eq!((s.state, s.expires), (State::Active, Some(59)));
        let s = SubscriptionState::parse(" Terminated ; reason=\"Giveup\" ; retry-after=7")
            .expect("parsed");
        assert_eq!(s.state, State::Terminated);
        assert_eq!(s.reason.as_deref(), Some("giveup"));
        assert_eq!(
            s.resubscribe(PAUSE),
            Resubscribe::After(Duration::from_secs(7))
        );
    }

    #[test]
    fn unknown_states_count_as_active_and_empty_is_rejected() {
        assert_eq!(
            SubscriptionState::parse("x-ext").expect("parsed").state,
            State::Active
        );
        assert_eq!(
            SubscriptionState::parse("pending").expect("parsed").state,
            State::Pending
        );
        assert!(SubscriptionState::parse("").is_none());
    }

    #[test]
    fn each_reason_has_its_own_reaction() {
        let react = |v| {
            SubscriptionState::parse(v)
                .expect("parsed")
                .resubscribe(PAUSE)
        };
        assert_eq!(react("terminated;reason=deactivated"), Resubscribe::Now);
        assert_eq!(react("terminated;reason=timeout"), Resubscribe::Now);
        assert_eq!(react("terminated;reason=rejected"), Resubscribe::Never);
        assert_eq!(react("terminated;reason=noresource"), Resubscribe::Never);
        assert_eq!(
            react("terminated;reason=probation"),
            Resubscribe::After(PAUSE)
        );
        assert_eq!(react("terminated"), Resubscribe::After(PAUSE));
    }
}
