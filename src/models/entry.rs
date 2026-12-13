use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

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
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub feed: BelongsTo<Feed>,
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
