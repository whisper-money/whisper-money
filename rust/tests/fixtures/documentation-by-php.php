<?php

/*
 * Documentation Markdown as PHP renders it, for `documentation_parity.rs`: every page under
 * resources/docs/documentation as it stands, plus hand-written cases for the corners of GitHub
 * flavoured Markdown the pages do not reach yet (tables, autolinks, stripped HTML, task lists,
 * nested lists, headings that repeat or carry markup…). Each case keeps its own Markdown, so the
 * fixture stays valid when a page is edited. For each one it records the page's HTML and headings
 * (`DocumentationMarkdown::render` with the configured levels), the Markdown served to agents
 * (`forAgents`), and its title and description as the navigation reads them. Regenerate from the
 * repository root:
 *
 *     php rust/tests/fixtures/documentation-by-php.php > rust/tests/fixtures/documentation-by-php.json
 */

use App\Support\Documentation\DocumentationMarkdown;
use App\Support\Documentation\DocumentationTree;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Facades\File;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.url' => 'https://whisper.money']);
url()->forceRootUrl('https://whisper.money');
url()->forceScheme('https');

$synthetic = [
    "# Title\n\nFirst *emphasis*, **strong**, `code`, ``a ` tick``, and ~~gone~~.\n",
    "# Title ##\n\n{{TOC}}\n\nA paragraph with a line break  \nand a backslash one\\\nand a soft one\nhere.\n",
    "Setext one\n==========\n\nSetext two\n----------\n\n## Repeat\n\n## Repeat\n\n### Repeat\n\n## ¿Cómo funciona «esto»? · Ñandú\n\n#### Deeper\n\n## `inline` and [link](/x) and *em*\n",
    "## Lists\n\n- one\n- two\n  - nested\n  - nested two\n- three\n\n1. first\n2. second\n\n3. loose third\n\n7) seven\n8) eight\n\n* star\n\n  with a paragraph\n\n* star two\n",
    "## Tasks\n\n- [ ] open\n- [x] done\n- [X] upper\n",
    "## Code\n\n```php\n<?php echo \"hi\" & 'x';\n```\n\n```\nplain <b>\n```\n\n    indented\n    code\n\n~~~bash title\nls -la\n~~~\n",
    "## Quote\n\n> quoted **text**\n> second line\n>\n> - list in quote\n\n---\n\n***\n",
    "## Table\n\n| Left | Centre | Right | None |\n|:-----|:------:|------:|------|\n| a | `b` | **c** | d \\| e |\n| f | | [g](/g) |\n",
    "## Table without body\n\n| A | B |\n|---|---|\n\nAfter.\n",
    "## HTML\n\n<div class=\"x\">\nhidden\n</div>\n\nInline <span>html</span> and <!-- comment --> here.\n\n<!-- a block comment -->\n\n<script>alert(1)</script>\n\nAfter.\n",
    "## Links\n\n<https://example.com/a?b=c&d=e> and <mail@example.com>.\n\nBare https://example.com/path, www.example.com/x. and someone@example.org!\n\n[titled](/docs \"The title\") [ref][r] [unsafe](javascript:alert(1)) ![img](/i.png \"t\")\n\n[r]: https://ref.example \"Ref\"\n",
    "## Entities\n\nAT&T &copy; &amp; &#35; \"quotes\" 'single' <not a tag & 5 > 3 \\*not em\\*\n",
    "## Images\n\n![A shot](/docs/documentation/balances-modal.png)\n\n![Missing](/docs/documentation/does-not-exist.png)\n\n![External](https://example.com/x.png)\n\n![A recording](/docs/documentation/savings-goal-create.mp4)\n\n![Recording \"quoted\" & co](/nope/clip.webm)\n",
    "## Cards\n\n<div class=\"cards-wrapper\">\n<div class=\"card\">\n\n### One\n\nText [link](/a).\n\n</div>\n<div class=\"card\">\n\n### Two\n\n- a\n- b\n\n</div>\n</div>\n\nBetween.\n\n<div class=\"cards-wrapper\">\n<div class=\"card\">\n</div>\n</div>\n",
    "## Diagram\n\n```mermaid\nflowchart LR\n    %% diagram: money-map-en\n    A --> B\n```\n\n```mermaid\nflowchart LR\n    %% diagram: not-drawn\n    A --> B\n```\n\n```mermaid\nflowchart LR\n    A --> B\n```\n",
    "<!-- title es: Referencia -->\n# Heading\n\n<div>markup first</div>\n\n- a list\n\n| table |\n\n`code`\n\n1. numbered\n\nThe description, at last.\n",
    "No heading at all.\n\n## Later\n\nText.\n",
    "# Only heading\n",
    "# Spaces   #   \n\n   Indented description   \n",
    "Para one\r\nstill one\r\n\r\n## Windows\r\n\r\nLink [x](/y) and [abs](https://z.example/a) and [anchor](#here)\r\n",
    "## Edge * *\n\n## 123\n\n## !!!\n\n## Ünïcödé çase\n\n## Line\\\nbreak heading\n",
    "## Autolinks\n\n~one~ and ~~two~~ and ~~~three~~~.\n\nfoo_bar@x.com, a.b-c+d@e-f.co.uk. and x@y.c_ and -lead@x.org\n\n(www.example.com) and https://x.com/a_(b) and https://x.com/a)b) and HTTP://X.COM/Q and www.x.com&lt; and http://x.com?a=1&b\n\nhttps://example.com/ñandú?q=é#frag, ftp://files.example.org:21/x. https://user:pass@host.example/p www.nohost and http://localhost:8080/a\n",
    "## Destinations\n\n[a](/ñ%20a) [b](</a b>) [c](/a%2x) [d](/a\\_b) [e](https://x.example/a?b=\"c\") [f](mailto:x@y.z) [g](/a&amp;b) [h](<>)\n\n![alt *with* `code` and [link](/l)](/img.png) [![inner](/i.png)](/outer)\n",
    "## Mixed ***both*** and *nested **strong** em* and **[link](/x)**\n\nText ending in backslash\\\n\nNon&nbsp;breaking &#x41; &unknown; &lt;b&gt;\n\n>\n\n> \n\n-\n- \n- item\n\n0. zero\n1. one\n",
    "## Code in table\n\n| a | b |\n|---|---|\n| `x \\| y` | <b>bold</b> |\n| one |\n| 1 | 2 | 3 |\n\n|not|a table\n|---\n",
    "#\nHeading on the next line\n\n## Heading with <!-- comment --> and <span>tag</span>\n\n## Heading with [link](https://x.example) & ampersand \"quote\"\n\n##    Many   spaces   ##   \n\n## Trailing \\#\n",
    "\tTab indented\n\n- a\n\n\n- b\n\n1. x\n   ```\n   code\n   ```\n2. y\n",
    "Para\r\n\r\n```php\r\n\$x = 1;\r\n```\r\n\r\n- a\r\n- b\r\n\r\n| h |\r\n|---|\r\n| c |\r\n",
    "Text with trailing hashes ## not heading\n\n#not heading\n\n####### seven\n",
    "## Income–Expenses—2020\n\n## A→B\n\n## Привет мир\n\n## Ελληνικά\n\n## Zero\u{200B}width\n",
    "## Tasks\n\n- [ ]\n- [X]\n- [x] done\n\n1. [ ] \n\nA ~b~ c and ~~a~~b.\n",
    "## 1. First\n\n## 2) Second\n\n## - Dash\n\n## > Quote\n\n## # Hash\n\n## ``` fence\n\n## ``` a ```\n\n## <div> x\n\n## *Em* and _under_ start\n\n## www.x.com first\n\n## 1.\n\n## ***\n",
    "Para\n\n    code\n    more",
    "<div class=\"cards-wrapper\">\n<div class=\"card\">\n 1.     Q&A\n</div>\n</div>\n",
    "~~~\nunclosed",
    "## Elsewhere\n\n[cdn](//cdn.example/x) [root](//) [triple](///x) ![pic](//cdn.example/p.png)\n",
    "## Odd destinations\n\n[a](/x[y]) [b](/x|y^z) [c](</x`y{z}\\w>) [d](/p?q=1#f#g) [e](/a?b?c) [f](HTTP://Example.COM/A)\n",
];

