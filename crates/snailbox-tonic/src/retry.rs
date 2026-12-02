//! When the RPC Store sends a call again: only when no answer arrived (ADR 0003), waiting longer
//! before each attempt, until the retry limit passes.

use std::error::Error as _;
use std::future::Future;
use std::time::Duration;

use tokio::time::Instant;
use tonic::Status;

/// How long the RPC Store keeps sending a call no answer arrived for. It waits `first_delay`
/// before the second attempt and twice as long before each attempt after. When `limit` has
/// passed since the first attempt began, an attempt still unanswered is given up and no other
/// starts, so a call with no answer ends about `limit` after it began.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub first_delay: Duration,
    pub limit: Duration,
}

impl Default for Retry {
    /// Retries for 30 seconds, the time the SQLite Store waits for its write lock, so a command
    /// waits about as long for either Store location (ADR 0003).
    fn default() -> Self {
        Self {
            first_delay: Duration::from_millis(100),
            limit: Duration::from_secs(30),
        }
    }
}

/// No answer arrived from the server, for any attempt, before the retry limit passed.
#[derive(Debug, thiserror::Error)]
#[error("no answer came from the server in {limit:?}")]
pub struct NoAnswer {
    limit: Duration,
    /// Why the last attempt got no answer: the client's own status for a connection refused or
    /// dropped, or the deadline that passed.
    #[source]
    last: Box<dyn std::error::Error + Send + Sync>,
}

impl Retry {
    /// What the server answered to `attempt`, made again each time no answer arrived, or
    /// `NoAnswer` once the limit passes. Runs on a tokio runtime with its timer enabled.
    pub(crate) async fn call<T, Attempt>(
        &self,
        mut attempt: impl FnMut() -> Attempt,
    ) -> Result<Result<T, Status>, NoAnswer>
    where
        Attempt: Future<Output = Result<T, Status>>,
    {
        let deadline = Instant::now() + self.limit;
        let mut delay = self.first_delay;
        loop {
            let last: Box<dyn std::error::Error + Send + Sync> =
                match tokio::time::timeout_at(deadline, attempt()).await {
                    Ok(Err(status)) if is_no_answer(&status) => Box::new(status),
                    Ok(answer) => return Ok(answer),
                    Err(elapsed) => Box::new(elapsed),
                };
            tokio::time::sleep_until(deadline.min(Instant::now() + delay)).await;
            if Instant::now() >= deadline {
                return Err(NoAnswer {
                    limit: self.limit,
                    last,
                });
            }
            delay *= 2;
        }
    }
}

/// Whether `status` is the client's own account of a call no answer arrived for. tonic gives a
/// status it makes from a transport failure (a connection refused, reset or closed) that
/// failure as its source; a status the server sent, decoded from the answer's trailers or HTTP
/// status, has none. That rests on tonic 0.14's `Status::from_error`; a tonic that gave a
/// server's status a source would make such a status retried, which the retry tests catch.
fn is_no_answer(status: &Status) -> bool {
    status.source().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_default_a_call_is_retried_for_the_sqlite_stores_30_second_writer_wait() {
        assert_eq!(Retry::default().limit, Duration::from_secs(30));
    }
}
