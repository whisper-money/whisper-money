<?php

namespace App\Services\Parity\Inventory\Rust;

use RuntimeException;

/**
 * Markers that can't be read: they claim nothing until they are fixed, so the
 * inventory must not be written without them.
 */
class InvalidRustMarkersException extends RuntimeException
{
    /**
     * @param  list<string>  $problems  one `path:line: what is wrong` per marker
     */
    public function __construct(public readonly array $problems)
    {
        parent::__construct("Invalid Rust parity markers:\n".implode("\n", $problems));
    }
}
