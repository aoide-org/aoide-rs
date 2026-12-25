// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

#[test]
fn abort_flag_is_reset_by_next_task() {
    let abort_flag = AbortFlag::default();
    abort_flag.abort();
    assert!(abort_flag.load(Ordering::Relaxed));
    abort_flag.reset();
    assert!(!abort_flag.load(Ordering::Relaxed));
}

#[test]
fn abort_flag_is_not_reset_after_termination() {
    let abort_flag = AbortFlag::default();
    abort_flag.terminate();
    assert!(abort_flag.load(Ordering::Relaxed));
    abort_flag.reset();
    assert!(abort_flag.load(Ordering::Relaxed));
}
