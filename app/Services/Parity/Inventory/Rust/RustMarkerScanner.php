<?php

namespace App\Services\Parity\Inventory\Rust;

use App\Services\Parity\Inventory\Support\SourceLocator;
use Symfony\Component\Finder\Finder;

/**
 * Reads the `// @parity <id> [partial|done]` line comments of the Rust code.
 * A marker sits directly above the code that implements the item, with only
 * other comments (more markers, doc comments) in between; the status is
 * `done` unless the marker says `partial`.
 */
class RustMarkerScanner
{
    private const string MARKER = '/^\s*\/\/[\/!]?\s*@parity\b(?<rest>.*)$/';

    public function __construct(private SourceLocator $locator) {}

    /**
     * Markers of the `.rs` files under $directory (absolute, or relative to
     * the repository root), in file and line order.
     *
     * @return list<RustMarker>
     *
     * @throws InvalidRustMarkersException when $directory doesn't exist (reading
     *                                     no markers would mark every item missing),
     *                                     or a marker has no id or no code below it
     */
    public function scan(string $directory = 'rust/src'): array
    {
        $path = str_starts_with($directory, '/') ? $directory : base_path($directory);

        if (! is_dir($path)) {
            throw new InvalidRustMarkersException(["{$directory} is not a directory."]);
        }

        $markers = [];
        $problems = [];

        foreach ($this->files($path) as $file) {
            [$found, $invalid] = $this->scanFile($file);
            array_push($markers, ...$found);
            array_push($problems, ...$invalid);
        }

        if ($problems !== []) {
            throw new InvalidRustMarkersException($problems);
        }

        return $markers;
    }

    /**
     * @return list<string>
     */
    private function files(string $directory): array
    {
        $files = [];

        foreach (Finder::create()->files()->in($directory)->name('*.rs')->contains('@parity') as $file) {
            $files[] = $file->getPathname();
        }

        sort($files);

        return $files;
    }

    /**
     * @return array{list<RustMarker>, list<string>}
     */
    private function scanFile(string $file): array
    {
        $lines = file($file, FILE_IGNORE_NEW_LINES) ?: [];
        $markers = [];
        $problems = [];

        foreach ($lines as $index => $line) {
            if (preg_match(self::MARKER, $line, $match) !== 1) {
                continue;
            }

            $at = $this->locator->at($file, $index + 1);
            $parsed = $this->parse(trim($match['rest']));
            $codeLine = $this->codeBelow($lines, $index);

            match (true) {
                $parsed === null => $problems[] = "{$at}: expected `// @parity <kind>:<key> [partial|done]`.",
                $codeLine === null => $problems[] = "{$at}: [{$parsed[0]}] is not directly above the code that implements it.",
                default => $markers[] = new RustMarker($parsed[0], $parsed[1], $this->locator->at($file, $codeLine)),
            };
        }

        return [$markers, $problems];
    }

    /**
     * The id and status of a marker's text, or null when it has no `kind:key` id.
     *
     * @return array{string, RustStatus}|null
     */
    private function parse(string $text): ?array
    {
        $status = RustStatus::Done;

        if (preg_match('/^(?<id>.+?)\s+(?<status>partial|done)$/', $text, $match) === 1) {
            [$text, $status] = [$match['id'], RustStatus::from($match['status'])];
        }

        return preg_match('/^[a-z-]+:\S/', $text) === 1 ? [$text, $status] : null;
    }

    /**
     * The 1-based number of the first line after $index that isn't a comment,
     * or null when a blank line, a closing brace or the end of the file comes first.
     *
     * @param  list<string>  $lines
     */
    private function codeBelow(array $lines, int $index): ?int
    {
        for ($next = $index + 1; $next < count($lines); $next++) {
            $line = trim($lines[$next]);

            if ($line === '' || str_starts_with($line, '}')) {
                return null;
            }

            if (! str_starts_with($line, '//')) {
                return $next + 1;
            }
        }

        return null;
    }
}
