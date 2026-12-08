<?php

namespace App\Services\Parity\Inventory\Support;

use ReflectionClass;
use ReflectionFunctionAbstract;

/**
 * Turns reflection and file positions into the `path:line` source of an item,
 * relative to the repository root so the inventory is the same on every machine.
 */
class SourceLocator
{
    /**
     * @param  ReflectionClass<covariant object>|ReflectionFunctionAbstract  $reflection
     */
    public function of(ReflectionClass|ReflectionFunctionAbstract $reflection): string
    {
        return $this->at((string) $reflection->getFileName(), (int) $reflection->getStartLine());
    }

    public function at(string $file, int $line): string
    {
        return $this->relative($file).':'.$line;
    }

    public function relative(string $file): string
    {
        $base = rtrim(base_path(), '/').'/';

        return str_starts_with($file, $base) ? substr($file, strlen($base)) : $file;
    }

    /**
     * The first line of $file (relative to the repository root) that contains
     * $needle, as a source, or null when no line does.
     */
    public function lineOf(string $file, string $needle): ?string
    {
        return $this->linesOf($file, $needle)[0] ?? null;
    }

    /**
     * Every line of $file (relative to the repository root) that contains $needle, as sources.
     *
     * @return list<string>
     */
    public function linesOf(string $file, string $needle): array
    {
        $path = base_path($file);
        $sources = [];

        foreach ((is_file($path) ? file($path) : false) ?: [] as $index => $line) {
            if (str_contains($line, $needle)) {
                $sources[] = $file.':'.($index + 1);
            }
        }

        return $sources;
    }

    /**
     * The vendor package (`laravel/fortify`) a file belongs to, or null for app code.
     */
    public function package(string $file): ?string
    {
        $relative = $this->relative($file);

        if (! str_starts_with($relative, 'vendor/')) {
            return null;
        }

        return implode('/', array_slice(explode('/', $relative), 1, 2));
    }
}
