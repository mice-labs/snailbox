//! When the RPC Store sends a call again: when no answer arrived or the answer was an Unavailable
//! status, as gRPC's retry design (gRFC A6) reads that status (ADR 0003), waiting a jittered,
//! growing delay before each attempt, until the retry limit passes.

use std::error::Error as _;
use std::future::Future;
use std::time::Duration;

use backon::{BackoffBuilder as _, ExponentialBuilder};
use tonic::{Code, Status};

/// How long the RPC Store keeps sending a call that got no answer or an Unavailable one. Each
/// wait has a base and a random part: the base is `first_delay` before the second attempt and
/// doubles before each attempt after it, up to `max_delay`, and the random part adds up to that
/// base again, so clients that failed together do not all come back together. An attempt still
/// unanswered `attempt_deadline` after it began is given up and the call sent again. When
/// `retry_limit` has passed since the first attempt began, an attempt still unanswered or a wait
/// still running is cut short and no other attempt starts, so such a call ends about
/// `retry_limit` after it began, however long its waits would have been.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub first_delay: Duration,
    pub max_delay: Duration,
    pub attempt_deadline: Duration,
    pub retry_limit: Duration,
}

impl Default for Retry {
    /// Retries for 30 seconds, the SQLite Store's `WRITER_WAIT` (the time it waits for its write
    /// lock), so a command waits about as long for either Store location (ADR 0003). An attempt
    /// gets 10 seconds, so a server that holds one call unanswered still gets two more attempts
    /// before the retry limit passes. A wait grows to no more than 5 seconds before its random
    /// part, so no wait between attempts reaches 10 seconds.
    fn default() -> Self {
        Self {
            first_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(5),
            attempt_deadline: Duration::from_secs(10),
            retry_limit: Duration::from_secs(30),
        }
    }
}

/// Every attempt got no answer or an Unavailable one until the retry limit passed.
#[derive(Debug, thiserror::Error)]
#[error("the Store stayed unavailable for {retry_limit:?}")]
pub struct StayedUnavailable {
    retry_limit: Duration,
    /// How the last attempt that ended failed: the client's own status for a transport failure
    /// (a connection refused or dropped, or a failed TLS handshake), the Unavailable status the
    /// server or a proxy before it answered with, or the attempt deadline that passed. An
    /// attempt the retry limit cuts short while it runs has not ended, so this is how the
    /// attempt before it failed; when no attempt had ended, the retry limit's own deadline.
    #[source]
    last: Box<dyn std::error::Error + Send + Sync>,
}

impl Retry {
    /// What the server answered to `attempt`, made again each time it got no answer or an
    /// Unavailable one, or `StayedUnavailable` once the retry limit passes. Runs on a tokio
    /// runtime with its timer enabled.
    pub(crate) async fn call<T, Attempt>(
        &self,
        mut attempt: impl FnMut() -> Attempt,
    ) -> Result<Result<T, Status>, StayedUnavailable>
    where
        Attempt: Future<Output = Result<T, Status>>,
    {
        // backon's own total-delay limit counts only the waits, not the attempts, so the timeout
        // around the loop is what ends the call.
        let mut delays = ExponentialBuilder::new()
            .with_min_delay(self.first_delay)
            .with_max_delay(self.max_delay)
            .with_factor(2.0)
            .with_jitter()
            .without_max_times()
            .build();
        // Held outside the loop so it survives the loop being cancelled by the timeout.
        let mut last: Option<Box<dyn std::error::Error + Send + Sync>> = None;
        let attempts = async {
            loop {
                match tokio::time::timeout(self.attempt_deadline, attempt()).await {
                    Ok(Err(status)) if is_retryable(&status) => last = Some(Box::new(status)),
                    Ok(answer) => return answer,
                    Err(elapsed) => last = Some(Box::new(elapsed)),
                }
                let delay = delays
                    .next()
                    .expect("a backoff with no limit on attempts or on total delay never runs out");
                tokio::time::sleep(delay).await;
            }
        };
        let outcome = tokio::time::timeout(self.retry_limit, attempts).await;
        outcome.map_err(|elapsed| StayedUnavailable {
            retry_limit: self.retry_limit,
            last: last.unwrap_or_else(|| Box::new(elapsed)),
        })
    }
}

/// Whether `status` is the client's own account of a transport failure before the server answered
/// (a connection refused, reset or closed, or a failed TLS handshake). It takes a status with a
/// source as one. On tonic 0.14, `Status::from_error` gives a source to every error it does not
/// recognise and codes that status Unknown, so an unrecognised error counts here too. A status the
/// server sent, decoded from the answer's trailers or HTTP status, has no source.
fn is_transport_failure(status: &Status) -> bool {
    status.source().is_some()
}

/// Whether a call that ended with `status` is made again, until the retry limit passes: when it is
/// a transport failure, retried whatever its code since it may come with a code other than
/// Unavailable, or when it is Unavailable. An attempt that passes its attempt deadline is made
/// again too, but that is the timeout arm of `Retry::call`, not a status, so this function does
/// not see it.
fn is_retryable(status: &Status) -> bool {
    is_transport_failure(status) || is_unavailable(status)
}

/// Whether `status` is Unavailable, made by the client or sent by a server or a proxy before it.
/// gRPC defines that code as a condition that may pass and that retrying can correct (gRFC A6),
/// so the Store behind several instances or a load balancer is tried again. A proxy may have
/// forwarded the call before answering Unavailable, which is why a `create` resends its
/// Idempotency key and one that ends this way has an unknown outcome.
fn is_unavailable(status: &Status) -> bool {
    status.code() == Code::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_default_a_call_is_retried_for_the_sqlite_stores_30_second_writer_wait() {
        assert_eq!(Retry::default().retry_limit, Duration::from_secs(30));
    }

    #[test]
    fn by_default_an_attempt_is_given_up_after_10_seconds() {
        assert_eq!(Retry::default().attempt_deadline, Duration::from_secs(10));
    }

    #[test]
    fn by_default_the_base_of_a_wait_grows_to_no_more_than_5_seconds() {
        assert_eq!(Retry::default().max_delay, Duration::from_secs(5));
    }
}
