// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Restoring persistent settings from files.

use std::{fs, io, path::Path};

/// Load settings from a JSON file.
///
/// Falls back to the defaults if the settings have not been saved
/// yet or could not be restored.
///
/// The `description` of the settings is only used for logging.
#[must_use]
pub(super) fn restore_or_default<T: Default>(
    file_path: &Path,
    description: &str,
    from_json: impl FnOnce(&[u8]) -> Option<T>,
) -> T {
    let json = match fs::read(file_path) {
        Ok(json) => json,
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                log::warn!(
                    "Failed to read {description} from file '{file_path}': {err}",
                    file_path = file_path.display(),
                );
            }
            return T::default();
        }
    };
    from_json(&json).unwrap_or_else(|| {
        log::warn!(
            "Ignoring invalid {description} in file '{file_path}'",
            file_path = file_path.display(),
        );
        T::default()
    })
}
