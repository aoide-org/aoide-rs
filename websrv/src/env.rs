// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    env::{self, VarError},
    fmt,
    str::{FromStr, ParseBoolError},
};

use aoide_storage_sqlite::connection::{IN_MEMORY_STORAGE, Storage as SqliteDatabaseStorage};
use dotenvy::dotenv;
use tracing_subscriber::EnvFilter;
use url::Url;

use crate::config::Config;

pub(crate) fn init_environment() {
    if let Ok(path) = dotenv() {
        // Print to stderr because logging has not been initialized yet
        eprintln!(
            "Loaded environment from dotenv file {path}",
            path = path.display()
        );
    }
}

const TRACING_SUBSCRIBER_ENV_FILTER_DEFAULT: &str = "info";

fn create_env_filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|err| {
        let rust_log_from_env = env::var("RUST_LOG").ok();
        if let Some(rust_log_from_env) = rust_log_from_env
            && !rust_log_from_env.is_empty()
        {
            eprintln!("Failed to parse RUST_LOG environment variable '{rust_log_from_env}': {err}");
        }
        EnvFilter::new(TRACING_SUBSCRIBER_ENV_FILTER_DEFAULT)
    })
}

pub(crate) fn init_tracing_and_logging() -> anyhow::Result<()> {
    // Also captures and redirects all log messages as tracing events
    tracing_subscriber::fmt()
        .with_env_filter(create_env_filter())
        .with_writer(std::io::stderr)
        .try_init()
        .map_err(anyhow::Error::from_boxed)
}

/// Read and parse an optional environment variable.
///
/// Empty or whitespace-only values are silently ignored. Parse errors
/// are logged as warnings.
fn parse_optional_var_with<T, E>(key: &str, parse: impl FnOnce(&str) -> Result<T, E>) -> Option<T>
where
    E: fmt::Display,
{
    let var = match env::var(key) {
        Ok(var) => var,
        // Not worth a warning
        Err(VarError::NotPresent) => return None,
        Err(err) => {
            log::warn!("{err}");
            return None;
        }
    };
    log::debug!("{key} = {var}");
    if var.trim().is_empty() {
        return None;
    }
    parse(&var)
        .map_err(|err| {
            log::warn!("Failed to parse '{key}' = '{var}': {err}");
        })
        .ok()
}

fn parse_optional_var<T>(key: &str) -> Option<T>
where
    T: FromStr,
    T::Err: fmt::Display,
{
    parse_optional_var_with(key, str::parse)
}

const ENDPOINT_IP_ENV: &str = "ENDPOINT_IP";

const ENDPOINT_PORT_ENV: &str = "ENDPOINT_PORT";

const DATABASE_URL_ENV: &str = "DATABASE_URL";

const DATABASE_CONNECTION_POOL_SIZE_ENV: &str = "DATABASE_CONNECTION_POOL_SIZE";

const DATABASE_MIGRATE_SCHEMA_ON_STARTUP_ENV: &str = "DATABASE_MIGRATE_SCHEMA_ON_STARTUP";

fn parse_sqlite_database_url(var: &str) -> Result<SqliteDatabaseStorage, String> {
    let var = var.trim();
    if var == IN_MEMORY_STORAGE {
        return Ok(SqliteDatabaseStorage::InMemory);
    }
    let url = var.parse::<Url>().map_err(|err| err.to_string())?;
    let path = url
        .to_file_path()
        .map_err(|()| "not a file path".to_owned())?;
    Ok(SqliteDatabaseStorage::File { path })
}

fn parse_bool_var(var: &str) -> Result<bool, ParseBoolError> {
    var.to_lowercase().parse::<bool>().or_else(|err| {
        if let Ok(val) = var.parse::<u8>() {
            match val {
                0 => return Ok(false),
                1 => return Ok(true),
                _ => (),
            }
        }
        Err(err)
    })
}

pub(crate) fn parse_config_into(config: &mut Config) {
    if let Some(ip_addr) = parse_optional_var(ENDPOINT_IP_ENV) {
        config.network.endpoint.ip_addr = ip_addr;
    }
    if let Some(port) = parse_optional_var(ENDPOINT_PORT_ENV) {
        config.network.endpoint.port = port;
    }
    if let Some(storage) = parse_optional_var_with(DATABASE_URL_ENV, parse_sqlite_database_url) {
        config.database.connection.storage = storage;
    }
    if let Some(connection_pool_size) = parse_optional_var(DATABASE_CONNECTION_POOL_SIZE_ENV) {
        config.database.connection.pool.max_size = connection_pool_size;
    }
    if let Some(migrate_schema_on_startup) =
        parse_optional_var_with(DATABASE_MIGRATE_SCHEMA_ON_STARTUP_ENV, parse_bool_var)
    {
        config.database.migrate_schema_on_startup = migrate_schema_on_startup;
    }
}

#[cfg(feature = "launcher-ui")]
const LAUNCH_HEADLESS_ENV: &str = "LAUNCH_HEADLESS";

#[cfg(feature = "launcher-ui")]
pub(crate) fn parse_launch_headless() -> Option<bool> {
    parse_optional_var_with(LAUNCH_HEADLESS_ENV, parse_bool_var)
}

const DEFAULT_CONFIG_ENV: &str = "DEFAULT_CONFIG";

pub(crate) fn parse_default_config() -> Option<bool> {
    parse_optional_var_with(DEFAULT_CONFIG_ENV, parse_bool_var)
}