$cases = [];

foreach ($synthetic as $index => $markdown) {
    $cases[] = ['name' => 'synthetic-'.$index, 'markdown' => $markdown];
}

$root = (string) config('documentation.root');

foreach (File::allFiles($root) as $file) {
    if ($file->getExtension() !== 'md' || $file->getFilename() === 'section.md') {
        continue;
    }

    $cases[] = ['name' => $file->getRelativePathname(), 'markdown' => File::get($file->getPathname())];
}

$levels = config('documentation.toc.levels');

$metadata = new ReflectionMethod(DocumentationTree::class, 'metadata');

$output = [];

foreach ($cases as $case) {
    $rendered = DocumentationMarkdown::render($case['markdown'], $levels);
    $scratch = tempnam(sys_get_temp_dir(), 'doc');
    File::put($scratch, $case['markdown']);

    $output[] = [
        ...$case,
        'html' => $rendered['html'],
        'headings' => $rendered['headings'],
        'agents' => DocumentationMarkdown::forAgents($case['markdown']),
        'metadata' => [
            'en' => $metadata->invoke(new DocumentationTree($root, 'en', 'en'), $scratch),
            'es' => $metadata->invoke(new DocumentationTree($root, 'es', 'en'), $scratch),
        ],
    ];

    unlink($scratch);
}

echo json_encode($output, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)."\n";
