use laravel::db::{self, Json};
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Feed;

#[model(table = "entries")]
pub struct Entry {
    pub id: i64,
    pub feed_id: i64,
    pub source_item_key: String,
    pub url: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub content_html: String,
    pub published_at: Option<Timestamp>,
    pub first_seen_at: Timestamp,
    #[default]
    pub enclosures: Json<Vec<Enclosure>>,

    #[belongs_to]
    pub feed: BelongsTo<Feed>,
}

/// A file an entry carries, such as a podcast episode's audio, stored in the shape the Reader API
/// serves and both clients read: `type` is `""` and `length` is 0 when the publisher didn't say, except
/// that an untyped file whose address ends in an image's extension is typed `image`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
pub struct Enclosure {
    pub href: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub length: u64,
}

#[factory(Entry)]
pub struct EntryFactory;

impl EntryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Entry> {
        let key = fake.uuid().to_string();

        create!(Entry {
            feed: Feed::factory(),
            url: format!("https://example.org/posts/{key}"),
            source_item_key: key,
            title: fake.sentence(),
            content_html: format!("<p>{}</p>", fake.paragraph()),
            published_at: laravel::now(),
            first_seen_at: laravel::now(),
        })
    }
}
