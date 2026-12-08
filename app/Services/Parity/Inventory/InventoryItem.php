<?php

namespace App\Services\Parity\Inventory;

/**
 * One thing the Rust backend has to implement. The collectors fill the
 * identity and description; `rust_status`, `rust_ref` and `covered_by` are
 * owned by later steps and only carried over by the repository.
 */
final readonly class InventoryItem
{
    /**
     * @param  array<string, mixed>  $signature
     */
    public function __construct(
        public string $id,
        public string $kind,
        public string $source,
        public array $signature,
    ) {}

    /**
     * @param  array<string, mixed>  $signature
     */
    public static function make(string $kind, string $key, string $source, array $signature = []): self
    {
        return new self("{$kind}:{$key}", $kind, $source, $signature);
    }
}
