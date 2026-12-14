use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

#[model]
pub struct Feed {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub site_url: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    #[default]
    pub next_fetch_at: Timestamp,
    pub last_fetched_at: Option<Timestamp>,
    #[default]
    pub failure_count: i32,
    pub last_error: Option<String>,
    pub failure_kind: Option<FailureKind>,
    pub failing_since: Option<Timestamp>,
    /// When the feed's last refresh started or ended, whichever is later. Only a refresh writes it.
    pub last_refresh_at: Option<Timestamp>,
    /// When someone asked for a refresh that hasn't started yet: a reader pressing "Fetch now", or a new
    /// subscriber while a refresh of the feed is claimed or its last one failed, unless that failed refresh
    /// was the subscriber's own first fetch. A refresh clears it as it starts and again as it ends, and
    /// while it's set the next tick refreshes the feed.
    pub refresh_requested_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Feed {
    /// The longest URL a feed may have, since the unique btree index on `feeds.url` refuses a value of
    /// more than about 2.7 KB.
    pub const MAX_URL_BYTES: usize = 2_048;
}

/// What kind of failure a feed's last refresh had, which a reader is told in fixed words, while
/// `last_error` keeps the full reason, in the network's or the publisher's words, for the operator. A
/// refresh that's running, or whose process stopped, is `Unfinished`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Unfinished,
    InvalidUrl,
    NotHttp,
    PrivateHost,
    TooManyRedirects,
    Status(u16),
    TooLarge,
    TimedOut,
    Unreachable,
    NotAFeed,
    ParseTimedOut,
    ParsedTooLarge,
    ParseFailed,
    NotStored,
    /// Any kind a newer build recorded while deployments overlap, whatever its shape.
    #[serde(untagged, deserialize_with = "any_kind")]
    Unknown,
}

fn any_kind<'de, D: serde::Deserializer<'de>>(stored: D) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(stored).map(drop)
}

#[factory(Feed)]
pub struct FeedFactory;

impl FeedFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Feed> {
        let site_url = format!("https://{}.example.org/", fake.unique().slug());

        create!(Feed {
            url: format!("{site_url}feed.xml"),
            title: fake.sentence(),
            site_url,
        })
    }
}
