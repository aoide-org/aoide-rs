// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod source;
pub mod tracker;

pub const DIGEST_BYTES_LEN: usize = 32;

pub type DigestBytes = [u8; DIGEST_BYTES_LEN];
