<?php

namespace App\Services\Parity\Schema;

use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Process;
use RuntimeException;
use Symfony\Component\Process\ExecutableFinder;

/**
 * Builds the Rust app's schema in a parity database with its own migrations, through its
 * `migrate:fresh` command (`cargo run` in `rust/`).
 *
 * The Rust app registers the PHP schema dump (`database/schema`) as its own, and `migrate:fresh`
 * loads a connection's dump before the migrations. An empty dump is passed instead, so only what
 * the Rust migrations build gets measured.
 */
readonly class RustSchemaMigrator
{
    /**
     * What cargo and rustup need to find the toolchain and the build cache.
     */
    private const array INHERITED_VARIABLES = [
        'PATH', 'HOME', 'TMPDIR', 'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR', 'CARGO_TERM_COLOR', 'CARGO_INCREMENTAL',
    ];

    public const string MISSING_CARGO = 'cargo is not installed, so the Rust migrations cannot run: install Rust (https://rustup.rs) or pass --php-only.';

    /**
     * A cold `cargo run` compiles the whole app first.
     */
    private const int TIMEOUT_SECONDS = 1800;

    public function __construct(private string $directory = 'rust') {}

    /**
     * The `cargo` binary: on the PATH or in rustup's default `~/.cargo/bin`, or null.
     */
    public function cargo(): ?string
    {
        $home = getenv('HOME') ?: null;

        return (new ExecutableFinder)->find('cargo', null, $home === null ? [] : ["{$home}/.cargo/bin"]);
    }

    /**
     * @throws RuntimeException when cargo is missing or the migrations fail
     */
    public function migrate(ParityDatabase $database): void
    {
        $cargo = $this->cargo() ?? throw new RuntimeException(self::MISSING_CARGO);
        $emptyDump = (string) tempnam(sys_get_temp_dir(), 'parity-empty-schema-');

        try {
            $result = Process::path(base_path($this->directory))
                ->env($this->environment($database))
                ->timeout(self::TIMEOUT_SECONDS)
                ->run([$cargo, 'run', '--quiet', '--', 'migrate:fresh', '--force', "--schema-path={$emptyDump}"]);
        } finally {
            File::delete($emptyDump);
        }

        if ($result->failed()) {
            throw new RuntimeException("Rust migrations failed on [{$database->database}]:\n".$result->output().$result->errorOutput());
        }
    }

    /**
     * A clean environment: the PHP app's own variables (`LOG_CHANNEL`, `DB_*`, `DATABASE_URL`…)
     * would otherwise reach the Rust app, which reads several of the same names with other
     * allowed values. Every inherited variable is unset (`false`) except the toolchain's, and the
     * parity database's settings are added.
     *
     * @return array<string, string|false>
     */
    private function environment(ParityDatabase $database): array
    {
        $inherited = [...$_SERVER, ...$_ENV, ...getenv()];
        $unset = array_fill_keys(array_keys(array_diff_key($inherited, array_flip(self::INHERITED_VARIABLES))), false);

        return [...$unset, 'APP_ENV' => 'local', ...$database->environment()];
    }
}
