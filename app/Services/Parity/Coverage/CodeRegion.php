<?php

namespace App\Services\Parity\Coverage;

/**
 * Lines of one file whose execution means an inventory item ran: a method
 * body, a closure body, a render call. `file` is relative to the repository root.
 */
final readonly class CodeRegion
{
    /**
     * @param  list<int>  $lines
     */
    public function __construct(
        public string $file,
        public array $lines,
    ) {}

    public static function span(string $file, int $start, int $end): self
    {
        return new self($file, $start > $end ? [] : range($start, $end));
    }

    /**
     * @param  list<int>  $lines
     */
    public function without(array $lines): self
    {
        return new self($this->file, array_values(array_diff($this->lines, $lines)));
    }
}
