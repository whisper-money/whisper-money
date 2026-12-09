<?php

namespace App\Services\Parity;

use RuntimeException;

/**
 * How the parity tooling writes its outputs under `parity/`: pretty-printed,
 * unescaped JSON ending in a newline, so diffs in PRs stay readable.
 */
final class JsonFile
{
    public static function encode(mixed $data): string
    {
        return json_encode($data, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n";
    }

    /**
     * @throws RuntimeException when the file can't be written
     */
    public static function put(string $path, string $contents): void
    {
        if (! is_dir(dirname($path)) && ! mkdir(dirname($path), 0755, true)) {
            throw new RuntimeException("Cannot create the directory of {$path}.");
        }

        if (file_put_contents($path, $contents) === false) {
            throw new RuntimeException("Cannot write {$path}.");
        }
    }
}
