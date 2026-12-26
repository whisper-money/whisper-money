//! `App\Services\Achievements`: the medals. The [`catalog`] names them, the [`history`] of a user
//! is read once and the [`evaluator`] finds what it holds, the [`awarder`] records what is new, and
//! [`progress`] and [`challenges`] put them on screen. A medal is struck as [`medal`] says and shared
//! as a [`card`].

pub mod awarder;
pub mod card;
pub mod catalog;
pub mod challenges;
pub mod evaluator;
pub mod history;
pub mod medal;
pub mod progress;
