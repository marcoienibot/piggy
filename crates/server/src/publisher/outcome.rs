//! How a delivery changes when a service says something about it.

use piggy_rules::Service;

use super::search::Verdict;
use crate::{
    delivery::{Delivery, OVERDUE, State},
    services::{Cause, Failure, Outlet, Status, direct::Part},
    time::unix_now,
};

/// When to ask what became of a post, in seconds after it was due. After that, only when the user asks.
const CHECKS: [i64; 4] = [20, 2 * 60, 10 * 60, OVERDUE];

/// In seconds.
const LONGEST_PAUSE: i64 = 6 * 60 * 60;

/// How long to wait before asking a service again that has not answered for some time, in seconds. Longer and
/// longer, because it can take days until somebody repairs something.
pub fn pause_after(silence: i64) -> i64 {
    (silence / 2).clamp(60, LONGEST_PAUSE)
}

impl Delivery {
    /// The service has the post.
    pub fn arrived(&mut self, remote_id: &str) {
        self.state = State::Scheduled;
        self.remote_id = Some(remote_id.to_owned());
        self.error = None;
        self.retry_at = None;
        self.check_at = self.next_check(unix_now());
    }

    /// A network has published the post, or the next post of a thread.
    pub fn is_out(&mut self, part: &Part, network: Outlet) {
        if self.parts.is_empty() {
            self.remote_id = Some(part.id.clone());
            self.url.clone_from(&part.url);
            self.published_at = Some(part.at);
        }
        self.parts.push(part.id.clone());
        if self.parts.len() >= self.content.segments.len() {
            // The network does not take the other one any more, or it was about the same draft.
            if self.has_rival(network) || self.shares_draft() {
                self.doubt = None;
            }
            self.state = State::Published;
            self.error = None;
            self.retry_at = None;
            self.check_at = None;
            if self.canceling {
                self.is_too_late(network);
            }
        }
    }

    /// The beginning of a thread is out, and the rest is not going to follow. Piggy looks at `check_at` whether the
    /// next post is there after all, and `may_be_out` if nobody knows it yet.
    pub fn has_stopped(&mut self, reason: &str, may_be_out: bool, check_at: Option<i64>) {
        self.state = State::Published;
        self.canceling = false;
        self.check_at = check_at;
        let (out, all) = (self.parts.len(), self.content.segments.len());
        let is_missing = if may_be_out { "may be" } else { "is" };
        let error = format!(
            "The thread stopped after {out} of its {all} posts, and the rest {is_missing} missing. {reason}"
        );
        self.error = Some(error.trim_end().to_owned());
    }

    /// The post, or the next post of a thread, got no clear answer on a network where Piggy cannot look for it.
    pub fn may_have_arrived(&mut self, reason: &str, network: Outlet) {
        let reason = format!("{reason} The post may have arrived anyway.");
        if self.parts.is_empty() {
            self.is_unclear(&reason, network);
        } else {
            self.has_stopped(&reason, true, None);
        }
    }

    /// Takes over what a look showed about a thread: the posts that are out, and what became of the next one. Returns
    /// whether any post of it is out.
    pub fn was_found(&mut self, parts: &[Part], next: &Verdict, network: Outlet) -> bool {
        for part in parts {
            self.is_out(part, network);
        }
        let amount = self.parts.len();
        if (1..self.content.segments.len()).contains(&amount) {
            let reason = match next {
                Verdict::Unsure(reason) => format!("{network} {reason}"),
                _ => String::new(),
            };
            self.has_stopped(&reason, !reason.is_empty(), None);
        }
        amount > 0
    }

