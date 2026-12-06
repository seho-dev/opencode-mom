use std::time::{Duration, Instant};

use serde::{
    de::{self, SeqAccess, Visitor},
    Deserialize, Deserializer,
};

use crate::error::AppError;

pub const SCAN_TIMEOUT: Duration = Duration::from_secs(60);
pub const PAGE_MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct Page<T> {
    #[serde(deserialize_with = "page_items")]
    pub data: Vec<T>,
    cursor: Cursor,
}

fn page_items<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Items<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Items<T> {
        type Value = Vec<T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("at most 1000 page items")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while let Some(item) = sequence.next_element()? {
                if items.len() == 1000 {
                    return Err(de::Error::custom("page item limit exceeded"));
                }
                items.push(item);
            }
            Ok(items)
        }
    }
    deserializer.deserialize_seq(Items(std::marker::PhantomData))
}

#[derive(Deserialize)]
struct Cursor {
    next: Option<String>,
}

impl<T> Page<T> {
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn item_count(&self) -> usize {
        self.data.len()
    }

    pub fn next_cursor(&self) -> Option<&str> {
        self.cursor.next.as_deref()
    }

    pub fn into_next_cursor(self) -> Option<String> {
        self.cursor.next
    }

    pub fn into_data(self) -> Vec<T> {
        self.data
    }
}

pub fn failure(reason: &str) -> AppError {
    AppError::configuration(format!("opencode token usage: {reason}."))
}

pub fn remaining(deadline: Instant) -> Result<Duration, AppError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|r| !r.is_zero())
        .ok_or_else(|| failure("scan timed out"))
}

pub fn valid_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
