//! Leaves out the name of a recipient SES would refuse for its length.

use laravel::mail::Address;

/// The longest address SES accepts, in bytes of its encoded `Name <email>` form.
const MAX_ADDRESS_LENGTH: usize = 320;

/// The longest line of a header (RFC 2047) and what wraps each encoded word in one.
const MAX_LINE_LENGTH: usize = 75;
const WRAPPER: &str = "=?utf-8?Q??=";
const LINE_BREAK: &str = "\r\n ";
const HEADER: &str = "To: ";

/// SES refuses the whole send when a recipient is longer than 320 characters, and it measures the
/// encoded `Name <email>` form: a long name outside ASCII is enough to cross the limit, and that
/// user would never get any email. The name is dropped for those recipients, so the send goes out.
// @parity listener:App\Listeners\DropOverlongRecipientNames@handle
#[must_use]
pub fn without_overlong_name(address: &Address) -> Address {
    // Symfony's `Address` takes the name without control characters or blanks around it.
    let name = address
        .name()
        .unwrap_or_default()
        .replace(|c: char| c.is_ascii_control() && c != '\t', "");
    let name = name.trim_matches([' ', '\t']);
    let around = " <>".len() + address.email().len();
    if !name.is_empty() && quoted_length(name).max(encoded_length(name)) + around > MAX_ADDRESS_LENGTH {
        return Address::new(address.email());
    }

    address.clone()
}

/// The name in quotes, as `Address::toString()` writes it.
fn quoted_length(name: &str) -> usize {
    name.len() + name.matches(['"', '\\']).count() + 2
}

/// The name as `MailboxHeader` writes it: the words that need it Q-encoded, over as many lines as
/// they take. One in plain ASCII is never longer than in quotes, so it counts as nothing here.
fn encoded_length(name: &str) -> usize {
    if name.is_ascii() {
        return 0;
    }

    encodable_words(name)
        .iter()
        .map(|word| {
            if !needs_encoding(word) {
                return word.len();
            }
            let text = word.strip_prefix([' ', '\t']).unwrap_or(word);

            word.len() - text.len() + encoded_word_length(text)
        })
        .sum()
}

fn needs_encoding(word: &str) -> bool {
    word.contains(|c: char| !c.is_ascii() || "()<>[]:;@,.\"".contains(c))
}

/// `getEncodableWordTokens()`: the name split before each blank, with the words to encode that
/// follow each other, or have only blanks between them, joined in one.
fn encodable_words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut blanks = 0;
    for piece in split_before_blanks(name) {
        let start = words.len() - blanks;
        if needs_encoding(piece) && start > 0 && needs_encoding(&words[start - 1]) {
            let between = words.split_off(start).concat();
            words[start - 1].push_str(&between);
            words[start - 1].push_str(piece);
            blanks = 0;
            continue;
        }
        blanks = if piece.trim_matches([' ', '\t']).is_empty() {
            blanks + 1
        } else {
            0
        };
        words.push(piece.to_owned());
    }

    words
}

fn split_before_blanks(name: &str) -> impl Iterator<Item = &str> {
    let starts = name.match_indices([' ', '\t']).map(|(at, _)| at).filter(|at| *at > 0);
    let ends = starts.clone().chain([name.len()]);

    [0].into_iter()
        .chain(starts)
        .zip(ends)
        .map(|(from, to)| &name[from..to])
}

/// `QpMimeHeaderEncoder`: four characters at a time, on a new line when they don't fit.
fn encoded_word_length(text: &str) -> usize {
    let line_length = MAX_LINE_LENGTH - WRAPPER.len();
    let mut available = line_length - HEADER.len();
    let (mut total, mut lines, mut line) = (0, 1, 0);
    let characters: Vec<char> = text.chars().collect();
    for chunk in characters.chunks(4) {
        let size: usize = chunk.iter().copied().map(q_encoded_length).sum();
        if line > 0 && line + size >= available {
            lines += 1;
            line = 0;
            available = line_length;
        }
        line += size;
        total += size;
    }

    total + lines * WRAPPER.len() + (lines - 1) * LINE_BREAK.len()
}

/// A character left as it is, or `=XX` for each of its bytes.
fn q_encoded_length(character: char) -> usize {
    if character.is_ascii_alphanumeric() || " !*+-/".contains(character) {
        1
    } else {
        3 * character.len_utf8()
    }
}
