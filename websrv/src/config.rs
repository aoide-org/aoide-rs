// aoide.org - Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    net::{IpAddr, Ipv6Addr, SocketAddr},
    num::{NonZeroU32, NonZeroU64},
};

use aoide_storage_sqlite::connection::{
    Config as DatabaseConnectionConfig, Storage,
    pool::{
        Config as DatabaseConnectionPoolConfig,
        gatekeeper::Config as DatabaseConnectionGatekeeperConfig,
    },
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub network: NetworkConfig,
    pub database: DatabaseConfig,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub endpoint: EndpointConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointConfig {
    pub ip_addr: IpAddr,
    pub port: u16,
}

const ENDPOINT_PORT_EPHEMERAL: u16 = 0;

impl EndpointConfig {
    pub const fn socket_addr(self) -> SocketAddr {
        let Self { ip_addr, port } = self;
        SocketAddr::new(ip_addr, port)
    }
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            ip_addr: IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            port: ENDPOINT_PORT_EPHEMERAL,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseConfig {
    pub connection: DatabaseConnectionConfig,
    pub migrate_schema_on_startup: bool,
}

const DEFAULT_DATABASE_CONNECTION_POOL_SIZE: NonZeroU32 = NonZeroU32::new(8).unwrap();

const DEFAULT_DATABASE_CONNECTION_TIMEOUT_ACQUIRE_READ_MILLIS: NonZeroU64 =
    NonZeroU64::new(10_000).unwrap();

const DEFAULT_DATABASE_CONNECTION_TIMEOUT_ACQUIRE_WRITE_MILLIS: NonZeroU64 =
    NonZeroU64::new(30_000).unwrap();

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            connection: DatabaseConnectionConfig {
                storage: Storage::InMemory,
                pool: DatabaseConnectionPoolConfig {
                    max_size: DEFAULT_DATABASE_CONNECTION_POOL_SIZE,
                    gatekeeper: DatabaseConnectionGatekeeperConfig {
                        acquire_read_timeout_millis:
                            DEFAULT_DATABASE_CONNECTION_TIMEOUT_ACQUIRE_READ_MILLIS,
                        acquire_write_timeout_millis:
                            DEFAULT_DATABASE_CONNECTION_TIMEOUT_ACQUIRE_WRITE_MILLIS,
                    },
                },
            },
            migrate_schema_on_startup: true,
        }
    }
}
