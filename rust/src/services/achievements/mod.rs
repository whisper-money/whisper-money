//! `App\Services\Achievements`: the medals. The [`catalog`] names them, the [`history`] of a user
//! is read once and the [`evaluator`] finds what it holds, the [`awarder`] records what is new, and
//! [`progress`] and [`challenges`] put them on screen. The medal card is the next port (C6b).

pub mod awarder;
pub mod catalog;
pub mod challenges;
pub mod evaluator;
pub mod history;
pub mod progress;
