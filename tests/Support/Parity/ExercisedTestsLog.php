<?php

namespace Tests\Support\Parity;

use RuntimeException;

/**
 * The sidecar of a rust-mode run that `parity:score --rust-exercised` reads: one JSON line per test
 * that ran against Rust, `{"id": "<test ID>", "routes": ["GET /privacy"]}`, empty `routes` when
 * none of its requests reached a Rust route (see {@see ExercisedRoutes}).
 *
 * Each test process appends to a file of its own, `rust-exercised-<process>.jsonl`, in
 * `PARITY_RUST_EXERCISED_DIR` (default `build/parity`): parallel workers and CI jobs whose
 * artifacts are merged never write to the same file. Lines from an earlier run stay, so delete
 * `build/parity/rust-exercised-*.jsonl` before a run, as CI starts from a clean checkout.
 */
final class ExercisedTestsLog
{
    private static ?self $default = null;

    public function __construct(private readonly string $path) {}

    /**
     * This process's sidecar.
     */
    public static function default(): self
    {
        return self::$default ??= self::forProcess(ParityTarget::environment('UNIQUE_TEST_TOKEN') ?? uniqid(more_entropy: true));
    }

    /**
     * @param  string  $process  unique to the test process: paratest's `UNIQUE_TEST_TOKEN` in a worker
     */
    public static function forProcess(string $process): self
    {
        $directory = ParityTarget::environment('PARITY_RUST_EXERCISED_DIR') ?? dirname(__DIR__, 3).'/build/parity';
        $process = preg_replace('/[^\w-]/', '-', $process);

        return new self(rtrim($directory, '/')."/rust-exercised-{$process}.jsonl");
    }

    public function path(): string
    {
        return $this->path;
    }

    /**
     * @param  list<string>  $routes
     */
    public function append(string $id, array $routes): void
    {
        $directory = dirname($this->path);

        if (! is_dir($directory) && ! @mkdir($directory, recursive: true) && ! is_dir($directory)) {
            throw new RuntimeException("Cannot create {$directory} for the rust-mode sidecar.");
        }

        $line = json_encode(['id' => $id, 'routes' => $routes], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)."\n";

        if (file_put_contents($this->path, $line, FILE_APPEND | LOCK_EX) === false) {
            throw new RuntimeException("Cannot write the rust-mode sidecar {$this->path}.");
        }
    }
}
