// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use semval::prelude::*;

///////////////////////////////////////////////////////////////////////
// Bitrate
///////////////////////////////////////////////////////////////////////

pub type BitrateBpsValue = f64;

/// The bit rate in bits per second (bps).
#[derive(Copy, Clone, Debug, Default, PartialEq, PartialOrd, derive_more::Display)]
#[display("{_0} {}", Self::UNIT_OF_MEASURE)]
#[repr(transparent)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
#[cfg_attr(
    feature = "json-schema",
    derive(schemars::JsonSchema),
    schemars(transparent)
)]
pub struct BitrateBps(BitrateBpsValue);

impl BitrateBps {
    pub const UNIT_OF_MEASURE: &'static str = "bps";

    pub const ZERO: Self = Self(0.0);
    pub const MIN: Self = Self(BitrateBpsValue::MIN_POSITIVE);
    pub const MAX: Self = Self(BitrateBpsValue::MAX);

    #[must_use]
    pub const fn new(value: BitrateBpsValue) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn value(self) -> BitrateBpsValue {
        let Self(value) = self;
        value
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        <Self as IsValid>::is_valid(self)
    }
}

#[derive(Copy, Clone, Debug)]
pub enum BitrateBpsInvalidity {
    Min(BitrateBps),
    Max(BitrateBps),
}

impl Validate for BitrateBps {
    type Invalidity = BitrateBpsInvalidity;

    fn validate(&self) -> ValidationResult<Self::Invalidity> {
        ValidationContext::new()
            .invalidate_if(*self < Self::MIN, Self::Invalidity::Min(Self::MIN))
            .invalidate_if(*self > Self::MAX, Self::Invalidity::Max(Self::MAX))
            .into()
    }
}

///////////////////////////////////////////////////////////////////////
// SampleRate
///////////////////////////////////////////////////////////////////////

pub type SampleRateHzValue = f64;

/// The sample rate in Hertz (Hz).
#[derive(Copy, Clone, Debug, Default, PartialEq, PartialOrd, derive_more::Display)]
#[display("{_0} {}", Self::UNIT_OF_MEASURE)]
#[repr(transparent)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
#[cfg_attr(
    feature = "json-schema",
    derive(schemars::JsonSchema),
    schemars(transparent)
)]
pub struct SampleRateHz(SampleRateHzValue);

impl SampleRateHz {
    pub const UNIT_OF_MEASURE: &'static str = "Hz";

    pub const ZERO: Self = Self(0.0);
    pub const MIN: Self = Self(SampleRateHzValue::MIN_POSITIVE);
    pub const MAX: Self = Self(SampleRateHzValue::MAX);

    #[must_use]
    pub const fn new(value: SampleRateHzValue) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn value(self) -> SampleRateHzValue {
        let Self(value) = self;
        value
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        <Self as IsValid>::is_valid(self)
    }
}

#[derive(Copy, Clone, Debug)]
pub enum SampleRateHzInvalidity {
    Min(SampleRateHz),
    Max(SampleRateHz),
}

impl Validate for SampleRateHz {
    type Invalidity = SampleRateHzInvalidity;

    fn validate(&self) -> ValidationResult<Self::Invalidity> {
        ValidationContext::new()
            .invalidate_if(*self < Self::MIN, Self::Invalidity::Min(Self::MIN))
            .invalidate_if(*self > Self::MAX, Self::Invalidity::Max(Self::MAX))
            .into()
    }
}

///////////////////////////////////////////////////////////////////////
// Loudness
///////////////////////////////////////////////////////////////////////

pub type LoudnessLufsValue = f64;

/// Loudness measured in "Loudness Units relative to Full Scale" (LUFS) with 1 LU = 1 dB
/// according to ITU-R BS.1770.
///
/// EBU R128 proposes a target level of -23 LUFS while the ReplayGain v2 specification (RG2)
/// proposes -18 LUFS for achieving similar perceptive results compared to ReplayGain v1 (RG1).
#[derive(Copy, Clone, Debug, Default, PartialEq, PartialOrd, derive_more::Display)]
#[display("{_0} {}", Self::UNIT_OF_MEASURE)]
#[repr(transparent)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
#[cfg_attr(
    feature = "json-schema",
    derive(schemars::JsonSchema),
    schemars(transparent)
)]
pub struct LoudnessLufs(LoudnessLufsValue);

// Loudness is measured according to ITU-R BS.1770 in "Loudness Units
// relative to Full Scale" (LUFS) with 1 LU = 1 dB.
// EBU R128 proposes a target level of -23 LUFS while the ReplayGain v2
// specification (RG2) proposes -18 LUFS for achieving similar perceptive
// results compared to ReplayGain v1 (RG1).
impl LoudnessLufs {
    pub const UNIT_OF_MEASURE: &'static str = "LUFS";

    #[must_use]
    pub const fn new(value: LoudnessLufsValue) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn value(self) -> LoudnessLufsValue {
        let Self(value) = self;
        value
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        <Self as IsValid>::is_valid(self)
    }
}

#[derive(Copy, Clone, Debug)]
pub enum LoudnessLufsInvalidity {
    OutOfRange,
}

impl Validate for LoudnessLufs {
    type Invalidity = LoudnessLufsInvalidity;

    fn validate(&self) -> ValidationResult<Self::Invalidity> {
        ValidationContext::new()
            .invalidate_if(!self.0.is_finite(), Self::Invalidity::OutOfRange)
            .into()
    }
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;
