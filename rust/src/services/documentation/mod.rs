//! The public product documentation: `App\Support\Documentation` and `config/documentation.php`.
//!
//! Each page's Markdown becomes the HTML the page renders and the Markdown agents read
//! ([`markdown`]).

pub mod markdown;

/// `documentation.toc.placeholder`: where a page asks for its contents, which the page draws
/// itself rather than the Markdown.
// @parity config:documentation.toc.placeholder
pub const TOC_PLACEHOLDER: &str = "{{TOC}}";
