use serde::Deserialize;

use crate::mood::Mood;

const TRACKS_ENDPOINT: &str = "https://api.jamendo.com/v3.0/tracks/";
const TRANSIENT_ATTEMPTS: usize = 2;

#[derive(Debug)]
pub enum JamendoError {
    MissingClientId,
    Unavailable(String),
    HttpClient(reqwest::Error),
    Request(reqwest::Error),
    InvalidResponse(reqwest::Error),
    Api(String),
    EmptyResults {
        mood: String,
        query: String,
    },
    Stream {
        track: String,
        source: reqwest::Error,
    },
    Read {
        track: String,
        source: reqwest::Error,
    },
}

impl std::fmt::Display for JamendoError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingClientId => {
                formatter.write_str("JAMENDO_CLIENT_ID is missing; add it to .env")
            }
            Self::Unavailable(message) => formatter.write_str(message),
            Self::HttpClient(error) => write!(formatter, "could not initialize Jamendo: {error}"),
            Self::Request(error) => write!(formatter, "Jamendo request failed: {error}"),
            Self::InvalidResponse(error) => {
                write!(formatter, "Jamendo returned invalid data: {error}")
            }
            Self::Api(message) => write!(formatter, "Jamendo error: {message}"),
            Self::EmptyResults { mood, query } => {
                write!(
                    formatter,
                    "no tracks found for {mood} (last query: {query})"
                )
            }
            Self::Stream { track, source } => {
                write!(formatter, "could not stream {track}: {source}")
            }
            Self::Read { track, source } => write!(formatter, "could not read {track}: {source}"),
        }
    }
}

impl std::error::Error for JamendoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::HttpClient(error) | Self::Request(error) | Self::InvalidResponse(error) => {
                Some(error)
            }
            Self::Stream { source, .. } | Self::Read { source, .. } => Some(source),
            Self::MissingClientId
            | Self::Unavailable(_)
            | Self::Api(_)
            | Self::EmptyResults { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub duration: u64,
    pub artist_id: String,
    pub artist_name: String,
    pub audio: String,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::Client;
    use crate::mood::Mood;

    use super::retryable_status;

    #[test]
    fn only_safe_transient_http_statuses_are_retryable() {
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(retryable_status(status));
        }
        for status in [400, 401, 403, 404, 422] {
            assert!(!retryable_status(status));
        }
    }

    #[test]
    #[ignore = "requires live Jamendo access"]
    fn live_mood_queries_return_distinct_catalogs() {
        let client = Client::from_environment().expect("Jamendo client should initialize");
        let catalogs = Mood::ALL.map(|mood| {
            client
                .tracks_for(mood, 0)
                .unwrap_or_else(|error| panic!("{} query failed: {error}", mood.name()))
                .into_iter()
                .map(|track| track.id)
                .collect::<HashSet<_>>()
        });
        for left in 0..catalogs.len() {
            for right in left + 1..catalogs.len() {
                assert_ne!(
                    catalogs[left],
                    catalogs[right],
                    "{} and {} returned the same song list",
                    Mood::ALL[left].name(),
                    Mood::ALL[right].name()
                );
            }
        }
    }

    #[test]
    #[ignore = "requires live Jamendo access"]
    fn live_mood_query_returns_streamable_tracks() {
        let client = Client::from_environment().expect("Jamendo client should initialize");
        for mood in Mood::ALL {
            let tracks = client
                .tracks_for(mood, 0)
                .unwrap_or_else(|error| panic!("{} query failed: {error}", mood.name()));
            assert!(
                !tracks[0].audio.is_empty(),
                "{} has no audio URL",
                mood.name()
            );
            assert!(tracks[0].duration > 0, "{} has no duration", mood.name());
        }

        let track = client
            .tracks_for(Mood::Calm, 0)
            .expect("second Calm query should succeed")
            .remove(0);
        let audio = client
            .download(&track)
            .expect("track audio should download");
        assert!(
            audio.len() > 16_384,
            "downloaded audio is unexpectedly small"
        );
    }
}

