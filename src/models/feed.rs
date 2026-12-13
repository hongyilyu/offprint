use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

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
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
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
