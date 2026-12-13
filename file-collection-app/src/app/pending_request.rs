// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Asynchronous requests whose results might arrive out of order.

use std::sync::atomic::{AtomicU64, Ordering};

/// Request ids are unique within the process.
///
/// Results of requests might still arrive after the owner of the
/// [`PendingRequest`] has been replaced by a new instance. Ids must
/// never be reused for distinguishing them.
static LAST_REQUEST_ID: AtomicU64 = AtomicU64::new(0);

#[must_use]
fn next_request_id() -> u64 {
    LAST_REQUEST_ID.fetch_add(1, Ordering::Relaxed) + 1
}

/// The most recent of multiple asynchronous requests.
///
/// Every request has an id that is unique within the process. Only the result of the pending request
/// is accepted, results of all previous requests are outdated.
///
/// The context of the pending request is returned when its result arrives.
#[derive(Debug)]
pub(crate) struct PendingRequest<T = ()> {
    pending: Option<(u64, T)>,
}

impl<T> Default for PendingRequest<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> PendingRequest<T> {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self { pending: None }
    }

    /// Start a new request that replaces the pending request, if any.
    ///
    /// Returns the id of the new request.
    pub(crate) fn start_with(&mut self, context: T) -> u64 {
        let id = next_request_id();
        self.pending = Some((id, context));
        id
    }

    /// Discard the result of the pending request, if any.
    ///
    /// Also needed if the request could not be sent.
    pub(crate) fn abort(&mut self) {
        self.pending = None;
    }

    /// Accept the result of the pending request.
    ///
    /// Returns the context if the request is still pending, otherwise
    /// the result is outdated and must be discarded.
    pub(crate) fn finish(&mut self, id: u64) -> Option<T> {
        self.pending
            .take_if(|(pending_id, _)| *pending_id == id)
            .map(|(_, context)| context)
    }

    #[must_use]
    pub(crate) const fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The context of the pending request.
    #[must_use]
    pub(crate) fn context(&self) -> Option<&T> {
        self.pending.as_ref().map(|(_, context)| context)
    }
}

impl PendingRequest {
    /// Start a new request without a context.
    pub(crate) fn start(&mut self) -> u64 {
        self.start_with(())
    }
}

#[cfg(test)]
mod tests {
    use super::PendingRequest;

    #[test]
    fn only_the_latest_request_is_accepted() {
        let mut request = PendingRequest::default();
        let outdated = request.start_with("outdated");
        let latest = request.start_with("latest");
        assert_eq!(Some(&"latest"), request.context());
        assert_eq!(None, request.finish(outdated));
        assert!(request.is_pending());
        assert_eq!(Some("latest"), request.finish(latest));
        assert!(!request.is_pending());
        // Each result is only accepted once.
        assert_eq!(None, request.finish(latest));
    }

    #[test]
    fn results_of_aborted_requests_are_discarded() {
        let mut request = PendingRequest::default();
        let aborted = request.start();
        request.abort();
        assert!(!request.is_pending());
        assert_eq!(None, request.finish(aborted));
        // Ids are not reused.
        assert_ne!(aborted, request.start());
    }

    #[test]
    fn ids_are_not_reused_by_new_instances() {
        let mut request = PendingRequest::default();
        let outdated = request.start();
        let mut request = PendingRequest::default();
        let latest = request.start();
        assert_ne!(outdated, latest);
        assert_eq!(None, request.finish(outdated));
        assert_eq!(Some(()), request.finish(latest));
    }
}
