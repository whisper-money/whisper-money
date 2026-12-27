<?php

namespace App\Services\Parity;

/**
 * The Markdown pieces the parity reports share (`parity/SCORECARD.md`, the
 * README progress block), so their numbers read the same everywhere.
 */
final class Markdown
{
    /**
     * @param  list<string>  $header
     * @param  list<list<string>>  $rows
     * @return list<string>
     */
    public static function table(array $header, array $rows): array
    {
        $line = fn (array $cells): string => '| '.implode(' | ', array_map(fn (string $cell): string => str_replace('|', '\|', $cell), $cells)).' |';

        return [$line($header), '|'.str_repeat(' --- |', count($header)), ...array_map($line, $rows)];
    }

    public static function percent(?float $percent): string
    {
        return $percent === null ? 'n/a' : number_format($percent, 1).' %';
    }

    public static function number(int $number): string
    {
        return number_format($number);
    }
}
