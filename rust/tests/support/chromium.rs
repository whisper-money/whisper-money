//! Headless Chromium faked as PHP's tests fake it: a file is written where each job asked for its
//! PNG, and the HTML it was handed is kept as it goes past, which is where the copy inside a card
//! can be read without decoding a picture.

use std::sync::{Arc, Mutex};

use app::services::cards::SCRIPT;
use laravel::process::{self, Invocation, ProcessFake};
use serde_json::Value;

/// What the faked browser was handed: each card's path on the disk and its HTML.
pub type Drawn = Arc<Mutex<Vec<(String, String)>>>;

pub fn chromium() -> (ProcessFake, Drawn) {
    let drawn: Drawn = Arc::default();
    let seen = Arc::clone(&drawn);
    let fake = process::fake().with("*", move |process: &Invocation| {
        let manifest = process.arguments().last().expect("a manifest");
        let jobs: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(manifest).expect("the manifest")).expect("a JSON manifest");
        for job in jobs {
            let html = std::fs::read_to_string(job["html"].as_str().expect("an HTML file")).expect("the HTML");
            std::fs::write(job["png"].as_str().expect("a PNG path"), "png").expect("the PNG");
            seen.lock()
                .expect("the drawn cards")
                .push((job["path"].as_str().expect("a path").to_owned(), html));
        }

        process::result()
    });

    (fake, drawn)
}

/// How many times the card script was run.
pub fn renders(fake: &ProcessFake) -> usize {
    fake.ran()
        .iter()
        .filter(|process| {
            process
                .arguments()
                .iter()
                .any(|argument| argument.to_string_lossy().ends_with(SCRIPT))
        })
        .count()
}