    /// Nothing was published, and the reason for that passes. Nobody watches a post that Piggy keeps until its time,
    /// so it tries again until it is too late. Returns whether it does.
    pub fn tries_again(&mut self, network: Outlet, failure: &Failure, pause: i64) -> bool {
        let passes = matches!(
            failure.cause,
            Cause::Unreachable | Cause::Limited { .. } | Cause::Unclear
        );
        let now = unix_now();
        let mut at = Some(now + pause).max(failure.retry_at());
        if let Some(attempt) = self.doubt.as_ref().filter(|_| self.is_kept(network, now)) {
            // Piggy only wanted to look for an earlier attempt, and has time for that until the post is due.
            let pause = pause_after(now - attempt.submitted_at);
            at = at.max(Some(now + pause)).min(self.due_at);
        }
        let is_in_time = at.is_some_and(|at| self.is_late(network, at).is_none());
        if !network.is_direct() || !passes || !is_in_time || self.canceling {
            return false;
        }
        self.state = State::Pending;
        self.submitted_at = None;
        self.check_at = at;
        self.error = Some(format!("{} Piggy tries again.", failure.message));
        true
    }

    /// The service does not have the post, or will not publish it.
    pub fn is_gone(&mut self, reason: &str, retry_at: Option<i64>) {
        if self.canceling {
            self.state = State::Canceled;
            self.error = None;
        } else {
            self.state = State::Failed;
            self.error = Some(reason.to_owned());
            self.retry_at = retry_at;
        }
        self.canceling = false;
        self.check_at = None;
        self.url = None;
    }

    /// If an earlier attempt may be at the service, the delivery is about that one again, and Piggy looks for
    /// it. Returns whether it is so.
    pub fn is_earlier_attempt(&mut self) -> bool {
        let Some(attempt) = self.doubt.take() else {
            return false;
        };
        self.state = State::Unknown;
        self.draft = attempt.draft.or_else(|| self.leave_draft());
        if self.content != attempt.content {
            self.texts_with_names = None;
        }
        self.content = attempt.content;
        self.reminder = attempt.reminder;
        self.due_at = attempt.due_at;
        self.submitted_at = Some(attempt.submitted_at);
        self.key = attempt.key;
        self.check_at = Some(unix_now());
        true
    }

    /// Says that this is an attempt from before, if there is nothing more important.
    pub fn had_arrived(&mut self, service: Outlet) {
        self.error.get_or_insert_with(|| {
            format!("The post had arrived at {service} the first time, so it was not sent again.")
        });
    }

    /// Piggy tries again later to find out whether the post is at the service.
    pub fn could_not_look(&mut self, service: Outlet, failure: &Failure) {
        let now = unix_now();
        let pause = pause_after(now - self.attempt().submitted_at);
        self.check_at = Some(now + pause).max(failure.retry_at());
        self.error = Some(format!(
            "Piggy does not know whether the post arrived at {service}, and could not look for it. {}",
            failure.message
        ));
    }

    /// The user wanted to take the post back, and nobody knows whether the service deleted it. Piggy asks
    /// again after a pause in seconds.
    pub fn may_be_gone(&mut self, service: Outlet, failure: &Failure, pause: i64) {
        self.state = State::Unknown;
        self.check_at = Some(unix_now() + pause).max(failure.retry_at());
        self.error = Some(format!(
            "Piggy could not find out whether the post is still in {service}. {}",
            failure.message
        ));
    }

    /// Only the user can find out what became of the post.
    pub fn is_unclear(&mut self, reason: &str, service: Outlet) {
        self.state = State::Unknown;
        // The user can have moved it, so it can be in either place at any time.
        let places = match service {
            Outlet::Service(service) => format!("in the schedule of {service} and on the channel"),
            Outlet::Direct { network, .. } => format!("on {network}"),
        };
        self.error = Some(format!(
            "{reason} Look {places}, and then say here what you found."
        ));
        self.check_at = None;
    }

    /// Another version of the post is there, and Piggy does not know any more what was in it.
    pub fn is_another(&mut self, url: String, service: Outlet) {
        self.state = State::Unknown;
        self.error = Some(match service.takes_ids() {
            true => format!(
                "{service} has another version of this post, and takes only one. If you want this one instead, delete \
                 the other one there first, with all posts of its thread. Then say here what you found."
            ),
            false => format!(
                "{service} has another version of this article. Its title, its text or its files are not the ones that \
                 you see here. If you want this one instead, delete the other one there first. Then say here what you \
                 found."
            ),
        });
        self.check_at = None;
        self.url = Some(url);
    }

