<!-- SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al. -->
<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Web API: The OpenAPI document is generated from the code and served at `/openapi.json`. The
  request and response schemas are derived from the JSON schemas of the corresponding types.
- Web API: Interactive API documentation (Swagger UI) at `/swagger-ui`.
- File collection app: Embedded player with a mono waveform display for playing the selected tracks.
  The waveform is colored by low/mid/high (red/green/blue) frequencies. Markers at the upper edge
  indicate full minutes.

### Changed

- Web server: Migrated from [warp](https://github.com/seanmonstar/warp) to
  [axum](https://github.com/tokio-rs/axum). Renamed `aoide-websrv-warp-sqlite` to
  `aoide-websrv-axum-sqlite`.
- Web API: Requests with a JSON body require the header `Content-Type: application/json` (415
  Unsupported Media Type otherwise).
- Web API: Malformed entity UIDs in the path are rejected with 400 Bad Request instead of 404 Not
  Found.
- Web API: `/` only accepts `GET` and `HEAD` requests.
- Web API: Violations of unique constraints, e.g. duplicate collection titles, are rejected with 409
  Conflict instead of 500 Internal Server Error.
- Web API: `POST /api/t/{trackUid}/export-metadata` has been moved to
  `POST /api/c/{collectionUid}/t/{trackUid}/export-metadata` and responds with 204 No Content
  instead of 200 with a `null` body. The file is re-imported after writing it, i.e. the track
  becomes synchronized. Custom tags are encoded as gig tags into the comment tag. Rejected with 409
  Conflict if the file has been modified since it has been imported for the last time.
- Web API: The `copyAll` playlist entries patch operation expects the field `sourcePlaylist` instead
  of `source_playlist`, as documented.
- OpenAPI: Validated against the implementation, fixed numerous deviations, and documented all
  missing endpoints and error responses.
- JSON schemas: Ambiguous schema names like `Entity`, `Kind`, or `Summary` have been replaced by
  unique, qualified names like `CollectionEntity`, `ActorKind`, or `CollectionSummary`.

### Fixed

- Web API: Exporting track metadata failed for all files, which were opened write-only, and for
  collections with relative content paths.
- Lancelot key codes were imported with swapped major/minor modes, e.g. "8A" as C major instead of A
  minor. A few Beatport and traditional key notations could not be parsed.
- Web API: Searching tracks with `encodeGigtags` crashed the server in debug builds.
- JSON schemas: Enums that are serialized as integers are no longer described as strings.
- Custom tags with labels that are not valid as gig tags, e.g. with a leading slash, crashed debug
  builds and were written into file tags without being able to read them again.
- File collection app: Unsaved changes of tracks and playlists are not discarded unintentionally
  anymore, neither from the menu nor when selecting another playlist or closing the application.
- File collection app: Edits of table cells are not lost when saving all pending edits or when
  scrolling the edited cell out of view.
- File collection app: Errors when editing multiple tracks are not hidden by subsequent edits.
- File collection app: Editing custom tags preserves tags that could not be displayed as gig tags.
- File collection app: Fetching more search results after editing tracks neither skips nor repeats
  tracks.
- File collection app: Playing a track after loading its file has failed loads the file again.
- File collection app: `search-tracks` and `create-spotify-playlist` fail instead of waiting forever
  without a collection. `search-tracks` exits with a non-zero code on errors.
- File collection app: `create-spotify-playlist` authorizes again if a scope is missing, ignores
  idle browser connections, and could resume adding tracks to an incomplete playlist.

### Removed

- Web API: The static OpenAPI document `/openapi.yaml` has been replaced by the generated
  `/openapi.json`.

## [0.8.0] - 2021-01-04

### Changed

- New REST API
- New JSON schema
- New database schema (100% relational)
- Replace command-line arguments with environment variables and
  [dotenv](https://crates.io/crates/dotenv)

## [0.7.4] - 2020-09-26

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added musical signature to tracks

### Changed

- Renamed numeric/sort field of tracks: musicTempo -> musicBpm

### Removed

- Disabled _beat & key_ markers

## [0.7.3] - 2020-06-14

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added _measure position_ to beat marker
- Added support for beat loops to _cue markers_
- Added optional _out behavior_ (stop/loop/next) to cue markers for quick edits and loops

### Changed

- Split track/marker colors into an RGB color code and a color index
- Add optional sample position to marker positions
- Renamed _position marker_ to _cue marker_
- Combined _beat_ and _key_ markers as _beat&key_ (bnk) markers

### Removed

- Removed end position of key and beat marker, i.e. store only a single position for each beat and
  key marker
- Removed optional (geographical) location field for playlists

## [0.7.2] - 2020-05-03

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Changed

- Separated properties for referencing embedded and external artwork resources
- Flattened content property in media source

## [0.7.1] - 2020-04-27

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Changed

- New database schema and API using 3 instead of 1 characters for property names
- Fixed handling of 4-digit year release dates

## [0.7.0] - 2020-04-17

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

**All upcoming minor versions in the 0.7.x release series are supposed to introduce breaking changes
without further notice. This will affect both the API as well as the database schema!**

### Changed

- Store all track tags in a single map/dictionary

## [0.6.6] - 2020-03-26

### Changed

- Tuned SQLite settings

## [0.6.5] - 2020-03-02

### Changed

- All artwork properties are optional, including image size

## [0.6.4] - 2020-02-10

### Changed

- Fixed parsing of query parameters for POST /tracks/resolve

## [0.6.3] - 2020-02-04

### Added

- Added a function for resolving the UIDs of tracks from a list of URIs

### Changed

- Return brief summary result when creating/updating/patching a playlist

## [0.6.2] - 2020-02-01

### Added

- Load multiple tracks by UID

## [0.6.1] - 2020-01-19

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added optional (geographical) location field for playlists

### Changed

- Flattened serialization format of playlist tracks
- Restructured serialization format of playlist brief entries
- Fixed OpenAPI spec

## [0.6.0] - 2020-01-18

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added support for playlist entities
- Added optional comment for track/collection relationships

### Changed

- Modified serialization format of track/collection relationships
- Renamed artwork background color field

### Removed

## [0.5.1] - 2020-01-05

### Changed

- Fixed serialization mapping of collection properties. The _name_ and _description_ of existing
  collections must be exchanged manually.

## [0.5.0] - 2019-12-19

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added auxiliary table for locating tracks by URI in collections
- Added constraints to prevent tracks with ambiguous/duplicate URIs in a single collection

## [0.4.0] - 2019-12-08

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Changed

- Aggregated position/beat/key markers into a separate abstraction level with `state`
- Renamed various marker properties in serialization format

### Removed

- Removed `source` from position/beat/key markers
- Removed `state` from individual position/beat/key markers

## [0.3.3] - 2019-11-29

### Changed

- Improved and fixed validation

## [0.3.2] - 2019-11-08

### Changed

- Updated OpenAPI spec

## [0.3.1] - 2019-09-22

**This release introduces a backward-incompatible API change. The parameter _mediaUri_ has been
replaced by _mediaUriDecoded_.**

### Added

- New string field _mediaUri_ for filtering canonical, percent-encoded URIs
- New string field _mediaUri_ and _mediaUriDecoded_ for ordering search results

### Changed

- Replaced string field _mediaUri_ with _mediaUriDecoded_

## [0.3.0] - 2019-09-13

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Added

- Added optional artwork to media sources

### Changed

- Changed the representation of media sources to allow adding optional metadata like artwork

### Removed

- Removed transparency (alpha channel) from RGB color codes

## [0.2.0] - 2019-09-04

**This release breaks backward compatibility with old versions! Existing databases need to be
rebuilt.**

### Changed

- Log executable path and version on startup
- Support both simple release dates (YyyyMmDdDateValue) and full time stamps
- Store complete release dates (YyyyMmDdDateValue) instead of only the year for filtering, sorting,
  and grouping of album tracks

## [0.1.1] - 2019-08-31

### Added

- New sort field `musicKey` (Circle of fifth / Open Key)

### Changed

- Fixed OpenAPI spec

## [0.1.0] - 2019-08-30

**This release breaks backward compatibility with existing versions! Existing databases need to be
rebuilt.**

### Added

- Support track/disc number and total for filtering and sorting
- Evaluate environment variables if corresponding command-line arguments are missing: LOG_LEVEL,
  LISTEN_ADDR, DATABASE_URL
- New multi-stage Docker build image

### Changed

- Re-engineered the JSON schema for improving space efficiency
- Improved semantic validation and reporting
- Separate routes for calculating album and tag statistics
- Allow to sort tag count results by various fields

### Removed

- No more language specific titles

## [0.0.9] - 2019-06-20

### Changed

- Support both prefix and exact match URI predicates for relocating tracks

## [0.0.8] - 2019-06-16

### Added

- Added /tracks/relocate (POST) to relocate track sources by their URI prefix

### Changed

- Delay advertising of endpoint address until server is listening

## [0.0.7] - 2019-06-14

### Changed

- Fix clux-muslrust build
- Update version numbers

## [0.0.6] - 2019-06-14

### Added

- Added missing documentation for /shutdown request

### Changed

- Purge tracks by either exact source URI or by prefix

## [0.0.5] - 2019-06-12

### Added

- Added _AutoCrop_ position marker type
- Added /about (GET) for health checks and monitoring
- Added /shutdown (POST) for graceful shutdown
- Added /tracks/purge (POST) to purge track sources and tracks by URI
- Print socket address to _stdout_ for connecting clients through an ephemeral port

### Changed

- Renamed _LoadCue_ position marker to just _Cue_

## [0.0.4] - 2019-05-11

### Added

- Web framework [Warp](https://github.com/seanmonstar/warp)

### Changed

- Embedded all static resources in executable
- Changed default port of Docker image from 8080 to 7878
- Fixed IPv6 wildcard address in Docker entrypoint script
- Fixed inconsistent version numbers across projects and documents

### Removed

- Web framework [Actix Web](https://github.com/actix/actix-web)

## [0.0.3] - 2019-04-24

### Added

- Added missing database indexes to improve search performance
- Added support for marking custom positions (points/sections) in a track
- Added filter for searching tracks by the labels of their position markers
- Added beat markers
- Added key markers

### Changed

- Fixed GreaterOrEqual numeric filtering
- Track: Renamed "markers" as "positionMarkers"

### Removed

- Removed support for assigning tags to track/position markers that were not searchable. The single
  label that can be assigned to a position marker should be sufficient and is supported for
  searching.

## [0.0.2] - 2019-03-31

### Added

- Added `count` POST request to report tracks per album

### Changed

- Split tags into `plain` and `faceted` tags
- The `label` of a faceted tag is now optional and may be missing
- Revised tag reporting for tracks by using `count` POST requests
- Fixed various documentation issues
- Changed the database schema. Existing SQLite databases need to be rebuilt from scratch!

### Removed

- Removed obsolete test executable

## [0.0.1] - 2019-03-24

### Added

- Initial public release

[unreleased]: https://gitlab.com/uklotzde/aoide-rs/compare/v0.8.0...development
[0.8.0]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.4
[0.7.4]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.4
[0.7.3]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.3
[0.7.2]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.2
[0.7.1]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.1
[0.7.0]: https://gitlab.com/uklotzde/aoide-rs/releases/v0.7.0
