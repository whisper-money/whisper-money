<?php

namespace App\Services\Parity\Tests;

/**
 * The phpunit.xml test suites, one per directory under tests/.
 */
enum Suite: string
{
    case Feature = 'Feature';
    case Unit = 'Unit';
    case Browser = 'Browser';
    case Performance = 'Performance';

    /**
     * The suite a test file belongs to, from its path relative to the project root.
     */
    public static function fromPath(string $relativePath): ?self
    {
        return self::tryFrom(explode('/', $relativePath)[1] ?? '');
    }
}