#[derive(Debug, Deserialize)]
struct ApiHeaders {
    status: String,
    error_message: String,
}

#[derive(Debug, Deserialize)]
struct TracksResponse {
    headers: ApiHeaders,
    results: Vec<Track>,
}

pub struct Client {
    client_id: String,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn from_environment() -> Result<Self, JamendoError> {
        dotenvy::dotenv().ok();
        let client_id =
            std::env::var("JAMENDO_CLIENT_ID").map_err(|_| JamendoError::MissingClientId)?;
        let http = reqwest::blocking::Client::builder()
            .user_agent(concat!("waxyy/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(JamendoError::HttpClient)?;
        Ok(Self { client_id, http })
    }

    pub fn tracks_for(&self, mood: Mood, offset: usize) -> Result<Vec<Track>, JamendoError> {
        let query = mood.search_tags();
        // Jamendo can occasionally return a successful but empty response for
        // a populated fuzzy-tag catalog. Retry the exact mood filter rather
        // than falling back to a generic tag shared by another mood.
        for _ in 0..TRANSIENT_ATTEMPTS {
            let tracks = self.tracks_for_tags(query, offset)?;
            if !tracks.is_empty() {
                return Ok(tracks);
            }
        }
        Err(JamendoError::EmptyResults {
            mood: mood.name().to_owned(),
            query: query.to_owned(),
        })
    }

    fn tracks_for_tags(&self, tags: &str, offset: usize) -> Result<Vec<Track>, JamendoError> {
        let offset = offset.to_string();
        let response = self
            .retry_get(|| {
                self.http
                    .get(TRACKS_ENDPOINT)
                    .query(&[
                        ("client_id", self.client_id.as_str()),
                        ("format", "json"),
                        ("limit", "50"),
                        ("offset", offset.as_str()),
                        ("audioformat", "mp31"),
                        ("include", "musicinfo"),
                        ("groupby", "artist_id"),
                        ("boost", "popularity_month"),
                        ("fuzzytags", tags),
                    ])
                    .send()
                    .and_then(reqwest::blocking::Response::error_for_status)
            })
            .map_err(JamendoError::Request)?
            .json::<TracksResponse>()
            .map_err(JamendoError::InvalidResponse)?;

        if response.headers.status != "success" {
            return Err(JamendoError::Api(response.headers.error_message));
        }
        Ok(response.results)
    }

    pub fn download(&self, track: &Track) -> Result<Vec<u8>, JamendoError> {
        self.retry_get(|| {
            self.http
                .get(&track.audio)
                .send()
                .and_then(reqwest::blocking::Response::error_for_status)
        })
        .map_err(|source| JamendoError::Stream {
            track: track.name.clone(),
            source,
        })?
        .bytes()
        .map(|bytes| bytes.to_vec())
        .map_err(|source| JamendoError::Read {
            track: track.name.clone(),
            source,
        })
    }

    /// Catalog and stream requests are idempotent public GETs, so a single
    /// bounded retry makes intermittent gateway and rate-limit failures far
    /// less likely to strand the listener without delaying intentional input.
    fn retry_get<T>(
        &self,
        request: impl Fn() -> Result<T, reqwest::Error>,
    ) -> Result<T, reqwest::Error> {
        for attempt in 0..TRANSIENT_ATTEMPTS {
            match request() {
                Ok(response) => return Ok(response),
                Err(error) if attempt + 1 < TRANSIENT_ATTEMPTS && retryable(&error) => {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("a non-zero retry count always returns from the loop")
    }
}

fn retryable(error: &reqwest::Error) -> bool {
    error.is_timeout()
        || error.is_connect()
        || error
            .status()
            .is_some_and(|status| retryable_status(status.as_u16()))
}

const fn retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}
