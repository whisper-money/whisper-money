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
        $start = strpos($readme, self::START);
        $end = strpos($readme, self::END);

        if ($start === false || $end === false || $end < $start || substr_count($readme, self::START) > 1 || substr_count($readme, self::END) > 1) {
            throw new InvalidScoreInputException('The README needs one `'.self::START.'` line, then one `'.self::END.'` line, around the progress block.');
        }

        $after = $start + strlen(self::START);

        return substr($readme, 0, $after)."\n".rtrim($block)."\n".substr($readme, $end);
    }
}
