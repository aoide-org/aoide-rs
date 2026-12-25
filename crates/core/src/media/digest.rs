// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use digest::Digest;

pub fn digest_u64<D: Digest>(digest: &mut D, val: u64) {
    digest.update(val.to_be_bytes());
}

pub fn digest_u128<D: Digest>(digest: &mut D, val: u128) {
    digest.update(val.to_be_bytes());
}

pub fn digest_duration<D: Digest>(digest: &mut D, duration: Duration) {
    digest_u128(digest, duration.as_nanos());
}

#[expect(clippy::missing_panics_doc)] // Never panics
pub fn digest_system_time<D: Digest>(digest: &mut D, system_time: SystemTime) {
    digest_duration(
        digest,
        system_time
            .duration_since(UNIX_EPOCH)
            .expect("valid system time not before 1970-01-01 00:00:00 UTC"),
    );
}

pub fn digest_os_str<D: Digest>(digest: &mut D, os_str: &std::ffi::OsStr) {
    digest.update(os_str.to_string_lossy().as_bytes());
}

#[derive(Debug)]
pub struct MediaDigest {
    hasher: Option<blake3::Hasher>,
}

impl MediaDigest {
    #[must_use]
    pub const fn void() -> Self {
        Self { hasher: None }
    }

    #[must_use]
    pub fn new() -> Self {
        Self {
            hasher: Some(blake3::Hasher::new()),
        }
    }

    pub fn digest_content_data(&mut self, content_data: &[u8]) -> &mut Self {
        if let Some(hasher) = &mut self.hasher {
            hasher.update(content_data);
        }
        self
    }

    pub fn finalize_reset(&mut self) -> Option<[u8; blake3::OUT_LEN]> {
        self.hasher
            .as_mut()
            .map(|hasher| hasher.finalize_reset().into())
    }
}

impl Default for MediaDigest {
    fn default() -> Self {
        Self::new()
    }
}
