//! `App\Services\Ai\RuleSuggestionConsolidator`: of two `contains` tokens on the same field into
//! the same category, one inside the other, the narrower is dropped, as the broader already files
//! everything it would ("endesa" covers "endesa energia"). Tokens heading to different categories
//! are left to rule priority.

use std::collections::HashSet;

use super::guard::{Suggestion, Target};
use crate::services::ai::matcher::Operator;
use crate::support::php_str;

/// `consolidate()`.
#[must_use]
pub fn consolidate(validated: Vec<Suggestion>) -> Vec<Suggestion> {
    let mut by_category: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, suggestion) in validated.iter().enumerate() {
        let key = category_key(&suggestion.target);
        match by_category.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, indices)) => indices.push(index),
            None => by_category.push((key, vec![index])),
        }
    }

    let mut dropped: HashSet<usize> = HashSet::new();
    for (_, indices) in &by_category {
        for &broad in indices {
            if dropped.contains(&broad) {
                continue;
            }
            for &narrow in indices {
                if broad != narrow && !dropped.contains(&narrow) && subsumes(&validated[broad], &validated[narrow]) {
                    dropped.insert(narrow);
                }
            }
        }
    }

    validated
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !dropped.contains(index))
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// Whether the broad suggestion's token already covers the narrow one's: the same field, both
/// `contains`, and the broad token inside the narrow one.
fn subsumes(broad: &Suggestion, narrow: &Suggestion) -> bool {
    broad.field == narrow.field
        && broad.operator == Operator::Contains
        && narrow.operator == Operator::Contains
        && broad.token != narrow.token
        && narrow.token.contains(&broad.token)
}

fn category_key(target: &Target) -> String {
    match target {
        Target::Existing(category_id) => format!("cat:{category_id}"),
        Target::New { name, direction } => format!("new:{direction}:{}", php_str::trim(name).to_lowercase()),
    }
}
