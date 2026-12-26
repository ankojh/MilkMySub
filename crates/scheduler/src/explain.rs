//! Why there is no plan, in words for the user.
use crate::{Reason, decide};
use decide::{Explanation, Kind};

const LATER: &str = "The app plans the next workday again.";

impl Reason {
    /// A limitation means that no early request can be planned for this
    /// subscription at all, on any day.
    pub fn kind(self) -> Kind {
        match self {
            Self::NoLimitsReported
            | Self::NoShortWindow
            | Self::UnknownPeriod
            | Self::SeveralShortWindows
            | Self::UnknownRule
            | Self::UnsupportedRule
            | Self::UnknownLength => Kind::Limitation,
            Self::NotAWorkday
            | Self::NoWorkTime
            | Self::DateOutOfRange
            | Self::WorkHasStarted
            | Self::TimeHasPassed => Kind::Over,
            Self::InvalidShift
            | Self::InvalidBreaks
            | Self::InvalidTime
            | Self::UnknownZone
            | Self::UnknownReset
            | Self::ResetAhead(_)
            | Self::NoActiveMinutes
            | Self::LeadTooLong
            | Self::PreviousShift => Kind::Changeable,
        }
    }

    pub fn explain(self) -> Explanation {
        let (reason, instead) = match self {
            Self::NoLimitsReported => return decide::Reason::LimitsUnknown.explain(),
            Self::NoShortWindow => return decide::Reason::NoShortWindow.explain(),
            Self::UnknownRule => return decide::Reason::RuleUnknown.explain(),
            Self::UnsupportedRule => return decide::Reason::NotFirstUse.explain(),
            Self::InvalidShift => ("These hours are not possible.", "Correct the hours."),
            Self::InvalidBreaks => ("These breaks are not possible.", "Correct the breaks."),
            Self::InvalidTime => ("This time is not possible.", "Correct the time."),
            Self::UnknownZone => ("This time zone is not known.", "Choose another time zone."),
            Self::DateOutOfRange => ("This date is out of range.", LATER),
            Self::NotAWorkday => ("You don't work on this day.", decide::NOTHING),
            Self::NoWorkTime => ("The clock change skips this whole shift.", decide::NOTHING),
            Self::UnknownPeriod => (
                "The provider does not say how often one of the limits resets.",
                decide::CHECK_BY_HAND,
            ),
            Self::SeveralShortWindows => (
                "This subscription has more than one short limit, and the app can't plan with that.",
                decide::BY_HAND,
            ),
            Self::UnknownLength => (
                "The provider does not say how long its short usage period lasts.",
                decide::CHECK_BY_HAND,
            ),
            Self::UnknownReset => (
                "A usage period is running, and the provider does not say when it ends.",
                "The app plans again after the next reading.",
            ),
            Self::ResetAhead(_) => (
                "The usage period that is running now ends too late for an early request.",
                LATER,
            ),
            Self::NoActiveMinutes => (
                "The app needs your usual time to the limit to find a time.",
                "Enter it, or choose a time yourself.",
            ),
            Self::WorkHasStarted => ("Work has already started.", LATER),
            Self::TimeHasPassed => ("The chosen time has already passed.", LATER),
            Self::LeadTooLong => (
                "The usage period would already be over when work starts.",
                "Choose a later time.",
            ),
            Self::PreviousShift => (
                "A usage period from the shift before could still be running.",
                "Choose a later time.",
            ),
        };
        Explanation { reason, instead }
    }
}
