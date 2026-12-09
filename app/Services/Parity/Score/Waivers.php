<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\JsonFile;

/**
 * `parity/waivers.json`, `{test ID: reason}`: baseline tests allowed to stop
 * passing against Rust for the reason given (reviewed in the PR that adds it).
 */
final readonly class Waivers
{
    /**
     * The reason `--prune-vacuous` waives a vacuous test it removes from the baseline with.
     */
    public const string VACUOUS = 'vacuous: never exercised Rust';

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

    /**
     * These waivers plus one with `$reason` for each test, keeping a test's earlier reason.
     *
     * @param  list<string>  $ids
     */
    public function adding(array $ids, string $reason): self
    {
        $reasons = $this->reasons + array_fill_keys($ids, $reason);
        ksort($reasons, SORT_STRING);

        return new self($reasons);
    }

    public function encode(): string
    {
        return JsonFile::encode((object) $this->reasons);
    }

    public function covers(string $id): bool
    {
        return isset($this->reasons[$id]);
    }
}
