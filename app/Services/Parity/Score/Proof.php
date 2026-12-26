<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\Tests\Portability;

/**
 * What proves a test's behaviour against Rust.
 */
enum Proof: string
{
    /** The test itself, run over HTTP against the Rust server. */
    case Portable = 'portable';

    /** Its 1:1 port to `cargo test` (`rust_port`). */
    case Ported = 'ported';

    /** Another test that already exercises the same behaviour (`covered_by`). */
    case CoveredBy = 'covered_by';

    /**
     * The proof an entry of `parity/tests.json` calls for; null when nothing replaces it in Rust yet.
     *
     * @param  array{class: string, rust_port: string|null, covered_by?: string}  $test
     */
    public static function of(array $test): ?self
    {
        return match (true) {
            $test['class'] === Portability::Portable->value => self::Portable,
            $test['rust_port'] !== null => self::Ported,
            isset($test['covered_by']) => self::CoveredBy,
            default => null,
        };
    }

    /**
     * How many of these tests each proof accounts for.
     *
     * @param  list<array{class: string, rust_port: string|null, covered_by?: string}>  $tests
     * @return array{portable: int, ported: int, covered_by: int}
     */
    public static function count(array $tests): array
    {
        $proofs = array_map(self::of(...), $tests);
        $of = fn (self $proof): int => count(array_keys($proofs, $proof, true));

        return ['portable' => $of(self::Portable), 'ported' => $of(self::Ported), 'covered_by' => $of(self::CoveredBy)];
    }
}