    /// The user wanted to take the post back, and that came too late.
    pub fn is_too_late(&mut self, service: Outlet) {
        self.canceling = false;
        self.error = Some(format!(
            "{service} was publishing this already, so it could not be stopped."
        ));
    }

    /// The first post of a thread is online, and nobody can tell whether the others are.
    pub fn is_unfinished(&mut self, reason: &str) {
        self.check_at = None;
        self.error = Some(format!(
            "The first post is published, but Piggy could not find out whether the replies are. {reason}"
        ));
    }

    /// The service did not answer whether the rest of a thread is out. Piggy asks a few more times.
    pub fn may_be_unfinished(&mut self, failure: &Failure, now: i64) {
        match self.next_check(now) {
            Some(at) => self.check_at = Some(at).max(failure.retry_at()),
            None => self.is_unfinished(&failure.message),
        }
    }

    /// The service answered what became of the post.
    pub fn update(&mut self, status: &Status, service: Outlet, now: i64) {
        match status {
            // The first post of a thread is online, whatever happens to the others.
            Status::Waiting { .. } | Status::Publishing | Status::Missing
                if self.state == State::Published =>
            {
                self.check_at = self.next_check(now);
            }
            Status::Failed(reason) | Status::Unclear(reason) if self.state == State::Published => {
                self.error = Some(format!(
                    "A part of it, such as a reply, may be missing. {reason}"
                ));
                self.check_at = None;
            }
            Status::Waiting { .. } | Status::Publishing => {
                if let Status::Waiting {
                    due_at: Some(moved),
                } = status
                    && self.due_at.is_some()
                {
                    self.due_at = Some(*moved);
                }
                self.state = State::Scheduled;
                self.check_at = self.next_check(now);
                let is_overdue = now >= self.time() + OVERDUE;
                self.error = is_overdue.then(|| format!("{service} still has not published this."));
            }
            Status::Published { at, url, problem } => {
                self.state = State::Published;
                self.published_at = Some(at.unwrap_or_else(|| self.time()));
                self.url = url.clone();
                self.error = problem.clone();
                // Postiz says this as soon as the first post of a thread is online.
                let is_postiz = service == Service::Postiz.into();
                let is_thread = is_postiz && self.content.segments.len() > 1;
                self.check_at = self
                    .next_check(now)
                    .filter(|_| is_thread && problem.is_none());
                if self.canceling {
                    self.is_too_late(service);
                }
            }
            Status::Failed(reason) => self.is_gone(reason, None),
            Status::Unclear(reason) => self.is_unclear(reason, service),
            Status::Missing if self.time() > now => {
                let reason =
                    format!("The post was deleted in {service}, so it will not be published.");
                self.is_gone(&reason, None);
            }
            // Somebody could delete it after it was published.
            Status::Missing => {
                let reason = format!(
                    "The post is not in {service} any more, so Piggy cannot find out whether it was published."
                );
                self.is_unclear(&reason, service);
            }
        }
    }

    pub fn next_check(&self, now: i64) -> Option<i64> {
        let checks = CHECKS.iter().map(|after| self.time() + after);
        checks.into_iter().find(|at| *at > now)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::id::Id;

    #[test]
    fn the_last_check_says_that_a_post_is_overdue() {
        let due_at = 1_900_000_000;
        let mut delivery: Delivery = serde_json::from_value(json!({
            "post": Id::new(), "channel": Id::new(), "request": Id::new(), "state": "scheduled",
            "requested_at": 0, "due_at": due_at, "reminder": false, "canceling": false,
            "content": { "segments": [], "settings": {} },
        }))
        .unwrap();
        let mut now = due_at;
        let buffer = Service::Buffer.into();
        delivery.update(&Status::Publishing, buffer, now);
        while let Some(next) = delivery.check_at {
            assert_eq!(delivery.error, None);
            now = next;
            delivery.update(&Status::Publishing, buffer, now);
        }
        assert_eq!(now, due_at + OVERDUE);
        let error = "Buffer still has not published this.";
        assert_eq!(delivery.error.as_deref(), Some(error));
    }
}
