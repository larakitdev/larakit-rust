//! Stands in for the `crate::models` module of an application, so that the docs' Rust examples compile:
//! `node docs/languages.mjs examples` copies them into rust/tests/docs, where `crate::models` is this file.
//!
//! These are the models the docs use. An example may use any of them, and only them: add a model or a field here
//! when a page needs one. Keep each the way a new Laravel Rust application would write it.

use laravel::auth::{Authenticatable, RememberToken};
use laravel::db::Json;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, BelongsToMany, HasMany, model};
use laravel::time::Timestamp;
use std::collections::BTreeMap;

/// The user model of a new application: someone who signs in.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub team_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub team: BelongsTo<Option<Team>>,
}

/// A blog post, written by a user, in a category, with tags and comments.
#[model]
pub struct Post {
    pub id: i64,
    pub user_id: u64,
    pub category_id: Option<i64>,
    pub team_id: Option<i64>,
    pub title: String,
    #[default]
    pub slug: String,
    #[default]
    pub body: String,
    pub status: String,
    #[default]
    pub featured: bool,
    #[default]
    pub views: i64,
    #[default]
    pub rating: i64,
    #[default]
    pub cover: String,
    pub options: Option<Json<BTreeMap<String, String>>>,
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub category: BelongsTo<Option<Category>>,
    #[belongs_to_many]
    pub tags: BelongsToMany<Tag>,
    #[has_many]
    pub comments: HasMany<Comment>,
}

/// Groups posts.
#[model]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub slug: String,
    #[default]
    pub sort: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A word a post is tagged with.
#[model]
pub struct Tag {
    pub id: i64,
    pub name: String,
}

/// What a reader wrote under a post.
#[model]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub user_id: u64,
    pub body: String,
    #[default]
    pub approved: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub post: BelongsTo<Post>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// Buys products.
#[model]
pub struct Customer {
    pub id: i64,
    pub team_id: Option<i64>,
    pub name: String,
    pub email: String,
    #[default]
    pub country: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[has_many]
    pub orders: HasMany<Order>,
}

/// What a customer bought. `total` is in cents.
#[model]
pub struct Order {
    pub id: i64,
    pub team_id: Option<i64>,
    pub customer_id: i64,
    pub number: String,
    pub status: String,
    pub total: i64,
    pub placed_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub customer: BelongsTo<Customer>,
    pub items: Option<Json<Vec<serde_json::Value>>>,
}

/// Something for sale. `price` is in cents.
#[model]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub sku: String,
    pub price: i64,
    #[default]
    pub stock: i64,
    #[default]
    pub active: bool,
    #[default]
    pub photo: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A tenant: a group of people who share their records.
#[model]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// What the post form sends.
#[laravel::input]
#[validate(anyone)]
pub struct PostInput {
    #[validate(required, max_length(120))]
    pub title: String,
    #[serde(default)]
    #[validate(max_length(120))]
    pub slug: String,
    #[serde(default)]
    #[validate(max_length(5000))]
    pub body: String,
    #[validate(required, one_of(["draft", "published"]))]
    pub status: String,
    #[serde(default)]
    pub featured: bool,
    #[validate(exists("users", "id"))]
    pub user_id: u64,
    #[validate(exists("categories", "id"))]
    pub category_id: Option<i64>,
    #[serde(default)]
    #[validate(each(exists("tags", "id")))]
    pub tags: Vec<i64>,
    #[serde(default)]
    #[validate(max_length(255))]
    pub cover: String,
    pub published_at: Option<Timestamp>,
}

/// What the category form sends.
#[laravel::input]
#[validate(anyone)]
pub struct CategoryInput {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(required, max_length(60))]
    pub slug: String,
}

/// What the tag form sends.
#[laravel::input]
#[validate(anyone)]
pub struct TagInput {
    #[validate(required, max_length(40))]
    pub name: String,
}

/// What the comment form sends.
#[laravel::input]
#[validate(anyone)]
pub struct CommentInput {
    #[validate(required, max_length(2000))]
    pub body: String,
    #[serde(default)]
    pub approved: bool,
}

/// What the customer form sends.
#[laravel::input]
#[validate(anyone)]
pub struct CustomerInput {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(255))]
    pub email: String,
    #[serde(default)]
    #[validate(max_length(2))]
    pub country: String,
}

/// What the order form sends.
#[laravel::input]
#[validate(anyone)]
pub struct OrderInput {
    #[validate(exists("customers", "id"))]
    pub customer_id: i64,
    #[validate(required, max_length(20))]
    pub number: String,
    #[validate(required, one_of(["new", "paid", "shipped", "cancelled"]))]
    pub status: String,
    #[validate(min_value(0))]
    pub total: i64,
    #[serde(default)]
    pub items: Option<Vec<serde_json::Value>>,
}

/// What the product form sends.
#[laravel::input]
#[validate(anyone)]
pub struct ProductInput {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(30))]
    pub sku: String,
    #[validate(min_value(0))]
    pub price: i64,
    #[validate(min_value(0))]
    pub stock: i64,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    #[validate(max_length(255))]
    pub photo: String,
}

/// What the user form sends.
#[laravel::input]
#[validate(anyone)]
pub struct UserInput {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(255))]
    pub email: String,
}
