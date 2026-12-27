<?php

namespace App\Services\Parity\Tests;

use PhpParser\Node;

/**
 * One Pest test found in a test file, before classification.
 */
final readonly class DiscoveredTest
{
    /**
     * @param  list<Node>  $scope  The test call (closure, chained datasets) and the
     *                             `beforeEach`/`afterEach` hooks of its file and describes.
     */
    public function __construct(
        public string $id,
        public string $file,
        public Suite $suite,
        public int $line,
        public bool $hasStaticName,
        public array $scope,
    ) {}
}
