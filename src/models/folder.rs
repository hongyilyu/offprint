use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::models::User;

#[model]
pub struct Folder {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

#[factory(Folder)]
pub struct FolderFactory;

impl FolderFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Folder> {
        create!(Folder {
            user: User::factory(),
            name: fake.unique().word(),
        })
    }
}
