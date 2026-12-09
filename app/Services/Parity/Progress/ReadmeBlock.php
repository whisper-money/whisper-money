<?php

namespace App\Services\Parity\Progress;

use App\Services\Parity\Score\InvalidScoreInputException;

/**
 * The part of a README between `<!-- parity-progress:start -->` and
 * `<!-- parity-progress:end -->`, which `parity:progress` owns.
 */
final class ReadmeBlock
{
    private const string START = '<!-- parity-progress:start -->';

    private const string END = '<!-- parity-progress:end -->';

    /**
     * The README with `$block` between the markers, in place of what was there.
     *
     * @throws InvalidScoreInputException when the markers are missing, repeated or out of order
     */
    public static function replace(string $readme, string $block): string
    {
        $starts = self::lines($readme, self::START);
        $ends = self::lines($readme, self::END);
        $start = $starts[0] ?? null;
        $end = $ends[0] ?? null;

        if (count($starts) !== 1 || count($ends) !== 1 || $end < $start) {
            throw new InvalidScoreInputException('The README needs one `'.self::START.'` line, then one `'.self::END.'` line, around the progress block.');
        }

        $after = $start + strlen(self::START);

        return substr($readme, 0, $after)."\n".rtrim($block)."\n".substr($readme, $end);
    }

    /**
     * Where the lines holding only `$marker` start: a marker quoted in prose or code doesn't count.
     *
     * @return list<int>
     */
    private static function lines(string $readme, string $marker): array
    {
        preg_match_all('/^'.preg_quote($marker, '/').'$/m', $readme, $matches, PREG_OFFSET_CAPTURE);

        return array_column($matches[0], 1);
    }
}
