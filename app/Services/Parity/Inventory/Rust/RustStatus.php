<?php

namespace App\Services\Parity\Inventory\Rust;

/**
 * How much of an inventory item the Rust code implements, as its markers claim.
 */
enum RustStatus: string
{
    case Missing = 'missing';
    case Partial = 'partial';
    case Done = 'done';

    /**
     * What the item counts towards the share of the inventory Rust implements.
     */
    public function weight(): float
    {
        return match ($this) {
            self::Missing => 0.0,
            self::Partial => 0.5,
            self::Done => 1.0,
        };
    }
}
