// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use semval::prelude::*;

use aoide_core::util::color::*;

/// Decodes the mutually exclusive columns `color_rgb` and `color_idx`.
pub(crate) fn decode_color(color_rgb: Option<i32>, color_idx: Option<i16>) -> Option<Color> {
    if let Some(color_rgb) = color_rgb {
        debug_assert!(color_idx.is_none());
        let rgb_color = RgbColor::new(color_rgb as RgbColorCode);
        debug_assert!(rgb_color.is_valid());
        Some(Color::Rgb(rgb_color))
    } else {
        color_idx.map(|idx| Color::Index(idx as ColorIndex))
    }
}

/// Encodes a color into the mutually exclusive columns `color_rgb` and `color_idx`.
pub(crate) const fn encode_color(color: Option<Color>) -> (Option<i32>, Option<i16>) {
    match color {
        Some(Color::Rgb(color)) => (Some(color.code().cast_signed()), None),
        Some(Color::Index(index)) => (None, Some(index)),
        None => (None, None),
    }
}
