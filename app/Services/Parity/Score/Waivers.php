<?php

namespace App\Services\Parity\Score;

/**
 * `parity/waivers.json`, `{test ID: reason}`: baseline tests allowed to stop
 * passing against Rust for the reason given (reviewed in the PR that adds it).
 */
final readonly class Waivers
{
    /**
     * @param  array<string, string>  $reasons  by test ID
     */
    public function __construct(public array $reasons = []) {}

    /**
     * No waivers when there is no file.
     *
     * @throws InvalidScoreInputException when the file is not an object of reasons
     */
    public static function fromFile(string $path): self
    {
        if (! is_file($path)) {
            return new self;
        }

        $document = json_decode((string) file_get_contents($path), true);
        $valid = is_array($document) && ($document === [] || ! array_is_list($document));

        foreach ($valid ? $document : [] as $reason) {
            $valid = $valid && is_string($reason) && trim($reason) !== '';
        }

        if (! $valid) {
            throw new InvalidScoreInputException("{$path} must be a JSON object of {\"test ID\": \"reason\"}, each with a reason.");
        }

        /** @var array<string, string> $document */
        ksort($document, SORT_STRING);

        return new self($document);
    }

    public function covers(string $id): bool
    {
        return isset($this->reasons[$id]);
    }
}
