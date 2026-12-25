// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fs::File,
    path::{Path, PathBuf},
};

use crate::Result;

pub mod digest;
pub mod visit;

pub fn open_file_for_reading(file_path: impl AsRef<Path>) -> Result<Option<(PathBuf, File)>> {
    let canonical_path = file_path.as_ref().canonicalize()?;
    if canonical_path.is_dir() {
        return Ok(None);
    }
    let file = File::open(&canonical_path)?;
    Ok(Some((canonical_path, file)))
}
