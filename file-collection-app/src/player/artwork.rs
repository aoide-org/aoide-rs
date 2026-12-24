// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fmt,
    io::{Read, Seek},
};

use aoide::media_file::fmt::load_embedded_artwork_picture;

/// Sufficient for displaying a small image on high-resolution screens.
const MAX_SIZE: u32 = 128;

/// The embedded cover image, scaled down for display.
#[derive(PartialEq, Eq)]
pub struct Artwork {
    pub width: usize,
    pub height: usize,
    /// 4 bytes per pixel with unmultiplied alpha.
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Artwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            width,
            height,
            rgba: _,
        } = self;
        f.debug_struct("Artwork")
            .field("width", width)
            .field("height", height)
            .finish_non_exhaustive()
    }
}

impl Artwork {
    /// Returns `None` if the file does not contain any artwork.
    pub(super) fn load(reader: impl Read + Seek) -> anyhow::Result<Option<Self>> {
        let Some(loaded) = load_embedded_artwork_picture(reader)? else {
            return Ok(None);
        };
        let mut picture = loaded.picture;
        if picture.width() > MAX_SIZE || picture.height() > MAX_SIZE {
            // Preserves the aspect ratio.
            picture = picture.thumbnail(MAX_SIZE, MAX_SIZE);
        }
        let rgba = picture.to_rgba8();
        Ok(Some(Self {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            rgba: rgba.into_raw(),
        }))
    }
}
