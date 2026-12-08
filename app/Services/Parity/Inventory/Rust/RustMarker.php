<?php

namespace App\Services\Parity\Inventory\Rust;

/**
 * One `// @parity <id> [partial|done]` comment of the Rust code: it claims the
 * code right below it implements the inventory item $id. $ref is that code's
 * `path:line`, relative to the repository root.
 */
final readonly class RustMarker
{
    public function __construct(
        public string $id,
        public RustStatus $status,
        public string $ref,
    ) {}
}
