<?php

namespace App\Services\Parity\Schema;

/**
 * How a table built by the Rust migrations compares with the one the PHP migrations build.
 */
enum TableStatus: string
{
    case Identical = 'identical';
    case Different = 'different';
    case MissingInRust = 'missing_in_rust';
    case ExtraInRust = 'extra_in_rust';
}
